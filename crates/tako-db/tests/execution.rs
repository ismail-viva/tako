//! Step 9.5: migration 0008 (execution runs, workspace tracks, stage attempts, handoffs,
//! delivery runs and steps, the task + workspace + agent session key, the legacy workflow).
//! A duplicate stage start and a twin live session must fail to insert.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, params};
use tako_core::ids::{
    AgentHandoffId, AgentId, CliAdapterId, DeliveryRunId, DeliveryStepId, ExecutionRunId,
    ProjectId, SessionId, StageExecutionId, TaskId, TaskWorkspaceId, WorkflowVersionId,
    WorkspaceExecutionId, WorkspaceId,
};
use tako_core::status::{
    DeliveryRunStatus, DeliveryStepKind, DeliveryStepStatus, ResolutionLevel, RunStatus,
    StageStatus, TrackStatus,
};
use tako_core::{TaskKey, UnixMs};
use tako_db::repo::execution::{
    AgentHandoff, DeliveryRun, DeliveryStep, ExecutionRun, StageExecution, WorkspaceExecution,
};
use tako_db::repo::project::Project;
use tako_db::repo::task::{self, Task};
use tako_db::repo::{self, Record};
use tako_db::seed::flow;
use tako_db::{Constraint, DbError, migrate};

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

fn sql_constraint(conn: &Connection, sql: &str, args: &[String]) -> Constraint {
    let err = conn
        .execute(sql, rusqlite::params_from_iter(args))
        .unwrap_err();
    DbError::from(err).constraint().unwrap()
}

/// A project with two workspaces, two agents and one task in both workspaces.
struct F {
    project: ProjectId,
    agents: [AgentId; 2],
    task: TaskId,
    tws: [TaskWorkspaceId; 2],
}

