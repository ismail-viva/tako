//! Step 5.2: the queue and assignment end to end. Three queued tasks, two slots: the two
//! first in queue order (priority, then `queued_at`) get a planning session from the planner,
//! which adds a workspace and a work item through the real `tako` CLI and finishes; Tako
//! assigns the developer by ranking, makes it lead, creates the task branch and worktree and
//! starts its session; the third task waits in `todo`. With plan approval on, the task waits
//! in `planned` until you approve the plan Tako opened.

use std::path::Path;

use serde_json::json;
use tako_core::ids::{CliAdapterId, TaskId};
use tako_core::status::TaskStatus;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::task::Task;
use tako_git::worktree::Layout;
use tako_testkit::TempRepo;

use super::identity::{Served, second_agent, served};
use super::*;
use crate::approvals::user_call;
use crate::orchestrator::queue;

const PLANNER: &str = r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "run"
argv = ["TAKO", "task", "workspace", "add", "be"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "add", "Build the Rust endpoint", "--workspace", "be"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "done", "planned"]
expect_code = 0
[[step]]
action = "wait_input"
"#;

pub(super) const DEVELOPER: &str = r#"
[[step]]
action = "print"
text = "DEV READY"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

/// The fake agent running `steps` as a launch command (`TAKO` is the `tako` binary).
fn fake_cmd(s: &Served, name: &str, steps: &str) -> String {
    let tako = workspace_bin("tako", "tako-cli").unwrap();
    let fake = workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap();
    let script = format!(
        "[agent]\nidle_prompt = \"\\n>\\n\"\n{}",
        steps.replace("TAKO", &tako.display().to_string().replace('\\', "\\\\"))
    );
    let path = s.live.dir.path().join(format!("{name}.toml"));
    write_file(&path, &script).unwrap();
    format!("'{}' --script '{}'", fake.display(), path.display())
}

impl Served {
    /// nova plans on the opencode adapter; kai (rank 2, knows rust) and lee (rank 1, knows
    /// go) develop on a copy of it running [`DEVELOPER`]; workspace `be` is a real repo. Starts
    /// the queue with worktrees under the test folder.
    fn queue(&self, repo: &TempRepo, plan_approval: bool) {
        self.queue_with(repo, plan_approval, DEVELOPER);
    }

