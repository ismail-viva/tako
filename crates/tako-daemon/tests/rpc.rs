//! Step 2.2: the local JSON-RPC transport. Each test runs the real takod with its own TAKO_HOME
//! and talks to it over its socket (a named pipe on Windows).

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use interprocess::local_socket::GenericFilePath;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::tokio::prelude::*;
use tako_client::{Client, ClientError};
use tako_core::UnixMs;
use tako_core::ids::{AgentId, ProjectId, SessionId};
use tako_core::status::{AgentRole, AgentStatus, ProjectStatus, SessionStatus, WorktreeMode};
use tako_db::repo::{
    self, agent::Agent, cli_adapter::CliAdapter, project::Project, session::AgentSession,
};
use tako_proto::methods::{
    ActivityFilter, ActivityReaders, ActivitySince, ActivitySinceParams, AgentProof, Caller,
    HelloParams, Ping, Subscribe, SubscribeParams, Unsubscribe, UnsubscribeParams, topics,
};
use tako_proto::rpc::{ErrorCode, Response};
use tako_proto::{PROTOCOL_VERSION, frame, token};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const WAIT: Duration = Duration::from_secs(60);
/// The documented exit code for a bad token or a bad frame.
const BAD: u8 = 4;

struct Daemon {
    child: Child,
    socket: String,
    _home: tempfile::TempDir,
}

impl Daemon {
    fn start() -> Self {
        Self::start_in(tempfile::tempdir().unwrap())
    }

    fn start_in(home: tempfile::TempDir) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_takod"))
            .arg("--exit-on-stdin-close")
            .env("TAKO_HOME", home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _n = BufReader::new(stdout).read_line(&mut line);
            let _sent = tx.send(line);
        });
        let ready = rx.recv_timeout(WAIT).expect("takod never said ready");
        let socket = ready
            .trim_end()
            .split_once(" socket=")
            .expect("ready line names the socket")
            .1
            .to_owned();
        Self {
            child,
            socket,
            _home: home,
        }
    }
}

impl Daemon {
    fn stop(&mut self) {
        drop(self.child.stdin.take());
        let _status = self.child.wait();
    }
}

impl Daemon {
    /// The user's hello, with the token this daemon wrote.
    fn user(&self) -> HelloParams {
        let token = std::fs::read_to_string(self._home.path().join("user.token")).unwrap();
        HelloParams {
            user_token: Some(token),
            ..user()
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.stop();
    }
}

fn user() -> HelloParams {
    HelloParams {
        protocol_version: PROTOCOL_VERSION,
        client: "test".into(),
        agent: None,
        user_token: None,
    }
}

fn agent(session_id: SessionId, token: &str) -> HelloParams {
    HelloParams {
        agent: Some(AgentProof {
            session_id: session_id.to_string(),
            token: token.into(),
        }),
        ..user()
    }
}

/// A seeded home with one open and one closed agent session, both with the hash of `token`.
fn home_with_sessions(token: &str) -> (tempfile::TempDir, SessionId, SessionId) {
    let home = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&home.path().join("tako.db")).unwrap();
    tako_db::seed::seed_builtins(&conn).unwrap();
    let now = UnixMs::from_millis(1_800_000_000_000);
    let cli = repo::list::<CliAdapter>(&conn).unwrap()[0].id;
    let project = repo::insert(
        &conn,
        ProjectId::from_parts(now, 1),
        &Project {
            name: "Shop".into(),
            key_prefix: "SHOP".parse().unwrap(),
            description: None,
            status: ProjectStatus::Backlog,
            lead_agent_id: None,
            next_task_no: 1,
            archived_at: None,
        },
    )
    .unwrap()
    .id;
    let agent = repo::insert(
        &conn,
        AgentId::from_parts(now, 1),
        &Agent {
            name: "Nova".into(),
            code_name: "nova".parse().unwrap(),
            role: AgentRole::Developer,
            title: None,
            icon: None,
            color: None,
            status: AgentStatus::Active,
            rank: 1,
            reports_to_agent_id: None,
            capabilities_json: "[]".into(),
            instructions: None,
            permissions_json: "{}".into(),
            cli_adapter_id: cli,
            model: None,
            extra_args: None,
            default_worktree_mode: WorktreeMode::Shared,
            max_concurrent_sessions: 3,
        },
    )
    .unwrap()
    .id;
    let session = |seq: u32, closed: Option<UnixMs>| AgentSession {
        assignment_id: None,
        project_id: project,
        agent_id: agent,
        task_id: None,
        task_workspace_id: None,
        seq,
        handle: format!("nova@SHOP.{seq}"),
        status: if closed.is_some() {
            SessionStatus::Closed
        } else {
            SessionStatus::Starting
        },
        stop_reason: None,
        worktree_mode: WorktreeMode::Shared,
        worktree_path: "/tmp/wt".into(),
        branch: "tako/x".into(),
        pid: None,
        cols: None,
        rows: None,
        resume_token: None,
        transcript_path: None,
        transcript_offset: 0,
        token_hash: token::hash(token),
        last_output_at: None,
        last_heartbeat_at: None,
        last_attached_at: None,
        started_at: Some(now),
        stopped_at: closed,
        completed_at: None,
        closed_at: closed,
        closed_reason: closed.map(|_| tako_core::status::CloseReason::TaskFinished),
    };
    let open = repo::insert(&conn, SessionId::from_parts(now, 1), &session(1, None))
        .unwrap()
        .id;
    let shut = repo::insert(&conn, SessionId::from_parts(now, 2), &session(2, Some(now)))
        .unwrap()
        .id;
    (home, open, shut)
}

