//! Step 10.5, the scheduler: runs tasks on their workflows.
//!
//! Each pass, in order:
//! 1. [`open_runs`]: every Ready task whose task dependencies are done and that has no running
//!    run gets the next run with one track per task workspace, on the workflow version the
//!    resolver picks for that workspace (snapshotted on the track), and with an agent for every
//!    role that workflow needs ([`team::fill`]).
//! 2. [`executor::expire`] times out attempts past their deadline, and [`parent::pass`] sums
//!    task progress and sends tasks whose tracks are all done to delivery.
//! 3. [`picks`] lists the stage each waiting track is on, highest priority then oldest task
//!    first, within the limits in this order: the global `automation.max_active_stages`, the
//!    agent's `max_concurrent_sessions` (a stage that reuses its scope's live session needs no
//!    new one), one active stage per track (its agents share the task's worktree for that
//!    workspace, `KEY/<ws>` on the task branch), and the track's workspace dependency (the
//!    track it depends on is done). A manual stage waits for you ([`open_gates`]), and a parent
//!    integration stage for every track of its run ([`parent::at_barrier`]).
//!    Before that, sessions that ended mid-stage start again ([`watch::revive`]) and a track
//!    whose next stage nobody can run blocks its task ([`staff`]).
//! 4. Each pick's session is opened (or resumed) outside the database lock, then [`claim`]
//!    starts the stage through [`executor::start`], whose insert is the claim: a start that
//!    raced another (or a restart) is refused and skipped, and one whose session doesn't open
//!    blocks the task with the reason. The first stage moves the task Ready → In Progress.
//!
//! A track on a group starts its stages one at a time, in order, in the one session of the
//! group's agent (one active stage per track).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, params};
use serde_json::json;
use tako_adapters::Which;
use tako_config::lookup::{self, Context};
use tako_core::UnixMs;
use tako_core::ids::{
    AgentId, AssignmentId, ExecutionRunId, ProjectId, TaskId, TaskTransitionId, TaskWorkspaceId,
    WorkspaceExecutionId, WorkspaceId,
};
use tako_core::machine::Guards;
use tako_core::machine::lifecycle::{self, LifecycleEvent};
use tako_core::status::{
    EntityType, LifecycleState, RunStatus, TrackStatus, TransitionActor, WorktreeMode,
};
use tako_core::workflow::{ExecutionMode, Graph, Stage, WorkflowDoc};
use tako_db::repo;
use tako_db::repo::execution::{ExecutionRun, WorkspaceExecution};
use tako_db::repo::task_flow::{self, TaskTransition};
use tako_db::repo::workflow::WorkflowVersion;
use tako_git::worktree::{self, Layout, TaskRepo};
use tracing::{info, warn};

use super::{executor, gates, parent, team, watch};
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;
use crate::session::lifecycle::{LIVE, NewSession};
use crate::session::recovery;
use crate::session::scope::{self, Scope};

const DAEMON: Actor = Actor::daemon();
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// The SQL list of open attempt statuses (an active stage).
const OPEN: &str = "'pending', 'running', 'waiting'";

/// One stage to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pick {
    pub(crate) track: WorkspaceExecutionId,
    pub(crate) stage: String,
    pub(crate) agent: AgentId,
    pub(crate) assignment: AssignmentId,
    pub(crate) project: ProjectId,
    pub(crate) task: TaskId,
    pub(crate) task_key: String,
    pub(crate) task_workspace: TaskWorkspaceId,
    pub(crate) workspace: WorkspaceId,
    /// The workspace's short code and repository path.
    pub(crate) short: String,
    pub(crate) repo: String,
    pub(crate) branch: String,
    pub(crate) base_commit: String,
    pub(crate) mode: WorktreeMode,
    pub(crate) agent_code: String,
    /// The scope's live session already exists (no new session, no new checkout).
    pub(crate) reuse: bool,
}

fn global_int(c: &Connection, key: &str) -> Result<i64> {
    Ok(lookup::get(c, key, Context::default())?
        .value
        .as_i64()
        .unwrap_or(0))
}

