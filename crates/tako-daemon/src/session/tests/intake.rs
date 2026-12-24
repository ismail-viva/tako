//! Intake's `task.create`: a goal you type becomes a task in Inbox on the workflow engine, with
//! the workspaces and dependencies you named. The planner's structured intake is in
//! [`super::triage`].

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
    assert_eq!(row["lifecycle_state"], "inbox");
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
    let state: String = conn
        .query_row(
            "SELECT lifecycle_state FROM task WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "inbox");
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

/// A task runs on its own profile when it has one, else its project's setting, else the global
/// one (Balanced as Tako ships).
#[test]
fn a_task_takes_its_profile_from_itself_then_its_project() {
    use crate::orchestrator::queue::profile_of;
    use tako_core::workflow::Profile;
    use tako_proto::setup::TaskConfigureParams;
    let f = fx();
    let conn = f.db.lock().unwrap();
    let create = |profile: Option<&str>| {
        intake::create(
            &conn,
            TaskCreateParams {
                goal: "Fix the login".into(),
                profile: profile.map(Into::into),
                ..TaskCreateParams::default()
            },
            &[],
        )
    };
    assert!(
        create(Some("fast"))
            .unwrap_err()
            .to_string()
            .contains("no profile")
    );
    let (plain, _) = create(None).unwrap();
    let (fast, _) = create(Some("performance")).unwrap();
    let (plain, fast) = (plain["id"].as_str().unwrap(), fast["id"].as_str().unwrap());
    assert_eq!(profile_of(&conn, plain).unwrap(), Profile::Balanced);
    assert_eq!(profile_of(&conn, fast).unwrap(), Profile::Performance);

    // The project's setting moves the tasks that have none of their own.
    conn.execute(
        "INSERT INTO setting (id, scope, scope_id, key, value_json)
         VALUES (?1, 'project', ?2, 'automation.profile', '\"economy\"')",
        rusqlite::params![
            tako_core::ids::SettingId::from_parts(now(), random_u128()).to_string(),
            f.project.to_string()
        ],
    )
    .unwrap();
    assert_eq!(profile_of(&conn, plain).unwrap(), Profile::Economy);
    assert_eq!(profile_of(&conn, fast).unwrap(), Profile::Performance);

    // You set it on the task, and null hands it back to the project.
    let set = |value: serde_json::Value| {
        crate::commands::inbox::configure(
            &conn,
            &TaskConfigureParams {
                id: plain.to_owned(),
                field: "profile".into(),
                workspace: None,
                value,
            },
        )
    };
    assert!(set(serde_json::json!("fast")).is_err());
    assert!(set(serde_json::json!(3)).is_err());
    set(serde_json::json!("balanced")).unwrap();
    assert_eq!(profile_of(&conn, plain).unwrap(), Profile::Balanced);
    let view = crate::commands::detail::detail(
        &conn,
        &tako_proto::detail::TaskRef {
            task: plain.to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        (
            view.task.profile.as_deref(),
            view.task.profile_effective.as_str()
        ),
        (Some("balanced"), "balanced")
    );
    set(serde_json::Value::Null).unwrap();
    assert_eq!(profile_of(&conn, plain).unwrap(), Profile::Economy);
}
