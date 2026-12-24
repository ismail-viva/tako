//! Step 2.5: the setup methods over the real socket, against a real takod.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, dead_code)]

use std::io::{BufRead as _, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};
use tako_client::{Client, ClientError};
use tako_core::UnixMs;
use tako_core::ids::{AgentId, ProjectId, SessionId};
use tako_core::status::{AgentStatus, SessionStatus, WorktreeMode};
use tako_db::repo::{
    self, agent::Agent, cli_adapter::CliAdapter, project::Project, session::AgentSession,
};
use tako_proto::methods::{AgentProof, HelloParams};
use tako_proto::rpc::ErrorCode;
use tako_proto::setup::{
    AgentCreate, AgentRetire, AgentUpdate, CreateParams, IdParams, ListParams, ProjectArchive,
    ProjectCreate, ProjectUpdate, RoleDefaultRemove, RoleDefaultSet, SettingGet, SettingGetParams,
    SettingSet, SettingSetParams, SetupList, TemplateCreate, TemplateDuplicate,
    TemplateDuplicateParams, TemplatePreview, TemplatePreviewParams, TemplateReset,
    TemplateResetParams, TemplateUpdate, UpdateParams, WorkspaceAdd, WorkspaceAddParams,
};
use tako_proto::{PROTOCOL_VERSION, token};

const WAIT: Duration = Duration::from_secs(60);
/// The documented exit code for a bad token or a bad frame.
const BAD: u8 = 4;

struct Daemon {
    child: Child,
    socket: String,
    home: std::path::PathBuf,
    _home: Option<tempfile::TempDir>,
}

impl Daemon {
    fn start() -> Self {
        Self::start_in(tempfile::tempdir().unwrap())
    }

    fn start_in(home: tempfile::TempDir) -> Self {
        let mut d = Self::start_at(home.path());
        d._home = Some(home);
        d
    }

    fn home(&self) -> &Path {
        &self.home
    }

