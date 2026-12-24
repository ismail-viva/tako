//! Step 3.5: resume and recovery, end to end with the fake agent behind a built-in adapter.
//! Each scenario ends a daemon's sessions one way (a clean stop, kill -9, a reboot), starts a
//! new registry on the same database as the next daemon would, recovers and resumes.

use std::path::{Path, PathBuf};

use tako_adapters::Which;
use tako_core::ids::{MessageId, TaskNoteId};
use tako_core::status::{
    ApprovalStatus, DeliveryState, MessagePriority, MessageTarget, TaskNoteKind,
};
use tako_db::repo::approval::Approval;
use tako_db::repo::message::{Delivery, Message};
use tako_db::repo::task::TaskNote;
use tako_proto::methods::{Method as _, SubscriptionId};
use tako_proto::session::AttachResult;

use super::*;
use crate::lifecycle::{Identity, Previous};
use crate::session::recovery::{self, Policy, Resumed};
use crate::session::{attach, launch};

/// The `pi` adapter (flag strategy): a resumed run prints its token.
const FLAG: &str = "pi";
/// The `codex` adapter (capture strategy): with no session id shown, there is no token.
const CAPTURE: &str = "codex";

/// The screens of `code`'s CLI as the fake agent shows them: idle and permission prompts.
fn script(code: &str, steps: &str) -> String {
    let (idle, permission) = if code == CAPTURE {
        (
            "\\n› Ask Codex to do anything\\n",
            "  Would you like to run the following command?\\n  $ {detail}\\n",
        )
    } else {
        (
            "\\n>\\n",
            "{tool}: {detail}\\nAllow {tool} to run this? (y/n) ",
        )
    };
    format!("[agent]\nidle_prompt = \"{idle}\"\npermission_prompt = \"{permission}\"\n{steps}")
}

/// Idle, then (when asked) a permission prompt, then idle until killed.
const FIRST: &str = r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "go"
[[step]]
action = "permission"
tool = "bash"
detail = "cargo test"
[[step]]
action = "wait_input"
"#;

/// A resumed run: shows its token, goes idle, takes one line and says so.
const AGAIN: &str = r#"
[[step]]
action = "print"
text = "resumed {session_id}"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "got a line"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

/// A fresh launch: idle, then the first line of the recap (after a relaunch), then it stays.
const FRESH: &str = r#"
[[step]]
action = "print"
text = "fresh start"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "got a line"
[[step]]
action = "sleep"
ms = 60000
"#;

impl Live {
    /// Points the agent at `code`'s built-in adapter with its commands swapped for the fake
    /// agent running `launch` and `resume`.
    fn fake_adapter(&self, code: &str, launch: &str, resume: &str) {
        let fake = workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap();
        let file = |name: &str, steps: &str| {
            let path = self.dir.path().join(format!("{code}-{name}.toml"));
            write_file(&path, script(code, steps)).unwrap();
            path
        };
        let (first, again) = (file("launch", launch), file("resume", resume));
        let flag = if code == FLAG {
            " --session-id {resume_token}"
        } else {
            ""
        };
        let launch = format!("'{}' --script '{}'{flag}", fake.display(), first.display());
        let resume = format!(
            "'{}' --script '{}' --resume {{resume_token}}",
            fake.display(),
            again.display()
        );
        let conn = command::lock(&self.db);
        conn.execute(
            "UPDATE cli_adapter SET launch_cmd = ?1, resume_cmd = ?2 WHERE code = ?3",
            [launch.as_str(), resume.as_str(), code],
        )
        .unwrap();
        conn.execute(
            "UPDATE agent SET cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = ?1)
             WHERE id = ?2",
            [code, self.f.agent.to_string().as_str()],
        )
        .unwrap();
    }

