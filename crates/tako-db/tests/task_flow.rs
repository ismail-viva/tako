//! Task sources, lifecycle columns, transitions, intake decisions and external refs.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tako_core::ids::{
    IntakeDecisionId, ProjectId, TaskExternalRefId, TaskId, TaskSourceId, TaskTransitionId,
};
use tako_core::status::{DecisionMaker, LifecycleState, TaskSourceKind, TransitionActor};
use tako_core::{TaskKey, UnixMs};
use tako_db::repo::project::Project;
use tako_db::repo::task::{self, Task};
use tako_db::repo::task_flow::{self, IntakeDecision, TaskExternalRef, TaskTransition};
use tako_db::repo::task_source::{self, TaskSource};
use tako_db::repo::{self, Record};
use tako_db::{Constraint, DbError, seed};

static NEXT: AtomicU64 = AtomicU64::new(1);

macro_rules! new_id {
    ($ty:ty) => {
        <$ty>::from_parts(
            UnixMs::from_millis(1_800_000_000_000),
            u128::from(NEXT.fetch_add(1, Ordering::Relaxed)),
        )
    };
}

fn constraint<T: std::fmt::Debug>(result: Result<T, DbError>) -> Constraint {
    match result {
        Ok(v) => panic!("expected a constraint error, got {v:?}"),
        Err(e) => e
            .constraint()
            .unwrap_or_else(|| panic!("not a constraint error: {e}")),
    }
}

fn project(conn: &Connection, prefix: &str) -> ProjectId {
    let data = Project {
        name: "Shop".to_owned(),
        key_prefix: prefix.parse().unwrap(),
        description: None,
        lead_agent_id: None,
        next_task_no: 1,
        archived_at: None,
    };
    repo::insert(conn, new_id!(ProjectId), &data).unwrap().id
}

fn task_data(project_id: ProjectId, key: TaskKey) -> Task {
    Task {
        project_id,
        branch_name: format!("tako/{key}"),
        key,
        title: "CSV export".to_owned(),
        description: None,
        goal: None,
        scope: None,
        acceptance_criteria: None,
        definition_of_done: None,
        risks: None,
        blocked_reason: None,
        priority: 2,
        lead_agent_id: None,
        iteration: 1,
        parent_task_id: None,
        created_by_agent_id: None,
        queued_at: None,
        due_at: None,
        started_at: None,
        completed_at: None,
    }
}

fn new_task(conn: &Connection, p: ProjectId) -> TaskId {
    task::insert(conn, new_id!(TaskId), p, |key| task_data(p, key))
        .unwrap()
        .id
}

fn state(conn: &Connection, id: TaskId) -> task_flow::TaskFlow {
    task_flow::flow(conn, id).unwrap().unwrap()
}

fn fresh() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
    (dir, conn)
}

#[test]
fn new_projects_get_a_manual_source_and_one_only() {
    let (_dir, conn) = fresh();
    let p = project(&conn, "SHOP");
    let manual = task_source::manual(&conn, p).unwrap().unwrap();
    assert_eq!(manual.data.name, "Manual");
    let mut second = manual.data.clone();
    second.name = "Manual 2".to_owned();
    assert_eq!(
        constraint(repo::insert(&conn, new_id!(TaskSourceId), &second)),
        Constraint::Unique
    );
    let mut github = manual.data.clone();
    github.kind = TaskSourceKind::Github;
    github.name = "GitHub issues".to_owned();
    github.config_json = r#"{"repo":"acme/shop"}"#.to_owned();
    github.default_priority = Some(1);
    let gh = repo::insert(&conn, new_id!(TaskSourceId), &github).unwrap();
    let mut bad = github.clone();
    bad.name = "Other".to_owned();
    bad.default_priority = Some(9);
    assert_eq!(
        constraint(repo::insert(&conn, new_id!(TaskSourceId), &bad)),
        Constraint::Check
    );
    let mut bad = github.clone();
    bad.name = "Other".to_owned();
    bad.policies_json = "[]".to_owned();
    assert_eq!(
        constraint(repo::insert(&conn, new_id!(TaskSourceId), &bad)),
        Constraint::Check
    );
    let back: Record<TaskSource> = repo::get(&conn, gh.id).unwrap().unwrap();
    assert_eq!(back.data, github);
}