    fn start_at(home: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_takod"))
            .arg("--exit-on-stdin-close")
            .env("TAKO_HOME", home)
            .env(
                "PATH",
                tako_testkit::path_without_agents(&home.join("stubs")).unwrap(),
            )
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
            home: home.to_owned(),
            _home: None,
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
        let token = std::fs::read_to_string(self.home.join("user.token")).unwrap();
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
            role: tako_core::role::DEVELOPER.parse().unwrap(),
            title: None,
            icon: None,
            color: None,
            status: AgentStatus::Active,
            rank: 1,
            instructions: None,
            permissions_json: "{}".into(),
            cli_adapter_id: cli,
            model: None,
            model_economy: None,
            model_performance: None,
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
        model: None,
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

fn fields(v: Value) -> CreateParams {
    CreateParams {
        fields: v.as_object().unwrap().clone(),
    }
}

fn id(v: &Value) -> String {
    v["id"].as_str().unwrap().to_owned()
}

fn git_init(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
    assert!(
        Command::new("git")
            .arg("init")
            .arg("-q")
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}

fn refused<T: std::fmt::Debug>(r: Result<T, ClientError>) -> ErrorCode {
    match r.expect_err("should have been refused") {
        ClientError::Rpc(e) => e.kind().expect("a known error code"),
        other => panic!("not an rpc error: {other:?}"),
    }
}

async fn list(c: &mut Client, table: &str) -> Vec<Value> {
    timeout(c.call::<SetupList>(&ListParams {
        table: table.into(),
    }))
    .await
    .unwrap()
}

#[test]
fn every_setup_method_works_over_the_socket() {
    let d = Daemon::start();
    let repos = tempfile::tempdir().unwrap();
    let be = repos.path().join("be");
    git_init(&be);
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();

        // project.create / update, setting.get / set
        let p = timeout(c.call::<ProjectCreate>(&fields(json!({
            "name": "Shop", "key_prefix": "SHOP", "max_parallel_tasks": 3
        }))))
        .await
        .unwrap();
        let pid = id(&p);
        let dup =
            timeout(c.call::<ProjectCreate>(&fields(json!({"name": "X", "key_prefix": "SHOP"}))))
                .await;
        assert!(dup.is_err());
        let up = timeout(
            c.call::<ProjectUpdate>(&UpdateParams {
                id: pid.clone(),
                fields: json!({"description": "A shop"})
                    .as_object()
                    .unwrap()
                    .clone(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(up["description"], "A shop");
        let got = timeout(c.call::<SettingGet>(&SettingGetParams {
            key: "automation.max_parallel_tasks".into(),
            project_id: Some(pid.clone()),
            ..Default::default()
        }))
        .await
        .unwrap();
        assert_eq!(
            (got.value, got.from.as_deref()),
            (json!(3), Some("project"))
        );
        timeout(c.call::<SettingSet>(&SettingSetParams {
            key: "automation.max_parallel_tasks".into(),
            scope: "global".into(),
            scope_id: None,
            value: json!(5),
        }))
        .await
        .unwrap();
        let global = timeout(c.call::<SettingGet>(&SettingGetParams {
            key: "automation.max_parallel_tasks".into(),
            ..Default::default()
        }))
        .await
        .unwrap();
        assert_eq!(
            (global.value, global.from.as_deref()),
            (json!(5), Some("global"))
        );
        let bad = timeout(c.call::<SettingSet>(&SettingSetParams {
            key: "automation.max_parallel_tasks".into(),
            scope: "global".into(),
            scope_id: None,
            value: json!("x"),
        }))
        .await;
        assert!(bad.is_err());

        // workspace.add
        let w = timeout(c.call::<WorkspaceAdd>(&WorkspaceAddParams {
            project_id: pid.clone(),
            path: be.to_string_lossy().into(),
            name: "Backend".into(),
            description: "API".into(),
            ..Default::default()
        }))
        .await
        .unwrap();
        assert_eq!(
            (w["short_code"].as_str(), w["status"].as_str()),
            (Some("bac"), Some("active"))
        );

        // agent.create / update / retire
        let cli = list(&mut c, "setting").await; // keeps the connection exercised
        drop(cli);
        let cli_id = {
            let conn = tako_db::open(&d.home().join("tako.db")).unwrap();
            repo::list::<CliAdapter>(&conn).unwrap()[0].id.to_string()
        };
        let a = timeout(c.call::<AgentCreate>(&fields(json!({
            "name": "Nova", "code_name": "nova", "role": "developer", "rank": 1,
            "cli_adapter_id": cli_id, "default_worktree_mode": "shared",
            "permissions_json": {"may_message_user": false}
        }))))
        .await
        .unwrap();
        let aid = id(&a);
        let bad_agent = timeout(c.call::<AgentCreate>(&fields(json!({
            "name": "B", "code_name": "bad", "role": "developer", "rank": 1,
            "cli_adapter_id": cli_id, "default_worktree_mode": "shared",
            "permissions_json": {"may_fly": true}
        }))))
        .await;
        assert!(bad_agent.is_err());
        let renamed = timeout(c.call::<AgentUpdate>(&UpdateParams {
            id: aid.clone(),
            fields: json!({"title": "Dev"}).as_object().unwrap().clone(),
        }))
        .await
        .unwrap();
        assert_eq!(renamed["title"], "Dev");
        let code = timeout(c.call::<AgentUpdate>(&UpdateParams {
            id: aid.clone(),
            fields: json!({"code_name": "other"}).as_object().unwrap().clone(),
        }))
        .await;
        assert!(code.is_err(), "code_name never changes");

        // role_default.set (twice moves) / remove
        let rd = |sort: i64| {
            fields(json!({"project_id": pid, "role": "developer", "agent_id": aid, "sort": sort}))
        };
        let r1 = timeout(c.call::<RoleDefaultSet>(&rd(2))).await.unwrap();
        let r2 = timeout(c.call::<RoleDefaultSet>(&rd(1))).await.unwrap();
        assert_eq!((id(&r1), r2["sort"].clone()), (id(&r2), json!(1)));
        assert_eq!(list(&mut c, "project_role_default").await.len(), 1);
        assert!(
            timeout(c.call::<RoleDefaultRemove>(&IdParams { id: id(&r1) }))
                .await
                .unwrap()
        );
        assert!(
            !timeout(c.call::<RoleDefaultRemove>(&IdParams { id: id(&r1) }))
                .await
                .unwrap()
        );

        let retired = timeout(c.call::<AgentRetire>(&IdParams { id: aid.clone() }))
            .await
            .unwrap();
        assert_eq!(retired["status"], "retired");

        // templates
        let t = timeout(c.call::<TemplateCreate>(&fields(json!({
            "kind": "launch", "name": "mine", "body": "Hi {{agent.name}}"
        }))))
        .await
        .unwrap();
        let bad_t = timeout(c.call::<TemplateCreate>(&fields(json!({
            "kind": "launch", "name": "bad", "body": "{{nope}}"
        }))))
        .await;
        assert!(bad_t.is_err());
        let copy = timeout(c.call::<TemplateDuplicate>(&TemplateDuplicateParams {
            id: id(&t),
            name: "copy".into(),
        }))
        .await
        .unwrap();
        assert_eq!(
            (copy["name"].as_str(), &copy["body"]),
            (Some("copy"), &t["body"])
        );
        let builtin = list(&mut c, "prompt_template")
            .await
            .into_iter()
            .find(|t| t["is_builtin"] == 1 && t["kind"] == "launch")
            .expect("a built-in launch template");
        // A built-in whose body was changed says so, until it is reset.
        assert_eq!(builtin["edited"], false);
        timeout(
            c.call::<TemplateUpdate>(&UpdateParams {
                id: id(&builtin),
                fields: json!({"body": "Hi {{agent.name}}"})
                    .as_object()
                    .unwrap()
                    .clone(),
            }),
        )
        .await
        .unwrap();
        let edited = |rows: Vec<Value>| {
            rows.into_iter()
                .find(|t| t["id"] == builtin["id"])
                .map(|t| t["edited"].clone())
        };
        assert_eq!(
            edited(list(&mut c, "prompt_template").await),
            Some(json!(true))
        );
        let reset = timeout(c.call::<TemplateReset>(&TemplateResetParams {
            kind: "launch".into(),
            name: builtin["name"].as_str().unwrap().into(),
        }))
        .await
        .unwrap();
        assert_eq!(reset["body"], builtin["body"]);
        assert_eq!(
            edited(list(&mut c, "prompt_template").await),
            Some(json!(false))
        );
        // The preview explains every variable: its sample value and what it is.
        let shown = timeout(c.call::<TemplatePreview>(&TemplatePreviewParams {
            body: "Hi {{agent.name}}".into(),
        }))
        .await
        .unwrap();
        assert_eq!(shown.text, "Hi Nova");
        assert_eq!(shown.about.len(), shown.known.len());
        let name = shown.about.iter().find(|v| v.name == "agent.name").unwrap();
        assert_eq!(
            (name.sample.as_str(), name.help.as_str()),
            ("Nova", "The agent's display name")
        );

        // archive, and the lists
        let archived = timeout(c.call::<ProjectArchive>(&IdParams { id: pid.clone() }))
            .await
            .unwrap();
        assert!(!archived["archived_at"].is_null());
        assert!(
            timeout(c.call::<ProjectArchive>(&IdParams { id: pid.clone() }))
                .await
                .is_err()
        );
        assert_eq!(list(&mut c, "workspace").await.len(), 1);
        assert_eq!(list(&mut c, "project").await.len(), 1);
        // Nova and the six built-in ones.
        assert_eq!(list(&mut c, "agent").await.len(), 7);
        assert!(
            timeout(c.call::<SetupList>(&ListParams {
                table: "nope".into()
            }))
            .await
            .is_err()
        );
    });
}

#[test]
fn non_git_and_nested_paths_are_refused() {
    let d = Daemon::start();
    let repos = tempfile::tempdir().unwrap();
    let be = repos.path().join("be");
    git_init(&be);
    let plain = repos.path().join("plain");
    std::fs::create_dir(&plain).unwrap();
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        let p = timeout(
            c.call::<ProjectCreate>(&fields(json!({"name": "Shop", "key_prefix": "SHOP"}))),
        )
        .await
        .unwrap();
        let add = |path: &Path| WorkspaceAddParams {
            project_id: id(&p),
            path: path.to_string_lossy().into(),
            name: "W".into(),
            description: String::new(),
            ..Default::default()
        };
        std::fs::create_dir(be.join("sub")).unwrap();
        for bad in [plain.clone(), be.join("sub"), repos.path().join("gone")] {
            assert!(
                timeout(c.call::<WorkspaceAdd>(&add(&bad))).await.is_err(),
                "{bad:?}"
            );
        }
        assert!(list(&mut c, "workspace").await.is_empty());
        // A branch the repo doesn't have is refused too.
        let no_branch = WorkspaceAddParams {
            default_branch: Some("no-such-branch".into()),
            ..add(&be)
        };
        assert!(timeout(c.call::<WorkspaceAdd>(&no_branch)).await.is_err());
        let w = timeout(c.call::<WorkspaceAdd>(&add(&be))).await.unwrap();
        // Still usable after refusals.
        assert_eq!(list(&mut c, "workspace").await.len(), 1);

        // A named branch that exists, and a verify command stored as the workspace's setting.
        let fe = repos.path().join("fe");
        git_init(&fe);
        // A branch exists once it has a commit.
        assert!(
            Command::new("git")
                .args(["-c", "user.name=T", "-c", "user.email=t@example.com", "-C"])
                .arg(&fe)
                .args(["commit", "-q", "--allow-empty", "-m", "first"])
                .status()
                .unwrap()
                .success()
        );
        let branch = w["default_branch"].as_str().unwrap().to_owned();
        let w2 = timeout(c.call::<WorkspaceAdd>(&WorkspaceAddParams {
            default_branch: Some(branch.clone()),
            verify_command: Some("cargo test".into()),
            ..add(&fe)
        }))
        .await
        .unwrap();
        assert_eq!(w2["default_branch"].as_str(), Some(branch.as_str()));
        let verify = timeout(c.call::<SettingGet>(&SettingGetParams {
            key: "verify.command".into(),
            workspace_id: Some(id(&w2)),
            ..Default::default()
        }))
        .await
        .unwrap();
        assert_eq!(
            (verify.value, verify.from.as_deref()),
            (json!("cargo test"), Some("workspace"))
        );
    });
}

#[test]
fn an_agent_caller_cannot_change_setup() {
    let (home, open, _shut) = home_with_sessions("secret");
    let d = Daemon::start_in(home);
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &agent(open, "secret")))
            .await
            .unwrap();
        let denied =
            timeout(c.call::<ProjectCreate>(&fields(json!({"name": "X", "key_prefix": "XX"}))))
                .await;
        assert_eq!(refused(denied), ErrorCode::NotPermitted);
        let denied = timeout(c.call::<SettingSet>(&SettingSetParams {
            key: "automation.max_parallel_tasks".into(),
            scope: "global".into(),
            scope_id: None,
            value: json!(2),
        }))
        .await;
        assert_eq!(refused(denied), ErrorCode::NotPermitted);
        // Reads are the user's too, and the connection still works after refusals.
        let denied = timeout(c.call::<SetupList>(&ListParams {
            table: "project".into(),
        }))
        .await;
        assert_eq!(refused(denied), ErrorCode::NotPermitted);
        let conn = tako_db::open(&d.home().join("tako.db")).unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM project", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "only the seeded project");
    });
}