fn rt() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

async fn timeout<T>(f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, f).await.expect("timed out")
}

fn bad_exit(result: Result<impl std::fmt::Debug, ClientError>) -> u8 {
    result.expect_err("should have been refused").exit_code()
}

/// Sends raw bytes and returns the one response and whether the daemon then closed.
async fn raw(socket: &str, bytes: &[u8]) -> (Response, bool) {
    let mut stream = Stream::connect(socket.to_fs_name::<GenericFilePath>().unwrap())
        .await
        .unwrap();
    stream.write_all(bytes).await.unwrap();
    let mut decoder = frame::Decoder::new();
    let mut buf = [0u8; 4096];
    let response = loop {
        if let Some(f) = decoder.next_frame().unwrap() {
            break serde_json::from_slice::<Response>(&f).unwrap();
        }
        let n = timeout(stream.read(&mut buf)).await.unwrap();
        assert!(n > 0, "closed without a response");
        decoder.push(&buf[..n]);
    };
    let closed = matches!(timeout(stream.read(&mut buf)).await, Ok(0) | Err(_));
    (response, closed)
}

fn code(r: &Response) -> ErrorCode {
    r.error
        .as_ref()
        .and_then(|e| e.kind())
        .expect("an error response")
}

#[test]
fn a_user_client_round_trips_and_gets_events() {
    let d = Daemon::start();
    rt().block_on(async {
        let (mut c, hello) = timeout(Client::connect(&d.socket, &d.user())).await.unwrap();
        assert_eq!(hello.caller, Caller::User);
        assert_eq!(hello.protocol_version, PROTOCOL_VERSION);
        assert_eq!(timeout(c.call::<Ping>(&())).await.unwrap(), "pong");
        let sub = timeout(c.call::<Subscribe>(&SubscribeParams {
            topic: topics::DAEMON_HEARTBEAT.into(),
            ..Default::default()
        }))
        .await
        .unwrap();
        let event = timeout(c.next_event()).await.unwrap();
        assert_eq!(event.subscription, sub);
        assert_eq!(event.topic, topics::DAEMON_HEARTBEAT);
        assert!(event.data["at"].as_i64().unwrap() > 0);
        assert!(timeout(c.call::<Unsubscribe>(&UnsubscribeParams { subscription: sub })).await.unwrap());
        let unknown = timeout(c.call::<Subscribe>(&SubscribeParams { topic: "nope".into(), ..Default::default() })).await;
        assert!(matches!(unknown, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::InvalidParams)));
        // Still usable after a refused call.
        assert_eq!(timeout(c.call::<Ping>(&())).await.unwrap(), "pong");
    });
}

