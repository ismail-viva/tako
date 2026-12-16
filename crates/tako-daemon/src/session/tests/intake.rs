//! Step 5.1: intake end to end. A goal you type becomes a backlog task; a planner session
//! starts on it with the intake prompt and runs the real `tako` CLI. A clear goal: the planner
//! fills the task and finishes, and the task joins the queue (`queued_at` with `auto_queue` on).
//! An unclear goal: the planner asks, the task waits in `clarifying`, your answer reaches the
//! planner and brings the task back to intake, and it ends in `todo` without `queued_at` when
//! `auto_queue` is off.

use serde_json::{Value, json};
use tako_core::status::{ApprovalType, TaskStatus};
use tako_db::repo::task::Task;
use tako_proto::setup::TaskCreateParams;

use super::identity::{Served, served};
use super::*;
use crate::approvals::user_call;
use crate::orchestrator::intake::{self, Intake};
use crate::reactor;

const CLEAR: &str = r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "INTAKE SHOP-2: Export orders as CSV"
[[step]]
action = "run"
argv = ["TAKO", "task", "update", "--title", "CSV export", "--priority", "1", "--criteria", "A CSV downloads"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "task", "update", "--priority", "9"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "done", "intake finished"]
expect_code = 0
[[step]]
action = "wait_input"
"#;

const UNCLEAR: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "approval", "clarify", "Which format?", "--options", "CSV,JSON"]
expect_code = 0
[[step]]
action = "print"
text = "ASKED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "INTAKE SHOP-2: Export the orders"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "GOT ANSWER"
[[step]]
action = "run"
argv = ["TAKO", "task", "update", "--criteria", "A CSV downloads"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "done", "intake finished"]
expect_code = 0
[[step]]
action = "wait_input"
"#;

