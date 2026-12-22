//! Step 4.1: agent mode from inside a fake-agent session. The agent runs the real `tako` CLI
//! against a real RPC server; the daemon knows it by `TAKO_TOKEN` alone.

use tako_core::ids::{AssignmentId, TaskWorkspaceId, WorkspaceId};
use tako_testkit::SocketPath;

use super::*;
use crate::rpc;

/// A registry whose sessions get `TAKO_SOCKET`, with the RPC server listening there.
pub(super) struct Served {
    pub(super) live: Live,
    pub(super) registry: Arc<Registry>,
    _socket: SocketPath,
    home: TempDir,
}

pub(super) fn served() -> Served {
    let live = live();
    let socket = SocketPath::new();
    let address = socket.path().display().to_string();
    let events = bus::new(bus::CAPACITY);
    let registry = Arc::new(
        Registry::new(
            Arc::clone(&live.db),
            events.clone(),
            Duration::from_secs(3600),
        )
        .with_socket(address.clone()),
    );
    let shared = rpc::Shared {
        db: Arc::clone(&live.db),
        events,
        stop: Arc::default(),
        user_token_hash: tako_proto::token::hash("user").into(),
        sessions: Arc::clone(&registry),
    };
    let listener = rpc::listen(&address).unwrap();
    drop(tokio::spawn(rpc::serve(listener, shared)));
    Served {
        live,
        registry,
        _socket: socket,
        home: temp_dir().unwrap(),
    }
}

/// Assigns `agent` to the fixture's task in workspace `ws`; returns the assignment.
pub(super) fn assign(
    s: &Served,
    agent: AgentId,
    ws: &str,
    role: &str,
    lead: bool,
) -> (AssignmentId, TaskWorkspaceId) {
    let conn = command::lock(&s.live.db);
    let (f, now) = (&s.live.f, now());
    let wid = WorkspaceId::from_parts(now, random_u128());
    conn.execute(
        "INSERT OR IGNORE INTO workspace
           (id, project_id, name, short_code, color, description, path, default_branch)
         VALUES (?1, ?2, ?3, ?3, '#112233', '', ?4, 'main')",
        rusqlite::params![
            wid.to_string(),
            f.project.to_string(),
            ws,
            format!("/repos/{ws}")
        ],
    )
    .unwrap();
    let wid: String = conn
        .query_row("SELECT id FROM workspace WHERE name = ?1", [ws], |r| {
            r.get(0)
        })
        .unwrap();
    let tw = TaskWorkspaceId::from_parts(now, random_u128());
    conn.execute(
        "INSERT OR IGNORE INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode)
         VALUES (?1, ?2, ?3, 'tako/SHOP-1', 'abc', 'shared')",
        rusqlite::params![tw.to_string(), f.task.to_string(), wid],
    )
    .unwrap();
    let tw: String = conn
        .query_row(
            "SELECT id FROM task_workspace WHERE workspace_id = ?1",
            [&wid],
            |r| r.get(0),
        )
        .unwrap();
    let a = AssignmentId::from_parts(now, random_u128());
    conn.execute(
        "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![a.to_string(), tw, agent.to_string(), role, lead],
    )
    .unwrap();
    (a, tw.parse().unwrap())
}

pub(super) fn second_agent(s: &Served, code: &str) -> AgentId {
    let conn = command::lock(&s.live.db);
    let id = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent
           (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode,
            max_concurrent_sessions)
         SELECT ?1, ?2, ?3, 'reviewer', 2, cli_adapter_id, 'shared', 3 FROM agent LIMIT 1",
        rusqlite::params![id.to_string(), code.to_uppercase(), code],
    )
    .unwrap();
    id
}

impl Served {
    /// Starts nova's session on her assignment, running `steps` with the `tako` CLI.
    fn start(&self, assignment: AssignmentId, tw: TaskWorkspaceId, steps: &str) -> SessionId {
        let mut new = new_session(&self.live.f);
        new.handle = "nova@SHOP-1.be".into();
        (new.cols, new.rows) = (120, 40);
        new.assignment_id = Some(assignment);
        new.task_workspace_id = Some(tw);
        self.registry.start(new, self.launch(steps, false)).unwrap()
    }

