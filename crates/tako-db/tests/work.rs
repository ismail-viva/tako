//! Step 1.4: the 9 work tables exist with every constraint the data model gives them; task keys
//! are unique and gap-free per project, also with several writers; dependency cycles are refused.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};

use rusqlite::Connection;
use tako_core::ids::{
    AgentId, ApprovalId, AssignmentId, CheckRunId, CliAdapterId, ProjectId, TaskDependencyId,
    TaskId, TaskNoteId, TaskWorkspaceId, WorkItemDependencyId, WorkItemId, WorkModeId, WorkspaceId,
};
use tako_core::status::{
    AgentRole, AgentStatus, ApprovalStatus, ApprovalType, AssignmentRole, CheckKind, CheckStatus,
    ProjectStatus, ResumeStrategy, TaskNoteKind, TaskStatus, TaskWorkspaceStatus, TranscriptFormat,
    UnassignedReason, WorkItemKind, WorkItemStatus, WorkspaceStatus, WorktreeMode,
};
use tako_core::{TaskKey, UnixMs, status};
use tako_db::repo::agent::Agent;
use tako_db::repo::approval::Approval;
use tako_db::repo::check_run::CheckRun;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::project::Project;
use tako_db::repo::task::{self, Assignment, Task, TaskDependency, TaskNote, TaskWorkspace};
use tako_db::repo::work_item::{self, WorkItem, WorkItemDependency};
use tako_db::repo::work_mode::WorkMode;
use tako_db::repo::workspace::Workspace;
use tako_db::repo::{self, Row};
use tako_db::{Constraint, DbError, migrate};

// ---------- helpers ----------

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A fresh id; ids made later sort later.
macro_rules! new_id {
    ($ty:ty) => {
        <$ty>::from_parts(
            UnixMs::from_millis(1_800_000_000_000),
            u128::from(NEXT.fetch_add(1, Ordering::Relaxed)),
        )
    };
}

const TABLES: [&str; 9] = [
    "task",
    "task_dependency",
    "task_note",
    "task_workspace",
    "task_workspace_agent",
    "work_item",
    "work_item_dependency",
    "check_run",
    "approval",
];

struct Db {
    dir: tempfile::TempDir,
    conn: Connection,
}

impl Db {
    fn path(&self) -> std::path::PathBuf {
        self.dir.path().join("tako.db")
    }
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
    Db { dir, conn }
}

fn constraint<T: std::fmt::Debug>(result: Result<T, DbError>) -> Constraint {
    match result {
        Ok(v) => panic!("expected a constraint error, got {v:?}"),
        Err(e) => e
            .constraint()
            .unwrap_or_else(|| panic!("not a constraint error: {e}")),
    }
}

/// The constraint a raw statement broke.
fn sql_constraint(conn: &Connection, sql: &str, id: impl ToString) -> Constraint {
    constraint(conn.execute(sql, [id.to_string()]).map_err(DbError::from))
}

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// A project, an agent and a work mode to hang tasks on.
struct Fixture {
    cli: CliAdapterId,
    agent: AgentId,
    project: ProjectId,
    workspace: WorkspaceId,
    mode: WorkModeId,
}

fn fixture(conn: &Connection) -> Fixture {
    let cli = repo::insert(
        conn,
        new_id!(CliAdapterId),
        &CliAdapter {
            code: "claude".to_owned(),
            name: "Claude Code".to_owned(),
            launch_cmd: "claude".to_owned(),
            resume_cmd: None,
            resume_strategy: ResumeStrategy::None,
            resume_pattern: None,
            idle_pattern: "^> $".to_owned(),
            permission_pattern: None,
            clear_pattern: None,
            interrupt_keys: None,
            transcript_locator: None,
            transcript_format: TranscriptFormat::PtyOnly,
        },
    )
    .unwrap()
    .id;
    let agent = agent(conn, "nova", cli);
    let project = project(conn, "SHOP");
    let workspace = workspace(conn, project, "be");
    let mode = repo::insert(conn, new_id!(WorkModeId), &work_mode(None, "standard"))
        .unwrap()
        .id;
    Fixture {
        cli,
        agent,
        project,
        workspace,
        mode,
    }
}

fn agent(conn: &Connection, code_name: &str, cli: CliAdapterId) -> AgentId {
    repo::insert(
        conn,
        new_id!(AgentId),
        &Agent {
            name: "Nova".to_owned(),
            code_name: code_name.parse().unwrap(),
            role: AgentRole::Developer,
            title: None,
            icon: None,
            color: None,
            status: AgentStatus::Active,
            rank: 1,
            reports_to_agent_id: None,
            capabilities_json: "[]".to_owned(),
            instructions: None,
            permissions_json: "{}".to_owned(),
            cli_adapter_id: cli,
            model: None,
            extra_args: None,
            default_worktree_mode: WorktreeMode::Own,
            max_concurrent_sessions: 3,
        },
    )
    .unwrap()
    .id
}

fn project(conn: &Connection, prefix: &str) -> ProjectId {
    repo::insert(
        conn,
        new_id!(ProjectId),
        &Project {
            name: "Shop".to_owned(),
            key_prefix: prefix.parse().unwrap(),
            description: None,
            status: ProjectStatus::Backlog,
            lead_agent_id: None,
            next_task_no: 1,
            archived_at: None,
        },
    )
    .unwrap()
    .id
}

fn workspace(conn: &Connection, project_id: ProjectId, short_code: &str) -> WorkspaceId {
    repo::insert(
        conn,
        new_id!(WorkspaceId),
        &Workspace {
            project_id,
            name: "Backend".to_owned(),
            short_code: short_code.parse().unwrap(),
            color: "#1a2b3c".to_owned(),
            description: "The API".to_owned(),
            path: format!("/{project_id}/{short_code}"),
            default_branch: "main".to_owned(),
            remote_url: None,
            status: WorkspaceStatus::Active,
        },
    )
    .unwrap()
    .id
}