fn fixture(c: &Connection) -> F {
    let project = repo::insert(
        c,
        new_id!(ProjectId),
        &Project {
            name: "Shop".to_owned(),
            key_prefix: "SHOP".parse().unwrap(),
            description: None,
            lead_agent_id: None,
            next_task_no: 1,
            archived_at: None,
        },
    )
    .unwrap()
    .id;
    let cli = new_id!(CliAdapterId);
    c.execute(
        "INSERT INTO cli_adapter (id, code, name, launch_cmd, resume_strategy, idle_pattern, \
         transcript_format) VALUES (?1, 'claude', 'Claude', 'claude', 'none', '> ', 'pty_only')",
        [cli.to_string()],
    )
    .unwrap();
    let agents = [new_id!(AgentId), new_id!(AgentId)];
    for (agent, name) in agents.iter().zip(["nova", "rex"]) {
        c.execute(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
             default_worktree_mode) VALUES (?1, ?2, ?2, 'developer', 1, ?3, 'own')",
            params![agent.to_string(), name, cli.to_string()],
        )
        .unwrap();
    }
    let task = new_task(c, project);
    let tws = [new_id!(TaskWorkspaceId), new_id!(TaskWorkspaceId)];
    for (tw, code) in tws.iter().zip(["be", "fe"]) {
        let ws = new_id!(WorkspaceId);
        c.execute(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
             default_branch) VALUES (?1, ?2, ?3, ?3, '#123456', 'x', ?4, 'main')",
            params![
                ws.to_string(),
                project.to_string(),
                code,
                format!("/repo/{code}")
            ],
        )
        .unwrap();
        c.execute(
            "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
             worktree_mode) VALUES (?1, ?2, ?3, 'tako/SHOP-1', 'abc', 'own')",
            params![tw.to_string(), task.to_string(), ws.to_string()],
        )
        .unwrap();
    }
    F {
        project,
        agents,
        task,
        tws,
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

fn new_task(c: &Connection, project: ProjectId) -> TaskId {
    if migrate::current_version(c).unwrap() < 15 {
        return old_task(c, project, "standard");
    }
    task::insert(c, new_id!(TaskId), project, |key: TaskKey| Task {
        project_id: project,
        branch_name: format!("tako/{key}"),
        key,
        title: "Auth".to_owned(),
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
    })
    .unwrap()
    .id
}

fn legacy_version() -> WorkflowVersionId {
    flow::version_id("legacy")
}

fn run(
    c: &Connection,
    task: TaskId,
    run_no: u32,
    status: RunStatus,
) -> Result<Record<ExecutionRun>, DbError> {
    repo::insert(
        c,
        new_id!(ExecutionRunId),
        &ExecutionRun {
            task_id: task,
            run_no,
            status,
            reason: None,
            started_at: None,
            finished_at: None,
        },
    )
}

fn track(
    c: &Connection,
    run: ExecutionRunId,
    tw: TaskWorkspaceId,
) -> Result<Record<WorkspaceExecution>, DbError> {
    repo::insert(
        c,
        new_id!(WorkspaceExecutionId),
        &WorkspaceExecution {
            run_id: run,
            task_workspace_id: tw,
            workflow_version_id: legacy_version(),
            resolved_from: ResolutionLevel::Global,
            status: TrackStatus::Running,
            progress: 0,
            current_stage_key: Some("implement".to_owned()),
            started_at: None,
            finished_at: None,
        },
    )
}

fn stage(track: WorkspaceExecutionId, key: &str, attempt: u32, agent: AgentId) -> StageExecution {
    StageExecution {
        workspace_execution_id: track,
        stage_key: key.to_owned(),
        attempt,
        agent_id: Some(agent),
        session_id: None,
        status: StageStatus::Running,
        result: None,
        inputs_json: "{}".to_owned(),
        outputs_json: "{}".to_owned(),
        artifacts_json: "[]".to_owned(),
        error: None,
        started_at: None,
        finished_at: None,
        deadline_at: None,
        received: String::new(),
        start_commit: None,
        end_commit: None,
    }
}

fn session(
    c: &Connection,
    f: &F,
    task: TaskId,
    tw: Option<TaskWorkspaceId>,
    agent: AgentId,
) -> Result<SessionId, DbError> {
    let id = new_id!(SessionId);
    let seq: i64 = c.query_row(
        "SELECT count(*) + 1 FROM agent_session WHERE project_id = ?1",
        [f.project.to_string()],
        |r| r.get(0),
    )?;
    c.execute(
        "INSERT INTO agent_session (id, project_id, agent_id, task_id, task_workspace_id, seq, \
         handle, worktree_mode, worktree_path, branch, token_hash) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'own', '/wt', 'b', 'h')",
        params![
            id.to_string(),
            f.project.to_string(),
            agent.to_string(),
            task.to_string(),
            tw.map(|t| t.to_string()),
            seq,
            format!("s{seq}"),
        ],
    )?;
    Ok(id)
}

fn fresh() -> (tempfile::TempDir, Connection) {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
    (dir, conn)
}

#[test]
fn a_duplicate_stage_start_fails_to_insert() {
    let (_d, c) = fresh();
    let f = fixture(&c);
    let r = run(&c, f.task, 1, RunStatus::Running).unwrap();
    let be = track(&c, r.id, f.tws[0]).unwrap();
    let fe = track(&c, r.id, f.tws[1]).unwrap();
    repo::insert(
        &c,
        new_id!(StageExecutionId),
        &stage(be.id, "test", 1, f.agents[0]),
    )
    .unwrap();
    // The same attempt again, from a second scheduler pass or after a restart: refused.
    assert_eq!(
        constraint(repo::insert(
            &c,
            new_id!(StageExecutionId),
            &stage(be.id, "test", 1, f.agents[1])
        )),
        Constraint::Unique
    );
    // A retry or loop is the next attempt of the same stage, in the same run.
    repo::insert(
        &c,
        new_id!(StageExecutionId),
        &stage(be.id, "test", 2, f.agents[0]),
    )
    .unwrap();
    // The other workspace's track runs the same stage on its own.
    repo::insert(
        &c,
        new_id!(StageExecutionId),
        &stage(fe.id, "test", 1, f.agents[0]),
    )
    .unwrap();
    let mut zero = stage(be.id, "fix", 0, f.agents[0]);
    zero.attempt = 0;
    assert_eq!(
        constraint(repo::insert(&c, new_id!(StageExecutionId), &zero)),
        Constraint::Check
    );
    let mut bad = stage(be.id, "fix", 1, f.agents[0]);
    bad.outputs_json = "[]".to_owned();
    assert_eq!(
        constraint(repo::insert(&c, new_id!(StageExecutionId), &bad)),
        Constraint::Check
    );
    // One track per task workspace in a run.
    assert_eq!(constraint(track(&c, r.id, f.tws[0])), Constraint::Unique);
}

#[test]
fn a_twin_live_session_fails_to_insert() {
    let (_d, c) = fresh();
    let f = fixture(&c);
    let [nova, rex] = f.agents;
    let [be, fe] = f.tws;
    let first = session(&c, &f, f.task, Some(be), nova).unwrap();
    // Same task, workspace and agent while the first is live: refused.
    assert_eq!(
        constraint(session(&c, &f, f.task, Some(be), nova)),
        Constraint::Unique
    );
    // Another agent, another workspace, or another task each get their own session.
    session(&c, &f, f.task, Some(be), rex).unwrap();
    session(&c, &f, f.task, Some(fe), nova).unwrap();
    let other = new_task(&c, f.project);
    let other_tw = new_id!(TaskWorkspaceId);
    c.execute(
        "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
         worktree_mode) SELECT ?1, ?2, workspace_id, 'tako/SHOP-2', 'abc', 'own' \
         FROM task_workspace WHERE id = ?3",
        params![other_tw.to_string(), other.to_string(), be.to_string()],
    )
    .unwrap();
    session(&c, &f, other, Some(other_tw), nova).unwrap();
    // Project-level sessions (no workspace) are outside the key.
    session(&c, &f, f.task, None, nova).unwrap();
    session(&c, &f, f.task, None, nova).unwrap();
    // Once the first closes, the scope can open a new session.
    c.execute(
        "UPDATE agent_session SET status = 'closed', closed_at = 1, closed_reason = 'cleared' \
         WHERE id = ?1",
        [first.to_string()],
    )
    .unwrap();
    session(&c, &f, f.task, Some(be), nova).unwrap();
}