    /// A launch of the fake agent running `steps` (`TAKO` is the `tako` binary). With
    /// `watched`, the opencode adapter's patterns watch the screen (its idle prompt is the fake
    /// agent's `\n>\n`), so the session goes idle and queued messages arrive.
    pub(super) fn launch(&self, steps: &str, watched: bool) -> Launch {
        self.launch_with("", steps, watched)
    }

    /// [`Served::launch`] with more `[agent]` keys (`agent`, one per line).
    pub(super) fn launch_with(&self, agent: &str, steps: &str, watched: bool) -> Launch {
        let tako = workspace_bin("tako", "tako-cli").unwrap();
        let script = format!(
            "[agent]\nidle_prompt = \"\\n>\\n\"\n{agent}{}",
            steps.replace("TAKO", &tako.display().to_string().replace('\\', "\\\\"))
        );
        let mut launch = self.live.launch(&script);
        launch.env = vec![
            ("TAKO_HOME".into(), self.home.path().as_os_str().to_owned()),
            ("HOME".into(), self.home.path().as_os_str().to_owned()),
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
        ];
        #[cfg(windows)]
        for var in [
            "SYSTEMROOT",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "TEMP",
        ] {
            if let Some(v) = std::env::var_os(var) {
                launch.env.push((var.into(), v));
            }
        }
        if watched {
            let conn = command::lock(&self.live.db);
            let row = conn
                .query_row(
                    "SELECT id FROM cli_adapter WHERE code = 'opencode'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .unwrap();
            let row =
                repo::get::<tako_db::repo::cli_adapter::CliAdapter>(&conn, row.parse().unwrap())
                    .unwrap()
                    .unwrap();
            launch.adapter = Some(Arc::new(tako_adapters::Adapter::new(&row.data).unwrap()));
        }
        launch
    }

    /// Starts `agent`'s session as `handle` on its assignment.
    pub(super) fn start_as(
        &self,
        agent: AgentId,
        handle: &str,
        (assignment, tw): (AssignmentId, TaskWorkspaceId),
        launch: Launch,
    ) -> SessionId {
        let mut new = new_session(&self.live.f);
        new.agent_id = agent;
        new.handle = handle.into();
        (new.cols, new.rows) = (120, 40);
        new.assignment_id = Some(assignment);
        new.task_workspace_id = Some(tw);
        self.registry.start(new, launch).unwrap()
    }

    pub(super) async fn screen_has(&self, id: SessionId, needles: &[&str]) {
        let deadline = Instant::now() + scaled(WAIT) * 3;
        loop {
            let screen = match self.registry.attach(id).unwrap() {
                Attached::Live { screen, .. } => Some(screen),
                Attached::Stored { screen, .. } => screen,
            };
            if let Some(screen) = &screen
                && needles.iter().all(|n| screen.contains(n))
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for {needles:?}; screen:\n{}",
                screen.map(|s| s.text().join("\n")).unwrap_or_default()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

const STEPS: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "whoami"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "who"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "project", "list"]
expect_code = 1
[[step]]
action = "print"
text = "ALL DONE"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

#[tokio::test]
async fn an_agent_sees_its_handle_task_and_teammates() {
    let s = served();
    {
        let conn = command::lock(&s.live.db);
        conn.execute(
            "UPDATE agent SET permissions_json = '{\"may_message_user\": true}' WHERE id = ?1",
            [s.live.f.agent.to_string()],
        )
        .unwrap();
    }
    let (mine, tw) = assign(&s, s.live.f.agent, "be", "developer", true);
    let kai = second_agent(&s, "kai");
    let _ = assign(&s, kai, "be", "reviewer", false);
    let id = s.start(mine, tw, STEPS);
    s.screen_has(
        id,
        &[
            "nova@SHOP-1.be (Nova, developer)",
            "task: SHOP-1",
            "workspace: be · worktree: shared · role: developer · lead",
            "permissions: may_message_user",
            "* nova@SHOP-1.be  Nova  developer",
            "kai (be)  KAI  reviewer  not started",
            "not permitted",
            "ALL DONE",
        ],
    )
    .await;
    s.registry.kill(id);
}
