//! Writing tasks: what you type becomes a task in Inbox ([`create`]), and [`run`] starts the
//! agent that writes it with the structured prompt ([`super::triage`]), which it answers with
//! `tako intake submit`. The Writer does it (mode `rewrite`), or the Analyst asks you about the
//! goal first (mode `goal`); [`rewrite`] opens either on a task that hasn't started yet.
//!
//! The writer is the project's own choice (`task.writer`, `task.analyst`), else Tako's built-in
//! one, else the project's planner ([`writer`]).
//!
//! A writing session is one on the task with no assignment and no task workspace. A task needs
//! one when it was created in Inbox, or you asked for a rewrite, after anything last happened to
//! its writing sessions (so an agent that already submitted, or that is still waiting for your
//! answer, isn't started twice). The rule reads the database alone, so a restart picks up where
//! it left off.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::{ProjectId, TaskDependencyId, TaskId, TaskWorkspaceId, WorkspaceId};
use tako_core::machine::lifecycle::LifecycleEvent;
use tako_core::status::{
    EntityType, MessageKind, TaskCreateMode, TaskWorkspaceStatus, TransitionActor, WorktreeMode,
};
use tako_db::repo::agent::Agent;
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Task, TaskWorkspace};
use tako_db::repo::{self, Record};
use tako_proto::setup::{TaskCreateParams, TaskRewriteParams};
use tokio::sync::broadcast::error::RecvError;
use tracing::{info, warn};

use crate::bus::{Bus, Event};
use crate::command::{self, Change};
use crate::lifecycle::{now, random_u128};
use crate::messaging::send;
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

/// `task.create`: a task in Inbox from your words. The first line is its title until the writer
/// sets one. `heads` are the workspaces you named, with their heads (see [`command`]); each
/// becomes a task workspace now, so the writer finds it there. Dependencies name tasks by key.
///
/// # Errors
///
/// When the goal is empty, the priority is out of range, the project or a dependency can't be
/// told, or a write fails.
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
    let mode = mode_of(p.mode.as_deref())?.unwrap_or(TaskCreateMode::Rewrite);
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
            blocked_reason: None,
            priority: p.priority.map_or(2, u32::from),
            lead_agent_id: None,
            branch_name,
            iteration: 1,
            parent_task_id: None,
            created_by_agent_id: None,
            queued_at: None,
            due_at: None,
            started_at: None,
            completed_at: None,
        }
    })?;
    let key = task.data.key.to_string();
    // It starts in Inbox (the column's default). Step 10.9: a task made here comes from the
    // project's manual source.
    c.execute(
        "UPDATE task SET source_id = (SELECT id FROM task_source
                                      WHERE project_id = ?2 AND kind = 'manual'
                                      ORDER BY rowid LIMIT 1)
         WHERE id = ?1 AND source_id IS NULL",
        params![id.to_string(), project.to_string()],
    )?;
    c.execute(
        "UPDATE task SET create_mode = ?2 WHERE id = ?1",
        params![id.to_string(), mode.as_str()],
    )?;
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
                worktree_mode: WorktreeMode::Shared,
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
            data: Some(json!({ "key": key, "workspace": name, "mode": "shared" })),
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
    let mut row = crate::commands::row_json(&task);
    row["lifecycle_state"] = json!("inbox");
    Ok((row, changes))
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

/// Whether `session` writes its task: it has one, with no assignment or task workspace.
pub(crate) fn is_intake(session: &Record<AgentSession>) -> bool {
    let s = &session.data;
    s.task_id.is_some() && s.assignment_id.is_none() && s.task_workspace_id.is_none()
}

/// The SQL test for a writing session `s`.
const INTAKE: &str = "s.assignment_id IS NULL AND s.task_workspace_id IS NULL";

