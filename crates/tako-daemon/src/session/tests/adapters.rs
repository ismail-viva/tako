//! Step 3.3: every built-in adapter, driven by the fake agent showing that CLI's prompts (the
//! same screens as tests/fixtures/cli). Each test opens a session through the adapter, sees it
//! go idle, ask for permission (with an approval row), answer in the terminal, clear (claude),
//! stop, and resume by the adapter's strategy.

use tako_adapters::Which;
use tako_core::status::{ApprovalStatus, ApprovalType, CloseReason, ResumeStrategy};
use tako_db::repo::approval::Approval;

use super::*;

/// How one CLI looks, as the fake agent shows it.
struct Cli {
    code: &'static str,
    idle: &'static str,
    permission: &'static str,
    session_line: &'static str,
    session_id: &'static str,
}

const UUID: &str = "5f1c2a9e-3b7d-4c61-9e0a-2d84f6b1c7a3";

const CLIS: &[Cli] = &[
    Cli {
        code: "claude",
        idle: "╭─────────╮\\n│ >       │\\n╰─────────╯\\n  ? for shortcuts\\n",
        permission: "│ Bash command: {detail}\\n│ Do you want to proceed?\\n│ ❯ 1. Yes\\n",
        session_line: "",
        session_id: UUID,
    },
    Cli {
        code: "codex",
        idle: "\\n› Ask Codex to do anything\\n",
        permission: "  Would you like to run the following command?\\n  $ {detail}\\n",
        session_line: "session id: {session_id}",
        session_id: UUID,
    },
    Cli {
        code: "gemini",
        idle: "\\n>   Type your message or @path/to/file\\n",
        permission: "│ Allow execution of: '{detail}'?\\n",
        session_line: "Session ID: {session_id}",
        session_id: UUID,
    },
    Cli {
        code: "opencode",
        idle: "\\n>\\n",
        permission: "Permission required\\n  {tool}: {detail}\\n",
        session_line: "opencode  session {session_id}",
        session_id: "ses_7f3KQ2mZxA91bT",
    },
    Cli {
        code: "omp",
        idle: "\\n>\\n",
        permission: "Tool call: shell\\n  {detail}\\nAllow this command? [y/N] ",
        session_line: "",
        session_id: UUID,
    },
    Cli {
        code: "pi",
        idle: "\\n>\\n",
        permission: "{tool}: {detail}\\nAllow {tool} to run this? (y/n) ",
        session_line: "",
        session_id: UUID,
    },
];

fn agent_section(cli: &Cli) -> String {
    format!(
        "[agent]\nidle_prompt = \"{}\"\npermission_prompt = \"{}\"\nsession_line = \"\"\n",
        cli.idle, cli.permission
    )
    .replace("session_line = \"\"\n", &session_line(cli))
}

fn session_line(cli: &Cli) -> String {
    if cli.session_line.is_empty() {
        String::new()
    } else {
        format!(
            "session_id_line = \"{}\"\nsession_id = \"{}\"\n",
            cli.session_line, cli.session_id
        )
    }
}

/// The first run: idle, a permission prompt, idle again, and for claude a cleared
/// conversation.
fn first_script(cli: &Cli) -> String {
    let mut s = agent_section(cli);
    if !cli.session_line.is_empty() {
        s.push_str("[[step]]\naction = \"session_id\"\n");
    }
    s.push_str(
        r#"[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "go"
[[step]]
action = "permission"
tool = "bash"
detail = "cargo test -p shop-api"
[[step]]
action = "idle"
"#,
    );
    if cli.code == "claude" {
        s.push_str(
            r#"[[step]]
action = "wait_input"
expect = "/clear"
[[step]]
action = "print"
text = "  ⎿  (no content)"
[[step]]
action = "idle"
"#,
        );
    }
    s.push_str("[[step]]\naction = \"wait_input\"\n");
    s
}

/// The resumed run: idle and wait.
fn resume_script(cli: &Cli) -> String {
    let mut s = agent_section(cli);
    s.push_str("[[step]]\naction = \"print\"\ntext = \"resumed {session_id}\"\n");
    s.push_str("[[step]]\naction = \"idle\"\n[[step]]\naction = \"wait_input\"\n");
    s
}

