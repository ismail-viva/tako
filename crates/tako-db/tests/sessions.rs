//! Step 1.5: the last 10 tables, so all 29 from the data model exist with their indexes; a
//! closed session frees its assignment and handle; transcript search; the activity log's seq
//! always increases; blob columns round-trip through zstd; the session_id columns 0002 left out.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs, dead_code)]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};

use rusqlite::Connection;
use tako_core::ids::{
    ActivityLogId, AgentId, ApprovalId, AssignmentId, CheckRunId, CliAdapterId, DaemonInstanceId,
    DeliveryId, EventConsumerId, MessageId, ProjectId, RoleId, SessionId, SessionStatusChangeId,
    StageTypeId, TaskId, TaskNoteId, TaskWorkspaceId, TerminalSnapshotId, TranscriptEntryId,
    WorkspaceId,
};
use tako_core::status::{
    ActivityActor, AgentStatus, ApprovalStatus, ApprovalType, CheckKind, CheckStatus, CloseReason,
    DeliveryState, EntityType, MessagePriority, MessageTarget, ResumeStrategy, SessionStatus,
    StatusChangeActor, TaskNoteKind, TaskWorkspaceStatus, TranscriptFormat, TranscriptKind,
    WorkspaceStatus, WorktreeMode,
};
use tako_core::{TaskKey, UnixMs, ids, status};
use tako_db::repo;
use tako_db::repo::activity::{self, ActivityLog, DaemonInstance, EventConsumer};
use tako_db::repo::agent::Agent;
use tako_db::repo::approval::Approval;
use tako_db::repo::check_run::CheckRun;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::message::{Delivery, Message};
use tako_db::repo::project::Project;
use tako_db::repo::role::{Role, StageType};
use tako_db::repo::session::{AgentSession, SessionStatusChange, TerminalSnapshot};
use tako_db::repo::task::{self, Assignment, Task, TaskNote, TaskWorkspace};
use tako_db::repo::transcript::{self, NewEntry};
use tako_db::repo::workspace::Workspace;
use tako_db::{Constraint, DbError, blob, migrate};

// ---------- helpers (as in work.rs) ----------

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

struct Db {
    _dir: tempfile::TempDir,
    path: std::path::PathBuf,
    conn: Connection,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let conn = tako_db::open(&path).unwrap();
    Db {
        _dir: dir,
        path,
        conn,
    }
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

/// A project and an agent to hang tasks on.
struct Fixture {
    cli: CliAdapterId,
    agent: AgentId,
    project: ProjectId,
    workspace: WorkspaceId,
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
    Fixture {
        cli,
        agent,
        project,
        workspace,
    }
}

/// An agent on a schema from before migration 31, which has no per-profile models.
fn old_agent(conn: &Connection, code_name: &str, cli: CliAdapterId) -> AgentId {
    let id = new_id!(AgentId);
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) VALUES (?1, 'Nova', ?2, 'developer', 1, ?3, 'own')",
        [id.to_string(), code_name.to_owned(), cli.to_string()],
    )
    .unwrap();
    id
}

fn agent(conn: &Connection, code_name: &str, cli: CliAdapterId) -> AgentId {
    let current: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('agent') WHERE name = 'model_economy')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if !current {
        return old_agent(conn, code_name, cli);
    }
    repo::insert(
        conn,
        new_id!(AgentId),
        &Agent {
            name: "Nova".to_owned(),
            code_name: code_name.parse().unwrap(),
            role: tako_core::role::DEVELOPER.parse().unwrap(),
            title: None,
            icon: None,
            color: None,
            status: AgentStatus::Active,
            rank: 1,
            instructions: None,
            permissions_json: "{}".to_owned(),
            cli_adapter_id: cli,
            model: None,
            model_economy: None,
            model_performance: None,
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
            status: WorkspaceStatus::Active,
        },
    )
    .unwrap()
    .id
}