/// The writing sessions to start now, highest priority first.
fn pending(conn: &Connection) -> Result<Vec<NewSession>> {
    let live = LIVE
        .iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT t.id, t.project_id, t.key, t.create_mode FROM task t
         WHERE t.lifecycle_state IN ('inbox', 'backlog')
           AND NOT EXISTS (SELECT 1 FROM agent_session s
                           WHERE s.task_id = t.id AND {INTAKE} AND s.status IN ({live}))
           AND (SELECT max(l.seq) FROM activity_log l
                WHERE l.entity_type = 'task' AND l.entity_id = t.id
                  AND (l.action = 'task.rewrite_requested'
                       OR (l.action = 'task.created' AND t.lifecycle_state = 'inbox')))
             > ifnull((SELECT max(l.seq) FROM activity_log l
                       JOIN agent_session s ON l.entity_type = 'session' AND l.entity_id = s.id
                       WHERE s.task_id = t.id AND {INTAKE}), 0)
         ORDER BY t.priority, t.rowid"
    );
    let tasks: Vec<(String, String, String, String)> = {
        let mut stmt = conn.prepare(&sql)?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (task, project, key, mode) in tasks {
        let Some((agent, code)) = writer(conn, project.parse()?, mode.parse()?)? else {
            warn!(task = %key, "nobody can write this task: no active Writer or planner");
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

/// The agent that writes tasks in `mode` for `project`, by id and code name: the one the
/// project's setting names, else Tako's built-in one, else the project's planner (its default
/// first, then by rank).
///
/// # Errors
///
/// A database error.
pub(crate) fn writer(
    conn: &Connection,
    project: ProjectId,
    mode: TaskCreateMode,
) -> Result<Option<(String, String)>> {
    let (key, builtin) = match mode {
        TaskCreateMode::Rewrite => ("task.writer", "writer"),
        TaskCreateMode::Goal => ("task.analyst", "analyst"),
    };
    let named = super::queue::setting(conn, project, key)?;
    Ok(conn
        .query_row(
            "SELECT a.id, a.code_name FROM agent a
             LEFT JOIN project_role_default d
               ON d.agent_id = a.id AND d.project_id = ?1 AND d.role = 'planner'
             WHERE a.status = 'active'
               AND (a.code_name = ?2 OR a.builtin = ?3 OR a.role = 'planner')
             ORDER BY a.code_name <> ?2, ifnull(a.builtin, '') <> ?3, d.sort IS NULL, d.sort,
                      a.rank, a.rowid
             LIMIT 1",
            params![
                project.to_string(),
                named.as_str().unwrap_or_default(),
                builtin
            ],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// `task.rewrite`: hands a task that hasn't started to the Writer or the Analyst. A Ready one
/// goes back to Backlog first, so it can't start half written. A writer still at its prompt gets
/// the job there; otherwise [`run`] starts one.
///
/// # Errors
///
/// When the task doesn't exist or has started, the mode is unknown, or nobody can write tasks.
pub(crate) fn rewrite(c: &Connection, p: &TaskRewriteParams) -> Result<(Value, Vec<Change>)> {
    let (id, key, project, state, mode): (String, String, String, String, String) = c
        .query_row(
            "SELECT id, key, project_id, lifecycle_state, create_mode FROM task
             WHERE id = ?1 OR key = ?1 COLLATE NOCASE",
            [&p.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no task {:?}", p.id))?;
    let task: TaskId = id.parse()?;
    let running: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM execution_run WHERE task_id = ?1 AND status = 'running')",
        [&id],
        |r| r.get(0),
    )?;
    if running || !matches!(state.as_str(), "inbox" | "backlog" | "ready") {
        bail!("{key} has started; it can only be rewritten before that");
    }
    let mode = mode_of(p.mode.as_deref())?.unwrap_or(mode.parse()?);
    let Some((agent, name)) = writer(c, project.parse()?, mode)? else {
        bail!("nobody can write tasks: turn on the Writer in Agents");
    };
    c.execute(
        "UPDATE task SET create_mode = ?2 WHERE id = ?1",
        params![id, mode.as_str()],
    )?;
    let mut changes = Vec::new();
    if state == "ready" {
        changes.extend(super::parent::move_task(
            c,
            task,
            LifecycleEvent::Defer,
            TransitionActor::Human,
            "you asked for a rewrite",
            now(),
        )?);
    }
    let note = p.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
    changes.push(Change {
        project_id: Some(project.parse()?),
        entity_type: EntityType::Task,
        entity_id: id.clone(),
        action: "task.rewrite_requested",
        data: Some(json!({ "key": key, "mode": mode.as_str(), "agent": name, "note": note })),
    });
    let open: Option<String> = c
        .query_row(
            &format!(
                "SELECT s.id FROM agent_session s WHERE s.task_id = ?1 AND s.agent_id = ?2
                   AND {INTAKE} AND s.status IN ('running', 'idle', 'waiting_approval')
                 ORDER BY s.rowid DESC LIMIT 1"
            ),
            params![id, agent],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(session) = open {
        let row = repo::get::<Task>(c, task)?.ok_or_else(|| anyhow!("no task {id}"))?;
        let who = repo::get::<Agent>(c, agent.parse()?)?.ok_or_else(|| anyhow!("no {name}"))?;
        let text = super::triage::prompt_with(c, &row, &who.data, note)?;
        changes.extend(send::prompt(
            c,
            session.parse()?,
            MessageKind::Prompt,
            &text,
        )?);
    }
    Ok((
        json!({ "key": key, "agent": name, "mode": mode.as_str() }),
        changes,
    ))
}

fn mode_of(mode: Option<&str>) -> Result<Option<TaskCreateMode>> {
    mode.map(|m| {
        m.parse()
            .map_err(|_| anyhow!("no way to write a task called {m:?}: use rewrite or goal"))
    })
    .transpose()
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
            Ok(id) => info!(session = %id, %handle, "writing started"),
            // Its session is failed; the scheduler's pass asks you about it.
            Err(e) => warn!(%handle, "intake: starting the writer failed: {e:#}"),
        }
    }
}

/// Starts writing sessions now, whenever a task is created and when you ask for a rewrite.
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
                matches!(e.action.as_str(), "task.created" | "task.rewrite_requested")
            }
            Ok(_) => false,
            Err(RecvError::Lagged(_)) => true,
            Err(RecvError::Closed) => break,
        };
    }
}