/// Opens the next run, with one track per task workspace, for every Ready workflow task whose
/// task dependencies are done and that has no running run, while its project has a free slot
/// (`automation.max_parallel_tasks`; highest priority, then oldest first). Answers the tasks.
///
/// # Errors
///
/// A database error, or a task workspace no workflow resolves for.
pub(crate) fn open_runs(c: &Connection, at: UnixMs) -> Result<(Vec<TaskId>, Vec<Change>)> {
    let ids: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT t.id, t.project_id FROM task t
             WHERE t.lifecycle_state = 'ready'
               AND NOT EXISTS (SELECT 1 FROM execution_run r
                               WHERE r.task_id = t.id AND r.status = 'running')
               AND EXISTS (SELECT 1 FROM task_workspace tw WHERE tw.task_id = t.id)
               AND NOT EXISTS (
                 SELECT 1 FROM task_dependency d JOIN task dt ON dt.id = d.depends_on_task_id
                 WHERE d.task_id = t.id AND dt.lifecycle_state <> 'done'
                   AND NOT (dt.lifecycle_state = 'archived' AND dt.completed_at IS NOT NULL))
             ORDER BY t.priority, ifnull(t.queued_at, t.created_at), t.rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut opened, mut changes) = (Vec::new(), Vec::new());
    let mut free: HashMap<String, i64> = HashMap::new();
    for (task, project) in ids {
        let slots = match free.get(&project) {
            Some(n) => *n,
            None => {
                let p: ProjectId = project.parse()?;
                let max = super::queue::setting(c, p, "automation.max_parallel_tasks")?
                    .as_i64()
                    .unwrap_or(0);
                max - i64::from(running_tasks(c, p)?)
            }
        };
        if slots <= 0 {
            free.insert(project, 0);
            continue;
        }
        let task: TaskId = task.parse()?;
        let id: ProjectId = project.parse()?;
        match command::alone(c, |c| open_run(c, task, id, None, at)) {
            Ok(change) => {
                free.insert(project, slots - 1);
                changes.push(change);
                changes.extend(ask_checks(c, task, at)?);
                opened.push(task);
            }
            // Only this task is held up, and it says why.
            Err(e) => {
                free.insert(project, slots);
                warn!(%task, "opening a run failed: {e:#}");
                changes.extend(parent::move_task(
                    c,
                    task,
                    LifecycleEvent::Block,
                    TransitionActor::Scheduler,
                    &format!("its run can't start: {e:#}"),
                    at,
                )?);
            }
        }
    }
    Ok((opened, changes))
}