/// The path check runs in the background after "ready", so wait for it.
async fn status_becomes(c: &mut Client, want: &str) {
    for _ in 0..200 {
        if list(c, "workspace").await[0]["status"] == want {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("workspace status never became {want}");
}

#[test]
fn a_deleted_workspace_path_is_missing_after_restart() {
    let home = tempfile::tempdir().unwrap();
    let repos = tempfile::tempdir().unwrap();
    let be = repos.path().join("be");
    git_init(&be);
    let mut d = Daemon::start_at(home.path());
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        let p = timeout(
            c.call::<ProjectCreate>(&fields(json!({"name": "Shop", "key_prefix": "SHOP"}))),
        )
        .await
        .unwrap();
        timeout(c.call::<WorkspaceAdd>(&WorkspaceAddParams {
            project_id: id(&p),
            path: be.to_string_lossy().into(),
            name: "Backend".into(),
            description: String::new(),
            ..Default::default()
        }))
        .await
        .unwrap();
    });
    d.stop();
    std::fs::remove_dir_all(&be).unwrap();
    let d = Daemon::start_at(home.path());
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        status_becomes(&mut c, "missing").await;
    });
    drop(d);
    // And back to active once the path returns.
    git_init(&be);
    let d = Daemon::start_at(home.path());
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        status_becomes(&mut c, "active").await;
    });
    drop(d);
}