fn task_data(project_id: ProjectId, key: TaskKey) -> Task {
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

fn new_task(conn: &Connection, f: &Fixture) -> Record {
    new_task_in(conn, f.project)
}

type Record = tako_db::Record<Task>;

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

fn new_task_in(conn: &Connection, project: ProjectId) -> Record {
    if migrate::current_version(conn).unwrap() < 15 {
        let id = old_task(conn, project, "standard");
        return repo::get(conn, id).unwrap().unwrap();
    }
    task::insert(conn, new_id!(TaskId), project, |key| {
        task_data(project, key)
    })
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
        role: tako_core::role::DEVELOPER.parse().unwrap(),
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
        stage_execution_id: None,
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

const TABLES: [&str; 47] = [
    "role",
    "stage_type",
    "project",
    "workspace",
    "agent",
    "cli_adapter",
    "project_role_default",
    "prompt_template",
    "task",
    "task_dependency",
    "task_note",
    "task_workspace",
    "task_workspace_agent",
    "task_commit",
    "commit_file",
    "uncommitted_file",
    "work_item",
    "work_item_dependency",
    "agent_session",
    "session_status_change",
    "transcript_entry",
    "terminal_snapshot",
    "message",
    "delivery",
    "check_run",
    "approval",
    "activity_log",
    "daemon_instance",
    "setting",
    "keybinding",
    "theme",
    "event_consumer",
    "task_type",
    "workflow_definition",
    "workflow_version",
    "workflow_mapping",
    "task_source",
    "task_external_ref",
    "task_transition",
    "intake_decision",
    "execution_run",
    "workspace_execution",
    "stage_execution",
    "stage_file",
    "agent_handoff",
    "delivery_run",
    "delivery_step",
];

const NEW_TABLES: [&str; 9] = [
    "agent_session",
    "session_status_change",
    "transcript_entry",
    "terminal_snapshot",
    "message",
    "delivery",
    "activity_log",
    "daemon_instance",
    "event_consumer",
];

/// A task with one workspace and one assignment.
struct Work {
    f: Fixture,
    task: TaskId,
    task_workspace: TaskWorkspaceId,
    assignment: AssignmentId,
}

fn work(conn: &Connection) -> Work {
    let f = fixture(conn);
    let task = new_task(conn, &f).id;
    let task_workspace = task_workspace(conn, task, f.workspace);
    let assignment = assignment(conn, task_workspace, f.agent);
    Work {
        f,
        task,
        task_workspace,
        assignment,
    }
}

fn session_data(w: &Work, seq: u32, handle: &str) -> AgentSession {
    AgentSession {
        assignment_id: Some(w.assignment),
        project_id: w.f.project,
        agent_id: w.f.agent,
        task_id: Some(w.task),
        task_workspace_id: Some(w.task_workspace),
        seq,
        handle: handle.to_owned(),
        status: SessionStatus::Starting,
        stop_reason: None,
        worktree_mode: WorktreeMode::Own,
        worktree_path: "/tmp/wt/SHOP-1".to_owned(),
        branch: "tako/SHOP-1-csv-export".to_owned(),
        pid: Some(4242),
        cols: Some(120),
        rows: Some(40),
        resume_token: None,
        transcript_path: None,
        transcript_offset: 0,
        token_hash: "ab".repeat(32),
        last_output_at: None,
        last_heartbeat_at: None,
        last_attached_at: None,
        started_at: Some(UnixMs::from_millis(1_800_000_000_000)),
        stopped_at: None,
        completed_at: None,
        closed_at: None,
        closed_reason: None,
        model: None,
    }
}

fn session(conn: &Connection, w: &Work) -> SessionId {
    repo::insert(
        conn,
        new_id!(SessionId),
        &session_data(w, 1, "nova@SHOP-1.be"),
    )
    .unwrap()
    .id
}

fn index_columns(conn: &Connection, index: &str) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT ifnull(name, '<expr>') FROM pragma_index_info(?1) ORDER BY seqno")
        .unwrap();
    stmt.query_map([index], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

/// (unique, partial) for an index on `table`.
fn index_flags(conn: &Connection, table: &str, index: &str) -> (bool, bool) {
    conn.query_row(
        "SELECT \"unique\", partial FROM pragma_index_list(?1) WHERE name = ?2",
        [table, index],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap_or_else(|_| panic!("index {index} on {table} is missing"))
}

fn entry<'a>(
    session_id: SessionId,
    seq: u32,
    summary: &'a str,
    body: Option<&'a str>,
) -> NewEntry<'a> {
    NewEntry {
        session_id,
        seq,
        ts: UnixMs::from_millis(1_800_000_000_000 + i64::from(seq)),
        kind: TranscriptKind::AssistantText,
        summary,
        body,
        tool_name: None,
        file_path: None,
        tokens: Some(12),
        model: None,
        split: None,
    }
}

fn activity_entry(seq: i64) -> ActivityLog {
    ActivityLog {
        seq,
        project_id: None,
        entity_type: EntityType::Task,
        entity_id: "01JF0000000000000000000000".to_owned(),
        actor_type: ActivityActor::Daemon,
        actor_id: None,
        action: "task.status_changed".to_owned(),
        data_json: Some(r#"{"from":"backlog","to":"queued"}"#.to_owned()),
    }
}

// ---------- schema ----------

#[test]
fn all_47_tables_exist_strict_with_their_triggers() {
    let db = db();
    let c = &db.conn;
    assert_eq!(migrate::latest_version(), 33);
    assert_eq!(migrate::current_version(c).unwrap(), 33);
    let mut stmt = c
        .prepare(
            "SELECT name FROM pragma_table_list \
             WHERE schema = 'main' AND type = 'table' AND name NOT LIKE 'sqlite_%'",
        )
        .unwrap();
    let found: BTreeSet<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let expected: BTreeSet<String> = TABLES.iter().map(|t| (*t).to_owned()).collect();
    assert_eq!(found, expected);
    assert_eq!(found.len(), 47);
    // tako-core has one id type per table, for the same 47 (role and stage_type from migration 31; 29 from the data model less
    // work_mode and file_claim, then 4, 4 and 6 from steps 9.3, 9.4 and 9.5, stage_file and the three
    // commit tables).
    let core: BTreeSet<String> = ids::TABLES.iter().map(|t| (*t).to_owned()).collect();
    assert_eq!(core, expected);
    for table in NEW_TABLES {
        let strict: i64 = c
            .query_row(
                "SELECT strict FROM pragma_table_list WHERE name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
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
    // The transcript index is a virtual FTS5 table, not one of the 29.
    let fts: String = c
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name = 'transcript_fts'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(fts.contains("fts5"));
}

#[test]
fn every_index_from_the_data_model_exists() {
    let db = db();
    let c = &db.conn;
    // agent_session: unique (assignment_id) and unique (handle) where closed_at is null; (status).
    assert_eq!(
        index_flags(c, "agent_session", "agent_session_live_assignment"),
        (true, true)
    );
    assert_eq!(
        index_columns(c, "agent_session_live_assignment"),
        ["assignment_id"]
    );
    assert_eq!(
        index_flags(c, "agent_session", "agent_session_live_handle"),
        (true, true)
    );
    assert_eq!(index_columns(c, "agent_session_live_handle"), ["handle"]);
    assert_eq!(index_columns(c, "agent_session_status"), ["status"]);
    // Unique (assignment_id, seq), with project-level sessions numbered per project.
    assert_eq!(
        index_flags(c, "agent_session", "agent_session_seq"),
        (true, false)
    );
    assert_eq!(
        index_columns(c, "agent_session_seq"),
        ["<expr>", "project_id", "seq"]
    );
    // transcript_entry: unique (session_id, seq); index (session_id, kind, seq).
    assert_eq!(
        index_columns(c, "transcript_entry_session_kind_seq"),
        ["session_id", "kind", "seq"]
    );
    let unique_on = |table: &str, columns: &[&str]| -> bool {
        let mut stmt = c
            .prepare("SELECT name FROM pragma_index_list(?1) WHERE \"unique\" = 1")
            .unwrap();
        let names: Vec<String> = stmt
            .query_map([table], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        names.iter().any(|n| index_columns(c, n) == columns)
    };
    assert!(unique_on("transcript_entry", &["session_id", "seq"]));
    assert!(unique_on("terminal_snapshot", &["session_id"]));
    assert!(unique_on("activity_log", &["seq"]));
    assert!(unique_on("event_consumer", &["name"]));
    // delivery: (recipient_session_id, state, created_at).
    assert_eq!(
        index_columns(c, "delivery_recipient_state_created"),
        ["recipient_session_id", "state", "created_at"]
    );
    // activity_log: (entity_type, entity_id, created_at) and (project_id, created_at).
    assert_eq!(
        index_columns(c, "activity_log_entity"),
        ["entity_type", "entity_id", "created_at"]
    );
    assert_eq!(
        index_columns(c, "activity_log_project"),
        ["project_id", "created_at"]
    );
    // The partial indexes say which rows they cover.
    let sql = |name: &str| -> String {
        c.query_row(
            "SELECT sql FROM sqlite_schema WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .unwrap()
    };
    assert!(sql("agent_session_live_assignment").contains("WHERE closed_at IS NULL"));
    assert!(sql("agent_session_live_handle").contains("WHERE closed_at IS NULL"));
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
            if !NEW_TABLES.contains(&table) {
                continue;
            }
            assert!(
                schema.contains(&info.sql_check(name)),
                "{column} has no CHECK from tako-core"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 14);
}

// ---------- agent_session ----------

#[test]
fn a_closed_session_allows_a_new_live_one() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let first = repo::insert(
        c,
        new_id!(SessionId),
        &session_data(&w, 1, "nova@SHOP-1.be"),
    )
    .unwrap();
    assert_eq!(first.data, session_data(&w, 1, "nova@SHOP-1.be"));

    // A second live session for the same assignment, or under the same handle, is refused.
    let again = repo::insert(
        c,
        new_id!(SessionId),
        &session_data(&w, 2, "nova@SHOP-1.be#2"),
    );
    assert_eq!(constraint(again), Constraint::Unique);
    let other_task = new_task(c, &w.f).id;
    let other_tw = task_workspace(c, other_task, w.f.workspace);
    let other = Work {
        assignment: assignment(c, other_tw, w.f.agent),
        task: other_task,
        task_workspace: other_tw,
        f: fixture_like(&w.f),
    };
    let same_handle = repo::insert(
        c,
        new_id!(SessionId),
        &session_data(&other, 1, "nova@SHOP-1.be"),
    );
    assert_eq!(constraint(same_handle), Constraint::Unique);

    // Close the first: the assignment and the handle are free again.
    let mut closed = first.data.clone();
    closed.status = SessionStatus::Closed;
    closed.closed_at = Some(UnixMs::from_millis(1_800_000_100_000));
    closed.closed_reason = Some(CloseReason::Cleared);
    repo::update(c, first.id, &closed).unwrap().unwrap();
    let second = repo::insert(
        c,
        new_id!(SessionId),
        &session_data(&w, 2, "nova@SHOP-1.be"),
    )
    .unwrap();
    assert_eq!(second.data.seq, 2);
    // Tab numbers stay unique within the assignment.
    let mut reused = session_data(&w, 2, "nova@SHOP-1.be#x");
    reused.closed_at = Some(UnixMs::from_millis(1_800_000_200_000));
    assert_eq!(
        constraint(repo::insert(c, new_id!(SessionId), &reused)),
        Constraint::Unique
    );
    // Reopening the closed one while the new one is live is refused.
    let mut reopened = closed.clone();
    reopened.closed_at = None;
    reopened.closed_reason = None;
    assert_eq!(
        constraint(repo::update(c, first.id, &reopened)),
        Constraint::Unique
    );
    // A close reason needs a close time.
    let mut half = closed;
    half.closed_at = None;
    assert_eq!(
        constraint(repo::update(c, first.id, &half)),
        Constraint::Check
    );
    assert_eq!(
        repo::list_by::<AgentSession>(c, "assignment_id", &w.assignment)
            .unwrap()
            .len(),
        2
    );
}

/// The same project, agent and workspace as `f`.
fn fixture_like(f: &Fixture) -> Fixture {
    Fixture {
        cli: f.cli,
        agent: f.agent,
        project: f.project,
        workspace: f.workspace,
    }
}

#[test]
fn project_level_sessions_need_no_assignment() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let planner = |seq, handle: &str| {
        let mut s = session_data(&w, seq, handle);
        s.assignment_id = None;
        s.task_id = None;
        s.task_workspace_id = None;
        s
    };
    repo::insert(c, new_id!(SessionId), &planner(1, "nova@SHOP")).unwrap();
    repo::insert(c, new_id!(SessionId), &planner(2, "nova@SHOP#2")).unwrap();
    // Numbered per project.
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(SessionId),
            &planner(2, "nova@SHOP#3")
        )),
        Constraint::Unique
    );
}

#[test]
fn session_checks_and_foreign_keys() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let id = session(c, &w);
    for sql in [
        "UPDATE agent_session SET status = 'asleep' WHERE id = ?1",
        "UPDATE agent_session SET stop_reason = 'bored' WHERE id = ?1",
        "UPDATE agent_session SET closed_reason = 'done', closed_at = 1 WHERE id = ?1",
        "UPDATE agent_session SET worktree_mode = 'mine' WHERE id = ?1",
        "UPDATE agent_session SET seq = 0 WHERE id = ?1",
        "UPDATE agent_session SET pid = 0 WHERE id = ?1",
        "UPDATE agent_session SET transcript_offset = -1 WHERE id = ?1",
    ] {
        assert_eq!(sql_constraint(c, sql, id), Constraint::Check, "{sql}");
    }
    assert_eq!(
        sql_constraint(
            c,
            "UPDATE agent_session SET agent_id = 'nope' WHERE id = ?1",
            id
        ),
        Constraint::ForeignKey
    );
    // A session's assignment can't go while the session row is there.
    assert_eq!(
        sql_constraint(
            c,
            "DELETE FROM task_workspace_agent WHERE id = ?1",
            w.assignment
        ),
        Constraint::ForeignKey
    );
}

#[test]
fn status_changes_and_snapshots_go_with_their_session() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let change = SessionStatusChange {
        session_id: s,
        from_status: None,
        to_status: SessionStatus::Running,
        reason: Some("launched".to_owned()),
        actor_type: StatusChangeActor::Daemon,
    };
    let stored = repo::insert(c, new_id!(SessionStatusChangeId), &change).unwrap();
    assert_eq!(stored.data, change);

    let grid = "\u{1b}[32m$\u{1b}[0m cargo test\n".repeat(2000);
    let snapshot = TerminalSnapshot {
        session_id: s,
        cols: 120,
        rows: 40,
        grid_zstd: blob::compress_str(&grid).unwrap(),
    };
    let stored = repo::insert(c, new_id!(TerminalSnapshotId), &snapshot).unwrap();
    assert!(stored.data.grid_zstd.len() < grid.len() / 10);
    assert_eq!(blob::decompress_str(&stored.data.grid_zstd).unwrap(), grid);
    // One snapshot per session.
    assert_eq!(
        constraint(repo::insert(c, new_id!(TerminalSnapshotId), &snapshot)),
        Constraint::Unique
    );

    c.execute("DELETE FROM agent_session WHERE id = ?1", [s.to_string()])
        .unwrap();
    assert_eq!(count(c, "session_status_change"), 0);
    assert_eq!(count(c, "terminal_snapshot"), 0);
}

