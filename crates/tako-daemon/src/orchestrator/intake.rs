//! Step 5.1, intake: a goal you type becomes a backlog task ([`create`]); [`run`] starts a
//! planner session for it with the intake prompt; the planner fills the task with `tako task
//! update` and either asks one clarification (`tako approval clarify`) or finishes with `tako
//! done`. The [`Intake`] reactor moves the task: a clarification moves it to `clarifying`, your
//! answer back to `backlog`, and the planner finishing to `todo`, with `queued_at` when the
//! project's `automation.auto_queue` is on.
//!
//! An intake session is a planner's session on the task with no assignment and no task
//! workspace. A task needs one while it is in `backlog`, has no live intake session, and entered
//! `backlog` after anything last happened to its intake sessions (so a planner that finished
//! before the reactor queued the task, or that is still waiting for your answer, isn't started
//! twice). The rule reads the database alone, so a restart picks up where it left off.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_config::lookup::{self, Context};
use tako_core::ids::{
    ApprovalId, ProjectId, SessionId, TaskDependencyId, TaskId, TaskWorkspaceId, WorkModeId,
    WorkspaceId,
};
use tako_core::machine::Guards;
use tako_core::machine::task::TaskEvent;
use tako_core::status::{
    AgentRole, ApprovalStatus, ApprovalType, EntityType, SessionStatus, TaskStatus,
    TaskWorkspaceStatus, WorktreeMode,
};
use tako_db::repo::agent::Agent;
use tako_db::repo::approval::Approval;
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Task, TaskWorkspace};
use tako_db::repo::{self, Record};
use tako_proto::methods::ActivityEntry;
use tako_proto::setup::TaskCreateParams;
use tokio::sync::broadcast::error::RecvError;
use tracing::{info, warn};

use crate::bus::{Bus, Event};
use crate::command::{self, Change};
use crate::lifecycle::{now, random_u128};
use crate::reactor::Reactor;
use crate::session::actor::Registry;
use crate::session::lifecycle::{LIVE, NewSession};

/// The longest title taken from a goal's first line.
const TITLE_MAX: usize = 80;

/// The intake terminal's size until someone attaches.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// `task.create` as takod serves it: reads the head of each workspace you named with git, off
/// the database lock, then makes the task ([`create`]).
///
/// # Errors
///
/// When the parameters don't parse, a workspace isn't the project's or its head can't be read,
/// or [`create`] refuses.
pub(crate) fn command(shared: &crate::rpc::Shared, params: Option<Value>) -> Result<Value> {
    let p: TaskCreateParams = serde_json::from_value(params.unwrap_or(Value::Null))?;
    let repos = if p.workspaces.is_empty() {
        Vec::new()
    } else {
        let c = command::lock(&shared.db);
        let project = project(&c, p.project.as_deref())?;
        workspaces(&c, project, &p.workspaces)?
    };
    let mut heads = Vec::with_capacity(repos.len());
    for w in repos {
        let base = tako_git::branch::resolve(Path::new(&w.path), &w.branch)
            .map_err(|e| anyhow!("{}: {e}", w.name))?;
        heads.push(Head { id: w.id, base });
    }
    let actor = command::Actor {
        kind: tako_core::status::ActivityActor::User,
        id: None,
    };
    command::run(&shared.db, &shared.events, &actor, |c| create(c, p, &heads))
}

/// A workspace you named for a new task, with its head read.
#[derive(Debug, Clone)]
pub(crate) struct Head {
    /// The workspace's id.
    pub(crate) id: WorkspaceId,
    /// Its default branch's commit when the task was made.
    pub(crate) base: String,
}

/// A workspace row `task.create` needs.
struct Repo {
    id: WorkspaceId,
    name: String,
    path: String,
    branch: String,
}

/// The project's active workspaces `names` (short code or name) name, each once.
fn workspaces(c: &Connection, project: ProjectId, names: &[String]) -> Result<Vec<Repo>> {
    let mut out: Vec<Repo> = Vec::new();
    for n in names {
        let n = n.trim();
        let w = c
            .query_row(
                "SELECT id, name, path, default_branch FROM workspace
                 WHERE project_id = ?1 AND status = 'active'
                   AND (short_code = ?2 COLLATE NOCASE OR name = ?2 COLLATE NOCASE)",
                params![project.to_string(), n],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| anyhow!("no active workspace {n:?} in this project"))?;
        let id: WorkspaceId = w.0.parse()?;
        if out.iter().all(|o| o.id != id) {
            out.push(Repo {
                id,
                name: w.1,
                path: w.2,
                branch: w.3,
            });
        }
    }
    Ok(out)
}

