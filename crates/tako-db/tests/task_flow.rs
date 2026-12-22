//! Step 9.4: migration 0007 (task sources, lifecycle columns, transitions, intake decisions,
//! external refs), its backfill from version 6, and 0015, which drops the old status and work modes.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tako_core::ids::{
    IntakeDecisionId, ProjectId, PromptTemplateId, TaskExternalRefId, TaskId, TaskSourceId,
    TaskTransitionId, TaskTypeId,
};
use tako_core::status::{
    DecisionMaker, LifecycleState, ProjectStatus, TaskSourceKind, TransitionActor,
};
use tako_core::{TaskKey, UnixMs};
use tako_db::repo::project::Project;
use tako_db::repo::task::{self, Task};
use tako_db::repo::task_flow::{self, IntakeDecision, TaskExternalRef, TaskTransition};
use tako_db::repo::task_source::{self, TaskSource};
use tako_db::repo::{self, Record};
use tako_db::{Constraint, DbError, migrate, seed};

/// The 13 statuses tasks had before the lifecycle, and the state 0007 maps each to.
const OLD_STATUSES: [(&str, LifecycleState); 13] = [
    ("backlog", LifecycleState::Inbox),
    ("clarifying", LifecycleState::Backlog),
    ("todo", LifecycleState::Ready),
    ("planned", LifecycleState::Ready),
    ("in_progress", LifecycleState::InProgress),
    ("testing", LifecycleState::InProgress),
    ("in_review", LifecycleState::InProgress),
    ("awaiting_approval", LifecycleState::AwaitingApproval),
    ("merging", LifecycleState::InProgress),
    ("blocked", LifecycleState::Blocked),
    ("done", LifecycleState::Done),
    ("cancelled", LifecycleState::Archived),
    ("archived", LifecycleState::Archived),
];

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