#[test]
fn bad_setup_input_is_refused_and_leaves_the_connection_usable() {
    let d = Daemon::start();
    let cli_id = {
        let _ = &d;
        let conn = tako_db::open(&d.home().join("tako.db")).unwrap();
        repo::list::<CliAdapter>(&conn).unwrap()[0].id.to_string()
    };
    rt().block_on(async {
        let (mut c, _) = timeout(Client::connect(&d.socket, &d.user()))
            .await
            .unwrap();
        let set = |scope: &str, scope_id: Option<&str>| SettingSetParams {
            key: "automation.max_parallel_tasks".into(),
            scope: scope.into(),
            scope_id: scope_id.map(Into::into),
            value: json!(2),
        };
        // Scope rules: global takes no id, others need an existing one, scope must parse.
        for bad in [
            set("global", Some("x")),
            set("project", None),
            set("project", Some("nope")),
            set("galaxy", None),
        ] {
            assert!(
                timeout(c.call::<SettingSet>(&bad)).await.is_err(),
                "{bad:?}"
            );
        }
        assert!(
            timeout(c.call::<SettingSet>(&SettingSetParams {
                key: "no.such.key".into(),
                ..set("global", None)
            }))
            .await
            .is_err()
        );

        // Agent validation: permissions shapes, retiring through update.
        let agent = |extra: Value| {
            let mut f = json!({
                "name": "A", "code_name": "aa", "role": "developer", "rank": 1,
                "cli_adapter_id": cli_id, "default_worktree_mode": "shared",
                "permissions_json": {}
            });
            f.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            fields(f)
        };
        for bad in [
            json!({"permissions_json": []}),
            json!({"permissions_json": {"may_merge": true}}),
            json!({"permissions_json": {"may_message_user": "yes"}}),
            json!({"capabilities_json": []}),
            json!({"nope": 1}),
        ] {
            assert!(
                timeout(c.call::<AgentCreate>(&agent(bad.clone())))
                    .await
                    .is_err(),
                "{bad}"
            );
        }
        let a = timeout(c.call::<AgentCreate>(&agent(
            json!({"permissions_json": {"may_message_user": true}}),
        )))
        .await
        .unwrap();
        let retire_via_update = timeout(c.call::<AgentUpdate>(&UpdateParams {
            id: id(&a),
            fields: json!({"status": "retired"}).as_object().unwrap().clone(),
        }))
        .await;
        assert!(retire_via_update.is_err());
        timeout(c.call::<AgentRetire>(&IdParams { id: id(&a) }))
            .await
            .unwrap();
        let revive = timeout(c.call::<AgentUpdate>(&UpdateParams {
            id: id(&a),
            fields: json!({"status": "active"}).as_object().unwrap().clone(),
        }))
        .await;
        assert!(revive.is_err(), "a retired agent is never assigned again");

        // Templates: unknown source, unknown kind, unknown built-in.
        let dup = timeout(c.call::<TemplateDuplicate>(&TemplateDuplicateParams {
            id: "nope".into(),
            name: "x".into(),
        }))
        .await;
        assert!(dup.is_err());
        for (kind, name) in [("launch", "no such builtin"), ("galaxy", "x")] {
            let r = timeout(c.call::<TemplateReset>(&TemplateResetParams {
                kind: kind.into(),
                name: name.into(),
            }))
            .await;
            assert!(r.is_err(), "{kind}/{name}");
        }
        assert_eq!(
            timeout(c.call::<tako_proto::methods::Ping>(&()))
                .await
                .unwrap(),
            "pong"
        );
    });
}