impl Live {
    /// Points the agent at `cli`'s built-in adapter with its commands swapped for the fake
    /// agent; the adapter's patterns stay as seeded.
    fn use_adapter(&self, cli: &Cli) -> ResumeStrategy {
        let fake = workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap();
        let script = |name: &str, text: &str| {
            let path = self.dir.path().join(format!("{}-{name}.toml", cli.code));
            write_file(&path, text).unwrap();
            path
        };
        let first = script("first", &first_script(cli));
        let again = script("resume", &resume_script(cli));
        let conn = command::lock(&self.db);
        let strategy: String = conn
            .query_row(
                "SELECT resume_strategy FROM cli_adapter WHERE code = ?1",
                [cli.code],
                |r| r.get(0),
            )
            .unwrap();
        let strategy: ResumeStrategy = strategy.parse().unwrap();
        let flag = if strategy == ResumeStrategy::Flag {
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
        conn.execute(
            "UPDATE cli_adapter SET launch_cmd = ?1, resume_cmd = ?2 WHERE code = ?3",
            [launch.as_str(), resume.as_str(), cli.code],
        )
        .unwrap();
        conn.execute(
            "UPDATE agent SET cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = ?1)
             WHERE id = ?2",
            [cli.code, self.f.agent.to_string().as_str()],
        )
        .unwrap();
        strategy
    }

    fn approvals(&self, id: SessionId) -> Vec<Approval> {
        let conn = command::lock(&self.db);
        repo::list_by::<Approval>(&conn, "session_id", &id)
            .unwrap()
            .into_iter()
            .map(|r| r.data)
            .collect()
    }

    async fn wait_token(&self, id: SessionId, want: &str) {
        let deadline = Instant::now() + scaled(WAIT);
        while self.row(id).resume_token.as_deref() != Some(want) {
            assert!(Instant::now() < deadline, "no resume token {want}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The live session after `id`'s conversation was cleared.
    async fn wait_next_tab(&self, id: SessionId) -> SessionId {
        let deadline = Instant::now() + scaled(WAIT);
        loop {
            let next: Option<String> = command::lock(&self.db)
                .query_row(
                    "SELECT id FROM agent_session WHERE closed_at IS NULL AND id <> ?1",
                    [id.to_string()],
                    |r| r.get(0),
                )
                .ok();
            if let Some(next) = next {
                return next.parse().unwrap();
            }
            assert!(Instant::now() < deadline, "no next tab");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

async fn walk(cli: &Cli) {
    let l = live();
    let strategy = l.use_adapter(cli);
    let mut new = new_session(&l.f);
    new.task_id = None;
    let id = l.registry.open(new).unwrap();
    let row = l.row(id);
    match strategy {
        ResumeStrategy::Flag => {
            assert_eq!(row.resume_token.as_ref().map(String::len), Some(36));
        }
        ResumeStrategy::Capture => l.wait_token(id, cli.session_id).await,
        ResumeStrategy::None => {}
    }
    let token = l.row(id).resume_token.unwrap();

    l.wait_status(id, SessionStatus::Idle).await;
    l.registry.input(id, "go\r", false).unwrap();
    l.wait_status(id, SessionStatus::WaitingApproval).await;
    // Scrolling over the prompt isn't an answer to it.
    let wheel = serde_json::json!({
        "session": id.to_string(), "text": "\u{1b}[<64;1;1M", "quiet": true
    });
    crate::session::attach::call(
        &l.registry,
        "session.input",
        Some(wheel),
        tako_proto::methods::SubscriptionId(1),
    )
    .unwrap();
    assert_eq!(l.row(id).status, SessionStatus::WaitingApproval);
    let asked = l.approvals(id);
    assert_eq!(asked.len(), 1, "{}", cli.code);
    assert_eq!(asked[0].approval_type, ApprovalType::Permission);
    assert_eq!(asked[0].status, ApprovalStatus::Pending);
    assert!(asked[0].title.starts_with("nova@SHOP-1 asks: "));
    assert!(asked[0].body.as_deref().unwrap().contains("cargo test"));

    l.registry.input(id, "y\r", false).unwrap();
    assert_eq!(l.row(id).status, SessionStatus::Running);
    assert_eq!(l.approvals(id)[0].status, ApprovalStatus::Answered);
    l.wait_status(id, SessionStatus::Idle).await;
    assert_eq!(
        l.approvals(id).len(),
        1,
        "the answered prompt isn't asked again"
    );

    let mut live = id;
    if cli.code == "claude" {
        l.registry.input(id, "/clear\r", false).unwrap();
        live = l.wait_next_tab(id).await;
        let old = l.row(id);
        assert_eq!(old.status, SessionStatus::Closed);
        assert_eq!(old.closed_reason, Some(CloseReason::Cleared));
        let next = l.row(live);
        assert_eq!((next.seq, next.handle.as_str()), (2, "nova@SHOP-1"));
        assert_eq!(next.token_hash, old.token_hash);
        assert!(next.resume_token.is_none());
        l.wait_status(live, SessionStatus::Idle).await;
        assert!(l.registry.has_process(live));
    }

    l.registry.stop(live).unwrap();
    let which = l.registry.resume(live, SessionEvent::Attach).unwrap();
    if cli.code == "claude" {
        // The cleared conversation has no id of its own: a fresh launch under a new one.
        assert_eq!(which, Which::Launch);
        assert_ne!(l.row(live).resume_token.as_deref(), Some(token.as_str()));
        l.wait_status(live, SessionStatus::Idle).await;
    } else {
        assert_eq!(which, Which::Resume);
        l.wait_screen(live, &format!("resumed {token}")).await;
        l.wait_status(live, SessionStatus::Idle).await;
    }
    l.registry.stop(live).unwrap();
}

macro_rules! adapter_tests {
    ($($name:ident => $i:expr),* $(,)?) => {$(
        #[tokio::test]
        async fn $name() {
            walk(&CLIS[$i]).await;
        }
    )*};
}

adapter_tests! {
    claude_launches_detects_clears_and_resumes => 0,
    codex_launches_detects_and_resumes => 1,
    gemini_launches_detects_and_resumes => 2,
    opencode_launches_detects_and_resumes => 3,
    omp_launches_detects_and_resumes => 4,
    pi_launches_detects_and_resumes => 5,
}

#[test]
fn launch_renders_argv_environment_and_instructions() {
    let f = fx();
    let conn = f.db.lock().unwrap();
    conn.execute(
        "UPDATE agent SET cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = 'claude'),
                          model = 'claude-sonnet-4-5',
                          extra_args = '--add-dir ''$(touch pwned); rm -rf ~''',
                          instructions = 'Keep diffs small.'
         WHERE id = ?1",
        [f.agent.to_string()],
    )
    .unwrap();
    let mut session = AgentSession {
        assignment_id: None,
        project_id: f.project,
        agent_id: f.agent,
        task_id: Some(f.task),
        task_workspace_id: None,
        seq: 1,
        handle: "nova@SHOP-1".into(),
        status: SessionStatus::Starting,
        stop_reason: None,
        worktree_mode: WorktreeMode::Shared,
        worktree_path: "/tmp/wt".into(),
        branch: "tako/shop-1".into(),
        pid: None,
        cols: None,
        rows: None,
        resume_token: Some(UUID.into()),
        transcript_path: None,
        transcript_offset: 0,
        token_hash: String::new(),
        last_output_at: None,
        last_heartbeat_at: None,
        last_attached_at: None,
        started_at: None,
        stopped_at: None,
        completed_at: None,
        closed_at: None,
        closed_reason: None,
        // What creating the session picked from its agent.
        model: Some("claude-sonnet-4-5".into()),
    };
    let p = super::super::launch::prepare(&conn, &session, false, 100).unwrap();
    assert_eq!(p.which, Which::Launch);
    assert_eq!(
        p.launch.argv,
        [
            "claude",
            "--session-id",
            UUID,
            "--model",
            "claude-sonnet-4-5",
            "--add-dir",
            "$(touch pwned); rm -rf ~"
        ]
        .map(OsString::from)
    );
    let env: std::collections::BTreeMap<String, String> = p
        .launch
        .env
        .iter()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    assert_eq!(env["TAKO_HANDLE"], "nova@SHOP-1");
    assert_eq!(env["TAKO_AGENT"], "nova");
    assert_eq!(env["TAKO_TASK"], "SHOP-1");
    assert_eq!(env["TAKO_WORKSPACE"], "");
    assert_eq!(env["TAKO_WORKTREE_MODE"], "shared");
    assert!(!env.contains_key("TAKO_WORK_MODE"));
    assert!(
        !env.contains_key("TAKO_TOKEN"),
        "the registry adds the token"
    );
    let text = super::super::launch::intro(&conn, &session).unwrap();
    assert!(
        text.contains("You are Nova (developer, nova@SHOP-1) on SHOP-1"),
        "{text}"
    );
    assert!(text.contains("Keep diffs small."));

    let p = super::super::launch::prepare(&conn, &session, true, 100).unwrap();
    assert_eq!(p.which, Which::Resume);
    assert!(p.prompt.is_none());

    session.resume_token = Some("--dangerously-skip-permissions".into());
    assert!(super::super::launch::prepare(&conn, &session, true, 100).is_err());
}