#[test]
fn the_three_session_ids_set_null_when_the_session_goes() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let mut note = note_data(w.task);
    note.session_id = Some(s);
    let note = repo::insert(c, new_id!(TaskNoteId), &note).unwrap();
    assert_eq!(note.data.session_id, Some(s));
    let mut run = check_run_data(w.task);
    run.session_id = Some(s);
    let run = repo::insert(c, new_id!(CheckRunId), &run).unwrap();
    let mut ask = approval_data(w.f.project, Some(w.task));
    ask.session_id = Some(s);
    let ask = repo::insert(c, new_id!(ApprovalId), &ask).unwrap();
    // A session that doesn't exist is refused.
    let mut dangling = note_data(w.task);
    dangling.session_id = Some(new_id!(SessionId));
    assert_eq!(
        constraint(repo::insert(c, new_id!(TaskNoteId), &dangling)),
        Constraint::ForeignKey
    );

    c.execute("DELETE FROM agent_session WHERE id = ?1", [s.to_string()])
        .unwrap();
    assert_eq!(
        repo::get::<TaskNote>(c, note.id)
            .unwrap()
            .unwrap()
            .data
            .session_id,
        None
    );
    assert_eq!(
        repo::get::<CheckRun>(c, run.id)
            .unwrap()
            .unwrap()
            .data
            .session_id,
        None
    );
    assert_eq!(
        repo::get::<Approval>(c, ask.id)
            .unwrap()
            .unwrap()
            .data
            .session_id,
        None
    );
}

