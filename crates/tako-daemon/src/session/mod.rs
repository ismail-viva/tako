//! Sessions (step 3.2): one actor per live session on top of `tako_pty::Pty`, with the status
//! lifecycle of the data model's session diagram. Step 3.3 starts them through the agent's CLI
//! adapter and lets the adapter's patterns drive idle, permission and clear.
//!
//! - [`lifecycle`]: rows, status moves with `session_status_change`, heartbeats, snapshots,
//!   interrupted sessions and failure detection.
//! - [`actor`]: the actors and their [`actor::Registry`].
//! - [`attach`]: attach, detach, input, resize and stop over RPC.
//! - [`launch`]: a session's argv, environment, launch instructions and recap from its adapter.
//! - [`recovery`]: shutdown and crash marking, stale approvals, auto-resume at start and resume
//!   on attach (step 3.5).
//! - [`shell`]: your own shells in a task's workspaces.
//! - [`scope`]: one session per task + workspace + agent for workflow stages (step 10.2).

pub(crate) mod actor;
pub(crate) mod attach;
pub(crate) mod launch;
pub(crate) mod lifecycle;
pub(crate) mod recovery;
// The stage executor (step 10.3) is the first caller outside tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod scope;
pub(crate) mod shell;
pub(crate) mod transcript;
pub(crate) mod usage;

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::ffi::OsString;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use rusqlite::Connection;
    use tako_core::UnixMs;
    use tako_core::ids::{AgentId, SessionId};
    use tako_core::machine::session::SessionEvent;
    use tako_core::status::{
        AgentStatus, MessageKind, SessionStatus, StatusChangeActor, StopReason, WorktreeMode,
    };
    use tako_db::repo::{
        self,
        agent::Agent,
        session::{AgentSession, SessionStatusChange},
    };
    use tako_testkit::{TempDir, scaled, temp_dir, workspace_bin, write_file};

    use super::actor::{Attached, FailureWatch, Launch, Registry};
    use super::lifecycle::{self, NewSession, Step};
    use crate::bus;
    use crate::command::{self, tests::Fx};
    use crate::lifecycle::{now, random_u128};
    use crate::reactor::Reactor as _;

    mod adapters;
    mod approvals;
    mod control;
    mod flow;
    mod graphs;
    mod identity;
    mod intake;
    mod messaging;
    mod pipeline;
    mod recovery;
    mod scheduler;
    mod scope;
    mod settings;
    mod sources;
    mod stage;
    mod transcripts;
    mod triage;

    const WAIT: Duration = Duration::from_secs(20);

    pub(crate) struct SessionFx {
        pub(crate) inner: Fx,
        pub(crate) agent: AgentId,
    }

    impl std::ops::Deref for SessionFx {
        type Target = Fx;
        fn deref(&self) -> &Fx {
            &self.inner
        }
    }

    /// The command fixture plus an agent.
    pub(crate) fn fx() -> SessionFx {
        let inner = command::tests::fx();
        let agent = {
            let conn = inner.db.lock().unwrap();
            let cli: String = conn
                .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
                .unwrap();
            repo::insert(
                &conn,
                AgentId::from_parts(now(), random_u128()),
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
                    cli_adapter_id: cli.parse().unwrap(),
                    model: None,
                    model_economy: None,
                    model_performance: None,
                    extra_args: None,
                    default_worktree_mode: WorktreeMode::Shared,
                    max_concurrent_sessions: 3,
                },
            )
            .unwrap()
            .id
        };
        SessionFx { inner, agent }
    }

    pub(crate) fn new_session(f: &SessionFx) -> NewSession {
        NewSession {
            assignment_id: None,
            project_id: f.project,
            agent_id: f.agent,
            task_id: Some(f.task),
            task_workspace_id: None,
            handle: "nova@SHOP-1".into(),
            worktree_mode: WorktreeMode::Shared,
            worktree_path: "/tmp/wt".into(),
            branch: "tako/shop-1".into(),
            cols: 60,
            rows: 12,
            token_hash: String::new(),
        }
    }

    /// The fixture's database moved behind an `Arc`, as the daemon holds it.
    struct Live {
        f: SessionFx,
        registry: Arc<Registry>,
        db: Arc<Mutex<Connection>>,
        dir: TempDir,
    }

    fn live() -> Live {
        let mut f = fx();
        let conn = std::mem::replace(
            &mut f.inner.db,
            Mutex::new(Connection::open_in_memory().unwrap()),
        )
        .into_inner()
        .unwrap();
        let db = Arc::new(Mutex::new(conn));
        let registry = Arc::new(Registry::new(
            Arc::clone(&db),
            bus::new(bus::CAPACITY),
            Duration::from_secs(3600),
        ));
        Live {
            f,
            registry,
            db,
            dir: temp_dir().unwrap(),
        }
    }

    impl Live {
        fn launch(&self, script: &str) -> Launch {
            let path = self.dir.path().join(format!("{}.toml", random_u128()));
            write_file(&path, script).unwrap();
            Launch {
                argv: vec![
                    workspace_bin("tako-fake-agent", "tako-fake-agent")
                        .unwrap()
                        .into_os_string(),
                    OsString::from("--script"),
                    path.into_os_string(),
                ],
                env: Vec::new(),
                cwd: self.dir.path().to_path_buf(),
                scrollback: 1000,
                adapter: None,
            }
        }

        fn start(&self, handle: &str, script: &str) -> SessionId {
            let mut new = new_session(&self.f);
            new.handle = handle.into();
            self.registry.start(new, self.launch(script)).unwrap()
        }

        fn row(&self, id: SessionId) -> AgentSession {
            let conn = command::lock(&self.db);
            repo::get::<AgentSession>(&conn, id).unwrap().unwrap().data
        }

        fn history(&self, id: SessionId) -> Vec<SessionStatus> {
            let conn = command::lock(&self.db);
            repo::list_by::<SessionStatusChange>(&conn, "session_id", &id)
                .unwrap()
                .into_iter()
                .map(|r| r.data.to_status)
                .collect()
        }

        fn step(&self, id: SessionId, event: SessionEvent) -> SessionStatus {
            self.registry
                .apply(id, &Step::new(event, StatusChangeActor::Daemon, "test"))
                .unwrap()
        }

        async fn wait_status(&self, id: SessionId, want: SessionStatus) {
            let deadline = Instant::now() + scaled(WAIT);
            while self.row(id).status != want {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {want}; history {:?}",
                    self.history(id)
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }

        async fn wait_screen(&self, id: SessionId, needle: &str) {
            let deadline = Instant::now() + scaled(WAIT);
            loop {
                if let Attached::Live { screen, .. } = self.registry.attach(id).unwrap()
                    && screen.contains(needle)
                {
                    return;
                }
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for {needle:?}"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }

    const IDLE_FOREVER: &str = r#"
[[step]]
action = "print"
text = "fake agent ready"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "first"
[[step]]
action = "print"
text = "got first"
[[step]]
action = "wait_input"
expect = "queued hello"
[[step]]
action = "print"
text = "got queued"
[[step]]
action = "wait_input"
"#;

    #[tokio::test]
    async fn a_clean_exit_stops_the_session_and_keeps_its_screen() {
        let l = live();
        let id = l.start(
            "nova@SHOP-1.a",
            "[[step]]\naction = \"print\"\ntext = \"bye now\"\n[[step]]\naction = \"exit\"\ncode = 0\n",
        );
        l.wait_status(id, SessionStatus::Stopped).await;
        let row = l.row(id);
        assert_eq!(row.stop_reason, Some(StopReason::Exited));
        assert_eq!((row.seq, row.pid), (1, None));
        assert!(row.started_at.is_some() && row.stopped_at.is_some());
        assert_eq!(
            l.history(id),
            [
                SessionStatus::Starting,
                SessionStatus::Running,
                SessionStatus::Stopped
            ]
        );
        match l.registry.attach(id).unwrap() {
            Attached::Stored { status, screen } => {
                assert_eq!(status, SessionStatus::Stopped);
                assert!(screen.unwrap().contains("bye now"));
            }
            Attached::Live { .. } => panic!("the session ended"),
        }
    }

    #[tokio::test]
    async fn a_crash_or_launch_error_fails_the_session() {
        let l = live();
        let id = l.start(
            "nova@SHOP-1.c",
            "[[step]]\naction = \"crash\"\nmessage = \"boom\"\n",
        );
        l.wait_status(id, SessionStatus::Failed).await;
        assert_eq!(l.row(id).stop_reason, Some(StopReason::Crash));

        let mut new = new_session(&l.f);
        new.handle = "nova@SHOP-1.e".into();
        let mut launch = l.launch("");
        launch.argv = vec![OsString::from("tako-no-such-program-anywhere")];
        l.registry.start(new, launch).unwrap_err();
        let conn = command::lock(&l.db);
        let failed: Vec<(String, Option<String>)> = conn
            .prepare("SELECT status, stop_reason FROM agent_session WHERE handle = 'nova@SHOP-1.e'")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(failed, [("failed".into(), Some("error".into()))]);
    }

    /// Every live edge with the fake agent: idle, input, approval, a queued line, submit,
    /// archive; then attach, detach and attach again.
    #[tokio::test]
    async fn the_fake_agent_walks_the_live_edges() {
        let l = live();
        let id = l.start("nova@SHOP-1.w", IDLE_FOREVER);
        l.wait_status(id, SessionStatus::Running).await;
        l.wait_screen(id, "fake agent ready").await;
        assert!(l.row(id).pid.is_some());
        assert_eq!(l.step(id, SessionEvent::IdleMatched), SessionStatus::Idle);
        l.registry.input(id, "first\r", false).unwrap();
        assert_eq!(l.row(id).status, SessionStatus::Running);
        l.wait_screen(id, "got first").await;
        assert_eq!(
            l.step(id, SessionEvent::PermissionMatched),
            SessionStatus::WaitingApproval
        );
        assert_eq!(
            l.step(id, SessionEvent::ApprovalAnswered),
            SessionStatus::Running
        );
        // A queued line waits for idle, then goes in and wakes the session.
        {
            let mut conn = command::lock(&l.db);
            let tx = conn.transaction().unwrap();
            crate::messaging::send::prompt(&tx, id, MessageKind::Prompt, "queued hello").unwrap();
            tx.commit().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(l.row(id).status, SessionStatus::Running);
        l.step(id, SessionEvent::IdleMatched);
        l.wait_screen(id, "got queued").await;
        l.wait_status(id, SessionStatus::Running).await;

        // Attach, detach (saves the screen), attach again: the screen is there at once.
        let Attached::Live { screen, .. } = l.registry.attach(id).unwrap() else {
            panic!("live session");
        };
        assert!(screen.contains("got queued"));
        assert!(l.row(id).last_attached_at.is_some());
        assert!(l.registry.snapshot(id).unwrap());
        let Attached::Live { screen, .. } = l.registry.attach(id).unwrap() else {
            panic!("live session");
        };
        assert!(screen.contains("got queued"));

        assert_eq!(
            l.step(id, SessionEvent::Submitted),
            SessionStatus::Completed
        );
        assert_eq!(l.step(id, SessionEvent::ArchiveTask), SessionStatus::Closed);
        l.registry.kill(id);
        let row = l.row(id);
        assert!(row.completed_at.is_some() && row.closed_at.is_some());
        let Attached::Stored { screen, .. } = l.registry.attach(id).unwrap() else {
            panic!("closed session");
        };
        assert!(screen.unwrap().contains("got queued"));
    }

    /// Stop, shutdown, daemon start and attach: the edges that need a process to start again.
    #[tokio::test]
    async fn stop_shutdown_and_relaunch() {
        let l = live();
        let id = l.start("nova@SHOP-1.r", IDLE_FOREVER);
        l.wait_screen(id, "fake agent ready").await;
        assert_eq!(l.registry.beat(UnixMs::from_millis(42)).unwrap(), 1);
        assert_eq!(l.row(id).last_heartbeat_at, Some(UnixMs::from_millis(42)));
        assert!(l.row(id).last_output_at.is_some());

        assert_eq!(l.registry.shutdown().await.unwrap(), 1);
        let row = l.row(id);
        assert_eq!(
            (row.status, row.stop_reason),
            (SessionStatus::Interrupted, Some(StopReason::Shutdown))
        );
        assert!(!l.registry.has_process(id));

        let launch = l.launch(IDLE_FOREVER);
        l.registry
            .relaunch(id, SessionEvent::DaemonStart, &launch)
            .unwrap();
        l.wait_screen(id, "fake agent ready").await;
        assert_eq!(l.registry.stop(id).unwrap(), SessionStatus::Stopped);
        assert_eq!(l.row(id).stop_reason, Some(StopReason::User));
        l.registry
            .relaunch(id, SessionEvent::Attach, &l.launch(IDLE_FOREVER))
            .unwrap();
        l.wait_screen(id, "fake agent ready").await;
        assert_eq!(l.step(id, SessionEvent::Clear), SessionStatus::Closed);
        l.registry.kill(id);
        assert_eq!(
            l.history(id),
            [
                SessionStatus::Starting,
                SessionStatus::Running,
                SessionStatus::Interrupted,
                SessionStatus::Starting,
                SessionStatus::Running,
                SessionStatus::Stopped,
                SessionStatus::Starting,
                SessionStatus::Running,
                SessionStatus::Closed,
            ]
        );
    }

    /// The failure watch on a fake clock: a live row with no process and a 30 s old heartbeat
    /// fails; one with a process is heartbeat instead.
    #[tokio::test]
    async fn the_failure_watch_fails_silent_sessions_without_a_process() {
        let l = live();
        let id = l.start("nova@SHOP-1.f", IDLE_FOREVER);
        l.wait_screen(id, "fake agent ready").await;
        let mut watch = FailureWatch {
            registry: Arc::clone(&l.registry),
            after: Duration::from_secs(30),
        };
        let t0 = UnixMs::from_millis(1_000_000);
        l.registry.beat(t0).unwrap();
        let late = UnixMs::from_millis(t0.as_millis() + 30_000);
        {
            let conn = command::lock(&l.db);
            let timer = watch
                .timers(&conn)
                .unwrap()
                .into_iter()
                .find(|t| t.key == id.to_string())
                .unwrap();
            assert_eq!(timer.at, late);
            // It still has a process: heartbeat, not failure.
            assert!(watch.on_timer(&conn, &timer, late).unwrap().is_empty());
        }
        assert_eq!(l.row(id).status, SessionStatus::Running);
        assert_eq!(l.row(id).last_heartbeat_at, Some(late));
        l.registry.stop(id).unwrap();
        // A live row whose process went without a word (here: never had one): the due timer
        // fails it.
        let mut new = new_session(&l.f);
        new.handle = "nova@SHOP-1.g".into();
        let ghost = command::run(&l.db, &bus::new(1), &command::tests::USER, |c| {
            let (row, mut ch) = lifecycle::create(c, &new, t0)?;
            let step = Step::new(SessionEvent::Launched, StatusChangeActor::Daemon, "test");
            ch.extend(lifecycle::transition(c, row.id, &step, t0)?.1);
            Ok((row.id, ch))
        })
        .unwrap();
        let changes = {
            let conn = command::lock(&l.db);
            let timer = watch
                .timers(&conn)
                .unwrap()
                .into_iter()
                .find(|t| t.key == ghost.to_string())
                .unwrap();
            assert_eq!(timer.at, late);
            assert!(
                watch
                    .on_timer(&conn, &timer, UnixMs::from_millis(late.as_millis() - 1))
                    .unwrap()
                    .is_empty()
            );
            watch.on_timer(&conn, &timer, late).unwrap()
        };
        assert_eq!(changes.len(), 1);
        let row = l.row(ghost);
        assert_eq!(
            (row.status, row.stop_reason),
            (SessionStatus::Failed, Some(StopReason::Crash))
        );
    }

    /// Over RPC: attach shows the screen at once and streams damage; detach saves; after a
    /// stop, attaching again shows the last screen at once.
    #[tokio::test]
    async fn attach_detach_attach_over_rpc() {
        use super::attach;
        use serde_json::json;
        use tako_proto::methods::SubscriptionId;

        let l = live();
        let id = l.start("nova@SHOP-1.p", IDLE_FOREVER);
        l.wait_screen(id, "fake agent ready").await;
        let params = Some(json!({ "session": id.to_string() }));
        let answer = attach::call(
            &l.registry,
            "session.attach",
            params.clone(),
            SubscriptionId(7),
        )
        .unwrap();
        assert_eq!(answer.value["subscription"], 7);
        assert_eq!(answer.value["status"], "running");
        assert!(
            answer.value["screen"]
                .to_string()
                .contains("fake agent ready")
        );
        let (out, mut notes) = tokio::sync::mpsc::channel(64);
        let stream = tokio::spawn(attach::forward(
            answer.updates.unwrap(),
            SubscriptionId(7),
            out,
            None,
        ));
        attach::call(
            &l.registry,
            "session.input",
            Some(json!({ "session": id.to_string(), "text": "first\r" })),
            SubscriptionId(8),
        )
        .unwrap();
        let deadline = Instant::now() + scaled(WAIT);
        loop {
            let note = tokio::time::timeout(scaled(WAIT), notes.recv())
                .await
                .unwrap()
                .unwrap();
            let note = String::from_utf8(note).unwrap();
            assert!(note.contains("session.grid"));
            if note.contains("got first") {
                break;
            }
            assert!(Instant::now() < deadline);
        }
        stream.abort();
        attach::detached(&l.registry, &id.to_string()).unwrap();
        let stopped = attach::call(
            &l.registry,
            "session.stop",
            params.clone(),
            SubscriptionId(9),
        )
        .unwrap();
        assert_eq!(stopped.value, "stopped");
        let again =
            attach::call(&l.registry, "session.attach", params, SubscriptionId(10)).unwrap();
        assert!(again.updates.is_none());
        assert_eq!(again.value["subscription"], serde_json::Value::Null);
        assert!(again.value["screen"].to_string().contains("got first"));
        let screen = attach::call(
            &l.registry,
            "session.screen",
            Some(json!({ "session": id.to_string() })),
            SubscriptionId(11),
        )
        .unwrap();
        assert!(screen.updates.is_none());
        assert!(screen.value.to_string().contains("got first"));
    }
}