#[test]
fn agents_need_a_matching_token_for_an_open_session() {
    let good = token::encode(&[7; token::TOKEN_BYTES]);
    let (home, open, closed) = home_with_sessions(&good);
    let d = Daemon::start_in(home);
    rt().block_on(async {
        let (mut c, hello) = timeout(Client::connect(&d.socket, &agent(open, &good)))
            .await
            .unwrap();
        assert_eq!(
            hello.caller,
            Caller::Agent {
                session_id: open.to_string()
            }
        );
        assert_eq!(timeout(c.call::<Ping>(&())).await.unwrap(), "pong");

        let wrong = token::encode(&[8; token::TOKEN_BYTES]);
        assert_eq!(
            bad_exit(timeout(Client::connect(&d.socket, &agent(open, &wrong))).await),
            BAD
        );
        // The token proves the session; a stale session id (a closed tab after a clear) is
        // only a hint, so the token still finds the open session.
        let (_, after_clear) = timeout(Client::connect(&d.socket, &agent(closed, &good)))
            .await
            .unwrap();
        assert_eq!(
            after_clear.caller,
            Caller::Agent {
                session_id: open.to_string()
            }
        );
        // A user hello needs this run's user token.
        assert_eq!(
            bad_exit(timeout(Client::connect(&d.socket, &user())).await),
            BAD
        );
        let stale = HelloParams {
            user_token: Some(token::encode(&[1; token::TOKEN_BYTES])),
            ..user()
        };
        assert_eq!(
            bad_exit(timeout(Client::connect(&d.socket, &stale)).await),
            BAD
        );
        // Closing the session ends what its connection may do: its subscription gets no more
        // events, and its next request is refused.
        timeout(c.call::<Subscribe>(&SubscribeParams {
            topic: topics::ACTIVITY.into(),
            ..Default::default()
        }))
        .await
        .unwrap();
        let db = tako_db::open(&d._home.path().join("tako.db")).unwrap();
        db.execute(
            "UPDATE agent_session SET closed_at = 1 WHERE id = ?1",
            [open.to_string()],
        )
        .unwrap();
        let (mut u, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        timeout(
            u.call::<tako_proto::setup::ProjectCreate>(&tako_proto::setup::CreateParams {
                fields: serde_json::from_value(
                    serde_json::json!({"name": "P", "key_prefix": "PP"}),
                )
                .unwrap(),
            }),
        )
        .await
        .unwrap();
        let quiet = tokio::time::timeout(Duration::from_secs(1), c.next_event()).await;
        assert!(quiet.is_err(), "a closed session still got {quiet:?}");
        assert!(timeout(c.call::<Ping>(&())).await.is_err());
        // With its session closed, the token proves nothing, whatever session id comes with it.
        let unknown = SessionId::from_parts(UnixMs::from_millis(1), 9);
        assert_eq!(
            bad_exit(timeout(Client::connect(&d.socket, &agent(unknown, &good))).await),
            BAD
        );
        let mut garbled = agent(open, &good);
        garbled.agent.as_mut().unwrap().session_id = "not-an-id".into();
        assert_eq!(
            bad_exit(timeout(Client::connect(&d.socket, &garbled)).await),
            BAD
        );
    });
}

#[test]
fn a_wrong_protocol_version_is_refused() {
    let d = Daemon::start();
    rt().block_on(async {
        let old = HelloParams {
            protocol_version: PROTOCOL_VERSION + 1,
            ..user()
        };
        let err = timeout(Client::connect(&d.socket, &old)).await.unwrap_err();
        assert!(
            matches!(&err, ClientError::Rpc(e) if e.kind() == Some(ErrorCode::VersionMismatch))
        );
        assert_eq!(err.exit_code(), BAD);
    });
}

#[test]
fn bad_frames_are_refused_and_the_connection_closed() {
    let d = Daemon::start();
    rt().block_on(async {
        let oversize = u32::MAX.to_be_bytes();
        let (r, closed) = raw(&d.socket, &oversize).await;
        assert_eq!(code(&r), ErrorCode::ParseError);
        assert!(r.id.is_none() && closed);
        assert_eq!(r.error.unwrap().exit_code(), BAD);

        let (r, closed) = raw(&d.socket, &0u32.to_be_bytes()).await;
        assert_eq!(code(&r), ErrorCode::ParseError);
        assert!(closed);

        let (r, closed) = raw(&d.socket, &frame::encode(b"{not json").unwrap()).await;
        assert_eq!(code(&r), ErrorCode::ParseError);
        assert!(closed);
        assert_eq!(r.error.unwrap().exit_code(), BAD);

        let ping_first = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let (r, closed) = raw(&d.socket, &frame::encode(ping_first).unwrap()).await;
        assert_eq!(code(&r), ErrorCode::InvalidRequest);
        assert!(closed);

        // The daemon is still fine.
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        assert_eq!(timeout(c.call::<Ping>(&())).await.unwrap(), "pong");
    });
}

#[cfg(unix)]
#[test]
fn the_socket_is_private_and_removed_on_stop() {
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;
    let mut d = Daemon::start();
    let mode = std::fs::metadata(&d.socket).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    d.stop();
    assert!(!Path::new(&d.socket).exists(), "the socket outlived takod");
}

#[test]
fn activity_since_and_filtered_subscribe_work_over_the_socket() {
    let d = Daemon::start();
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        let r = timeout(c.call::<ActivitySince>(&ActivitySinceParams::default()))
            .await
            .unwrap();
        assert!(r.entries.is_empty());
        assert_eq!(r.until, 0);
        let sub = |entity_type: &str| SubscribeParams {
            topic: topics::ACTIVITY.into(),
            filter: ActivityFilter {
                entity_type: Some(entity_type.into()),
                ..Default::default()
            },
        };
        let bad = timeout(c.call::<Subscribe>(&sub("not_an_entity"))).await;
        assert!(
            matches!(bad, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::InvalidParams))
        );
        timeout(c.call::<Subscribe>(&sub("task"))).await.unwrap();
        assert_eq!(timeout(c.call::<Ping>(&())).await.unwrap(), "pong");
    });
}