fn work_mode(project_id: Option<ProjectId>, code: &str) -> WorkMode {
    WorkMode {
        project_id,
        code: code.to_owned(),
        name: "Standard".to_owned(),
        description: None,
        instructions: "Plan, build, test, review.".to_owned(),
        work_item_order_json: None,
        plan_approval: None,
        required_checks_json: None,
        allow_code_changes: true,
        definition_of_done: None,
        is_builtin: false,
        archived_at: None,
    }
}

fn task_data(project_id: ProjectId, mode: WorkModeId, key: TaskKey) -> Task {
    Task {
        project_id,
        branch_name: format!("tako/{key}-csv-export"),
        key,
        title: "CSV export".to_owned(),
        description: Some("Export orders as CSV".to_owned()),
        goal: None,
        scope: None,
        acceptance_criteria: Some("- [ ] downloads a file".to_owned()),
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

fn new_task(conn: &Connection, f: &Fixture) -> Record {
    new_task_in(conn, f.project, f.mode)
}

type Record = tako_db::Record<Task>;

fn new_task_in(conn: &Connection, project: ProjectId, mode: WorkModeId) -> Record {
    task::insert(conn, new_id!(TaskId), project, |key| {
        task_data(project, mode, key)
    })
    .unwrap()
}

fn key(text: &str) -> TaskKey {
    text.parse().unwrap()
}

fn next_task_no(conn: &Connection, project: ProjectId) -> u32 {
    conn.query_row(
        "SELECT next_task_no FROM project WHERE id = ?1",
        [project.to_string()],
        |r| r.get(0),
    )
    .unwrap()
}

fn task_workspace_data(task_id: TaskId, workspace_id: WorkspaceId) -> TaskWorkspace {
    TaskWorkspace {
        task_id,
        workspace_id,
        branch: "tako/SHOP-1-csv-export".to_owned(),
        base_commit: "0c8e191".to_owned(),
        worktree_mode: WorktreeMode::Own,
        shared_worktree_path: None,
        status: TaskWorkspaceStatus::Pending,
        merged_at: None,
        merge_commit: None,
    }
}

fn task_workspace(
    conn: &Connection,
    task_id: TaskId,
    workspace_id: WorkspaceId,
) -> TaskWorkspaceId {
    repo::insert(
        conn,
        new_id!(TaskWorkspaceId),
        &task_workspace_data(task_id, workspace_id),
    )
    .unwrap()
    .id
}

fn assignment_data(task_workspace_id: TaskWorkspaceId, agent_id: AgentId) -> Assignment {
    Assignment {
        task_workspace_id,
        agent_id,
        role: AssignmentRole::Developer,
        is_lead: false,
        worktree_mode: None,
        assigned_by_agent_id: None,
        unassigned_at: None,
        unassigned_reason: None,
    }
}

fn assignment(
    conn: &Connection,
    task_workspace_id: TaskWorkspaceId,
    agent_id: AgentId,
) -> AssignmentId {
    repo::insert(
        conn,
        new_id!(AssignmentId),
        &assignment_data(task_workspace_id, agent_id),
    )
    .unwrap()
    .id
}

fn note_data(task_id: TaskId) -> TaskNote {
    TaskNote {
        task_id,
        kind: TaskNoteKind::Decision,
        author_agent_id: None,
        body: "Use the streaming writer.".to_owned(),
        pinned: false,
        session_id: None,
    }
}

fn work_item_data(task_id: TaskId, title: &str) -> WorkItem {
    WorkItem {
        task_id,
        task_workspace_id: None,
        assignment_id: None,
        kind: WorkItemKind::Implement,
        title: title.to_owned(),
        description: None,
        status: WorkItemStatus::Todo,
        attempt: 1,
        source_check_run_id: None,
        created_by_agent_id: None,
        result: None,
        started_at: None,
        finished_at: None,
    }
}

fn work_item(conn: &Connection, task_id: TaskId, title: &str) -> WorkItemId {
    repo::insert(conn, new_id!(WorkItemId), &work_item_data(task_id, title))
        .unwrap()
        .id
}

fn check_run_data(task_id: TaskId) -> CheckRun {
    CheckRun {
        task_id,
        iteration: 1,
        work_item_id: None,
        kind: CheckKind::Test,
        status: CheckStatus::Failed,
        summary: "2 of 40 tests failed".to_owned(),
        details: None,
        criteria_json: Some(r#"[{"criterion":"downloads a file","met":false}]"#.to_owned()),
        session_id: None,
    }
}

fn check_run(conn: &Connection, task_id: TaskId) -> CheckRunId {
    repo::insert(conn, new_id!(CheckRunId), &check_run_data(task_id))
        .unwrap()
        .id
}

fn approval_data(project_id: ProjectId, task_id: Option<TaskId>) -> Approval {
    Approval {
        project_id,
        task_id,
        requested_by_agent_id: None,
        approval_type: ApprovalType::Clarification,
        title: "Which date format?".to_owned(),
        body: None,
        options_json: Some(r#"["ISO 8601","US"]"#.to_owned()),
        status: ApprovalStatus::Pending,
        answer: None,
        decision_note: None,
        notified_at: None,
        decided_at: None,
        session_id: None,
    }
}

fn approval(conn: &Connection, project_id: ProjectId, task_id: Option<TaskId>) -> ApprovalId {
    repo::insert(
        conn,
        new_id!(ApprovalId),
        &approval_data(project_id, task_id),
    )
    .unwrap()
    .id
}

fn exists(conn: &Connection, table: &str, id: impl ToString) -> bool {
    conn.query_row(
        &format!("SELECT count(*) FROM {table} WHERE id = ?1"),
        [id.to_string()],
        |r| r.get::<_, i64>(0),
    )
    .unwrap()
        == 1
}

fn column<T: rusqlite::types::FromSql>(
    conn: &Connection,
    table: &str,
    col: &str,
    id: impl ToString,
) -> T {
    conn.query_row(
        &format!("SELECT {col} FROM {table} WHERE id = ?1"),
        [id.to_string()],
        |r| r.get(0),
    )
    .unwrap()
}

// ---------- schema ----------

#[test]
fn the_work_tables_migrate_with_their_triggers_and_indexes() {
    let db = db();
    let c = &db.conn;
    assert!(migrate::latest_version() >= 2);
    assert_eq!(
        migrate::current_version(c).unwrap(),
        migrate::latest_version()
    );
    for table in TABLES {
        let strict: i64 = c
            .query_row(
                "SELECT strict FROM pragma_table_list WHERE name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| panic!("table {table} is missing"));
        assert_eq!(strict, 1, "{table} is STRICT");
        let trigger: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger' AND name = ?1",
                [format!("{table}_updated_at")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(trigger, 1, "{table} has its updated_at trigger");
    }
    // The two indexes the data model names, with their columns in order.
    let columns = |index: &str| -> Vec<String> {
        let mut stmt = c
            .prepare("SELECT name FROM pragma_index_info(?1) ORDER BY seqno")
            .unwrap();
        stmt.query_map([index], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    assert_eq!(columns("work_item_task_status"), ["task_id", "status"]);
    assert_eq!(
        columns("check_run_task_iteration_kind"),
        ["task_id", "iteration", "kind"]
    );
}

#[test]
fn a_config_only_database_upgrades() {
    // A file at version 1 (step 1.3) gains the work tables and keeps its rows.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch(&migrate::expand(&migrate::MIGRATIONS[0]).unwrap())
            .unwrap();
        tx.pragma_update(None, "user_version", 1).unwrap();
        tx.commit().unwrap();
        project(&conn, "SHOP");
    }
    let conn = tako_db::open(&path).unwrap();
    assert_eq!(
        migrate::current_version(&conn).unwrap(),
        migrate::latest_version()
    );
    assert_eq!(count(&conn, "project"), 1);
    assert_eq!(count(&conn, "task"), 0);
}

#[test]
fn enum_checks_come_from_tako_core() {
    let db = db();
    let schema: String = db
        .conn
        .query_row(
            "SELECT group_concat(sql, ' ') FROM sqlite_schema",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut checked = 0;
    for info in status::ENUMS {
        for column in info.columns {
            let (table, name) = column.split_once('.').unwrap();
            if !TABLES.contains(&table) {
                continue;
            }
            assert!(
                schema.contains(&info.sql_check(name)),
                "{column} has no CHECK from tako-core"
            );
            checked += 1;
        }
    }
    // task.status, task_note.kind, task_workspace.status and worktree_mode,
    // task_workspace_agent.role, worktree_mode and unassigned_reason, work_item.kind and status,
    // check_run.kind and status, approval.type and status; step 9.4 adds task.lifecycle_state,
    // task.blocked_from_state and task_workspace.recommended_by.
    assert_eq!(checked, 16);
}

// ---------- round trips ----------

fn round_trip<T: Row + std::fmt::Debug + PartialEq + Clone>(
    conn: &Connection,
    inserted: tako_db::Record<T>,
    changed: T,
) {
    assert!(inserted.created_at.as_millis() > 0);
    assert_eq!(inserted.created_at, inserted.updated_at);
    assert_eq!(
        repo::get::<T>(conn, inserted.id).unwrap().as_ref(),
        Some(&inserted)
    );
    assert!(repo::list::<T>(conn).unwrap().contains(&inserted));
    let updated = repo::update(conn, inserted.id, &changed).unwrap().unwrap();
    assert_eq!(updated.data, changed);
    assert_eq!(updated.created_at, inserted.created_at);
    assert!(updated.updated_at > inserted.updated_at, "updated_at moves");
}

#[test]
fn every_table_round_trips() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let lead = agent(c, "lead", f.cli);

    let t = new_task(c, &f);
    assert_eq!(t.data.key, key("SHOP-1"));
    let mut changed = t.data.clone();
    changed.status = TaskStatus::InProgress;
    changed.priority = 0;
    changed.lead_agent_id = Some(lead);
    changed.goal = Some("Finance can reconcile orders".to_owned());
    changed.iteration = 2;
    changed.started_at = Some(UnixMs::from_millis(1_800_000_000_500));
    round_trip(c, t.clone(), changed);

    let other = new_task(c, &f);
    let dep = task::add_dependency(c, new_id!(TaskDependencyId), other.id, t.id).unwrap();
    assert_eq!(dep.data.task_id, other.id);
    let mut reversed = dep.data.clone();
    reversed.depends_on_task_id = other.id;
    reversed.task_id = t.id;
    round_trip(c, dep, reversed);

    let note = repo::insert(c, new_id!(TaskNoteId), &note_data(t.id)).unwrap();
    let mut pinned = note.data.clone();
    pinned.pinned = true;
    pinned.author_agent_id = Some(lead);
    round_trip(c, note, pinned);

    let tw = repo::insert(
        c,
        new_id!(TaskWorkspaceId),
        &task_workspace_data(t.id, f.workspace),
    )
    .unwrap();
    let mut merged = tw.data.clone();
    merged.status = TaskWorkspaceStatus::Merged;
    merged.merge_commit = Some("abc1234".to_owned());
    merged.merged_at = Some(UnixMs::from_millis(1_800_000_001_000));
    round_trip(c, tw.clone(), merged);

    let a = repo::insert(c, new_id!(AssignmentId), &assignment_data(tw.id, f.agent)).unwrap();
    let mut closed = a.data.clone();
    closed.worktree_mode = Some(WorktreeMode::SharedAware);
    closed.unassigned_at = Some(UnixMs::from_millis(1_800_000_002_000));
    closed.unassigned_reason = Some(UnassignedReason::Finished);
    round_trip(c, a.clone(), closed);

    let item = repo::insert(c, new_id!(WorkItemId), &work_item_data(t.id, "Writer")).unwrap();
    let mut started = item.data.clone();
    started.task_workspace_id = Some(tw.id);
    started.assignment_id = Some(a.id);
    started.status = WorkItemStatus::InProgress;
    started.attempt = 2;
    round_trip(c, item.clone(), started);

    let second = work_item(c, t.id, "Endpoint");
    let wdep =
        work_item::add_dependency(c, new_id!(WorkItemDependencyId), second, item.id).unwrap();
    let mut flipped = wdep.data.clone();
    flipped.work_item_id = item.id;
    flipped.depends_on_work_item_id = second;
    round_trip(c, wdep, flipped);

    let run = repo::insert(c, new_id!(CheckRunId), &check_run_data(t.id)).unwrap();
    let mut passed = run.data.clone();
    passed.status = CheckStatus::Passed;
    passed.work_item_id = Some(item.id);
    passed.criteria_json = None;
    round_trip(c, run, passed);

    let ap = repo::insert(
        c,
        new_id!(ApprovalId),
        &approval_data(f.project, Some(t.id)),
    )
    .unwrap();
    let mut answered = ap.data.clone();
    answered.status = ApprovalStatus::Answered;
    answered.answer = Some("ISO 8601".to_owned());
    answered.decided_at = Some(UnixMs::from_millis(1_800_000_003_000));
    round_trip(c, ap.clone(), answered);

    // The approval's `type` column keeps its SQL name.
    assert!(Approval::COLUMNS.contains(&"type"));
    let by_type: Vec<tako_db::Record<Approval>> =
        repo::list_by(c, "type", &ApprovalType::Clarification).unwrap();
    assert_eq!(by_type.len(), 1);
    assert_eq!(by_type[0].id, ap.id);
}

#[test]
fn defaults_apply_when_a_column_is_left_out() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    c.execute(
        "INSERT INTO task (id, project_id, key, title, work_mode_id, branch_name) \
         VALUES (?1, ?2, 'SHOP-1', 'T', ?3, 'b')",
        [
            new_id!(TaskId).to_string(),
            f.project.to_string(),
            f.mode.to_string(),
        ],
    )
    .unwrap();
    let t = &repo::list::<Task>(c).unwrap()[0];
    assert_eq!(t.data.status, TaskStatus::Backlog);
    assert_eq!(t.data.priority, 2);
    assert_eq!(t.data.iteration, 1);

    let item = new_id!(WorkItemId);
    c.execute(
        "INSERT INTO work_item (id, task_id, kind, title) VALUES (?1, ?2, 'implement', 'W')",
        [item.to_string(), t.id.to_string()],
    )
    .unwrap();
    let item = repo::get::<WorkItem>(c, item).unwrap().unwrap();
    assert_eq!(item.data.status, WorkItemStatus::Todo);
    assert_eq!(item.data.attempt, 1);

    let tw = new_id!(TaskWorkspaceId);
    c.execute(
        "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode) \
         VALUES (?1, ?2, ?3, 'b', 'c', 'own')",
        [tw.to_string(), t.id.to_string(), f.workspace.to_string()],
    )
    .unwrap();
    assert_eq!(
        repo::get::<TaskWorkspace>(c, tw)
            .unwrap()
            .unwrap()
            .data
            .status,
        TaskWorkspaceStatus::Pending
    );
    let a = new_id!(AssignmentId);
    c.execute(
        "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role) \
         VALUES (?1, ?2, ?3, 'developer')",
        [a.to_string(), tw.to_string(), f.agent.to_string()],
    )
    .unwrap();
    assert!(!repo::get::<Assignment>(c, a).unwrap().unwrap().data.is_lead);

    let n = new_id!(TaskNoteId);
    c.execute(
        "INSERT INTO task_note (id, task_id, kind, body) VALUES (?1, ?2, 'note', 'x')",
        [n.to_string(), t.id.to_string()],
    )
    .unwrap();
    assert!(!repo::get::<TaskNote>(c, n).unwrap().unwrap().data.pinned);

    let r = new_id!(CheckRunId);
    c.execute(
        "INSERT INTO check_run (id, task_id, iteration, kind, summary) \
         VALUES (?1, ?2, 1, 'lint', 's')",
        [r.to_string(), t.id.to_string()],
    )
    .unwrap();
    assert_eq!(
        repo::get::<CheckRun>(c, r).unwrap().unwrap().data.status,
        CheckStatus::Pending
    );
    let ap = new_id!(ApprovalId);
    c.execute(
        "INSERT INTO approval (id, project_id, type, title) VALUES (?1, ?2, 'plan', 'p')",
        [ap.to_string(), f.project.to_string()],
    )
    .unwrap();
    assert_eq!(
        repo::get::<Approval>(c, ap).unwrap().unwrap().data.status,
        ApprovalStatus::Pending
    );
}

// ---------- task keys ----------

#[test]
fn task_keys_count_up_per_project() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let shop = |n| new_task(c, &f).data.key == key(&format!("SHOP-{n}"));
    assert!(shop(1));
    assert!(shop(2));
    assert_eq!(next_task_no(c, f.project), 3);

    // Another project has its own numbers.
    let ops = project(c, "OPS");
    assert_eq!(task::next_key(c, ops).unwrap(), key("OPS-1"));
    assert_eq!(new_task_in(c, ops, f.mode).data.key, key("OPS-1"));
    assert!(shop(3));
    assert_eq!(next_task_no(c, ops), 2);
    assert_eq!(task::next_key(c, f.project).unwrap(), key("SHOP-4"));

    // A project that doesn't exist has no next key.
    let ghost = new_id!(ProjectId);
    assert!(matches!(
        task::next_key(c, ghost),
        Err(DbError::NotFound {
            table: "project",
            ..
        })
    ));
    assert!(matches!(
        task::insert(c, new_id!(TaskId), ghost, |k| task_data(ghost, f.mode, k)),
        Err(DbError::NotFound { .. })
    ));
}

#[test]
fn a_failed_insert_uses_no_number() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    new_task(c, &f);
    let bad = task::insert(c, new_id!(TaskId), f.project, |k| {
        let mut t = task_data(f.project, f.mode, k);
        t.priority = 9;
        t
    });
    assert_eq!(constraint(bad), Constraint::Check);
    let bad_mode = task::insert(c, new_id!(TaskId), f.project, |k| {
        task_data(f.project, new_id!(WorkModeId), k)
    });
    assert_eq!(constraint(bad_mode), Constraint::ForeignKey);
    assert_eq!(next_task_no(c, f.project), 2);
    assert_eq!(new_task(c, &f).data.key, key("SHOP-2"));
    assert!(c.is_autocommit(), "no transaction is left open");
}

#[test]
fn the_schema_refuses_any_key_but_the_next() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let ops = project(c, "OPS");
    // Skipping a number, reusing one, or another project's prefix.
    for wrong in ["SHOP-2", "SHOP-0", "OPS-1", "shop-1"] {
        let raw = c.execute(
            "INSERT INTO task (id, project_id, key, title, work_mode_id, branch_name) \
             VALUES (?1, ?2, ?3, 'T', ?4, 'b')",
            [
                new_id!(TaskId).to_string(),
                f.project.to_string(),
                wrong.to_owned(),
                f.mode.to_string(),
            ],
        );
        assert_eq!(
            constraint(raw.map_err(DbError::from)),
            Constraint::Rule,
            "{wrong} is refused"
        );
    }
    // The generic insert works with the right key, and still raises the number.
    let right = repo::insert(
        c,
        new_id!(TaskId),
        &task_data(f.project, f.mode, key("SHOP-1")),
    )
    .unwrap();
    assert_eq!(next_task_no(c, f.project), 2);
    let again = repo::insert(
        c,
        new_id!(TaskId),
        &task_data(f.project, f.mode, key("SHOP-1")),
    );
    assert_eq!(constraint(again), Constraint::Rule);

    // A missing project fails as a foreign key, not as a key rule.
    let ghost = new_id!(ProjectId);
    let orphan = repo::insert(c, new_id!(TaskId), &task_data(ghost, f.mode, key("SHOP-2")));
    assert_eq!(constraint(orphan), Constraint::ForeignKey);

    // Keys and projects never change.
    let mut renamed = right.data.clone();
    renamed.key = key("SHOP-9");
    assert_eq!(
        constraint(repo::update(c, right.id, &renamed)),
        Constraint::Rule
    );
    let mut moved = right.data.clone();
    moved.project_id = ops;
    assert_eq!(
        constraint(repo::update(c, right.id, &moved)),
        Constraint::Rule
    );
    // Other columns still update.
    let mut titled = right.data.clone();
    titled.title = "New title".to_owned();
    repo::update(c, right.id, &titled).unwrap().unwrap();
}

#[test]
fn task_insert_joins_the_callers_transaction() {
    let mut db = db();
    let f = fixture(&db.conn);
    {
        let tx = db.conn.transaction().unwrap();
        assert_eq!(new_task(&tx, &f).data.key, key("SHOP-1"));
        assert_eq!(new_task(&tx, &f).data.key, key("SHOP-2"));
        // A failure inside rolls back only its own savepoint.
        let bad = task::insert(&tx, new_id!(TaskId), f.project, |k| {
            let mut t = task_data(f.project, f.mode, k);
            t.iteration = 0;
            t
        });
        assert_eq!(constraint(bad), Constraint::Check);
        assert_eq!(new_task(&tx, &f).data.key, key("SHOP-3"));
        // Rolling back the caller's transaction gives every number back.
        tx.rollback().unwrap();
    }
    let c = &db.conn;
    assert_eq!(count(c, "task"), 0);
    assert_eq!(next_task_no(c, f.project), 1);
    assert_eq!(new_task(c, &f).data.key, key("SHOP-1"));
}

#[test]
fn slow_keys_stay_gap_free_with_concurrent_writers() {
    const WRITERS: usize = 6;
    const EACH: usize = 25;
    let db = db();
    let f = fixture(&db.conn);
    let ops = project(&db.conn, "OPS");
    let path = db.path();
    let start = Arc::new(Barrier::new(WRITERS));
    let threads: Vec<_> = (0..WRITERS)
        .map(|w| {
            let path = path.clone();
            let start = Arc::clone(&start);
            let (shop, mode) = (f.project, f.mode);
            std::thread::spawn(move || {
                let conn = tako_db::open(Path::new(&path)).unwrap();
                start.wait();
                let mut keys = Vec::new();
                for i in 0..EACH {
                    // Half the writers alternate projects, so both sequences interleave.
                    let project = if w % 2 == 0 && i % 2 == 1 { ops } else { shop };
                    keys.push(new_task_in(&conn, project, mode).data.key);
                }
                keys
            })
        })
        .collect();
    let keys: Vec<TaskKey> = threads
        .into_iter()
        .flat_map(|t| t.join().unwrap())
        .collect();
    assert_eq!(keys.len(), WRITERS * EACH);

    for (prefix, project) in [("SHOP", f.project), ("OPS", ops)] {
        let numbers: Vec<u32> = keys
            .iter()
            .filter(|k| k.prefix().as_str() == prefix)
            .map(TaskKey::number)
            .collect();
        let unique: BTreeSet<u32> = numbers.iter().copied().collect();
        assert_eq!(unique.len(), numbers.len(), "{prefix}: no number repeats");
        let n = u32::try_from(numbers.len()).unwrap();
        assert_eq!(
            unique,
            (1..=n).collect::<BTreeSet<u32>>(),
            "{prefix}: numbers are 1..{n} with no gaps"
        );
        assert_eq!(next_task_no(&db.conn, project), n + 1);
    }
    // What was returned is what was stored.
    let stored: BTreeSet<String> = repo::list::<Task>(&db.conn)
        .unwrap()
        .into_iter()
        .map(|t| t.data.key.to_string())
        .collect();
    let returned: BTreeSet<String> = keys.iter().map(ToString::to_string).collect();
    assert_eq!(stored, returned);
}

// ---------- dependencies ----------

#[test]
fn task_dependencies_refuse_duplicates_self_and_cycles() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let [a, b, cc, d] = [(); 4].map(|()| new_task(c, &f).id);
    let dep = |x, y| task::add_dependency(c, new_id!(TaskDependencyId), x, y);

    // a -> b -> c, and a -> d -> c (a diamond is fine).
    dep(a, b).unwrap();
    dep(b, cc).unwrap();
    dep(a, d).unwrap();
    dep(d, cc).unwrap();

    // The same edge twice.
    assert_eq!(constraint(dep(a, b)), Constraint::Unique);
    // A task waiting on itself: the helper says cycle, the schema says check.
    assert!(matches!(dep(a, a), Err(DbError::DependencyCycle { .. })));
    let raw = repo::insert(
        c,
        new_id!(TaskDependencyId),
        &TaskDependency {
            task_id: a,
            depends_on_task_id: a,
        },
    );
    assert_eq!(constraint(raw), Constraint::Check);
    // Direct and longer cycles.
    for (x, y) in [(b, a), (cc, a), (cc, b), (cc, d), (d, a)] {
        assert!(task::would_close_cycle(c, x, y).unwrap());
        assert!(
            matches!(
                dep(x, y),
                Err(DbError::DependencyCycle {
                    table: "task_dependency",
                    ..
                })
            ),
            "{x} -> {y} closes a cycle"
        );
    }
    assert!(!task::would_close_cycle(c, b, d).unwrap());
    dep(b, d).unwrap();
    // A missing task is a foreign key error.
    assert_eq!(constraint(dep(a, new_id!(TaskId))), Constraint::ForeignKey);
    assert_eq!(count(c, "task_dependency"), 5);
    assert!(c.is_autocommit());
}

#[test]
fn work_item_dependencies_refuse_duplicates_self_and_cycles() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let t = new_task(c, &f).id;
    let [a, b, cc] = ["a", "b", "c"].map(|n| work_item(c, t, n));
    let dep = |x, y| work_item::add_dependency(c, new_id!(WorkItemDependencyId), x, y);

    dep(a, b).unwrap();
    dep(b, cc).unwrap();
    assert_eq!(constraint(dep(b, cc)), Constraint::Unique);
    assert!(matches!(dep(b, b), Err(DbError::DependencyCycle { .. })));
    let raw = repo::insert(
        c,
        new_id!(WorkItemDependencyId),
        &WorkItemDependency {
            work_item_id: b,
            depends_on_work_item_id: b,
        },
    );
    assert_eq!(constraint(raw), Constraint::Check);
    for (x, y) in [(b, a), (cc, a), (cc, b)] {
        assert!(work_item::would_close_cycle(c, x, y).unwrap());
        assert!(matches!(
            dep(x, y),
            Err(DbError::DependencyCycle {
                table: "work_item_dependency",
                ..
            })
        ));
    }
    dep(a, cc).unwrap();
    assert_eq!(
        constraint(dep(a, new_id!(WorkItemId))),
        Constraint::ForeignKey
    );
    assert_eq!(count(c, "work_item_dependency"), 3);
}

// ---------- foreign keys ----------

/// A task with one of everything that hangs off it.
struct Full {
    task: TaskId,
    tw: TaskWorkspaceId,
    assignment: AssignmentId,
    item: WorkItemId,
    run: CheckRunId,
}

fn full_task(c: &Connection, f: &Fixture) -> Full {
    let task = new_task(c, f).id;
    let other = new_task(c, f).id;
    task::add_dependency(c, new_id!(TaskDependencyId), task, other).unwrap();
    task::add_dependency(c, new_id!(TaskDependencyId), other, new_task(c, f).id).unwrap();
    repo::insert(c, new_id!(TaskNoteId), &note_data(task)).unwrap();
    let tw = task_workspace(c, task, f.workspace);
    let assignment = assignment(c, tw, f.agent);
    let run = check_run(c, task);
    let mut fix = work_item_data(task, "Fix the header");
    fix.kind = WorkItemKind::Fix;
    fix.task_workspace_id = Some(tw);
    fix.assignment_id = Some(assignment);
    fix.source_check_run_id = Some(run);
    let item = repo::insert(c, new_id!(WorkItemId), &fix).unwrap().id;
    let next = work_item(c, task, "Retest");
    work_item::add_dependency(c, new_id!(WorkItemDependencyId), next, item).unwrap();
    let mut verify = check_run_data(task);
    verify.work_item_id = Some(item);
    repo::insert(c, new_id!(CheckRunId), &verify).unwrap();
    approval(c, f.project, Some(task));
    Full {
        task,
        tw,
        assignment,
        item,
        run,
    }
}

#[test]
fn deleting_a_task_cascades_to_its_work() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let full = full_task(c, &f);
    let project_level = approval(c, f.project, None);
    assert_eq!(count(c, "task"), 3);

    c.execute("DELETE FROM task WHERE id = ?1", [full.task.to_string()])
        .unwrap();
    for table in [
        "task_note",
        "task_workspace",
        "task_workspace_agent",
        "work_item",
        "work_item_dependency",
        "check_run",
    ] {
        assert_eq!(count(c, table), 0, "{table} rows went with the task");
    }
    assert!(!exists(c, "task_workspace_agent", full.assignment));
    assert!(!exists(c, "work_item", full.item));
    assert!(!exists(c, "task_workspace", full.tw));
    // Only the dependency between the two other tasks is left.
    assert_eq!(count(c, "task_dependency"), 1);
    assert_eq!(count(c, "task"), 2);
    // The task's approval went; the project's stays.
    assert_eq!(count(c, "approval"), 1);
    assert!(exists(c, "approval", project_level));
}