// ---------- transcript ----------

#[test]
fn transcript_search_finds_entries_by_summary_and_body() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let body = "Wrote the streaming CSV writer in src/export.rs\n".repeat(50);
    let a = transcript::insert(
        c,
        new_id!(TranscriptEntryId),
        &entry(s, 1, "Planning the export", None),
    )
    .unwrap();
    let b = transcript::insert(
        c,
        new_id!(TranscriptEntryId),
        &entry(s, 2, "Edited a file", Some(&body)),
    )
    .unwrap();
    assert!(b.data.body_zstd.as_ref().unwrap().len() < body.len() / 10);
    assert_eq!(
        transcript::body(&b.data).unwrap().as_deref(),
        Some(body.as_str())
    );
    assert_eq!(transcript::body(&a.data).unwrap(), None);

    // A second session's entries.
    let mut other = session_data(&w, 2, "nova@SHOP-1.be#2");
    other.assignment_id = None;
    // Project-level, since one task + workspace + agent has one live session (step 9.5).
    other.task_workspace_id = None;
    let s2 = repo::insert(c, new_id!(SessionId), &other).unwrap().id;
    let d = transcript::insert(
        c,
        new_id!(TranscriptEntryId),
        &entry(s2, 1, "streaming tests", None),
    )
    .unwrap();

    let ids = |hits: Vec<tako_db::Record<transcript::TranscriptEntry>>| -> Vec<TranscriptEntryId> {
        hits.into_iter().map(|r| r.id).collect()
    };
    assert_eq!(
        ids(transcript::search(c, None, "export").unwrap()),
        [a.id, b.id]
    );
    assert_eq!(
        ids(transcript::search(c, None, "streaming").unwrap()),
        [b.id, d.id]
    );
    assert_eq!(
        ids(transcript::search(c, Some(s2), "streaming").unwrap()),
        [d.id]
    );
    assert_eq!(
        ids(transcript::search(c, None, "body:writer").unwrap()),
        [b.id]
    );
    assert!(transcript::search(c, None, "nothing").unwrap().is_empty());
    assert!(transcript::search(c, None, "\"unclosed").is_err());

    // One seq per session; a failed insert leaves no index row.
    assert_eq!(
        constraint(transcript::insert(
            c,
            new_id!(TranscriptEntryId),
            &entry(s, 2, "orphan", None)
        )),
        Constraint::Unique
    );
    assert!(transcript::search(c, None, "orphan").unwrap().is_empty());

    // Deleting the session removes its entries and their index rows.
    c.execute("DELETE FROM agent_session WHERE id = ?1", [s.to_string()])
        .unwrap();
    assert_eq!(count(c, "transcript_entry"), 1);
    assert!(transcript::search(c, None, "export").unwrap().is_empty());
    assert_eq!(
        ids(transcript::search(c, None, "streaming").unwrap()),
        [d.id]
    );
}