impl Served {
    /// Makes nova the planner, her CLI the fake agent running `steps`, with a one-line intake
    /// prompt; starts the intake reactor and launcher. With `auto_queue` off for the project.
    fn intake(&self, steps: &str, auto_queue: bool) {
        let tako = workspace_bin("tako", "tako-cli").unwrap();
        let fake = workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap();
        let script = format!(
            "[agent]\nidle_prompt = \"\\n>\\n\"\n{}",
            steps.replace("TAKO", &tako.display().to_string().replace('\\', "\\\\"))
        );
        let path = self.live.dir.path().join("planner.toml");
        write_file(&path, &script).unwrap();
        {
            let conn = command::lock(&self.live.db);
            let launch = format!("'{}' --script '{}'", fake.display(), path.display());
            conn.execute(
                "UPDATE cli_adapter SET launch_cmd = ?1 WHERE code = 'opencode'",
                [launch.as_str()],
            )
            .unwrap();
            conn.execute(
                "UPDATE agent SET role = 'planner',
                   cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = 'opencode')
                 WHERE id = ?1",
                [self.live.f.agent.to_string()],
            )
            .unwrap();
            conn.execute(
                "UPDATE prompt_template SET body = 'INTAKE {{task.key}}: {{task.goal}}'
                 WHERE kind = 'intake'",
                [],
            )
            .unwrap();
            if !auto_queue {
                conn.execute(
                    "INSERT INTO setting (id, scope, scope_id, key, value_json)
                     VALUES (?1, 'project', ?2, 'automation.auto_queue', 'false')",
                    rusqlite::params![
                        tako_core::ids::SettingId::from_parts(now(), random_u128()).to_string(),
                        self.live.f.project.to_string()
                    ],
                )
                .unwrap();
            }
        }
        let events = self.registry.events().clone();
        drop(tokio::spawn(reactor::drive(
            reactor::Runner::new(vec![Box::new(Intake)]),
            Arc::clone(&self.live.db),
            events.clone(),
        )));
        drop(tokio::spawn(intake::run(
            Arc::clone(&self.registry),
            events,
        )));
    }

    fn new_task(&self, goal: &str) -> Value {
        command::run(
            &self.live.db,
            self.registry.events(),
            &command::tests::USER,
            |c| {
                intake::create(
                    c,
                    TaskCreateParams {
                        project: Some("shop".into()),
                        goal: goal.into(),
                        priority: None,
                        ..TaskCreateParams::default()
                    },
                    &[],
                )
            },
        )
        .unwrap()
    }

    fn task(&self, key: &str) -> Task {
        let conn = command::lock(&self.live.db);
        let id: String = conn
            .query_row("SELECT id FROM task WHERE key = ?1", [key], |r| r.get(0))
            .unwrap();
        repo::get::<Task>(&conn, id.parse().unwrap())
            .unwrap()
            .unwrap()
            .data
    }

    async fn wait_task(&self, key: &str, want: TaskStatus) -> Task {
        let deadline = Instant::now() + scaled(WAIT) * 3;
        loop {
            let task = self.task(key);
            if task.status == want {
                return task;
            }
            assert!(
                Instant::now() < deadline,
                "{key} stayed {} (wanted {want})",
                task.status
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The intake sessions of `key`: handle and status.
    fn intakes(&self, key: &str) -> Vec<(String, String)> {
        let conn = command::lock(&self.live.db);
        let mut stmt = conn
            .prepare(
                "SELECT s.handle, s.status FROM agent_session s JOIN task t ON t.id = s.task_id
                 WHERE t.key = ?1 AND s.assignment_id IS NULL ORDER BY s.rowid",
            )
            .unwrap();
        stmt.query_map([key], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }
}

#[tokio::test]
async fn a_clear_goal_joins_the_queue() {
    let s = served();
    s.intake(CLEAR, true);
    let row = s.new_task("Export orders as CSV\nfrom the admin page");
    assert_eq!(row["key"], "SHOP-2");
    assert_eq!(row["status"], "backlog");
    assert_eq!(row["title"], "Export orders as CSV");
    assert_eq!(row["branch_name"], "tako/SHOP-2-export-orders-as-csv");
    let task = s.wait_task("SHOP-2", TaskStatus::Todo).await;
    assert_eq!(task.title, "CSV export");
    assert_eq!(task.priority, 1);
    assert_eq!(task.acceptance_criteria.as_deref(), Some("A CSV downloads"));
    assert!(task.queued_at.is_some(), "auto_queue is on");
    assert_eq!(
        s.intakes("SHOP-2"),
        [("nova@SHOP-2".to_owned(), "completed".to_owned())]
    );
    // The fixture's task has no task.created entry, so intake leaves it alone.
    assert!(s.intakes("SHOP-1").is_empty());
}

#[tokio::test]
async fn an_unclear_goal_waits_for_your_answer() {
    let s = served();
    s.intake(UNCLEAR, false);
    s.new_task("Export the orders");
    s.wait_task("SHOP-2", TaskStatus::Clarifying).await;
    let rows = user_call(&s.registry, "approval.list", None).unwrap();
    let asked = rows
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["approval_type"] == ApprovalType::Clarification.to_string())
        .unwrap()
        .clone();
    assert_eq!(asked["task"], "SHOP-2");
    user_call(
        &s.registry,
        "approval.decide",
        Some(json!({ "approval": asked["id"], "decision": "answer", "answer": "CSV" })),
    )
    .unwrap();
    let task = s.wait_task("SHOP-2", TaskStatus::Todo).await;
    assert_eq!(task.acceptance_criteria.as_deref(), Some("A CSV downloads"));
    assert!(task.queued_at.is_none(), "auto_queue is off");
    // One planner session saw it through: the answer reached it, so intake started no other.
    assert_eq!(
        s.intakes("SHOP-2"),
        [("nova@SHOP-2".to_owned(), "completed".to_owned())]
    );
}

#[test]
fn a_goal_needs_words_and_a_project() {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let params = |project: Option<&str>, goal: &str, priority| TaskCreateParams {
        project: project.map(Into::into),
        goal: goal.into(),
        priority,
        ..TaskCreateParams::default()
    };
    let create = |p| intake::create(&conn, p, &[]);
    assert!(create(params(None, "  ", None)).is_err());
    assert!(create(params(None, "x", Some(5))).is_err());
    assert!(create(params(Some("NOPE"), "x", None)).is_err());
    // One project: it needn't be named.
    let (row, changes) = create(params(None, "Fix the login", Some(0))).unwrap();
    assert_eq!(
        (row["key"].as_str(), row["priority"].as_i64()),
        (Some("SHOP-2"), Some(0))
    );
    assert_eq!(changes[0].action, "task.created");
}

/// Step 7.2: the New task overlay's fields (work mode, workspaces, dependencies, plan approval)
/// reach the task through the same `task.create` the CLI calls.
#[test]
fn a_new_task_takes_its_mode_workspaces_dependencies_and_plan_approval() {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let ws = tako_core::ids::WorkspaceId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO workspace (id, project_id, name, short_code, color, description, path,
                                default_branch)
         VALUES (?1, ?2, 'Backend', 'be', '#336699', 'API', '/tmp/tako-be', 'main')",
        rusqlite::params![ws.to_string(), f.project.to_string()],
    )
    .unwrap();
    let base = |goal: &str| TaskCreateParams {
        goal: goal.into(),
        ..TaskCreateParams::default()
    };
    let refused = |p: TaskCreateParams| intake::create(&conn, p, &[]).unwrap_err().to_string();
    assert!(
        refused(TaskCreateParams {
            work_mode: Some("nope".into()),
            ..base("x")
        })
        .contains("no work mode")
    );
    assert!(
        refused(TaskCreateParams {
            depends_on: vec!["SHOP-99".into()],
            ..base("x")
        })
        .contains("SHOP-99")
    );
    let head = intake::Head {
        id: ws,
        base: "abc123".into(),
    };
    let (row, changes) = intake::create(
        &conn,
        TaskCreateParams {
            work_mode: Some("tdd".into()),
            workspaces: vec!["be".into()],
            depends_on: vec!["shop-1".into(), "SHOP-1".into()],
            plan_approval: Some(true),
            priority: Some(1),
            ..base("Add CSV export\nto the reports page")
        },
        std::slice::from_ref(&head),
    )
    .unwrap();
    assert_eq!(row["title"], "Add CSV export");
    assert_eq!(row["plan_approval"], 1);
    let actions: Vec<_> = changes.iter().map(|c| c.action).collect();
    assert_eq!(
        actions,
        [
            "task.created",
            "task.workspace_added",
            "task.dependency_added"
        ]
    );
    let id = row["id"].as_str().unwrap();
    let mode: String = conn
        .query_row(
            "SELECT m.code FROM task t JOIN work_mode m ON m.id = t.work_mode_id WHERE t.id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mode, "tdd");
    let (ws_base, deps): (String, i64) = conn
        .query_row(
            "SELECT (SELECT base_commit FROM task_workspace WHERE task_id = ?1),
                    (SELECT count(*) FROM task_dependency WHERE task_id = ?1)",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((ws_base.as_str(), deps), ("abc123", 1));
}