/// `task.create`: a backlog task from your goal. The first line is its title until the planner
/// sets one. `heads` are the workspaces you named, with their heads (see [`command`]); each
/// becomes a task workspace now, so the planner finds it there. Dependencies name tasks by key.
///
/// # Errors
///
/// When the goal is empty, the priority is out of range, the project, work mode or a dependency
/// can't be told, or a write fails.
pub(crate) fn create(
    c: &Connection,
    p: TaskCreateParams,
    heads: &[Head],
) -> Result<(Value, Vec<Change>)> {
    let goal = p.goal.trim();
    if goal.is_empty() {
        bail!("say what you want done: the goal is empty");
    }
    if p.priority.is_some_and(|n| n > 4) {
        bail!("priority runs from 0 (highest) to 4");
    }
    let project = project(c, p.project.as_deref())?;
    let mode = match p.work_mode.as_deref() {
        Some(code) => code.trim().to_owned(),
        None => {
            let ctx = Context {
                project: Some(project),
                ..Context::default()
            };
            lookup::get(c, "task.default_work_mode", ctx)?
                .value
                .as_str()
                .ok_or_else(|| anyhow!("task.default_work_mode isn't a work mode code"))?
                .to_owned()
        }
    };
    // A project row with the same code overrides the global one.
    let mode: WorkModeId = c
        .query_row::<String, _, _>(
            "SELECT id FROM work_mode
             WHERE code = ?1 AND archived_at IS NULL AND (project_id = ?2 OR project_id IS NULL)
             ORDER BY project_id IS NULL LIMIT 1",
            params![mode, project.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no work mode {mode:?}"))?
        .parse()?;
    let mut after: Vec<(TaskId, String)> = Vec::new();
    for key in &p.depends_on {
        let key = key.trim();
        let id: String = c
            .query_row(
                "SELECT id FROM task WHERE key = ?1 COLLATE NOCASE",
                [key],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| anyhow!("no task {key:?} to depend on"))?;
        let id: TaskId = id.parse()?;
        if after.iter().all(|a| a.0 != id) {
            after.push((id, key.to_uppercase()));
        }
    }
    let title: String = goal
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(TITLE_MAX)
        .collect();
    let title = title.trim().to_owned();
    let id = TaskId::from_parts(now(), random_u128());
    let task = repo::task::insert(c, id, project, |key| {
        let key_text = key.to_string();
        let branch_name = tako_git::branch::task_branch(&key_text, &title)
            .unwrap_or_else(|_| format!("tako/{key_text}"));
        Task {
            project_id: project,
            key,
            title: title.clone(),
            description: None,
            goal: Some(goal.to_owned()),
            scope: None,
            acceptance_criteria: None,
            definition_of_done: None,
            risks: None,
            status: TaskStatus::Backlog,
            blocked_reason: None,
            priority: p.priority.map_or(2, u32::from),
            work_mode_id: mode,
            lead_agent_id: None,
            branch_name,
            iteration: 1,
            parent_task_id: None,
            created_by_agent_id: None,
            queued_at: None,
            due_at: None,
            started_at: None,
            completed_at: None,
            plan_approval: p.plan_approval,
        }
    })?;
    let key = task.data.key.to_string();
    // A project on the workflow engine (step 10.8): the task starts in Inbox for structured
    // intake and is run by the scheduler, not the legacy queue.
    let ctx = Context {
        project: Some(project),
        ..Context::default()
    };
    // Step 10.9: a task made here comes from the project's manual source.
    c.execute(
        "UPDATE task SET source_id = (SELECT id FROM task_source
                                      WHERE project_id = ?2 AND kind = 'manual'
                                      ORDER BY rowid LIMIT 1)
         WHERE id = ?1 AND source_id IS NULL",
        params![id.to_string(), project.to_string()],
    )?;
    if lookup::get(c, "automation.workflow_engine", ctx)?.value == Value::Bool(true) {
        c.execute(
            "UPDATE task SET engine = 'workflow', lifecycle_state = 'inbox' WHERE id = ?1",
            [id.to_string()],
        )?;
    }
    let mut changes = vec![Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: id.to_string(),
        action: "task.created",
        data: Some(json!({ "key": key, "title": task.data.title })),
    }];
    for h in heads {
        let name: String = c.query_row(
            "SELECT name FROM workspace WHERE id = ?1 AND project_id = ?2",
            params![h.id.to_string(), project.to_string()],
            |r| r.get(0),
        )?;
        repo::insert(
            c,
            TaskWorkspaceId::from_parts(now(), random_u128()),
            &TaskWorkspace {
                task_id: id,
                workspace_id: h.id,
                branch: task.data.branch_name.clone(),
                base_commit: h.base.clone(),
                worktree_mode: WorktreeMode::Own,
                shared_worktree_path: None,
                status: TaskWorkspaceStatus::Pending,
                merged_at: None,
                merge_commit: None,
            },
        )?;
        changes.push(Change {
            project_id: Some(project),
            entity_type: EntityType::Task,
            entity_id: id.to_string(),
            action: "task.workspace_added",
            data: Some(json!({ "key": key, "workspace": name, "mode": "own" })),
        });
    }
    for (dep, dep_key) in after {
        repo::task::add_dependency(
            c,
            TaskDependencyId::from_parts(now(), random_u128()),
            id,
            dep,
        )?;
        changes.push(Change {
            project_id: Some(project),
            entity_type: EntityType::Task,
            entity_id: id.to_string(),
            action: "task.dependency_added",
            data: Some(json!({ "key": key, "after": dep_key })),
        });
    }
    Ok((crate::commands::row_json(&task), changes))
}