#[test]
fn deleting_a_project_cascades_through_its_tasks() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    // A project-level work mode, used by a task, goes with the project too.
    let local_mode = repo::insert(c, new_id!(WorkModeId), &work_mode(Some(f.project), "local"))
        .unwrap()
        .id;
    full_task(c, &f);
    new_task_in(c, f.project, local_mode);
    let other = project(c, "OPS");
    new_task_in(c, other, f.mode);

    c.execute("DELETE FROM project WHERE id = ?1", [f.project.to_string()])
        .unwrap();
    assert_eq!(count(c, "task"), 1, "only OPS-1 is left");
    for table in TABLES.iter().filter(|t| **t != "task") {
        assert_eq!(count(c, table), 0, "{table} rows went with the project");
    }
    assert_eq!(count(c, "workspace"), 0);
}

#[test]
fn foreign_keys_restrict() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let full = full_task(c, &f);
    let fk = Constraint::ForeignKey;

    // A work mode in use by a task.
    assert_eq!(
        sql_constraint(c, "DELETE FROM work_mode WHERE id = ?1", f.mode),
        fk
    );
    // A workspace a task works in.
    assert_eq!(
        sql_constraint(c, "DELETE FROM workspace WHERE id = ?1", f.workspace),
        fk
    );
    // An agent with an assignment.
    assert_eq!(
        sql_constraint(c, "DELETE FROM agent WHERE id = ?1", f.agent),
        fk
    );
    // A task workspace that work items point at.
    assert_eq!(
        sql_constraint(c, "DELETE FROM task_workspace WHERE id = ?1", full.tw),
        fk
    );
    // A check run a fix item came from.
    assert_eq!(
        sql_constraint(c, "DELETE FROM check_run WHERE id = ?1", full.run),
        fk
    );
    // A project with an approval that isn't about a task.
    let lone = project(c, "LONE");
    approval(c, lone, None);
    assert_eq!(
        sql_constraint(c, "DELETE FROM project WHERE id = ?1", lone),
        fk
    );
    // An agent that created a work item.
    let planner = agent(c, "planner", f.cli);
    let mut planned = work_item_data(full.task, "Planned");
    planned.created_by_agent_id = Some(planner);
    repo::insert(c, new_id!(WorkItemId), &planned).unwrap();
    assert_eq!(
        sql_constraint(c, "DELETE FROM agent WHERE id = ?1", planner),
        fk
    );
    assert!(exists(c, "agent", planner));

    // References to rows that don't exist.
    let ghost_task = new_id!(TaskId);
    assert_eq!(
        constraint(repo::insert(c, new_id!(TaskNoteId), &note_data(ghost_task))),
        fk
    );
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(TaskWorkspaceId),
            &task_workspace_data(full.task, new_id!(WorkspaceId))
        )),
        fk
    );
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(AssignmentId),
            &assignment_data(new_id!(TaskWorkspaceId), f.agent)
        )),
        fk
    );
    let mut stray = work_item_data(full.task, "Stray");
    stray.source_check_run_id = Some(new_id!(CheckRunId));
    assert_eq!(constraint(repo::insert(c, new_id!(WorkItemId), &stray)), fk);
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(CheckRunId),
            &check_run_data(ghost_task)
        )),
        fk
    );
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(ApprovalId),
            &approval_data(new_id!(ProjectId), None)
        )),
        fk
    );
    let mut child = task_data(f.project, f.mode, key("SHOP-1"));
    child.parent_task_id = Some(ghost_task);
    assert_eq!(
        constraint(task::insert(c, new_id!(TaskId), f.project, |k| Task {
            key: k,
            ..child
        })),
        fk
    );
}