/// Asks how merges are checked in the task's workspaces where nothing says so, while its agents
/// get going.
fn ask_checks(c: &Connection, task: TaskId, at: UnixMs) -> Result<Vec<Change>> {
    let all: Vec<String> = c
        .prepare_cached(
            "SELECT workspace_id FROM task_workspace WHERE task_id = ?1 ORDER BY rowid",
        )?
        .query_map([task.to_string()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut changes = Vec::new();
    for ws in all {
        changes.extend(super::checkup::look(c, ws.parse()?, at)?);
    }
    Ok(changes)
}

/// How many of `project`'s tasks hold one of its `automation.max_parallel_tasks` slots: those
/// with a running run (delivery and a block keep the slot until the run ends).
///
/// # Errors
///
/// A database error.
pub(crate) fn running_tasks(c: &Connection, project: ProjectId) -> Result<u32> {
    Ok(c.query_row(
        "SELECT count(DISTINCT r.task_id) FROM execution_run r JOIN task t ON t.id = r.task_id
         WHERE t.project_id = ?1 AND r.status = 'running'",
        [project.to_string()],
        |r| r.get(0),
    )?)
}

/// Opens `task`'s next run with one track per task workspace, each on the workflow version the
/// resolver picks for it (snapshotted). `reason` defaults to first run or re-run.
///
/// # Errors
///
/// A database error, or a task workspace no workflow resolves for.
pub(crate) fn open_run(
    c: &Connection,
    task: TaskId,
    project: ProjectId,
    reason: Option<&str>,
    at: UnixMs,
) -> Result<Change> {
    let run_no: u32 = c.query_row(
        "SELECT ifnull(max(run_no), 0) + 1 FROM execution_run WHERE task_id = ?1",
        [task.to_string()],
        |r| r.get(0),
    )?;
    let run = ExecutionRunId::from_parts(at, random_u128());
    let reason = reason.unwrap_or(if run_no == 1 { "first run" } else { "re-run" });
    // The profile is pinned here: the run keeps it, whatever the task or the settings say later.
    let profile = super::queue::profile_of(c, &task.to_string())?;
    repo::insert(
        c,
        run,
        &ExecutionRun {
            task_id: task,
            run_no,
            status: RunStatus::Running,
            reason: Some(reason.to_owned()),
            started_at: None,
            finished_at: None,
        },
    )?;
    c.execute(
        "UPDATE execution_run SET profile = ?2 WHERE id = ?1",
        params![run.to_string(), profile.as_str()],
    )?;
    let tws: Vec<String> = {
        let mut stmt =
            c.prepare("SELECT id FROM task_workspace WHERE task_id = ?1 ORDER BY rowid")?;
        stmt.query_map([task.to_string()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for tw in tws {
        let tw: TaskWorkspaceId = tw.parse()?;
        let resolved = tako_db::resolve::resolve(c, tw)?
            .ok_or_else(|| anyhow!("no workflow resolves for task workspace {tw}"))?;
        if let Some(version) = repo::get::<WorkflowVersion>(c, resolved.version_id)? {
            let doc = WorkflowDoc::from_json(&version.data.graph_json)?;
            team::fill(c, tw, doc.graph_for(profile), at)?;
        }
        repo::insert(
            c,
            WorkspaceExecutionId::from_parts(at, random_u128()),
            &WorkspaceExecution {
                run_id: run,
                task_workspace_id: tw,
                workflow_version_id: resolved.version_id,
                resolved_from: resolved.level,
                status: TrackStatus::Pending,
                progress: 0,
                current_stage_key: None,
                started_at: None,
                finished_at: None,
            },
        )?;
    }
    Ok(Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "run.opened",
        data: Some(json!({
            "run": run.to_string(),
            "run_no": run_no,
            "reason": reason,
            "profile": profile.as_str(),
        })),
    })
}

/// A waiting track, as [`picks`] reads it.
struct Waiting {
    track: WorkspaceExecutionId,
    current: Option<String>,
    project: ProjectId,
    task: TaskId,
    task_key: String,
    tw: TaskWorkspaceId,
    workspace: WorkspaceId,
    short: String,
    repo: String,
    branch: String,
    base_commit: String,
    mode: WorktreeMode,
    depends_on: Option<String>,
    run: String,
}

fn waiting(c: &Connection) -> Result<Vec<Waiting>> {
    let mut stmt = c.prepare(&format!(
        "SELECT we.id, we.current_stage_key, t.project_id, t.id, t.key, tw.id, w.id,
                w.short_code, w.path, tw.branch, tw.base_commit, tw.worktree_mode,
                tw.depends_on_task_workspace_id, we.run_id
         FROM workspace_execution we
         JOIN execution_run er ON er.id = we.run_id AND er.status = 'running'
         JOIN task_workspace tw ON tw.id = we.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id
         JOIN task t ON t.id = tw.task_id
         WHERE t.lifecycle_state IN ('ready', 'in_progress')
           AND we.status IN ('pending', 'running')
           AND NOT EXISTS (SELECT 1 FROM stage_execution s
                           WHERE s.workspace_execution_id = we.id AND s.status IN ({OPEN}))
         ORDER BY t.priority, t.created_at, t.rowid, tw.rowid"
    ))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                (
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, Option<String>>(12)?,
                    r.get::<_, String>(13)?,
                ),
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(
            |(
                track,
                current,
                project,
                task,
                task_key,
                tw,
                ws,
                (short, repo, b, base, m, dep, run),
            )| {
                Ok(Waiting {
                    track: track.parse()?,
                    current,
                    project: project.parse()?,
                    task: task.parse()?,
                    task_key,
                    tw: tw.parse()?,
                    workspace: ws.parse()?,
                    short,
                    repo,
                    branch: b,
                    base_commit: base,
                    mode: m.parse()?,
                    depends_on: dep,
                    run,
                })
            },
        )
        .collect()
}

/// The stage the track of `w` starts next, with its graph ([`executor::on_stage`]).
fn next_stage(c: &Connection, w: &Waiting) -> Result<Option<(Graph, Stage)>> {
    let (_, graph) = executor::track_graph(c, w.track)?;
    let stage = executor::on_stage(c, w.track, &graph)?;
    Ok(stage.map(|s| (graph, s)))
}

fn live_sql() -> String {
    LIVE.iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Asks you for every manual stage a waiting track has reached (its workspace dependency
/// done): a waiting attempt and an approval ([`gates::open`]); the first one moves its task
/// Ready → In Progress. Then withdraws stage approvals nobody waits for any more. Answers how
/// many stages it opened.
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn open_gates(c: &Connection, at: UnixMs) -> Result<(usize, Vec<Change>)> {
    let (mut opened, mut changes) = (0, Vec::new());
    for w in waiting(c)? {
        // A track whose workflow can't be read is blocked by [`staff`].
        let Ok(next) = next_stage(c, &w) else {
            continue;
        };
        if let Some(dep) = &w.depends_on {
            let done: bool = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM workspace_execution
                                WHERE run_id = ?1 AND task_workspace_id = ?2 AND status = 'done')",
                params![w.run, dep],
                |r| r.get(0),
            )?;
            if !done {
                continue;
            }
        }
        let Some((graph, stage)) = next else {
            continue;
        };
        if stage.mode != ExecutionMode::Manual {
            continue;
        }
        let place = gates::At {
            project: w.project,
            task: w.task,
            task_key: &w.task_key,
            workspace: &w.short,
        };
        changes.extend(gates::open(c, w.track, &graph, &stage, &place, at)?);
        changes.extend(started(c, w.project, w.task, &stage.key, at)?);
        opened += 1;
    }
    changes.extend(gates::withdraw(c, at)?);
    Ok((opened, changes))
}

/// Blocks every waiting track whose next stage has nobody to run it, after filling in the
/// project's default agents once more (one may have been added since the run opened).
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn staff(c: &Connection, at: UnixMs) -> Result<(usize, Vec<Change>)> {
    let (mut blocked, mut changes) = (0, Vec::new());
    for w in waiting(c)? {
        let next = match next_stage(c, &w) {
            Ok(next) => next,
            Err(e) => {
                let why = format!("its workflow in {} can't be read: {e:#}", w.short);
                changes.extend(started(c, w.project, w.task, "its workflow", at)?);
                let node = w.current.as_deref().unwrap_or_default();
                changes.extend(executor::block_track(c, w.track, node, &why, at)?);
                blocked += 1;
                continue;
            }
        };
        let Some((graph, stage)) = next else {
            continue;
        };
        let role = graph.role_of(&stage.key);
        if stage.mode == ExecutionMode::Manual || team::agent_for(c, w.tw, role)?.is_some() {
            continue;
        }
        team::fill(c, w.tw, &graph, at)?;
        if team::agent_for(c, w.tw, role)?.is_some() {
            continue;
        }
        changes.extend(started(c, w.project, w.task, &stage.key, at)?);
        let why = format!(
            "nobody can run {} in {}: there is no active {} agent",
            stage.name,
            w.short,
            super::brief::role_name(role.unwrap_or("planner")),
        );
        changes.extend(executor::block_track(c, w.track, &stage.key, &why, at)?);
        blocked += 1;
    }
    Ok((blocked, changes))
}

/// The stages to start now, within every limit (see the module docs), in priority order.
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn picks(c: &Connection) -> Result<Vec<Pick>> {
    let max = global_int(c, "automation.max_active_stages")?;
    let mut active: i64 = c.query_row(
        &format!(
            "SELECT count(*) FROM stage_execution s
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             JOIN execution_run er ON er.id = we.run_id AND er.status = 'running'
             WHERE s.status IN ({OPEN})"
        ),
        [],
        |r| r.get(0),
    )?;
    // Agents' live sessions and their limits.
    let mut load: HashMap<String, i64> = {
        let mut stmt = c.prepare(&format!(
            "SELECT agent_id, count(*) FROM agent_session WHERE status IN ({}) GROUP BY agent_id",
            live_sql()
        ))?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut picks = Vec::new();
    let mut scopes: HashSet<Scope> = HashSet::new();
    for w in waiting(c)? {
        if active >= max {
            break;
        }
        // The workspace dependency: the track it depends on, in this run, is done.
        if let Some(dep) = &w.depends_on {
            let done: bool = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM workspace_execution
                                WHERE run_id = ?1 AND task_workspace_id = ?2 AND status = 'done')",
                params![w.run, dep],
                |r| r.get(0),
            )?;
            if !done {
                continue;
            }
        }
        let Ok(Some((graph, stage))) = next_stage(c, &w) else {
            continue;
        };
        if stage.mode == ExecutionMode::Manual {
            continue;
        }
        // The parent integration stage waits for every track of the run.
        if parent::is_integration(&graph, &stage) && !parent::at_barrier(c, w.track, &w.run)? {
            continue;
        }
        let Some(team::Assigned {
            assignment,
            agent,
            code: agent_code,
        }) = team::agent_for(c, w.tw, graph.role_of(&stage.key))?
        else {
            continue;
        };
        let scope = Scope {
            task_id: w.task,
            task_workspace_id: w.tw,
            agent_id: agent,
        };
        let reuse = scope::live(c, scope)?.is_some() || scopes.contains(&scope);
        if !reuse {
            let limit: i64 = c.query_row(
                "SELECT max_concurrent_sessions FROM agent WHERE id = ?1",
                [agent.to_string()],
                |r| r.get(0),
            )?;
            let used = load.entry(agent.to_string()).or_insert(0);
            if *used >= limit {
                continue;
            }
            *used += 1;
            scopes.insert(scope);
        }
        active += 1;
        picks.push(Pick {
            track: w.track,
            stage: stage.key,
            agent,
            assignment,
            project: w.project,
            task: w.task,
            task_key: w.task_key,
            task_workspace: w.tw,
            workspace: w.workspace,
            short: w.short,
            repo: w.repo,
            branch: w.branch,
            base_commit: w.base_commit,
            mode: w.mode,
            agent_code,
            reuse,
        });
    }
    Ok(picks)
}

/// The session a pick runs in, at `path` on `branch`.
pub(crate) fn session_for(p: &Pick, path: String, branch: String) -> NewSession {
    NewSession {
        assignment_id: Some(p.assignment),
        project_id: p.project,
        agent_id: p.agent,
        task_id: Some(p.task),
        task_workspace_id: Some(p.task_workspace),
        handle: format!("{}@{}.{}", p.agent_code, p.task_key, p.short),
        worktree_mode: p.mode,
        worktree_path: path,
        branch,
        cols: COLS,
        rows: ROWS,
        token_hash: String::new(),
    }
}

/// Starts `p`'s stage in the session `new` describes; the first stage of a task moves it Ready
/// → In Progress and stamps the run. `Ok(false)` when the stage was already started (a racing
/// pass or a restart).
///
/// # Errors
///
/// A database error, or a stage the executor refuses for another reason.
pub(crate) fn claim(
    c: &Connection,
    p: &Pick,
    new: &NewSession,
    afresh: bool,
    at: UnixMs,
) -> Result<(bool, Vec<Change>)> {
    // Checked again inside the write: the pick was read before the session opened.
    let open: bool = c.query_row(
        &format!(
            "SELECT EXISTS (SELECT 1 FROM stage_execution
                            WHERE workspace_execution_id = ?1 AND status IN ({OPEN}))"
        ),
        [p.track.to_string()],
        |r| r.get(0),
    )?;
    if open {
        return Ok((false, Vec::new()));
    }
    let (_, mut changes) = executor::start(c, p.track, &p.stage, p.agent, new, afresh, at)?;
    c.execute(
        "UPDATE execution_run SET started_at = ifnull(started_at, ?2)
         WHERE id = (SELECT run_id FROM workspace_execution WHERE id = ?1)",
        params![p.track.to_string(), at.as_millis()],
    )?;
    changes.extend(started(c, p.project, p.task, &p.stage, at)?);
    Ok((true, changes))
}

/// The first stage of a task (an agent's or a manual one) moves it Ready → In Progress.
fn started(
    c: &Connection,
    project: ProjectId,
    task: TaskId,
    stage: &str,
    at: UnixMs,
) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    if let Some(mut flow) = task_flow::flow(c, task)?
        && flow.lifecycle_state == LifecycleState::Ready
    {
        let guards = Guards {
            dependencies_done: true,
        };
        let to = lifecycle::transition(flow.lifecycle_state, LifecycleEvent::Start, &guards)
            .map_err(|e| anyhow!("{e}"))?;
        flow.lifecycle_state = to;
        task_flow::set_flow(c, task, &flow)?;
        repo::insert(
            c,
            TaskTransitionId::from_parts(at, random_u128()),
            &TaskTransition {
                task_id: task,
                from_state: Some(LifecycleState::Ready),
                to_state: to,
                event: LifecycleEvent::Start.as_str().to_owned(),
                actor_kind: TransitionActor::Scheduler,
                actor_id: None,
                reason: Some(format!("{stage} started")),
            },
        )?;
        c.execute(
            "UPDATE task SET started_at = ifnull(started_at, ?2) WHERE id = ?1",
            params![task.to_string(), at.as_millis()],
        )?;
        changes.push(Change {
            project_id: Some(project),
            entity_type: EntityType::Task,
            entity_id: task.to_string(),
            action: "task.lifecycle_changed",
            data: Some(json!({ "from": "ready", "to": to.as_str(), "reason": "scheduler" })),
        });
    }
    Ok(changes)
}

/// Makes the branch and checkout for a pick whose scope has no session, outside the lock.
fn checkout(layout: &Layout, p: &Pick) -> Result<(String, String)> {
    let repo = Path::new(&p.repo);
    tako_git::branch::create(repo, &p.branch, &p.base_commit)?;
    let c = worktree::prepare(
        layout,
        TaskRepo {
            repo,
            workspace: &p.short,
            key: &p.task_key,
            task_branch: &p.branch,
        },
    )?;
    Ok((c.path.display().to_string(), c.branch))
}

/// Opens or resumes the pick's session, then claims its stage.
fn launch(registry: &Arc<Registry>, layout: &Layout, p: &Pick) -> Result<bool> {
    let scope = Scope {
        task_id: p.task,
        task_workspace_id: p.task_workspace,
        agent_id: p.agent,
    };
    let live = scope::live(&command::lock(registry.db()), scope)?;
    let mut opened = None;
    // The CLI started again without its conversation.
    let mut afresh = false;
    let new = match live {
        Some(s) => {
            if !crate::session::lifecycle::is_live(s.data.status) {
                afresh = recovery::resume(registry, s.id, true)?
                    == recovery::Resumed::Started(Which::Launch);
            }
            session_for(p, s.data.worktree_path.clone(), s.data.branch.clone())
        }
        None => {
            // Looked at before every start: a CLI can go, or change its place, at any time.
            crate::commands::cli_there(&command::lock(registry.db()), p.agent)?;
            let (path, branch) = checkout(layout, p)?;
            let new = session_for(p, path, branch);
            opened = Some(registry.open(new.clone())?);
            new
        }
    };
    // Where the stage starts from, so its end can say which files it changed.
    let head = tako_git::branch::resolve(Path::new(&new.worktree_path), "HEAD").ok();
    let claimed = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let (claimed, changes) = claim(c, p, &new, afresh, now())?;
        if claimed {
            c.execute(
                "UPDATE stage_execution SET start_commit = ?3
                 WHERE workspace_execution_id = ?1 AND stage_key = ?2 AND status = 'running'",
                params![p.track.to_string(), p.stage, head],
            )?;
        }
        Ok((claimed, changes))
    });
    // A session nobody has a job for must not sit there with an empty prompt.
    if !matches!(claimed, Ok(true))
        && let Some(id) = opened
        && let Err(e) = registry.stop(id)
    {
        warn!(session = %id, "stopping an unused session failed: {e:#}");
    }
    claimed
}