/// The project `name` (key prefix or id) names, or the one active project.
fn project(c: &Connection, name: Option<&str>) -> Result<ProjectId> {
    let rows: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT id, key_prefix FROM project WHERE archived_at IS NULL ORDER BY rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let hit = match name {
        Some(n) => rows
            .iter()
            .find(|(id, key)| id == n || key.eq_ignore_ascii_case(n))
            .ok_or_else(|| anyhow!("no active project {n:?}"))?,
        None => match rows.as_slice() {
            [one] => one,
            [] => bail!("no project yet: create one with `tako project create`"),
            _ => bail!("more than one project: name it with --project"),
        },
    };
    Ok(hit.0.parse()?)
}

/// The intake reactor: moves tasks through intake as approvals and planner sessions change.
pub(crate) struct Intake;

impl Reactor for Intake {
    fn name(&self) -> &'static str {
        "orchestrator.intake"
    }

    fn handles(&self, action: &str) -> bool {
        matches!(
            action,
            "approval.created" | "approval.decided" | "session.status_changed"
        )
    }

    fn handle(&mut self, conn: &Connection, event: &ActivityEntry) -> Result<Vec<Change>> {
        match event.action.as_str() {
            "session.status_changed" => finished(conn, event),
            _ => clarification(conn, event),
        }
    }
}

/// A clarification opened (backlog to clarifying) or answered (back to backlog).
fn clarification(conn: &Connection, event: &ActivityEntry) -> Result<Vec<Change>> {
    let id: ApprovalId = event.entity_id.parse()?;
    let Some(row) = repo::get::<Approval>(conn, id)? else {
        return Ok(Vec::new());
    };
    let (Some(task), ApprovalType::Clarification) = (row.data.task_id, row.data.approval_type)
    else {
        return Ok(Vec::new());
    };
    let status = status(conn, task)?;
    let event = match (event.action.as_str(), status, row.data.status) {
        ("approval.created", TaskStatus::Backlog, ApprovalStatus::Pending) => TaskEvent::Clarify,
        ("approval.decided", TaskStatus::Clarifying, ApprovalStatus::Answered) => {
            TaskEvent::ClarificationAnswered
        }
        _ => return Ok(Vec::new()),
    };
    Ok(command::transition_task(conn, task, event, &Guards::default())?.1)
}

/// The planner finished intake: the task joins the queue.
fn finished(conn: &Connection, event: &ActivityEntry) -> Result<Vec<Change>> {
    let data: Value = event
        .data_json
        .as_deref()
        .map_or(Ok(Value::Null), serde_json::from_str)?;
    let completed =
        data.get("to").and_then(Value::as_str) == Some(SessionStatus::Completed.as_str());
    if !completed {
        return Ok(Vec::new());
    }
    let id: SessionId = event.entity_id.parse()?;
    let Some(session) = repo::get::<AgentSession>(conn, id)? else {
        return Ok(Vec::new());
    };
    let Some(task) = session.data.task_id else {
        return Ok(Vec::new());
    };
    if !is_intake(conn, &session)? || status(conn, task)? != TaskStatus::Backlog {
        return Ok(Vec::new());
    }
    // Workflow-engine tasks are routed by their intake proposal (`tako intake submit`).
    let engine: String = conn.query_row(
        "SELECT engine FROM task WHERE id = ?1",
        [task.to_string()],
        |r| r.get(0),
    )?;
    if engine == "workflow" {
        return Ok(Vec::new());
    }
    let (_, changes) = command::transition_task(conn, task, TaskEvent::Queue, &Guards::default())?;
    let mut row = repo::get::<Task>(conn, task)?.ok_or_else(|| anyhow!("no task {task}"))?;
    let ctx = Context {
        project: Some(row.data.project_id),
        ..Context::default()
    };
    if lookup::get(conn, "automation.auto_queue", ctx)?.value == Value::Bool(true) {
        row.data.queued_at = Some(now());
        repo::update(conn, task, &row.data)?;
    }
    Ok(changes)
}