#[test]
fn foreign_keys_set_null() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let lead = agent(c, "lead", f.cli);
    let parent = new_task(c, &f).id;
    let child = task::insert(c, new_id!(TaskId), f.project, |k| {
        let mut t = task_data(f.project, f.mode, k);
        t.lead_agent_id = Some(lead);
        t.created_by_agent_id = Some(lead);
        t.parent_task_id = Some(parent);
        t
    })
    .unwrap()
    .id;
    let mut note = note_data(child);
    note.author_agent_id = Some(lead);
    let note = repo::insert(c, new_id!(TaskNoteId), &note).unwrap().id;
    let tw = task_workspace(c, child, f.workspace);
    let mut a = assignment_data(tw, f.agent);
    a.assigned_by_agent_id = Some(lead);
    let a = repo::insert(c, new_id!(AssignmentId), &a).unwrap().id;
    let mut ap = approval_data(f.project, Some(child));
    ap.requested_by_agent_id = Some(lead);
    let ap = repo::insert(c, new_id!(ApprovalId), &ap).unwrap().id;

    // Deleting the lead agent clears every reference to it.
    c.execute("DELETE FROM agent WHERE id = ?1", [lead.to_string()])
        .unwrap();
    assert_eq!(
        column::<Option<String>>(c, "task", "lead_agent_id", child),
        None
    );
    assert_eq!(
        column::<Option<String>>(c, "task", "created_by_agent_id", child),
        None
    );
    assert_eq!(
        column::<Option<String>>(c, "task_note", "author_agent_id", note),
        None
    );
    assert_eq!(
        column::<Option<String>>(c, "task_workspace_agent", "assigned_by_agent_id", a),
        None
    );
    assert_eq!(
        column::<Option<String>>(c, "approval", "requested_by_agent_id", ap),
        None
    );

    // Deleting the parent task leaves the child without one.
    c.execute("DELETE FROM task WHERE id = ?1", [parent.to_string()])
        .unwrap();
    assert_eq!(
        column::<Option<String>>(c, "task", "parent_task_id", child),
        None
    );

    // Deleting a work item clears the check runs that checked it; deleting an assignment clears
    // the work items it was doing.
    let mut item = work_item_data(child, "Writer");
    item.assignment_id = Some(a);
    let item = repo::insert(c, new_id!(WorkItemId), &item).unwrap().id;
    let mut run = check_run_data(child);
    run.work_item_id = Some(item);
    let run = repo::insert(c, new_id!(CheckRunId), &run).unwrap().id;
    let other = work_item(c, child, "Other");
    c.execute("DELETE FROM work_item WHERE id = ?1", [item.to_string()])
        .unwrap();
    assert_eq!(
        column::<Option<String>>(c, "check_run", "work_item_id", run),
        None
    );
    let mut doing = work_item_data(child, "Doing");
    doing.assignment_id = Some(a);
    let doing = repo::insert(c, new_id!(WorkItemId), &doing).unwrap().id;
    c.execute(
        "DELETE FROM task_workspace_agent WHERE id = ?1",
        [a.to_string()],
    )
    .unwrap();
    assert_eq!(
        column::<Option<String>>(c, "work_item", "assignment_id", doing),
        None
    );
    assert!(exists(c, "work_item", other));
}