#[test]
fn transcript_search_is_bounded() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    // One outer transaction keeps this bound test quick while exercising the public insert path.
    repo::write(c, |c| {
        for seq in 1..=tako_db::repo::transcript::SEARCH_LIMIT as u32 + 1 {
            transcript::insert(
                c,
                new_id!(TranscriptEntryId),
                &entry(s, seq, "bounded needle", None),
            )?;
        }
        Ok(())
    })
    .unwrap();
    let hits = transcript::search(c, Some(s), "needle").unwrap();
    assert_eq!(hits.len(), transcript::SEARCH_LIMIT as usize);
    assert_eq!(hits.first().unwrap().data.seq, 1);
    assert_eq!(
        hits.last().unwrap().data.seq,
        transcript::SEARCH_LIMIT as u32
    );
}

#[test]
fn transcript_kinds_are_checked() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let e = transcript::insert(c, new_id!(TranscriptEntryId), &entry(s, 1, "x", None)).unwrap();
    assert_eq!(
        sql_constraint(
            c,
            "UPDATE transcript_entry SET kind = 'chat' WHERE id = ?1",
            e.id
        ),
        Constraint::Check
    );
}

// ---------- messages ----------

#[test]
fn messages_have_one_delivery_per_recipient() {
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let msg = |to_kind, to_ref: Option<&str>| Message {
        project_id: w.f.project,
        task_id: Some(w.task),
        from_session_id: Some(s),
        to_kind,
        to_ref: to_ref.map(str::to_owned),
        priority: MessagePriority::Normal,
        body: "Ready for review".to_owned(),
        reply_to_id: None,
        kind: tako_core::status::MessageKind::Message,
    };
    let m = repo::insert(
        c,
        new_id!(MessageId),
        &msg(MessageTarget::Agent, Some("nova")),
    )
    .unwrap();
    assert_eq!(m.data, msg(MessageTarget::Agent, Some("nova")));
    // The target ref is set for every target but you.
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(MessageId),
            &msg(MessageTarget::User, Some("me"))
        )),
        Constraint::Check
    );
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(MessageId),
            &msg(MessageTarget::Task, None)
        )),
        Constraint::Check
    );
    let mut reply = msg(MessageTarget::User, None);
    reply.reply_to_id = Some(m.id);
    let reply = repo::insert(c, new_id!(MessageId), &reply).unwrap();

    let delivery = |recipient| Delivery {
        message_id: m.id,
        recipient_session_id: recipient,
        state: DeliveryState::Queued,
        attempts: 0,
        delivered_at: None,
        read_at: None,
        error: None,
    };
    repo::insert(c, new_id!(DeliveryId), &delivery(Some(s))).unwrap();
    repo::insert(c, new_id!(DeliveryId), &delivery(None)).unwrap();
    assert_eq!(
        constraint(repo::insert(c, new_id!(DeliveryId), &delivery(Some(s)))),
        Constraint::Unique
    );
    assert_eq!(
        constraint(repo::insert(c, new_id!(DeliveryId), &delivery(None))),
        Constraint::Unique
    );
    assert_eq!(
        sql_constraint(
            c,
            "UPDATE delivery SET state = 'lost' WHERE message_id = ?1",
            m.id
        ),
        Constraint::Check
    );
    // A session with deliveries can't be deleted; a sender can (the message keeps, from null).
    assert_eq!(
        sql_constraint(c, "DELETE FROM agent_session WHERE id = ?1", s),
        Constraint::ForeignKey
    );
    c.execute(
        "DELETE FROM delivery WHERE recipient_session_id = ?1",
        [s.to_string()],
    )
    .unwrap();
    c.execute("DELETE FROM agent_session WHERE id = ?1", [s.to_string()])
        .unwrap();
    let kept = repo::get::<Message>(c, m.id).unwrap().unwrap();
    assert_eq!(kept.data.from_session_id, None);
    // Deleting a message takes its deliveries; a reply keeps it.
    assert_eq!(
        sql_constraint(c, "DELETE FROM message WHERE id = ?1", m.id),
        Constraint::ForeignKey
    );
    c.execute("DELETE FROM message WHERE id = ?1", [reply.id.to_string()])
        .unwrap();
    c.execute("DELETE FROM message WHERE id = ?1", [m.id.to_string()])
        .unwrap();
    assert_eq!(count(c, "delivery"), 0);
}

// ---------- activity log ----------