    /// The worktree a session runs in.
    fn worktree(&self, name: &str) -> PathBuf {
        let path = self.dir.path().join("wt").join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    /// Opens a session in `worktree` and waits for it to be idle. Without a task it gets no
    /// launch instructions.
    async fn open_idle(&self, handle: &str, worktree: &Path) -> SessionId {
        let mut new = new_session(&self.f);
        new.task_id = None;
        new.handle = handle.into();
        new.worktree_path = worktree.display().to_string();
        let id = self.registry.open(new).unwrap();
        self.wait_status(id, SessionStatus::Idle).await;
        id
    }

    /// The next daemon: a fresh registry on the same database.
    fn next_daemon(&self) -> Arc<Registry> {
        Arc::new(Registry::new(
            Arc::clone(&self.db),
            bus::new(bus::CAPACITY),
            Duration::from_secs(3600),
        ))
    }

    fn recover(&self, crashed: bool) -> recovery::Recovered {
        command::run(
            &self.db,
            &bus::new(bus::CAPACITY),
            &command::Actor::daemon(),
            |c| recovery::recover(c, crashed, now()),
        )
        .unwrap()
    }
}

async fn wait_live_screen(registry: &Registry, id: SessionId, needle: &str) {
    let deadline = Instant::now() + scaled(WAIT);
    loop {
        if let Attached::Live { screen, .. } = registry.attach(id).unwrap() {
            // As one line: what the agent prints can land in the middle of the terminal's echo of
            // a long paste, and wrap there.
            let text: String = screen
                .scrollback
                .iter()
                .chain(&screen.lines)
                .map(|line| line.text())
                .collect();
            if text.contains(needle) {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn attach_over_rpc(registry: &Arc<Registry>, id: SessionId) -> AttachResult {
    let answer = attach::call(
        registry,
        tako_proto::session::SessionAttach::NAME,
        Some(serde_json::json!({ "session": id.to_string() })),
        SubscriptionId(1),
    )
    .unwrap();
    serde_json::from_value(answer.value).unwrap()
}

fn policy(max_parallel: usize) -> Policy {
    Policy {
        max_parallel,
        ..Policy::default()
    }
}

#[tokio::test]
async fn clean_restart_resumes_only_working_sessions() {
    let l = live();
    l.fake_adapter(FLAG, FIRST, AGAIN);
    let working = l.open_idle("nova@SHOP-1", &l.worktree("a")).await;
    let stopped = l.open_idle("nova@SHOP-1/b", &l.worktree("b")).await;
    let done = l.open_idle("nova@SHOP-1/c", &l.worktree("c")).await;
    l.registry.stop(stopped).unwrap();
    l.step(done, SessionEvent::Submitted);
    l.registry.kill(done);
    let token = l.row(working).resume_token.unwrap();

    assert_eq!(l.registry.shutdown().await.unwrap(), 1);
    let row = l.row(working);
    assert_eq!(
        (row.status, row.stop_reason),
        (SessionStatus::Interrupted, Some(StopReason::Shutdown))
    );
    assert!(
        lifecycle::load_snapshot(&command::lock(&l.db), working)
            .unwrap()
            .is_some()
    );

    let next = l.next_daemon();
    assert_eq!(l.recover(false), recovery::Recovered::default());
    let summary = recovery::resume_interrupted(Arc::clone(&next), policy(3)).await;
    assert_eq!(
        (summary.resumed, summary.watch_only, summary.failed),
        (1, 0, 0)
    );
    wait_live_screen(&next, working, &format!("resumed {token}")).await;
    l.wait_status(working, SessionStatus::Idle).await;
    assert_eq!(l.row(stopped).status, SessionStatus::Stopped);
    assert_eq!(l.row(done).status, SessionStatus::Completed);
    assert!(!next.has_process(stopped) && !next.has_process(done));

    // Attaching to the stopped one resumes it, in its worktree, with its token.
    let stopped_token = l.row(stopped).resume_token.unwrap();
    let answer = attach_over_rpc(&next, stopped);
    assert!(answer.subscription.is_some() && !answer.watch_only);
    wait_live_screen(&next, stopped, &format!("resumed {stopped_token}")).await;
    next.shutdown().await.unwrap();
}

#[tokio::test]
async fn kill_9_interrupts_as_a_crash_and_makes_approvals_stale() {
    let l = live();
    l.fake_adapter(FLAG, FIRST, AGAIN);
    let idle = l.open_idle("nova@SHOP-1", &l.worktree("a")).await;
    let asking = l.open_idle("nova@SHOP-1/b", &l.worktree("b")).await;
    let stopped = l.open_idle("nova@SHOP-1/c", &l.worktree("c")).await;
    l.registry.input(asking, "go\r", false).unwrap();
    l.wait_status(asking, SessionStatus::WaitingApproval).await;
    l.registry.stop(stopped).unwrap();

    // kill -9: the processes end and nothing is recorded.
    for id in [idle, asking] {
        l.registry.kill(id);
    }
    assert_eq!(l.row(asking).status, SessionStatus::WaitingApproval);

    let next = l.next_daemon();
    let recovered = l.recover(true);
    assert_eq!(
        recovered,
        recovery::Recovered {
            interrupted: 2,
            stale: 1
        }
    );
    for id in [idle, asking] {
        let row = l.row(id);
        assert_eq!(
            (row.status, row.stop_reason),
            (SessionStatus::Interrupted, Some(StopReason::Crash))
        );
    }
    let approvals =
        repo::list_by::<Approval>(&command::lock(&l.db), "session_id", &asking).unwrap();
    assert_eq!(approvals.len(), 1);
    assert_eq!(approvals[0].data.status, ApprovalStatus::Stale);

    // One at a time: both still resume.
    let summary = recovery::resume_interrupted(Arc::clone(&next), policy(1)).await;
    assert_eq!((summary.resumed, summary.failed), (2, 0));
    l.wait_status(idle, SessionStatus::Idle).await;
    l.wait_status(asking, SessionStatus::Idle).await;
    assert_eq!(l.row(stopped).status, SessionStatus::Stopped);
    next.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_reboot_is_seen_as_a_crash_at_the_next_start() {
    let l = live();
    l.fake_adapter(FLAG, FIRST, AGAIN);
    let me = Identity {
        hostname: "box".into(),
        pid: 1,
        version: "0.0.0".into(),
        socket: "sock".into(),
    };
    let first = crate::lifecycle::start(&command::lock(&l.db), &me, now()).unwrap();
    assert!(matches!(first.previous, Previous::First));
    let id = l.open_idle("nova@SHOP-1", &l.worktree("a")).await;

    // Power off: every process is gone, the daemon recorded nothing.
    l.registry.kill(id);
    drop(l.registry.clone());

    let second = crate::lifecycle::start(&command::lock(&l.db), &me, now()).unwrap();
    let crashed = matches!(second.previous, Previous::Crash(_));
    assert!(crashed);
    let next = l.next_daemon();
    assert_eq!(l.recover(crashed).interrupted, 1);
    assert_eq!(l.row(id).stop_reason, Some(StopReason::Crash));
    let summary = recovery::resume_interrupted(Arc::clone(&next), Policy::default()).await;
    assert_eq!(summary.resumed, 1);
    l.wait_status(id, SessionStatus::Idle).await;
    next.shutdown().await.unwrap();
}

/// A conversation is resumed for as long as its transcript is there, however the last start went.
#[tokio::test]
async fn a_kept_transcript_is_always_resumed() {
    let l = live();
    l.fake_adapter(FLAG, FIRST, AGAIN);
    let id = l.open_idle("nova@SHOP-1", &l.worktree("a")).await;
    let token = l.row(id).resume_token.unwrap();
    let transcript = l.dir.path().join("transcript.jsonl");
    write_file(&transcript, "{}").unwrap();
    l.registry.stop(id).unwrap();
    command::lock(&l.db)
        .execute(
            "UPDATE agent_session SET transcript_path = ?1, stop_reason = 'error' WHERE id = ?2",
            [transcript.display().to_string(), id.to_string()],
        )
        .unwrap();
    let started = recovery::resume(&l.registry, id, true).unwrap();
    assert_eq!(started, Resumed::Started(Which::Resume));
    assert_eq!(l.row(id).resume_token.as_deref(), Some(token.as_str()));
    l.wait_status(id, SessionStatus::Idle).await;

    // The CLI deleted it: there is nothing to resume, so it starts fresh.
    l.registry.stop(id).unwrap();
    std::fs::remove_file(&transcript).unwrap();
    let started = recovery::resume(&l.registry, id, false).unwrap();
    assert_eq!(started, Resumed::Started(Which::Launch));
    assert_ne!(l.row(id).resume_token.as_deref(), Some(token.as_str()));
    l.registry.shutdown().await.unwrap();
}

#[tokio::test]
async fn no_token_relaunches_and_pastes_the_recap() {
    let l = live();
    l.fake_adapter(CAPTURE, FRESH, AGAIN);
    let id = l.open_idle("nova@SHOP-1", &l.worktree("a")).await;
    assert!(l.row(id).resume_token.is_none());
    {
        let conn = command::lock(&l.db);
        // Opened without a task so no launch instructions are typed; the recap needs one.
        conn.execute(
            "UPDATE agent_session SET task_id = ?1 WHERE id = ?2",
            [l.f.task.to_string(), id.to_string()],
        )
        .unwrap();
        repo::insert(
            &conn,
            TaskNoteId::from_parts(now(), random_u128()),
            &TaskNote {
                task_id: l.f.task,
                kind: TaskNoteKind::Note,
                author_agent_id: None,
                body: "Keep the CSV columns stable".into(),
                pinned: true,
                session_id: None,
            },
        )
        .unwrap();
        let message = repo::insert(
            &conn,
            MessageId::from_parts(now(), random_u128()),
            &Message {
                project_id: l.f.project,
                task_id: Some(l.f.task),
                from_session_id: None,
                to_kind: MessageTarget::Agent,
                to_ref: Some("nova".into()),
                priority: MessagePriority::Normal,
                body: "Use semicolons".into(),
                reply_to_id: None,
                kind: tako_core::status::MessageKind::Message,
            },
        )
        .unwrap();
        repo::insert(
            &conn,
            tako_core::ids::DeliveryId::from_parts(now(), random_u128()),
            &Delivery {
                message_id: message.id,
                recipient_session_id: Some(id),
                state: DeliveryState::Queued,
                attempts: 0,
                delivered_at: None,
                read_at: None,
                error: None,
            },
        )
        .unwrap();
        let recap = launch::recap(&conn, id).unwrap().unwrap();
        assert!(recap.contains("You are resuming SHOP-1"), "{recap}");
        assert!(recap.contains("Keep the CSV columns stable"), "{recap}");
        assert!(recap.contains("you: Use semicolons"), "{recap}");
    }
    l.registry.shutdown().await.unwrap();

    let next = l.next_daemon();
    let resumed = recovery::resume(&next, id, true).unwrap();
    assert_eq!(resumed, Resumed::Started(Which::Launch));
    wait_live_screen(&next, id, "fresh start").await;
    // The recap is typed once the CLI is idle.
    wait_live_screen(&next, id, "got a line").await;
    next.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_deleted_worktree_stays_watch_only() {
    let l = live();
    l.fake_adapter(FLAG, FIRST, AGAIN);
    let worktree = l.worktree("gone");
    let id = l.open_idle("nova@SHOP-1", &worktree).await;
    l.registry.shutdown().await.unwrap();
    // Windows keeps the folder locked until the stopped agent's process is gone.
    let mut tries = 0;
    while let Err(e) = std::fs::remove_dir_all(&worktree) {
        tries += 1;
        assert!(tries < 50, "remove worktree: {e}");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    let next = l.next_daemon();
    let summary = recovery::resume_interrupted(Arc::clone(&next), Policy::default()).await;
    assert_eq!((summary.resumed, summary.watch_only), (0, 1));
    assert_eq!(l.row(id).status, SessionStatus::Interrupted);
    assert!(!next.has_process(id));

    let answer = attach_over_rpc(&next, id);
    assert!(answer.watch_only && answer.subscription.is_none());
    assert!(answer.screen.is_some(), "the saved screen is still shown");
    assert_eq!(answer.status, "interrupted");
}

#[test]
fn the_resume_settings_are_read() {
    let f = fx();
    let conn = f.db.lock().unwrap();
    assert_eq!(Policy::read(&conn), Policy::default());
    conn.execute(
        "UPDATE setting SET value_json = '1' WHERE key = 'resume.max_parallel' AND scope = 'global'",
        [],
    )
    .unwrap();
    assert_eq!(Policy::read(&conn).max_parallel, 1);
}

/// Step 7.4: the task detail's launch agents action leaves a live session running and resumes
/// a stopped one with its token, as an attach would.
#[tokio::test]
async fn launch_resumes_the_tasks_stopped_sessions() {
    let l = live();
    l.fake_adapter(FLAG, FIRST, AGAIN);
    let running = l.open_idle("nova@SHOP-1", &l.worktree("a")).await;
    let stopped = l.open_idle("nova@SHOP-1/b", &l.worktree("b")).await;
    l.registry.stop(stopped).unwrap();
    {
        let c = command::lock(&l.db);
        c.execute(
            "UPDATE agent_session SET task_id = ?1",
            [l.f.task.to_string()],
        )
        .unwrap();
    }
    let token = l.row(stopped).resume_token.unwrap();

    let answer = attach::call(
        &l.registry,
        tako_proto::session::SessionLaunch::NAME,
        Some(serde_json::json!({ "task": l.f.task.to_string() })),
        SubscriptionId(1),
    )
    .unwrap();
    let got: tako_proto::detail::LaunchResult = serde_json::from_value(answer.value).unwrap();
    let outcomes: Vec<_> = got
        .sessions
        .iter()
        .map(|s| (s.handle.as_str(), s.outcome.as_str()))
        .collect();
    assert_eq!(
        outcomes,
        [("nova@SHOP-1", "running"), ("nova@SHOP-1/b", "resumed")]
    );
    wait_live_screen(&l.registry, stopped, &format!("resumed {token}")).await;
    assert!(l.registry.has_process(running));
    l.registry.shutdown().await.unwrap();
}

/// Rewrite opens the writer once per task: again while it runs, then with the same conversation
/// after it ended. It is only prompted when it has something new to go on.
#[tokio::test]
async fn a_rewrite_goes_back_to_the_same_session() {
    let l = live();
    l.fake_adapter(FLAG, FRESH, AGAIN);
    command::lock(&l.db)
        .execute(
            "UPDATE agent SET cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = ?1)
             WHERE builtin = 'writer'",
            [FLAG],
        )
        .unwrap();
    let shared = crate::rpc::Shared {
        db: Arc::clone(&l.db),
        events: bus::new(bus::CAPACITY),
        stop: Arc::default(),
        user_token_hash: "".into(),
        sessions: Arc::clone(&l.registry),
    };
    let rewrite = |note: Option<&str>| -> SessionId {
        let params = serde_json::json!({ "id": "SHOP-1", "note": note });
        let out = crate::orchestrator::intake::command_rewrite(&shared, Some(params)).unwrap();
        assert_eq!(out["handle"], "writer@SHOP-1");
        out["session"].as_str().unwrap().parse().unwrap()
    };
    let prompts = || -> i64 {
        command::lock(&l.db)
            .query_row(
                "SELECT count(*) FROM message WHERE kind = 'prompt'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };

    let id = rewrite(None);
    wait_live_screen(&l.registry, id, "got a line").await;
    assert_eq!((rewrite(None), prompts()), (id, 1), "only shown");
    assert_eq!((rewrite(Some("Shorter")), prompts()), (id, 2));
    // Until it is written, a lost conversation is asked to write, not to build.
    let recap = launch::recap(&command::lock(&l.db), id).unwrap().unwrap();
    assert!(recap.contains("tako intake submit -"), "{recap}");

    // `tako done` completes it with its CLI still open.
    let done = Step::new(
        SessionEvent::Submitted,
        StatusChangeActor::Agent,
        "tako done",
    );
    l.registry.apply(id, &done).unwrap();
    assert!(l.registry.has_process(id));
    let transcript = l.dir.path().join("transcript.jsonl");
    write_file(&transcript, "{}").unwrap();
    {
        let c = command::lock(&l.db);
        c.execute(
            "UPDATE agent_session SET transcript_path = ?1 WHERE id = ?2",
            [transcript.display().to_string(), id.to_string()],
        )
        .unwrap();
        c.execute(
            "UPDATE activity_log SET action = 'intake.submitted'
             WHERE action = 'task.rewrite_requested'",
            [],
        )
        .unwrap();
        assert!(launch::recap(&c, id).unwrap().is_none());
    }
    let token = l.row(id).resume_token.unwrap();
    assert_eq!((rewrite(None), prompts()), (id, 2));
    wait_live_screen(&l.registry, id, &format!("resumed {token}")).await;
    l.registry.shutdown().await.unwrap();
}