#[test]
fn flow_columns_round_trip_and_are_checked() {
    let (_dir, conn) = fresh();
    seed::seed_builtins(&conn).unwrap();
    let p = project(&conn, "SHOP");
    let id = new_task(&conn, p);
    let mut flow = state(&conn, id);
    flow.lifecycle_state = LifecycleState::Blocked;
    flow.blocked_from_state = Some(LifecycleState::Ready);
    flow.progress = 40;
    flow.labels_json = r#"["auth","p1"]"#.to_owned();
    flow.fields_json = r#"{"severity":"high"}"#.to_owned();
    assert!(task_flow::set_flow(&conn, id, &flow).unwrap());
    assert_eq!(state(&conn, id), flow);
    assert!(!task_flow::set_flow(&conn, new_id!(TaskId), &flow).unwrap());

    let mut bad = flow.clone();
    bad.progress = 101;
    assert_eq!(
        constraint(task_flow::set_flow(&conn, id, &bad)),
        Constraint::Check
    );
    let mut bad = flow.clone();
    bad.labels_json = "{}".to_owned();
    assert_eq!(
        constraint(task_flow::set_flow(&conn, id, &bad)),
        Constraint::Check
    );
    for sql in [
        "UPDATE task SET lifecycle_state = 'testing'",
        "UPDATE task SET blocked_from_state = 'nowhere'",
        "UPDATE task SET fields_json = '[]'",
    ] {
        let err = DbError::from(conn.execute_batch(sql).unwrap_err());
        assert_eq!(err.constraint(), Some(Constraint::Check), "{sql}");
    }
}

#[test]
fn transitions_decisions_and_refs_hold_their_rules() {
    let (_dir, conn) = fresh();
    let p = project(&conn, "SHOP");
    let id = new_task(&conn, p);
    let source = task_source::manual(&conn, p).unwrap().unwrap().id;

    let first = TaskTransition {
        task_id: id,
        from_state: Some(LifecycleState::Inbox),
        to_state: LifecycleState::Ready,
        event: "approve".to_owned(),
        actor_kind: TransitionActor::Rule,
        actor_id: Some("auto-approve".to_owned()),
        reason: Some("trusted label".to_owned()),
    };
    repo::insert(&conn, new_id!(TaskTransitionId), &first).unwrap();
    let rows = task_flow::transitions(&conn, id).unwrap();
    assert_eq!(rows.last().unwrap().data, first);
    assert_eq!(
        sql_constraint(&conn, "UPDATE task_transition SET actor_kind = 'ghost'"),
        Constraint::Check
    );

    let ai = IntakeDecision {
        task_id: id,
        task_workspace_id: None,
        field: "type".to_owned(),
        value_json: r#""bug_fix""#.to_owned(),
        reason: Some("the issue says it crashes".to_owned()),
        confidence: Some(82),
        decided_by: DecisionMaker::Agent,
        overrides_id: None,
    };
    let ai_row = repo::insert(&conn, new_id!(IntakeDecisionId), &ai).unwrap();
    let human = IntakeDecision {
        value_json: r#""feature""#.to_owned(),
        reason: None,
        confidence: None,
        decided_by: DecisionMaker::Human,
        overrides_id: Some(ai_row.id),
        ..ai.clone()
    };
    repo::insert(&conn, new_id!(IntakeDecisionId), &human).unwrap();
    let mut bad = ai.clone();
    bad.confidence = Some(120);
    assert_eq!(
        constraint(repo::insert(&conn, new_id!(IntakeDecisionId), &bad)),
        Constraint::Check
    );
    let mut bad = ai.clone();
    bad.value_json = "not json".to_owned();
    assert_eq!(
        constraint(repo::insert(&conn, new_id!(IntakeDecisionId), &bad)),
        Constraint::Check
    );

    let link = TaskExternalRef {
        task_id: id,
        source_id: source,
        external_id: "42".to_owned(),
        url: Some("https://example.com/issues/42".to_owned()),
        synced_at: None,
    };
    repo::insert(&conn, new_id!(TaskExternalRefId), &link).unwrap();
    assert_eq!(
        constraint(repo::insert(&conn, new_id!(TaskExternalRefId), &link)),
        Constraint::Unique
    );

    // Deleting the task takes its transitions, decisions and refs with it.
    conn.execute("DELETE FROM task WHERE id = ?1", [id.to_string()])
        .unwrap();
    for table in ["task_transition", "intake_decision", "task_external_ref"] {
        let n: i64 = conn
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

fn sql_constraint(conn: &Connection, sql: &str) -> Constraint {
    DbError::from(conn.execute_batch(sql).unwrap_err())
        .constraint()
        .unwrap()
}