#[test]
fn the_notifier_reader_registers_and_has_no_lag() {
    let d = Daemon::start();
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        // It registers when the reactor loop starts, which can be just after the ready line.
        let readers = timeout(async {
            loop {
                let r = c.call::<ActivityReaders>(&()).await.unwrap();
                if !r.is_empty() {
                    break r;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        let notifier = readers
            .iter()
            .find(|r| r.name == "notifier")
            .expect("notifier reader");
        assert_eq!(notifier.lag, 0);
    });
}

#[test]
fn the_hello_handshake_is_enforced_and_unknown_methods_refused() {
    let d = Daemon::start();
    rt().block_on(async {
        // A method before hello is refused (the connection is then closed).
        let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
        let (r, _) = raw(&d.socket, &frame::encode(ping).unwrap()).await;
        assert_eq!(code(&r), ErrorCode::InvalidRequest);
        // A second hello and an unknown method are refused on a live connection.
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user())).await.unwrap();
        let again = timeout(c.call::<tako_proto::methods::Hello>(&d.user())).await;
        assert!(matches!(again, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::InvalidRequest)));
        let unknown = timeout(c.call::<Nope>(&())).await;
        assert!(matches!(unknown, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::MethodNotFound)));
        assert_eq!(timeout(c.call::<Ping>(&())).await.unwrap(), "pong");
    });
}

struct Nope;
impl tako_proto::methods::Method for Nope {
    const NAME: &'static str = "nope";
    type Params = ();
    type Result = serde_json::Value;
}