#[test]
fn activity_seq_always_increases() {
    let db = db();
    let c = &db.conn;
    let mut seqs = Vec::new();
    for _ in 0..5 {
        let e = activity::append(c, new_id!(ActivityLogId), activity_entry).unwrap();
        seqs.push(e.data.seq);
    }
    assert_eq!(seqs, [1, 2, 3, 4, 5]);
    // The schema refuses a seq that isn't above every stored one.
    for seq in [0, 3, 5] {
        let result = repo::insert(c, new_id!(ActivityLogId), &activity_entry(seq));
        assert!(
            matches!(result, Err(DbError::Sqlite(_))),
            "seq {seq} was taken: {result:?}"
        );
    }
    let jump = repo::insert(c, new_id!(ActivityLogId), &activity_entry(10)).unwrap();
    assert_eq!(activity::next_seq(c).unwrap(), 11);
    assert!(
        c.execute(
            "UPDATE activity_log SET seq = 20 WHERE id = ?1",
            [jump.id.to_string()]
        )
        .is_err()
    );
    // Consumers read in seq order from where they stopped.
    let after: Vec<i64> = activity::after(c, 3, 10)
        .unwrap()
        .into_iter()
        .map(|e| e.data.seq)
        .collect();
    assert_eq!(after, [4, 5, 10]);
    assert_eq!(activity::after(c, 1, 2).unwrap().len(), 2);
    // Checks.
    assert_eq!(
        sql_constraint(
            c,
            "UPDATE activity_log SET data_json = '{' WHERE id = ?1",
            jump.id
        ),
        Constraint::Check
    );
    assert_eq!(
        sql_constraint(
            c,
            "UPDATE activity_log SET entity_type = 'cat' WHERE id = ?1",
            jump.id
        ),
        Constraint::Check
    );
}

#[test]
fn concurrent_appends_never_share_a_seq() {
    let db = db();
    let writers = 6;
    let each = 20;
    let barrier = Arc::new(Barrier::new(writers));
    let handles: Vec<_> = (0..writers)
        .map(|_| {
            let path = db.path.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                let conn = tako_db::open(&path).unwrap();
                barrier.wait();
                (0..each)
                    .map(|_| {
                        activity::append(&conn, new_id!(ActivityLogId), activity_entry)
                            .unwrap()
                            .data
                            .seq
                    })
                    .collect::<Vec<_>>()
            })
        })
        .collect();
    let mut all = Vec::new();
    for handle in handles {
        let seqs = handle.join().unwrap();
        // Each writer sees its own entries in increasing order.
        assert!(seqs.windows(2).all(|p| p[0] < p[1]));
        all.extend(seqs);
    }
    all.sort_unstable();
    let total = i64::try_from(writers * each).unwrap();
    assert_eq!(all, (1..=total).collect::<Vec<_>>());
}

#[test]
fn daemon_instances_and_event_consumers_round_trip() {
    let db = db();
    let c = &db.conn;
    let daemon = DaemonInstance {
        hostname: "mac".to_owned(),
        pid: 777,
        version: "0.1.0".to_owned(),
        socket_path: "/tmp/tako.sock".to_owned(),
        started_at: UnixMs::from_millis(1_800_000_000_000),
        last_heartbeat_at: UnixMs::from_millis(1_800_000_005_000),
        stopped_at: None,
        clean_shutdown: false,
    };
    let stored = repo::insert(c, new_id!(DaemonInstanceId), &daemon).unwrap();
    assert_eq!(stored.data, daemon);
    let consumer = EventConsumer {
        name: "orchestrator.qa".to_owned(),
        last_seq: 0,
    };
    let stored = repo::insert(c, new_id!(EventConsumerId), &consumer).unwrap();
    assert_eq!(stored.data, consumer);
    let mut moved = consumer.clone();
    moved.last_seq = 42;
    assert_eq!(
        repo::update(c, stored.id, &moved)
            .unwrap()
            .unwrap()
            .data
            .last_seq,
        42
    );
    assert_eq!(
        constraint(repo::insert(c, new_id!(EventConsumerId), &consumer)),
        Constraint::Unique
    );
    assert_eq!(
        sql_constraint(
            c,
            "UPDATE event_consumer SET last_seq = -1 WHERE id = ?1",
            stored.id
        ),
        Constraint::Check
    );
}

// ---------- upgrade ----------