/// Blocks the track of a pick whose session didn't open, and says why on the task.
fn refuse(registry: &Arc<Registry>, p: &Pick, why: &str) {
    let done = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let at = now();
        let mut changes = started(c, p.project, p.task, &p.stage, at)?;
        let why = format!("couldn't start {} for {}: {why}", p.agent_code, p.stage);
        changes.extend(executor::block_track(c, p.track, &p.stage, &why, at)?);
        Ok(((), changes))
    });
    if let Err(e) = done {
        warn!(task = %p.task_key, "blocking a task failed: {e:#}");
    }
}

/// One scheduler pass (see the module docs).
pub(crate) fn pass(registry: &Arc<Registry>, layout: &Layout) {
    match command::run(registry.db(), registry.events(), &DAEMON, |c| {
        open_runs(c, now())
    }) {
        Ok(opened) if !opened.is_empty() => info!(tasks = opened.len(), "runs opened"),
        Ok(_) => {}
        Err(e) => warn!("scheduler: opening runs failed: {e:#}"),
    }
    if let Err(e) = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        executor::expire(c, now())
    }) {
        warn!("scheduler: timing out stages failed: {e:#}");
    }
    match command::run(registry.db(), registry.events(), &DAEMON, |c| {
        open_gates(c, now())
    }) {
        Ok(n) if n > 0 => info!(stages = n, "manual stages wait for you"),
        Ok(_) => {}
        Err(e) => warn!("scheduler: opening manual stages failed: {e:#}"),
    }
    match command::run(registry.db(), registry.events(), &DAEMON, |c| {
        parent::pass(c, now())
    }) {
        Ok(done) if !done.is_empty() => info!(tasks = done.len(), "tasks entered delivery"),
        Ok(_) => {}
        Err(e) => warn!("scheduler: parent orchestration failed: {e:#}"),
    }
    watch::revive(registry);
    if let Err(e) = command::run(registry.db(), registry.events(), &DAEMON, watch::unwritten) {
        warn!("scheduler: checking unwritten tasks failed: {e:#}");
    }
    match command::run(registry.db(), registry.events(), &DAEMON, |c| {
        staff(c, now())
    }) {
        Ok(n) if n > 0 => warn!(tracks = n, "tracks blocked: no agent for their next stage"),
        Ok(_) => {}
        Err(e) => warn!("scheduler: staffing failed: {e:#}"),
    }
    let picks = match picks(&command::lock(registry.db())) {
        Ok(p) => p,
        Err(e) => {
            warn!("scheduler: listing stages failed: {e:#}");
            return;
        }
    };
    for p in picks {
        match launch(registry, layout, &p) {
            Ok(true) => info!(task = %p.task_key, stage = %p.stage, "stage started"),
            Ok(false) => {}
            Err(e) => {
                warn!(task = %p.task_key, stage = %p.stage, "starting a stage failed: {e:#}");
                refuse(registry, &p, &format!("{e:#}"));
            }
        }
    }
}