/// Step 3.2: a session the daemon found live at start is interrupted; attaching shows its
/// stored screen (none yet) with no stream; typing into it is refused; agents can't use
/// session methods.
#[test]
fn session_methods_are_the_users_and_need_a_process() {
    use tako_proto::session::{
        AttachResult, InputParams, SessionAttach, SessionInput, SessionParams,
    };
    let good = token::encode(&[7; token::TOKEN_BYTES]);
    let (home, open, _closed) = home_with_sessions(&good);
    let d = Daemon::start_in(home);
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        let attached: AttachResult = timeout(c.call::<SessionAttach>(&SessionParams {
            session: open.to_string(),
        }))
        .await
        .unwrap();
        assert_eq!(attached.status, "interrupted");
        assert_eq!((attached.screen, attached.subscription), (None, None));
        let typed = timeout(c.call::<SessionInput>(&InputParams {
            session: open.to_string(),
            text: "hi".into(),
            paste: false,
        }))
        .await;
        assert!(
            matches!(typed, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::InvalidParams))
        );

        let (mut a, _) = timeout(Client::connect(&d.socket, &agent(open, &good)))
            .await
            .unwrap();
        let refused = timeout(a.call::<SessionAttach>(&SessionParams {
            session: open.to_string(),
        }))
        .await;
        assert!(
            matches!(refused, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::NotPermitted))
        );
    });
}

#[test]
fn agent_mode_is_the_agents_and_scoped_to_its_session() {
    use tako_proto::agent::{Who, WhoParams, Whoami};
    let good = token::encode(&[7; token::TOKEN_BYTES]);
    let (home, open, _closed) = home_with_sessions(&good);
    let d = Daemon::start_in(home);
    rt().block_on(async {
        let (mut a, _) = timeout(Client::connect(&d.socket, &agent(open, &good)))
            .await
            .unwrap();
        let me = timeout(a.call::<Whoami>(&())).await.unwrap();
        assert_eq!(me.handle, "nova@SHOP.1");
        assert_eq!(me.session_id, open.to_string());
        assert_eq!((me.task, me.lead), (None, false));
        assert!(me.permissions.is_empty());
        // A session with no task is assigned to nothing (exit code 5).
        let who = timeout(a.call::<Who>(&WhoParams { all: true })).await;
        assert!(
            matches!(&who, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::NotAssigned))
        );
        assert_eq!(who.unwrap_err().exit_code(), 5);

        // The user has no agent identity.
        let (mut u, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        let refused = timeout(u.call::<Whoami>(&())).await;
        assert!(
            matches!(refused, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::NotPermitted))
        );

        // An agent reads only its own project's activity, whatever filter it sends.
        let other = timeout(
            u.call::<tako_proto::setup::ProjectCreate>(&tako_proto::setup::CreateParams {
                fields: serde_json::from_value(
                    serde_json::json!({"name": "P", "key_prefix": "PP"}),
                )
                .unwrap(),
            }),
        )
        .await
        .unwrap();
        let other_id = other["id"].as_str().unwrap().to_owned();
        let seen = timeout(u.call::<ActivitySince>(&ActivitySinceParams {
            after: 0,
            limit: None,
            filter: ActivityFilter {
                project_id: Some(other_id.clone()),
                ..ActivityFilter::default()
            },
        }))
        .await
        .unwrap();
        assert!(!seen.entries.is_empty(), "the user sees the new project");
        let hidden = timeout(a.call::<ActivitySince>(&ActivitySinceParams {
            after: 0,
            limit: None,
            filter: ActivityFilter {
                project_id: Some(other_id.clone()),
                ..ActivityFilter::default()
            },
        }))
        .await
        .unwrap();
        assert!(
            hidden
                .entries
                .iter()
                .all(|e| e.project_id.as_deref() != Some(other_id.as_str())),
            "an agent read another project's activity"
        );
        // Reader lag is the user's.
        let lag = timeout(a.call::<ActivityReaders>(&())).await;
        assert!(
            matches!(lag, Err(ClientError::Rpc(e)) if e.kind() == Some(ErrorCode::NotPermitted))
        );
    });
}