// ---------- unique keys and checks ----------

#[test]
fn unique_keys_are_enforced() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let t = new_task(c, &f).id;
    let tw = task_workspace(c, t, f.workspace);
    // One row per task and workspace.
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(TaskWorkspaceId),
            &task_workspace_data(t, f.workspace)
        )),
        Constraint::Unique
    );
    // One assignment per task workspace and agent, also once it is closed.
    let a = assignment(c, tw, f.agent);
    let mut closed = assignment_data(tw, f.agent);
    closed.unassigned_at = Some(UnixMs::from_millis(1));
    closed.unassigned_reason = Some(UnassignedReason::Removed);
    repo::update(c, a, &closed).unwrap().unwrap();
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(AssignmentId),
            &assignment_data(tw, f.agent)
        )),
        Constraint::Unique
    );
    // The same agent in another workspace of the task is fine.
    let fe = workspace(c, f.project, "fe");
    let tw2 = task_workspace(c, t, fe);
    assignment(c, tw2, f.agent);
}

#[test]
fn checks_reject_bad_values() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    let t = new_task(c, &f);
    let tw = task_workspace(c, t.id, f.workspace);
    let check = Constraint::Check;
    let set = |table: &str, assignment: &str, id: String| {
        constraint(
            c.execute(
                &format!("UPDATE {table} SET {assignment} WHERE id = ?1"),
                [id],
            )
            .map_err(DbError::from),
        )
    };
    let tid = t.id.to_string();
    for bad in [
        "status = 'started'",
        "priority = 5",
        "priority = -1",
        "iteration = 0",
        "parent_task_id = id",
    ] {
        assert_eq!(set("task", bad, tid.clone()), check, "task: {bad}");
    }
    let note = repo::insert(c, new_id!(TaskNoteId), &note_data(t.id))
        .unwrap()
        .id
        .to_string();
    for bad in ["kind = 'idea'", "pinned = 2"] {
        assert_eq!(
            set("task_note", bad, note.clone()),
            check,
            "task_note: {bad}"
        );
    }
    for bad in ["status = 'done'", "worktree_mode = 'mine'"] {
        assert_eq!(
            set("task_workspace", bad, tw.to_string()),
            check,
            "task_workspace: {bad}"
        );
    }
    let a = assignment(c, tw, f.agent).to_string();
    for bad in [
        "role = 'planner'",
        "is_lead = 3",
        "worktree_mode = 'mine'",
        "unassigned_reason = 'bored', unassigned_at = 1",
        // A time without a reason, or a reason without a time.
        "unassigned_at = 1",
        "unassigned_reason = 'finished'",
    ] {
        assert_eq!(
            set("task_workspace_agent", bad, a.clone()),
            check,
            "assignment: {bad}"
        );
    }
    let item = work_item(c, t.id, "W").to_string();
    for bad in ["kind = 'design'", "status = 'review'", "attempt = 0"] {
        assert_eq!(
            set("work_item", bad, item.clone()),
            check,
            "work_item: {bad}"
        );
    }
    let run = check_run(c, t.id).to_string();
    for bad in [
        "kind = 'fuzz'",
        "status = 'skipped'",
        "iteration = 0",
        "criteria_json = '{}'",
        "criteria_json = 'not json'",
    ] {
        assert_eq!(
            set("check_run", bad, run.clone()),
            check,
            "check_run: {bad}"
        );
    }
    let ap = approval(c, f.project, None).to_string();
    for bad in [
        "type = 'question'",
        "status = 'maybe'",
        "options_json = '\"one\"'",
        "options_json = '['",
    ] {
        assert_eq!(set("approval", bad, ap.clone()), check, "approval: {bad}");
    }
    // STRICT columns refuse the wrong type.
    assert_eq!(
        set("task", "priority = 'high'", tid.clone()),
        Constraint::Datatype
    );
    // Required columns.
    assert_eq!(set("task", "title = NULL", tid), Constraint::NotNull);
    assert_eq!(set("check_run", "summary = NULL", run), Constraint::NotNull);
}

#[test]
fn every_table_has_the_trigger() {
    let db = db();
    let c = &db.conn;
    let f = fixture(c);
    full_task(c, &f);
    for table in TABLES {
        assert!(count(c, table) > 0, "{table} has a row");
        c.execute(&format!("UPDATE {table} SET updated_at = 1"), [])
            .unwrap();
        c.execute(&format!("UPDATE {table} SET created_at = created_at"), [])
            .unwrap();
        let at: i64 = c
            .query_row(&format!("SELECT min(updated_at) FROM {table}"), [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(at > 1, "{table}'s trigger moved updated_at");
    }
}
