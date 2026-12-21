//! Step 9.4: migration 0007 (task sources, lifecycle columns, transitions, intake decisions,
//! external refs), its backfill from version 6, and the trigger that keeps the lifecycle in step
//! with the old status.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tako_core::ids::{
    IntakeDecisionId, ProjectId, TaskExternalRefId, TaskId, TaskSourceId, TaskTransitionId,
    WorkModeId,
};
use tako_core::machine::lifecycle;
use tako_core::status::{
    DecisionMaker, LifecycleState, ProjectStatus, TaskSourceKind, TaskStatus, TransitionActor,
};
use tako_core::{TaskKey, UnixMs};
use tako_db::repo::project::Project;
use tako_db::repo::task::{self, Task};
use tako_db::repo::task_flow::{self, IntakeDecision, TaskExternalRef, TaskTransition};
use tako_db::repo::task_source::{self, TaskSource};
use tako_db::repo::work_mode::WorkMode;
use tako_db::repo::{self, Record};
use tako_db::{Constraint, DbError, migrate, seed};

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
        status: ProjectStatus::Backlog,
        lead_agent_id: None,
        next_task_no: 1,
        archived_at: None,
    };
    repo::insert(conn, new_id!(ProjectId), &data).unwrap().id
}

fn work_mode(conn: &Connection, code: &str) -> WorkModeId {
    let data = WorkMode {
        project_id: None,
        code: code.to_owned(),
        name: code.to_owned(),
        description: None,
        instructions: "Do it.".to_owned(),
        work_item_order_json: None,
        plan_approval: None,
        required_checks_json: None,
        allow_code_changes: true,
        definition_of_done: None,
        is_builtin: false,
        archived_at: None,
    };
    repo::insert(conn, new_id!(WorkModeId), &data).unwrap().id
}

fn task_data(project_id: ProjectId, mode: WorkModeId, key: TaskKey) -> Task {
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
        status: TaskStatus::Backlog,
        blocked_reason: None,
        priority: 2,
        work_mode_id: mode,
        lead_agent_id: None,
        iteration: 1,
        parent_task_id: None,
        created_by_agent_id: None,
        queued_at: None,
        due_at: None,
        started_at: None,
        completed_at: None,
        plan_approval: None,
    }
}

fn new_task(conn: &Connection, p: ProjectId, mode: WorkModeId) -> TaskId {
    task::insert(conn, new_id!(TaskId), p, |key| task_data(p, mode, key))
        .unwrap()
        .id
}

fn set_status(conn: &Connection, id: TaskId, status: TaskStatus) {
    conn.execute(
        "UPDATE task SET status = ?1 WHERE id = ?2",
        [status.as_str(), &id.to_string()],
    )
    .unwrap();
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
fn a_version_6_database_backfills_the_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (p, tasks) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..6] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let p = project(&conn, "SHOP");
        let review = work_mode(&conn, "review");
        let tasks: Vec<(TaskId, TaskStatus)> = TaskStatus::ALL
            .iter()
            .map(|&status| {
                let id = new_task(&conn, p, review);
                set_status(&conn, id, status);
                (id, status)
            })
            .collect();
        (p, tasks)
    };
    // Up to 0011: 0012 then moves every task off the old pipeline (tests/execution.rs).
    let mut conn = Connection::open(&path).unwrap();
    tako_db::conn::configure(&conn).unwrap();
    for m in &migrate::MIGRATIONS[6..11] {
        let tx = conn.transaction().unwrap();
        tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
        tx.pragma_update(None, "user_version", m.version).unwrap();
        tx.commit().unwrap();
    }

    // The project got its manual source, with the project's id, and every task points at it.
    let manual = task_source::manual(&conn, p).unwrap().unwrap();
    assert_eq!(manual.id.to_string(), p.to_string());
    assert_eq!(manual.data.kind, TaskSourceKind::Manual);
    assert_eq!(manual.data.initial_state, LifecycleState::Inbox);

    for &(id, status) in &tasks {
        let flow = state(&conn, id);
        assert_eq!(
            flow.lifecycle_state,
            lifecycle::from_legacy(status),
            "{status}"
        );
        assert_eq!(flow.source_id, Some(manual.id));
        assert_eq!(flow.needs_answer, status == TaskStatus::Clarifying);
        assert_eq!(
            flow.blocked_from_state,
            (status == TaskStatus::Blocked).then_some(LifecycleState::InProgress)
        );
        assert_eq!((flow.progress, flow.labels_json.as_str()), (0, "[]"));
        let rows = task_flow::transitions(&conn, id).unwrap();
        assert_eq!(rows.len(), 1, "{status}");
        let first = &rows[0].data;
        assert_eq!(first.from_state, None);
        assert_eq!(first.to_state, flow.lifecycle_state);
        assert_eq!(first.actor_kind, TransitionActor::Migration);
        assert_eq!(
            first.reason.as_deref(),
            Some(format!("from status {status}").as_str())
        );
        assert_eq!(flow.task_type_id, None);
    }

    // Seeding brings the types in and gives each task the one its work mode maps to.
    seed::seed_builtins(&conn).unwrap();
    let code_review: String = conn
        .query_row(
            "SELECT id FROM task_type WHERE project_id IS NULL AND code = 'code_review'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for &(id, _) in &tasks {
        assert_eq!(
            state(&conn, id).task_type_id.unwrap().to_string(),
            code_review
        );
    }
}

#[test]
fn the_old_pipeline_keeps_the_lifecycle_in_step() {
    let (_dir, conn) = fresh();
    let p = project(&conn, "SHOP");
    let mode = work_mode(&conn, "standard");
    let id = new_task(&conn, p, mode);
    // A new task the old way waits in Inbox until intake moves its status.
    assert_eq!(state(&conn, id).lifecycle_state, LifecycleState::Inbox);
    for status in TaskStatus::ALL.iter().rev().chain(TaskStatus::ALL) {
        set_status(&conn, id, *status);
        assert_eq!(
            state(&conn, id).lifecycle_state,
            lifecycle::from_legacy(*status),
            "{status}"
        );
    }
    set_status(&conn, id, TaskStatus::Clarifying);
    assert!(state(&conn, id).needs_answer);
    set_status(&conn, id, TaskStatus::Todo);
    assert!(!state(&conn, id).needs_answer);
    set_status(&conn, id, TaskStatus::Blocked);
    assert_eq!(
        state(&conn, id).blocked_from_state,
        Some(LifecycleState::Ready)
    );
    set_status(&conn, id, TaskStatus::InProgress);
    assert_eq!(state(&conn, id).blocked_from_state, None);
    set_status(&conn, id, TaskStatus::AwaitingApproval);
    set_status(&conn, id, TaskStatus::Blocked);
    assert_eq!(
        state(&conn, id).blocked_from_state,
        Some(LifecycleState::AwaitingApproval)
    );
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
    let mode = work_mode(&conn, "mine");
    let id = new_task(&conn, p, mode);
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
    let mode = work_mode(&conn, "standard");
    let id = new_task(&conn, p, mode);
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