/// A task in a database from before 0015, whose tasks need a work mode (`standard`, or `mode`).
fn old_task(conn: &Connection, project: ProjectId, mode: &str) -> TaskId {
    let id = new_id!(TaskId);
    conn.execute(
        "INSERT INTO work_mode (id, code, name, instructions) SELECT ?1, ?1, ?1, 'x'
         WHERE NOT EXISTS (SELECT 1 FROM work_mode WHERE id = ?1)",
        [mode],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO task (id, project_id, key, title, work_mode_id, branch_name)
         SELECT ?1, id, key_prefix || '-' || next_task_no, 'Auth', ?3, 'tako/auth'
         FROM project WHERE id = ?2",
        [id.to_string(), project.to_string(), mode.to_owned()],
    )
    .unwrap();
    id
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
        let tasks: Vec<(TaskId, &str, LifecycleState)> = OLD_STATUSES
            .iter()
            .map(|&(status, lifecycle)| {
                let id = old_task(&conn, p, "review");
                conn.execute(
                    "UPDATE task SET status = ?1 WHERE id = ?2",
                    [status, &id.to_string()],
                )
                .unwrap();
                (id, status, lifecycle)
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

    for &(id, status, lifecycle) in &tasks {
        let flow = state(&conn, id);
        assert_eq!(flow.lifecycle_state, lifecycle, "{status}");
        assert_eq!(flow.source_id, Some(manual.id));
        assert_eq!(flow.needs_answer, status == "clarifying");
        assert_eq!(
            flow.blocked_from_state,
            (status == "blocked").then_some(LifecycleState::InProgress)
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
}

/// 0015: the old status, engine, plan approval and work modes go. A typeless task gets the type
/// its mode maps to, and prompt templates that use the work mode variables get their text (the
/// launch prompt nobody edited then becomes today's).
#[test]
fn a_version_14_database_drops_the_status_and_work_modes() {
    const STEPS: &str = "Work in small, tested steps. Commit when a work item is done and message \
                         the lead when you finish or get stuck.";
    let launch = |conn: &Connection, name: &str| -> String {
        conn.query_row(
            "SELECT body FROM prompt_template WHERE kind = 'launch' AND name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap()
    };
    let shipped = {
        let (_dir, conn) = fresh();
        seed::seed_builtins(&conn).unwrap();
        launch(&conn, "default")
    };
    // The body an earlier release shipped, before work modes left the launch prompt.
    let old = "You are {{agent.name}} ({{agent.role}}) on {{task.key}}: {{task.title}}, in the {{workspace.name}} workspace ({{workspace.path}}).

Goal:
{{task.goal}}

Acceptance criteria:
{{task.acceptance_criteria}}

Work mode: {{work_mode.name}}
{{work_mode.instructions}}

Your rules:
{{agent.instructions}}

Your handle is {{session.handle}}. Talk to other agents and to the lead only through the `tako` CLI (`tako msg`, `tako inbox`, `tako claim`, `tako done`). Claim files before you change them.
";
    assert_ne!(old, shipped);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (typed, tasks) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..14] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        // Built-in task types as an earlier start seeded them, and three launch prompts.
        for code in ["feature", "research", "code_review", "hotfix"] {
            conn.execute(
                "INSERT INTO task_type (id, code, name, icon, color, is_builtin, work_mode_code)
                 VALUES (?1, ?2, ?2, 'bug', '#ffffff', 1, 'x')",
                [new_id!(TaskTypeId).to_string(), code.to_owned()],
            )
            .unwrap();
        }
        for (name, builtin, body) in [
            ("default", true, old),
            (
                "mine",
                false,
                "{{ work_mode.name }}: {{work_mode.instructions}} {{task.key}}",
            ),
            ("plain", false, "{{task.key}}"),
        ] {
            conn.execute(
                "INSERT INTO prompt_template (id, kind, name, body, is_builtin)
                 VALUES (?1, 'launch', ?2, ?3, ?4)",
                rusqlite::params![new_id!(PromptTemplateId).to_string(), name, body, builtin],
            )
            .unwrap();
        }
        let p = project(&conn, "SHOP");
        let typed = old_task(&conn, p, "review");
        conn.execute(
            "UPDATE task SET priority = 1,
                 task_type_id = (SELECT id FROM task_type WHERE code = 'feature')",
            [],
        )
        .unwrap();
        let tasks = [
            ("standard", "feature"),
            ("tdd", "feature"),
            ("ask", "research"),
            ("review", "code_review"),
            ("hotfix", "hotfix"),
        ]
        .map(|(mode, code)| (old_task(&conn, p, mode), code));
        (typed, tasks)
    };

    let conn = tako_db::open(&path).unwrap();
    let type_of = |id: TaskId| -> Option<String> {
        conn.query_row(
            "SELECT tt.code FROM task t JOIN task_type tt ON tt.id = t.task_type_id WHERE t.id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .unwrap()
    };
    for (id, code) in tasks {
        assert_eq!(type_of(id).as_deref(), Some(code));
    }
    assert_eq!(
        type_of(typed).as_deref(),
        Some("feature"),
        "a set type stays"
    );
    let kept: Record<Task> = repo::get(&conn, typed).unwrap().unwrap();
    assert_eq!(
        (kept.data.key.to_string().as_str(), kept.data.priority),
        ("SHOP-1", 1)
    );
    let gone: i64 = conn
        .query_row(
            "SELECT (SELECT count(*) FROM pragma_table_info('task')
                     WHERE name IN ('status', 'engine', 'plan_approval', 'work_mode_id'))
                  + (SELECT count(*) FROM pragma_table_info('task_type')
                     WHERE name = 'work_mode_code')
                  + (SELECT count(*) FROM sqlite_schema
                     WHERE name IN ('work_mode', 'task_status_lifecycle'))",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(gone, 0);

    assert_eq!(
        launch(&conn, "mine"),
        format!("Standard: {STEPS} {{{{task.key}}}}")
    );
    assert_eq!(launch(&conn, "plain"), "{{task.key}}");
    seed::seed_builtins(&conn).unwrap();
    assert_eq!(launch(&conn, "default"), shipped);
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