#[test]
fn runs_handoffs_and_delivery_hold_their_rules() {
    let (_d, c) = fresh();
    let f = fixture(&c);
    let first = run(&c, f.task, 1, RunStatus::Running).unwrap();
    // One running run per task; run numbers are unique.
    assert_eq!(
        constraint(run(&c, f.task, 2, RunStatus::Running)),
        Constraint::Unique
    );
    assert_eq!(
        constraint(run(&c, f.task, 1, RunStatus::Failed)),
        Constraint::Unique
    );
    let mut ended = first.data.clone();
    ended.status = RunStatus::Superseded;
    repo::update(&c, first.id, &ended).unwrap();
    let second = run(&c, f.task, 2, RunStatus::Running).unwrap();

    let be = track(&c, second.id, f.tws[0]).unwrap();
    let build = repo::insert(
        &c,
        new_id!(StageExecutionId),
        &stage(be.id, "implement", 1, f.agents[0]),
    )
    .unwrap();
    let test = repo::insert(
        &c,
        new_id!(StageExecutionId),
        &stage(be.id, "test", 1, f.agents[1]),
    )
    .unwrap();
    let handoff = AgentHandoff {
        from_stage_execution_id: build.id,
        to_stage_execution_id: Some(test.id),
        from_agent_id: Some(f.agents[0]),
        to_agent_id: Some(f.agents[1]),
        summary: "Login API done; run the auth suite.".to_owned(),
        artifacts_json: r#"["src/auth.rs"]"#.to_owned(),
    };
    repo::insert(&c, new_id!(AgentHandoffId), &handoff).unwrap();
    let mut to_self = handoff.clone();
    to_self.to_stage_execution_id = Some(build.id);
    assert_eq!(
        constraint(repo::insert(&c, new_id!(AgentHandoffId), &to_self)),
        Constraint::Check
    );

    // A version a track runs on can't be deleted.
    assert_eq!(
        sql_constraint(
            &c,
            "DELETE FROM workflow_version WHERE id = ?1",
            &[legacy_version().to_string()]
        ),
        Constraint::ForeignKey
    );

    let delivery = repo::insert(
        &c,
        new_id!(DeliveryRunId),
        &DeliveryRun {
            task_id: f.task,
            run_id: Some(second.id),
            pipeline_json: r#"{"steps":["merge","cleanup"]}"#.to_owned(),
            status: DeliveryRunStatus::Running,
            started_at: None,
            finished_at: None,
        },
    )
    .unwrap();
    let step = |tw: Option<TaskWorkspaceId>, kind: DeliveryStepKind, position: u32| DeliveryStep {
        delivery_run_id: delivery.id,
        task_workspace_id: tw,
        step: kind,
        position,
        status: DeliveryStepStatus::Pending,
        detail_json: "{}".to_owned(),
        started_at: None,
        finished_at: None,
    };
    for (i, tw) in f.tws.iter().enumerate() {
        let position = u32::try_from(i).unwrap();
        repo::insert(
            &c,
            new_id!(DeliveryStepId),
            &step(Some(*tw), DeliveryStepKind::Merge, position),
        )
        .unwrap();
    }
    repo::insert(
        &c,
        new_id!(DeliveryStepId),
        &step(None, DeliveryStepKind::Complete, 9),
    )
    .unwrap();
    for dup in [
        step(Some(f.tws[0]), DeliveryStepKind::Merge, 5),
        step(None, DeliveryStepKind::Complete, 10),
    ] {
        assert_eq!(
            constraint(repo::insert(&c, new_id!(DeliveryStepId), &dup)),
            Constraint::Unique
        );
    }

    // Deleting the task takes runs, tracks, stages, handoffs and deliveries with it.
    c.execute("DELETE FROM task WHERE id = ?1", [f.task.to_string()])
        .unwrap();
    for table in [
        "execution_run",
        "workspace_execution",
        "stage_execution",
        "stage_file",
        "agent_handoff",
        "delivery_run",
        "delivery_step",
    ] {
        let n: i64 = c
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "{table}");
    }
}