/// 0031: agents, assignments, role defaults and runs made before it are all still there, with
/// their roles now rows of `role`, an empty model per extra profile and the Balanced profile.
#[test]
fn migration_31_keeps_agents_assignments_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (w, run) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..30] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let w = work(&conn);
        let run = new_id!(SessionId).to_string();
        conn.execute_batch(&format!(
            "UPDATE agent SET role = 'custom', model = 'opus', builtin = 'writer';
             UPDATE task_workspace_agent SET role = 'lead', is_lead = 1;
             INSERT INTO project_role_default (id, project_id, role, agent_id)
                 VALUES ('{run}', '{}', 'reviewer', '{}');
             INSERT INTO execution_run (id, task_id, run_no) VALUES ('{run}', '{}', 1);",
            w.f.project, w.f.agent, w.task
        ))
        .unwrap();
        (w, run)
    };
    let c = tako_db::open(&path).unwrap();
    assert_eq!(
        migrate::current_version(&c).unwrap(),
        migrate::latest_version()
    );
    let agent = repo::get::<Agent>(&c, w.f.agent).unwrap().unwrap().data;
    assert_eq!(agent.role.as_str(), "custom");
    assert_eq!(agent.model.as_deref(), Some("opus"));
    assert_eq!((agent.model_economy, agent.model_performance), (None, None));
    let builtin: String = c
        .query_row("SELECT builtin FROM agent", [], |r| r.get(0))
        .unwrap();
    assert_eq!(builtin, "writer");
    let a = repo::get::<Assignment>(&c, w.assignment)
        .unwrap()
        .unwrap()
        .data;
    assert_eq!((a.role.as_str(), a.is_lead), ("lead", true));
    let (default_role, profile, task_profile): (String, String, Option<String>) = c
        .query_row(
            "SELECT (SELECT role FROM project_role_default), (SELECT profile FROM execution_run \
             WHERE id = ?1), (SELECT profile FROM task)",
            [&run],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(default_role, "reviewer");
    assert_eq!((profile.as_str(), task_profile), ("balanced", None));

    // The built-in roles are tako-core's, in its order.
    let roles = repo::list::<Role>(&c).unwrap();
    let mut listed: Vec<_> = roles.iter().map(|r| &r.data).collect();
    listed.sort_by_key(|r| r.sort);
    assert_eq!(listed.len(), tako_core::role::BUILT_IN.len());
    for (row, core) in listed.iter().zip(tako_core::role::BUILT_IN) {
        assert_eq!(
            (
                row.code.as_str(),
                row.name.as_str(),
                row.description.as_str()
            ),
            (core.code, core.name, core.description)
        );
        assert!(row.is_builtin && row.archived_at.is_none());
    }

    // A role in use can't be deleted, a role of your own can be used, and renaming its code
    // follows through.
    let fk = |sql: &str| constraint(c.execute(sql, []).map_err(DbError::from));
    assert_eq!(
        fk("DELETE FROM role WHERE code = 'custom'"),
        Constraint::ForeignKey
    );
    assert_eq!(fk("UPDATE agent SET role = 'boss'"), Constraint::ForeignKey);
    assert_eq!(fk("UPDATE task SET profile = 'fast'"), Constraint::Check);
    assert_eq!(
        fk("UPDATE execution_run SET profile = 'fast'"),
        Constraint::Check
    );
    let own = repo::insert(
        &c,
        new_id!(RoleId),
        &Role {
            code: "security".parse().unwrap(),
            name: "Security".to_owned(),
            description: String::new(),
            is_builtin: false,
            sort: 10,
            archived_at: None,
        },
    )
    .unwrap();
    c.execute("UPDATE agent SET role = 'security'", []).unwrap();
    assert_eq!(repo::role::uses(&c, "security").unwrap(), 1);
    assert!(repo::role::is_live(&c, "security").unwrap());
    c.execute(
        "UPDATE role SET code = 'sec' WHERE id = ?1",
        [own.id.to_string()],
    )
    .unwrap();
    let agent = repo::get::<Agent>(&c, w.f.agent).unwrap().unwrap().data;
    assert_eq!(agent.role.as_str(), "sec");
    assert!(!repo::role::is_live(&c, "security").unwrap());

    let kind = repo::insert(
        &c,
        new_id!(StageTypeId),
        &StageType {
            code: "spike".parse().unwrap(),
            name: "Spike".to_owned(),
            guidance: "Try it quickly.".to_owned(),
            passes_json: "[]".to_owned(),
            archived_at: None,
        },
    )
    .unwrap();
    assert!(repo::role::stage_type_is_live(&c, "spike").unwrap());
    assert_eq!(
        fk("UPDATE stage_type SET passes_json = '{}'"),
        Constraint::Check
    );
    c.execute("UPDATE stage_type SET archived_at = 1", [])
        .unwrap();
    assert!(!repo::role::stage_type_is_live(&c, "spike").unwrap());
    let after = repo::get::<StageType>(&c, kind.id).unwrap().unwrap();
    assert!(after.updated_at > kind.updated_at, "the trigger is there");
}

#[test]
fn a_version_2_database_upgrades() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..2] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let w = work(&conn);
        conn.execute(
            "INSERT INTO task_note (id, task_id, kind, body) VALUES (?1, ?2, 'decision', 'x')",
            [new_id!(TaskNoteId).to_string(), w.task.to_string()],
        )
        .unwrap();
    }
    let conn = tako_db::open(&path).unwrap();
    assert_eq!(
        migrate::current_version(&conn).unwrap(),
        migrate::latest_version()
    );
    let notes = repo::list::<TaskNote>(&conn).unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].data.session_id, None);
    // Version 5 rebuilt workspace: its rows and the task links to them survive.
    let linked: i64 = conn
        .query_row(
            "SELECT count(*) FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(linked >= 1);
    let fk_on: bool = conn
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert!(fk_on, "foreign keys are back on after migrating");
}