fn status(conn: &Connection, task: TaskId) -> Result<TaskStatus> {
    Ok(repo::get::<Task>(conn, task)?
        .ok_or_else(|| anyhow!("no task {task}"))?
        .data
        .status)
}

/// Whether `session` is an intake session: a planner's, on a task, with no assignment or task
/// workspace.
pub(crate) fn is_intake(conn: &Connection, session: &Record<AgentSession>) -> Result<bool> {
    let s = &session.data;
    if s.task_id.is_none() || s.assignment_id.is_some() || s.task_workspace_id.is_some() {
        return Ok(false);
    }
    Ok(repo::get::<Agent>(conn, s.agent_id)?.is_some_and(|a| a.data.role == AgentRole::Planner))
}

/// The SQL test for an intake session `s` joined to its agent `a`.
const INTAKE: &str =
    "s.assignment_id IS NULL AND s.task_workspace_id IS NULL AND a.role = 'planner'";

/// The intake sessions to start now, highest priority first.
fn pending(conn: &Connection) -> Result<Vec<NewSession>> {
    let live = LIVE
        .iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT t.id, t.project_id, t.key FROM task t
         WHERE t.status = 'backlog'
           AND NOT EXISTS (SELECT 1 FROM agent_session s JOIN agent a ON a.id = s.agent_id
                           WHERE s.task_id = t.id AND {INTAKE} AND s.status IN ({live}))
           AND (SELECT max(l.seq) FROM activity_log l
                WHERE l.entity_type = 'task' AND l.entity_id = t.id
                  AND (l.action = 'task.created'
                       OR (l.action = 'task.status_changed'
                           AND json_extract(l.data_json, '$.to') = 'backlog')))
             > ifnull((SELECT max(l.seq) FROM activity_log l
                       JOIN agent_session s ON l.entity_type = 'session' AND l.entity_id = s.id
                       JOIN agent a ON a.id = s.agent_id
                       WHERE s.task_id = t.id AND {INTAKE}), 0)
         ORDER BY t.priority, t.rowid"
    );
    let tasks: Vec<(String, String, String)> = {
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (task, project, key) in tasks {
        let Some((agent, code)) = planner(conn, &project)? else {
            warn!(task = %key, "intake waits: no active planner agent");
            continue;
        };
        let (path, branch) = conn
            .query_row(
                "SELECT path, default_branch FROM workspace
                 WHERE project_id = ?1 AND status = 'active' ORDER BY rowid LIMIT 1",
                [&project],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .unwrap_or_else(|| (std::env::temp_dir().display().to_string(), String::new()));
        out.push(NewSession {
            assignment_id: None,
            project_id: project.parse()?,
            agent_id: agent.parse()?,
            task_id: Some(task.parse()?),
            task_workspace_id: None,
            handle: format!("{code}@{key}"),
            worktree_mode: WorktreeMode::Shared,
            worktree_path: path,
            branch,
            cols: COLS,
            rows: ROWS,
            token_hash: String::new(),
        });
    }
    Ok(out)
}

/// The project's planner: its planner role default first, then any active planner by rank.
fn planner(conn: &Connection, project: &str) -> Result<Option<(String, String)>> {
    Ok(conn
        .query_row(
            "SELECT a.id, a.code_name FROM agent a
             LEFT JOIN project_role_default d
               ON d.agent_id = a.id AND d.project_id = ?1 AND d.role = 'planner'
             WHERE a.role = 'planner' AND a.status = 'active'
             ORDER BY d.sort IS NULL, d.sort, a.rank, a.rowid LIMIT 1",
            params![project],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// Starts every intake session that is due, one after another.
fn start_pending(registry: &Arc<Registry>) {
    let due = match pending(&command::lock(registry.db())) {
        Ok(due) => due,
        Err(e) => {
            warn!("intake: finding new tasks failed: {e:#}");
            return;
        }
    };
    for new in due {
        let handle = new.handle.clone();
        match registry.open(new) {
            Ok(id) => info!(session = %id, %handle, "intake started"),
            Err(e) => warn!(%handle, "intake: starting the planner failed: {e:#}"),
        }
    }
}

/// Starts intake sessions now and whenever a task is created or moves.
pub(crate) async fn run(registry: Arc<Registry>, events: Bus) {
    let mut rx = events.subscribe();
    let mut due = true;
    loop {
        if due {
            let r = Arc::clone(&registry);
            if let Err(e) = tokio::task::spawn_blocking(move || start_pending(&r)).await {
                warn!("intake: {e}");
            }
        }
        due = match rx.recv().await {
            Ok(Event::Activity(e)) => {
                matches!(e.action.as_str(), "task.created" | "task.status_changed")
            }
            Ok(_) => false,
            Err(RecvError::Lagged(_)) => true,
            Err(RecvError::Closed) => break,
        };
    }
}
