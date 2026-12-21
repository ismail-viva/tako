//! Intake's `task.create`: a goal you type becomes a task in Inbox on the workflow engine, with
//! the workspaces and dependencies you named. The planner's structured intake is in
//! [`super::triage`].

use serde_json::Value;
use tako_proto::setup::TaskCreateParams;

use super::*;
use crate::orchestrator::intake;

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

/// Step 7.2: the New task overlay's fields (workspaces, dependencies) reach the task through the
/// same `task.create` the CLI calls. Every task starts in Inbox on the workflow engine, with the
/// built-in standard work mode row the schema still needs.
#[test]
fn a_new_task_takes_its_workspaces_and_dependencies() {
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
            workspaces: vec!["be".into()],
            depends_on: vec!["shop-1".into(), "SHOP-1".into()],
            priority: Some(1),
            ..base("Add CSV export\nto the reports page")
        },
        std::slice::from_ref(&head),
    )
    .unwrap();
    assert_eq!(row["title"], "Add CSV export");
    assert_eq!(row["plan_approval"], Value::Null);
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
    assert_eq!(mode, "standard");
    let (engine, state): (String, String) = conn
        .query_row(
            "SELECT engine, lifecycle_state FROM task WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((engine.as_str(), state.as_str()), ("workflow", "inbox"));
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