/// Step 7.14: usage sums the transcript's tokens by bucket and splits status time across the
/// buckets it covers, clipped to the range, with what to group the session by.
#[test]
fn usage_sums_tokens_and_status_time_by_bucket() {
    use tako_db::repo::usage::{self, Window};
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let t0 = 1_800_000_000_000_i64;
    for (seq, at, tokens) in [(1, 0, 10), (2, 500, 20), (3, 1_500, 5), (4, 9_000, 100)] {
        let mut e = entry(s, seq, "work", None);
        e.ts = UnixMs::from_millis(t0 + at);
        e.tokens = Some(tokens);
        transcript::insert(c, new_id!(TranscriptEntryId), &e).unwrap();
    }
    // Running from 0, waiting from 1,200, idle from 2,600 until "now" at 3,500.
    for (status, at) in [
        (SessionStatus::Running, 0),
        (SessionStatus::WaitingApproval, 1_200),
        (SessionStatus::Idle, 2_600),
    ] {
        let id = new_id!(SessionStatusChangeId);
        let change = SessionStatusChange {
            session_id: s,
            from_status: None,
            to_status: status,
            reason: None,
            actor_type: StatusChangeActor::Daemon,
        };
        repo::insert(c, id, &change).unwrap();
        c.execute(
            "UPDATE session_status_change SET created_at = ?1 WHERE id = ?2",
            rusqlite::params![t0 + at, id.to_string()],
        )
        .unwrap();
    }
    let window = Window {
        from: t0,
        to: t0 + 3_000,
        bucket_ms: 1_000,
        now: t0 + 3_500,
    };
    let got = usage::report(c, window).unwrap();
    assert_eq!(got.len(), 1);
    let u = &got[0];
    assert_eq!(u.handle, "nova@SHOP-1.be");
    assert!(u.task.as_deref().is_some_and(|k| k.starts_with("SHOP-")));
    // The entry at 9,000 is outside the range.
    assert_eq!((u.totals.tokens, u.totals.entries), (35, 3));
    assert_eq!(
        (u.totals.running_ms, u.totals.waiting_ms, u.totals.idle_ms),
        (1_200, 1_400, 400)
    );
    assert_eq!(u.buckets[&0].tokens, 30);
    assert_eq!(
        (u.buckets[&1].running_ms, u.buckets[&1].waiting_ms),
        (200, 800)
    );
    assert_eq!(
        (u.buckets[&2].waiting_ms, u.buckets[&2].idle_ms),
        (600, 400)
    );
    // The buckets add up to the totals.
    let mut sum = usage::Totals::default();
    u.buckets.values().for_each(|b| sum.add(b));
    assert_eq!(sum, u.totals);
    // A range with nothing in it has no rows.
    let empty = Window {
        from: t0 - 10_000,
        to: t0 - 5_000,
        ..window
    };
    assert!(usage::report(c, empty).unwrap().is_empty());
}

/// Usage by model: tokens summed apart by model, prompt length and whether their kinds are
/// known, so each sum has one price.
#[test]
fn usage_sums_tokens_by_model_and_prompt_length() {
    use tako_core::tokens::Split;
    use tako_db::repo::usage::{self, Window};
    let db = db();
    let c = &db.conn;
    let w = work(c);
    let s = session(c, &w);
    let t0 = 1_800_000_000_000_i64;
    let split = |input, cache_read, output| Split {
        input,
        cache_write: 30,
        cache_write_long: 20,
        cache_read,
        output,
    };
    let rows = [
        (0, Some("opus"), Some(split(10, 100, 5))),
        (10, Some("opus"), Some(split(20, 100, 5))),
        // Longer than the first two of the prompt steps.
        (20, Some("opus"), Some(split(10, 250_000, 5))),
        (30, Some("opus"), None),
        (40, None, None),
        (1_000, Some("haiku"), Some(split(1, 0, 1))),
        (5_000, Some("haiku"), Some(split(1, 0, 1))),
    ];
    for (seq, (at, model, split)) in (0_u32..).zip(rows) {
        let mut e = entry(s, seq, "work", None);
        e.ts = UnixMs::from_millis(t0 + at);
        e.tokens = Some(split.map_or(7, |s| s.total()));
        e.model = model;
        e.split = split;
        transcript::insert(c, new_id!(TranscriptEntryId), &e).unwrap();
    }
    let window = Window {
        from: t0,
        to: t0 + 2_000,
        bucket_ms: 1_000,
        now: t0 + 2_000,
    };
    let got: Vec<_> = usage::used(c, window)
        .unwrap()
        .into_iter()
        .map(|(_, at, u)| (at, u.model, u.band, u.tokens, u.split))
        .collect();
    let opus = || Some("opus".to_owned());
    let both = Split {
        input: 30,
        cache_write: 60,
        cache_write_long: 40,
        cache_read: 200,
        output: 10,
    };
    let mut want = vec![
        (0, None, 0, 7, None),
        (1, Some("haiku".to_owned()), 0, 32, Some(split(1, 0, 1))),
        (0, opus(), 0, 7, None),
        (0, opus(), 0, 300, Some(both)),
        (0, opus(), 2, 250_045, Some(split(10, 250_000, 5))),
    ];
    let mut got = got;
    got.sort_by_key(|r| (r.1.clone(), r.2, r.3));
    want.sort_by_key(|r| (r.1.clone(), r.2, r.3));
    assert_eq!(got, want);
    // The newest entry that names a model, for a reader that starts in the middle.
    assert_eq!(
        transcript::last_model(c, s).unwrap().as_deref(),
        Some("haiku")
    );
}

/// 0033: a database made before the workflow editor's keys refuses a `workflow` keybinding;
/// after the upgrade it takes one, and the rows it had are all still there.
#[test]
fn migration_33_lets_keybindings_name_the_workflow_editor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let insert = "INSERT INTO keybinding (id, context, keys, command, is_builtin)
                  VALUES ('k-new', 'workflow', 'a', 'workflow.add_stage', 1)";
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..32] {
            // As the list of places was before this migration.
            let sql = migrate::expand(m).unwrap().replace(", 'workflow'", "");
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&sql).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        conn.execute_batch(
            "INSERT INTO keybinding (id, context, keys, command, is_builtin, disabled)
             VALUES ('k-old', 'watch', 'f', 'watch.follow_live', 0, 1)",
        )
        .unwrap();
        assert!(conn.execute_batch(insert).is_err());
    }
    let c = tako_db::open(&path).unwrap();
    assert_eq!(
        migrate::current_version(&c).unwrap(),
        migrate::latest_version()
    );
    c.execute_batch(insert).unwrap();
    let kept: (String, String, bool) = c
        .query_row(
            "SELECT context, command, disabled FROM keybinding WHERE id = 'k-old'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(kept, ("watch".into(), "watch.follow_live".into(), true));
    // The trigger came back with the table.
    let triggers: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'keybinding'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(triggers, 1);
}