    /// As [`Served::queue`], with kai running `kai_steps` on an adapter of its own.
    pub(super) fn queue_with(&self, repo: &TempRepo, plan_approval: bool, kai_steps: &str) {
        let kai = second_agent(self, "kai");
        let lee = second_agent(self, "lee");
        {
            let conn = command::lock(&self.live.db);
            let planner = fake_cmd(self, "planner", PLANNER);
            conn.execute(
                "UPDATE cli_adapter SET launch_cmd = ?1 WHERE code = 'opencode'",
                [planner.as_str()],
            )
            .unwrap();
            let id: String = conn
                .query_row(
                    "SELECT id FROM cli_adapter WHERE code = 'opencode'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let mut dev = repo::get::<CliAdapter>(&conn, id.parse().unwrap())
                .unwrap()
                .unwrap()
                .data;
            dev.code = "fakedev".into();
            dev.name = "Fake developer".into();
            dev.launch_cmd = fake_cmd(self, "developer", DEVELOPER);
            let dev_id = CliAdapterId::from_parts(now(), random_u128());
            repo::insert(&conn, dev_id, &dev).unwrap();
            let mut own = dev.clone();
            own.code = "fakekai".into();
            own.name = "Fake kai".into();
            own.launch_cmd = fake_cmd(self, "kai", kai_steps);
            let kai_adapter = CliAdapterId::from_parts(now(), random_u128());
            repo::insert(&conn, kai_adapter, &own).unwrap();
            conn.execute(
                "UPDATE agent SET role = 'planner',
                   cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = 'opencode')
                 WHERE id = ?1",
                [self.live.f.agent.to_string()],
            )
            .unwrap();
            for (agent, rank, caps, adapter) in [
                (kai, 2, r#"["rust"]"#, kai_adapter),
                (lee, 1, r#"["go"]"#, dev_id),
            ] {
                conn.execute(
                    "UPDATE agent SET role = 'developer', rank = ?2, capabilities_json = ?3,
                       cli_adapter_id = ?4 WHERE id = ?1",
                    rusqlite::params![agent.to_string(), rank, caps, adapter.to_string()],
                )
                .unwrap();
            }
            conn.execute(
                "INSERT INTO workspace
                   (id, project_id, name, short_code, color, description, path, default_branch)
                 VALUES (?1, ?2, 'backend', 'be', '#112233', 'Rust API', ?3, 'main')",
                rusqlite::params![
                    tako_core::ids::WorkspaceId::from_parts(now(), random_u128()).to_string(),
                    self.live.f.project.to_string(),
                    repo.path().display().to_string()
                ],
            )
            .unwrap();
            if plan_approval {
                conn.execute(
                    "INSERT INTO setting (id, scope, scope_id, key, value_json)
                     VALUES (?1, 'project', ?2, 'automation.plan_approval', 'true')",
                    rusqlite::params![
                        tako_core::ids::SettingId::from_parts(now(), random_u128()).to_string(),
                        self.live.f.project.to_string()
                    ],
                )
                .unwrap();
            }
        }
        let layout = Layout::new(self.live.dir.path().join("wt"));
        drop(tokio::spawn(queue::run(
            Arc::clone(&self.registry),
            self.registry.events().clone(),
            layout,
        )));
    }

    /// A queued task (todo, `queued_at`) with this priority and queue time, in the standard work
    /// mode (no plan approval of its own).
    pub(super) fn queued(&self, title: &str, priority: u32, queued_at: i64) -> String {
        let conn = command::lock(&self.live.db);
        let base = repo::get::<Task>(&conn, self.live.f.task)
            .unwrap()
            .unwrap()
            .data;
        let standard: String = conn
            .query_row(
                "SELECT id FROM work_mode WHERE code = 'standard' AND project_id IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let row = repo::task::insert(
            &conn,
            TaskId::from_parts(now(), random_u128()),
            self.live.f.project,
            |key| Task {
                key,
                title: title.into(),
                status: TaskStatus::Todo,
                priority,
                branch_name: format!("tako/{}", title.to_lowercase()),
                queued_at: Some(UnixMs::from_millis(queued_at)),
                work_mode_id: standard.parse().unwrap(),
                ..base
            },
        )
        .unwrap();
        row.data.key.to_string()
    }

    pub(super) fn status_of(&self, key: &str) -> TaskStatus {
        let conn = command::lock(&self.live.db);
        conn.query_row("SELECT status FROM task WHERE key = ?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
        .parse()
        .unwrap()
    }

    pub(super) async fn wait_status(&self, key: &str, want: TaskStatus) {
        let deadline = Instant::now() + scaled(WAIT) * 4;
        loop {
            let got = self.status_of(key);
            if got == want {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "{key} stayed {got} (wanted {want}); {}",
                self.dump()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits until `key` has `n` work sessions. A task moves to `in_progress` first and its
    /// sessions open just after, so a check right after `wait_status` can race them.
    pub(super) async fn wait_work_sessions(
        &self,
        key: &str,
        n: usize,
    ) -> Vec<(String, String, String)> {
        let deadline = Instant::now() + scaled(WAIT) * 4;
        loop {
            let got = self.work_sessions(key);
            if got.len() == n {
                return got;
            }
            assert!(
                Instant::now() < deadline,
                "{key} has {} work sessions (wanted {n}); {}",
                got.len(),
                self.dump()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Sessions and recent activity, for a failure message.
    pub(super) fn dump(&self) -> String {
        let conn = command::lock(&self.live.db);
        let sessions: Vec<(String, String)> = conn
            .prepare("SELECT handle, status FROM agent_session ORDER BY rowid")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let log: Vec<(String, Option<String>)> = conn
            .prepare("SELECT action, data_json FROM activity_log ORDER BY seq DESC LIMIT 15")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        format!("sessions {sessions:?}; activity {log:?}")
    }

    /// The seq of the entry that moved `key` to `to`.
    fn moved_at(&self, key: &str, to: &str) -> i64 {
        let conn = command::lock(&self.live.db);
        conn.query_row(
            "SELECT l.seq FROM activity_log l JOIN task t ON t.id = l.entity_id
             WHERE t.key = ?1 AND l.action = 'task.status_changed'
               AND json_extract(l.data_json, '$.to') = ?2",
            [key, to],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// Sessions on the task workspaces of `key`: handle, worktree path and branch.
    pub(super) fn work_sessions(&self, key: &str) -> Vec<(String, String, String)> {
        let conn = command::lock(&self.live.db);
        let mut stmt = conn
            .prepare(
                "SELECT s.handle, s.worktree_path, s.branch FROM agent_session s
                 JOIN task t ON t.id = s.task_id
                 WHERE t.key = ?1 AND s.assignment_id IS NOT NULL ORDER BY s.rowid",
            )
            .unwrap();
        stmt.query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Who holds what on `key`: agent, role, lead, and the holder of each work item.
    fn assigned(&self, key: &str) -> (Vec<(String, String, bool)>, Vec<String>, String) {
        let conn = command::lock(&self.live.db);
        let agents = conn
            .prepare(
                "SELECT a.code_name, twa.role, twa.is_lead FROM task_workspace_agent twa
                 JOIN task_workspace tw ON tw.id = twa.task_workspace_id
                 JOIN task t ON t.id = tw.task_id JOIN agent a ON a.id = twa.agent_id
                 WHERE t.key = ?1 ORDER BY twa.rowid",
            )
            .unwrap()
            .query_map([key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let items = conn
            .prepare(
                "SELECT a.code_name FROM work_item w JOIN task t ON t.id = w.task_id
                 JOIN task_workspace_agent twa ON twa.id = w.assignment_id
                 JOIN agent a ON a.id = twa.agent_id WHERE t.key = ?1 ORDER BY w.rowid",
            )
            .unwrap()
            .query_map([key], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let lead = conn
            .query_row(
                "SELECT a.code_name FROM task t JOIN agent a ON a.id = t.lead_agent_id
                 WHERE t.key = ?1",
                [key],
                |r| r.get(0),
            )
            .unwrap();
        (agents, items, lead)
    }
}

#[tokio::test]
async fn two_queued_tasks_start_in_order_and_a_third_waits_for_a_slot() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    // Queue order: priority first (0 is urgent), then the oldest queued_at.
    let later = s.queued("Later", 2, 200);
    let first = s.queued("First", 2, 100);
    let urgent = s.queued("Urgent", 1, 300);
    s.queue(&repo, false);

    s.wait_status(&urgent, TaskStatus::InProgress).await;
    s.wait_status(&first, TaskStatus::InProgress).await;
    assert!(s.moved_at(&urgent, "planned") < s.moved_at(&first, "planned"));
    // max_parallel_tasks is 2: the third waits.
    assert_eq!(s.status_of(&later), TaskStatus::Todo);

    for key in [&urgent, &first] {
        // kai knows rust, which the workspace and the work item mention; lee doesn't.
        assert_eq!(
            s.assigned(key),
            (
                vec![("kai".into(), "developer".into(), true)],
                vec!["kai".into()],
                "kai".into()
            ),
            "{key}"
        );
        let sessions = s.wait_work_sessions(key, 1).await;
        let (handle, path, branch) = &sessions[0];
        assert_eq!(handle, &format!("kai@{key}.be"));
        assert!(Path::new(path).is_dir(), "worktree {path}");
        assert!(
            Path::new(path).ends_with(Path::new(&key.to_lowercase()).join("be-kai")),
            "{path}"
        );
        assert!(branch.ends_with("-kai"), "own-mode branch {branch}");
    }
}

#[tokio::test]
async fn plan_approval_holds_the_task_until_you_approve() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let key = s.queued("Gated", 2, 100);
    s.queue(&repo, true);

    let deadline = Instant::now() + scaled(WAIT) * 4;
    let approval = loop {
        let rows = user_call(&s.registry, "approval.list", None).unwrap();
        if let Some(row) = rows
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["approval_type"] == "plan")
        {
            break row.clone();
        }
        assert!(Instant::now() < deadline, "no plan approval");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(approval["task"], key.as_str());
    assert!(
        approval["body"]
            .as_str()
            .unwrap()
            .contains("backend: kai (developer, lead)"),
        "{approval}"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(s.status_of(&key), TaskStatus::Planned);
    assert!(s.work_sessions(&key).is_empty());

    user_call(
        &s.registry,
        "approval.decide",
        Some(json!({ "approval": approval["id"], "decision": "approve" })),
    )
    .unwrap();
    s.wait_status(&key, TaskStatus::InProgress).await;
    s.wait_work_sessions(&key, 1).await;
}

#[tokio::test]
async fn raising_max_parallel_tasks_starts_a_waiting_task_at_once() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let project = s.live.f.project.to_string();
    let shared = crate::rpc::Shared {
        db: Arc::clone(&s.live.db),
        events: s.registry.events().clone(),
        stop: Arc::default(),
        user_token_hash: tako_proto::token::hash("user").into(),
        sessions: Arc::clone(&s.registry),
    };
    let set = |n: u32| {
        super::settings::call(
            &shared,
            "setting.set",
            json!({"key": "automation.max_parallel_tasks", "scope": "project",
                    "scope_id": project, "value": n}),
        )
    };
    set(1);
    let first = s.queued("First", 2, 100);
    let second = s.queued("Second", 2, 200);
    s.queue(&repo, false);
    s.wait_status(&first, TaskStatus::InProgress).await;
    s.wait_work_sessions(&first, 1).await;
    // Let the first task's sessions settle, so only the setting can wake the queue.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(s.status_of(&second), TaskStatus::Todo, "one slot");

    // No restart: the queue reads the limit on every pass, and a setting change wakes it
    // (its own timer is 30 s away, longer than this wait).
    set(2);
    s.wait_status(&second, TaskStatus::InProgress).await;
}