/// 0008 put tasks that were running on the legacy workflow (run 1); 0012 then retired the
/// legacy engine: that run ends as cancelled, the started task waits Blocked (back to Ready on
/// unblock) and the one not started yet goes back to Inbox.
#[test]
fn a_version_7_database_puts_running_tasks_on_the_legacy_workflow() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (f, waiting, twins) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..7] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let f = fixture(&conn);
        conn.execute(
            "UPDATE task SET status = 'testing', started_at = 77 WHERE id = ?1",
            [f.task.to_string()],
        )
        .unwrap();
        let waiting = new_task(&conn, f.project);
        // Two live sessions on one task + workspace + agent (only possible before 0008).
        let twins = [
            session(&conn, &f, f.task, Some(f.tws[0]), f.agents[0]).unwrap(),
            session(&conn, &f, f.task, Some(f.tws[0]), f.agents[0]).unwrap(),
        ];
        (f, waiting, twins)
    };
    let c = tako_db::open(&path).unwrap();
    assert_eq!(
        migrate::current_version(&c).unwrap(),
        migrate::latest_version()
    );

    let runs: Vec<Record<ExecutionRun>> = repo::list(&c).unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].data.task_id, f.task);
    assert_eq!(
        (runs[0].data.run_no, runs[0].data.status),
        (1, RunStatus::Cancelled)
    );
    assert_eq!(runs[0].data.started_at, Some(UnixMs::from_millis(77)));
    assert!(runs.iter().all(|r| r.data.task_id != waiting));
    let tracks: Vec<Record<WorkspaceExecution>> = repo::list(&c).unwrap();
    assert_eq!(tracks.len(), 2);
    for t in &tracks {
        assert_eq!(t.data.workflow_version_id, legacy_version());
        assert_eq!(t.data.resolved_from, ResolutionLevel::Legacy);
        assert_eq!(t.data.status, TrackStatus::Cancelled);
        assert!(f.tws.contains(&t.data.task_workspace_id));
    }
    let moved = |id: TaskId| -> (String, Option<String>, Option<String>) {
        c.query_row(
            "SELECT t.lifecycle_state, t.blocked_from_state,
                    (SELECT actor_kind || ' ' || to_state FROM task_transition
                     WHERE task_id = t.id ORDER BY rowid DESC LIMIT 1)
             FROM task t WHERE t.id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    };
    assert_eq!(
        moved(f.task),
        (
            "blocked".into(),
            Some("ready".into()),
            Some("migration blocked".into())
        )
    );
    // Already in Inbox: so no transition row.
    assert_eq!(moved(waiting), ("inbox".into(), None, None));

    // The older twin closed as replaced (0008); the newer, on its own branch, closed when own
    // worktrees went (0014).
    let state = |id: SessionId| -> (Option<i64>, Option<String>) {
        c.query_row(
            "SELECT closed_at, closed_reason FROM agent_session WHERE id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
    };
    assert_eq!(state(twins[0]).1.as_deref(), Some("new_session"));
    assert_eq!(state(twins[1]).1.as_deref(), Some("unassigned"));
}

/// 0014: agents no longer work on their own branches. A running workflow task with a live
/// own-mode session waits Blocked (remembering In Progress), that session closes, its running
/// attempt is cancelled with its track blocked on it, and the task workspace, assignment and
/// agent defaults become shared.
#[test]
fn a_version_13_database_moves_own_worktrees_to_the_task_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (f, live, attempt, tr) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..13] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let f = fixture(&conn);
        conn.execute(
            "UPDATE task SET engine = 'workflow', lifecycle_state = 'in_progress' WHERE id = ?1",
            [f.task.to_string()],
        )
        .unwrap();
        let r = run(&conn, f.task, 1, RunStatus::Running).unwrap();
        let tr = track(&conn, r.id, f.tws[0]).unwrap().id;
        let live = session(&conn, &f, f.task, Some(f.tws[0]), f.agents[0]).unwrap();
        // By hand: the row type has columns this old schema doesn't.
        let attempt = new_id!(StageExecutionId);
        conn.execute(
            "INSERT INTO stage_execution (id, workspace_execution_id, stage_key, attempt, \
             agent_id, session_id, status) VALUES (?1, ?2, 'implement', 1, ?3, ?4, 'running')",
            params![
                attempt.to_string(),
                tr.to_string(),
                f.agents[0].to_string(),
                live.to_string()
            ],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead,              worktree_mode) VALUES ('X1', ?1, ?2, 'developer', 1, 'own')",
            params![f.tws[0].to_string(), f.agents[0].to_string()],
        )
        .unwrap();
        (f, live, attempt, tr)
    };
    let c = tako_db::open(&path).unwrap();
    let one =
        |sql: &str, id: String| -> Option<String> { c.query_row(sql, [id], |r| r.get(0)).unwrap() };
    assert_eq!(
        one(
            "SELECT lifecycle_state || ' ' || blocked_from_state FROM task WHERE id = ?1",
            f.task.to_string()
        )
        .as_deref(),
        Some("blocked in_progress")
    );
    assert!(
        one(
            "SELECT reason FROM task_transition WHERE task_id = ?1 ORDER BY rowid DESC LIMIT 1",
            f.task.to_string()
        )
        .unwrap()
        .starts_with("needs attention: agents worked on their own branches")
    );
    assert_eq!(
        one(
            "SELECT status || ' ' || closed_reason FROM agent_session WHERE id = ?1",
            live.to_string()
        )
        .as_deref(),
        Some("closed unassigned")
    );
    assert_eq!(
        one(
            "SELECT status FROM stage_execution WHERE id = ?1",
            attempt.to_string()
        )
        .as_deref(),
        Some("cancelled")
    );
    assert_eq!(
        one(
            "SELECT status FROM workspace_execution WHERE id = ?1",
            tr.to_string()
        )
        .as_deref(),
        Some("blocked")
    );
    let owns: i64 = c
        .query_row(
            "SELECT (SELECT count(*) FROM task_workspace WHERE worktree_mode = 'own')
                  + (SELECT count(*) FROM task_workspace_agent WHERE worktree_mode = 'own')
                  + (SELECT count(*) FROM agent WHERE default_worktree_mode = 'own')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(owns, 0);
}
