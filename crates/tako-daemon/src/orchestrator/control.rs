//! What you do about a task that is under way: try again, send its work back, cancel it. Every
//! way in (Needs you, the task page, a notification, `tako approve|retry|cancel`) comes here.
//!
//! Work that is sent back goes on in the same run. Its tracks start again at their first Build
//! stage with what must change ([`executor::reopen`]), so nothing is analyzed twice and every
//! earlier attempt stays in the history. An action of yours gives the stages their tries back.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{
    AgentId, ApprovalId, DeliveryRunId, ProjectId, SessionId, TaskId, TaskWorkspaceId,
    WorkspaceExecutionId,
};
use tako_core::machine::approval::{self as machine, ApprovalEvent};
use tako_core::machine::lifecycle::{LifecycleEvent, LifecycleState, unblock_event};
use tako_core::status::{DeliveryRunStatus, EntityType, TransitionActor};
use tako_core::workflow::{ExecutionMode, Graph};
use tako_db::repo::approval::Approval;
use tako_db::repo::task::Task;
use tako_db::repo::{self, task_flow};

use super::parent::move_task;
use super::{delivery, executor, pipeline, queue, scheduler, team};
use crate::command::Change;

const YOU: TransitionActor = TransitionActor::Human;

/// A task by id or key: its id, key, project and lifecycle state.
///
/// # Errors
///
/// A database error, or no such task.
pub(crate) fn find(
    c: &Connection,
    name: &str,
) -> Result<(TaskId, String, ProjectId, LifecycleState)> {
    let (id, key, project, state): (String, String, String, String) = c
        .query_row(
            "SELECT id, key, project_id, lifecycle_state FROM task
             WHERE id = ?1 OR key = ?1 COLLATE NOCASE",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no task {name:?}"))?;
    Ok((id.parse()?, key, project.parse()?, state.parse()?))
}

/// The task's running run, if it has one.
fn running_run(c: &Connection, task: TaskId) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT id FROM execution_run WHERE task_id = ?1 AND status = 'running'
         ORDER BY rowid DESC LIMIT 1",
        [task.to_string()],
        |r| r.get(0),
    )
    .optional()?)
}

/// The task's newest run, over or not.
fn newest_run(c: &Connection, task: TaskId) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT id FROM execution_run WHERE task_id = ?1 ORDER BY rowid DESC LIMIT 1",
        [task.to_string()],
        |r| r.get(0),
    )
    .optional()?)
}

/// The task's newest delivery and where it stands.
fn newest_delivery(
    c: &Connection,
    task: TaskId,
) -> Result<Option<(DeliveryRunId, DeliveryRunStatus)>> {
    let row: Option<(String, String)> = c
        .query_row(
            "SELECT id, status FROM delivery_run WHERE task_id = ?1 ORDER BY rowid DESC LIMIT 1",
            [task.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    row.map(|(id, s)| Ok((id.parse()?, s.parse()?))).transpose()
}

fn tracks(c: &Connection, run: &str, blocked: bool) -> Result<Vec<WorkspaceExecutionId>> {
    let ids: Vec<String> = c
        .prepare_cached(
            "SELECT id FROM workspace_execution WHERE run_id = ?1
               AND (NOT ?2 OR status = 'blocked') ORDER BY rowid",
        )?
        .query_map(params![run, blocked], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.iter().map(|t| Ok(t.parse()?)).collect()
}

/// Where a track that is sent back starts again: its first Build stage, or the stage it stands
/// at when that comes before it; without a Build or Fix stage, its first stage an agent runs.
fn back_to(c: &Connection, track: WorkspaceExecutionId, graph: &Graph) -> Result<Option<String>> {
    let place = |key: &str| graph.stages.iter().position(|s| s.key == key);
    let auto = || {
        graph
            .stages
            .iter()
            .find(|s| s.mode != ExecutionMode::Manual)
    };
    let Some(work) = executor::rework_stage(graph).or_else(auto) else {
        return Ok(None);
    };
    // A track that is done stands nowhere.
    let on: bool = c.query_row(
        "SELECT current_stage_key IS NOT NULL FROM workspace_execution WHERE id = ?1",
        [track.to_string()],
        |r| r.get(0),
    )?;
    let here = if on {
        executor::on_stage(c, track, graph)?
    } else {
        None
    };
    let here = here.filter(|s| s.mode != ExecutionMode::Manual && place(&s.key) < place(&work.key));
    Ok(Some(here.map_or_else(|| work.key.clone(), |s| s.key)))
}

/// Sends every track of the task's newest run back to work with `note`, in that run: the merge
/// you asked changes to, or a delivery that failed. A delivery still open is cancelled.
///
/// # Errors
///
/// A database error.
pub(crate) fn rework(c: &Connection, task: TaskId, note: &str, at: UnixMs) -> Result<Vec<Change>> {
    let delivery = newest_delivery(c, task)?;
    if let Some((id, status)) = delivery
        && !matches!(
            status,
            DeliveryRunStatus::Done | DeliveryRunStatus::Failed | DeliveryRunStatus::Cancelled
        )
    {
        pipeline::end_run(c, id, DeliveryRunStatus::Cancelled, at)?;
    }
    let project: String = c.query_row(
        "SELECT project_id FROM task WHERE id = ?1",
        [task.to_string()],
        |r| r.get(0),
    )?;
    let mut changes: Vec<Change> = match newest_run(c, task)? {
        Some(run) => reopen_run(c, &run, &tracks(c, &run, false)?, note, true, at)?,
        // A delivery with no run of its own: a new run does the work.
        None => vec![scheduler::open_run(
            c,
            task,
            project.parse()?,
            Some("changes requested"),
            at,
        )?],
    };
    changes.extend(move_task(
        c,
        task,
        LifecycleEvent::RequestChanges,
        YOU,
        "changes requested",
        at,
    )?);
    changes.push(sent_back(project.parse()?, task, true));
    Ok(changes)
}

/// The note itself stays out: every agent of the project reads events.
fn sent_back(project: ProjectId, task: TaskId, yours: bool) -> Change {
    Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "task.sent_back",
        data: Some(json!({ "by_you": yours })),
    }
}

/// Takes `run` back to running with `all` of its tracks sent back.
fn reopen_run(
    c: &Connection,
    run: &str,
    all: &[WorkspaceExecutionId],
    note: &str,
    yours: bool,
    at: UnixMs,
) -> Result<Vec<Change>> {
    for track in all {
        let (_, graph) = executor::track_graph(c, *track)?;
        let Some(stage) = back_to(c, *track, &graph)? else {
            bail!("this workflow has no stage an agent could take the work back to");
        };
        executor::reopen(c, *track, &stage, note, at)?;
    }
    c.execute(
        "UPDATE execution_run SET status = 'running', finished_at = NULL,
             send_backs = CASE WHEN ?2 THEN 0 ELSE send_backs + 1 END WHERE id = ?1",
        params![run, yours],
    )?;
    Ok(Vec::new())
}

/// Sends one workspace's work back by itself after its merge failed, while the task's run has
/// send-backs left (`automation.send_backs`) and the workflow has a stage for it. `None` when it
/// is for you to say.
///
/// # Errors
///
/// A database error.
pub(crate) fn send_back_alone(
    c: &Connection,
    delivery: DeliveryRunId,
    tw: TaskWorkspaceId,
    note: &str,
    at: UnixMs,
) -> Result<Option<Vec<Change>>> {
    let found: Option<(String, String, String, i64, String)> = c
        .query_row(
            "SELECT r.id, r.task_id, t.project_id, r.send_backs, we.id
             FROM delivery_run d JOIN execution_run r ON r.id = d.run_id
             JOIN task t ON t.id = r.task_id
             JOIN workspace_execution we ON we.run_id = r.id AND we.task_workspace_id = ?2
             WHERE d.id = ?1",
            params![delivery.to_string(), tw.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((run, task, project, used, track)) = found else {
        return Ok(None);
    };
    let (task, project): (TaskId, ProjectId) = (task.parse()?, project.parse()?);
    let max = queue::setting(c, project, "automation.send_backs")?
        .as_i64()
        .unwrap_or(0);
    let track: WorkspaceExecutionId = track.parse()?;
    let (_, graph) = executor::track_graph(c, track)?;
    if used >= max || executor::rework_stage(&graph).is_none() {
        return Ok(None);
    }
    let mut changes = reopen_run(c, &run, &[track], note, false, at)?;
    changes.push(sent_back(project, task, false));
    Ok(Some(changes))
}

/// Takes a blocked task back to the state it was blocked in.
///
/// # Errors
///
/// A database error.
pub(crate) fn unblock(
    c: &Connection,
    task: TaskId,
    reason: &str,
    at: UnixMs,
) -> Result<Vec<Change>> {
    let Some(flow) = task_flow::flow(c, task)? else {
        return Ok(Vec::new());
    };
    if flow.lifecycle_state != LifecycleState::Blocked {
        return Ok(Vec::new());
    }
    let event = flow
        .blocked_from_state
        .and_then(unblock_event)
        .unwrap_or(LifecycleEvent::UnblockInProgress);
    Ok(move_task(c, task, event, YOU, reason, at)?
        .into_iter()
        .collect())
}

fn blocked(key: &str, state: LifecycleState) -> Result<()> {
    if state != LifecycleState::Blocked {
        bail!(
            "{key} isn't stuck (it is {})",
            state.as_str().replace('_', " ")
        );
    }
    Ok(())
}

/// Tries a blocked task again where it stopped: its blocked stages get their tries back, a
/// failed delivery goes on from the step that failed. With `other`, an agent's code name, that
/// agent takes the stages over; after a failed delivery it gets the work back to fix it.
///
/// # Errors
///
/// When the task isn't blocked, the agent isn't there, or a write fails.
pub(crate) fn retry(
    c: &Connection,
    name: &str,
    other: Option<&str>,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let (task, key, project, state) = find(c, name)?;
    blocked(&key, state)?;
    let other = other.map(|code| team::active(c, code)).transpose()?;
    let mut changes = Vec::new();
    if let Some(run) = running_run(c, task)? {
        for track in tracks(c, &run, true)? {
            let (_, graph) = executor::track_graph(c, track)?;
            let stage = executor::on_stage(c, track, &graph)?
                .ok_or_else(|| anyhow!("{key}'s workflow has no stage to start"))?;
            if let Some((agent, _)) = &other {
                hand_over(c, track, &graph, &stage.key, *agent, at)?;
            }
            executor::reopen(c, track, &stage.key, "", at)?;
        }
    } else if let (Some((agent, _)), Some(run)) = (&other, newest_run(c, task)?) {
        let why = why_blocked(c, task)?;
        for track in tracks(c, &run, false)? {
            let (_, graph) = executor::track_graph(c, track)?;
            if let Some(stage) = back_to(c, track, &graph)? {
                hand_over(c, track, &graph, &stage, *agent, at)?;
            }
        }
        changes = rework(c, task, &why, at)?;
    } else if let Some((id, DeliveryRunStatus::Failed)) = newest_delivery(c, task)? {
        pipeline::retry(c, id)?;
        c.execute(
            "UPDATE execution_run SET send_backs = 0
             WHERE id = (SELECT run_id FROM delivery_run WHERE id = ?1)",
            [id.to_string()],
        )?;
    }
    changes.extend(unblock(c, task, "you tried again", at)?);
    let mut data = json!({ "key": key });
    if let Some((_, name)) = &other {
        data["agent"] = json!(name);
    }
    changes.push(Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "task.retried",
        data: Some(data.clone()),
    });
    data["action"] = json!("retry");
    Ok((data, changes))
}

/// Gives the role that runs `stage` on `track`'s workspace to `agent`.
fn hand_over(
    c: &Connection,
    track: WorkspaceExecutionId,
    graph: &Graph,
    stage: &str,
    agent: AgentId,
    at: UnixMs,
) -> Result<()> {
    let tw: String = c.query_row(
        "SELECT task_workspace_id FROM workspace_execution WHERE id = ?1",
        [track.to_string()],
        |r| r.get(0),
    )?;
    let role = team::assignment_role(graph.role_of(stage));
    team::hand_over(c, &tw, role, agent, at)
}

/// Why the task was blocked last.
fn why_blocked(c: &Connection, task: TaskId) -> Result<String> {
    let why: Option<Option<String>> = c
        .query_row(
            "SELECT reason FROM task_transition WHERE task_id = ?1 AND to_state = 'blocked'
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
            [task.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(why
        .flatten()
        .unwrap_or_else(|| "The delivery failed.".to_owned()))
}

/// Sends a blocked task's work back to its developer with your note: the workspaces that are
/// stuck, or all of them when it was the delivery that failed.
///
/// # Errors
///
/// When the task isn't blocked, the note is empty, or a write fails.
pub(crate) fn send_back(
    c: &Connection,
    name: &str,
    note: &str,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let (task, key, project, state) = find(c, name)?;
    blocked(&key, state)?;
    let note = note.trim();
    if note.is_empty() {
        bail!("say what must change");
    }
    let mut changes = match running_run(c, task)? {
        Some(run) => {
            let stuck = tracks(c, &run, true)?;
            let mut changes = reopen_run(c, &run, &stuck, note, true, at)?;
            changes.push(sent_back(project, task, true));
            changes
        }
        None => rework(c, task, note, at)?,
    };
    changes.extend(unblock(c, task, "you sent it back", at)?);
    Ok((json!({ "key": key, "action": "send_back" }), changes))
}

/// Withdraws a pending approval nobody has to decide any more.
///
/// # Errors
///
/// A database error.
pub(crate) fn withdraw(c: &Connection, id: ApprovalId, at: UnixMs) -> Result<Option<Change>> {
    let Some(mut row) = repo::get::<Approval>(c, id)? else {
        return Ok(None);
    };
    let ty = row.data.approval_type;
    let Ok(to) = machine::transition(ty, row.data.status, ApprovalEvent::Cancel) else {
        return Ok(None);
    };
    row.data.status = to;
    row.data.decided_at = Some(at);
    repo::update(c, id, &row.data)?;
    Ok(Some(Change {
        project_id: Some(row.data.project_id),
        entity_type: EntityType::Approval,
        entity_id: id.to_string(),
        action: "approval.decided",
        data: Some(json!({ "type": ty.to_string(), "status": to.to_string() })),
    }))
}

/// Ends a task for good: its agents stop, its run and delivery end, what it asked is withdrawn
/// and it goes to the archive. Its branches and worktrees stay, so no work is lost. Answers the
/// sessions whose process should be killed.
///
/// # Errors
///
/// When its merge is landing this moment, the task is over already, or a write fails.
pub(crate) fn cancel(
    c: &Connection,
    task: TaskId,
    event: LifecycleEvent,
    why: &str,
    at: UnixMs,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let row = repo::get::<Task>(c, task)?.ok_or_else(|| anyhow!("no task {task}"))?;
    let key = &row.data.key;
    let id = task.to_string();
    let landing: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM delivery_step s JOIN delivery_run d ON d.id = s.delivery_run_id
           WHERE d.task_id = ?1 AND d.status = 'running' AND s.status = 'running'
             AND (s.step = 'deploy' OR s.detail_json ->> '$.landing' IS NOT NULL))",
        [&id],
        |r| r.get(0),
    )?;
    if landing {
        bail!("{key} is being merged or deployed this moment; try again in a bit");
    }
    let Some(moved) = move_task(c, task, event, YOU, why, at)? else {
        bail!("{key} is over already");
    };
    let mut changes = vec![moved];
    let tracks: Vec<String> = c
        .prepare_cached(
            "SELECT we.id FROM workspace_execution we JOIN execution_run r ON r.id = we.run_id
             WHERE r.task_id = ?1 AND r.status = 'running' AND we.status <> 'done'",
        )?
        .query_map([&id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for t in tracks {
        executor::cancel_open(c, t.parse()?, why, at)?;
        c.execute(
            "UPDATE workspace_execution SET status = 'cancelled', finished_at = ?2 WHERE id = ?1",
            params![t, at.as_millis()],
        )?;
    }
    c.execute(
        "UPDATE execution_run SET status = 'cancelled', finished_at = ?2
         WHERE task_id = ?1 AND status = 'running'",
        params![id, at.as_millis()],
    )?;
    c.execute(
        "UPDATE delivery_run SET status = 'cancelled', finished_at = ?2
         WHERE task_id = ?1 AND status IN ('pending', 'running', 'awaiting_approval')",
        params![id, at.as_millis()],
    )?;
    let asked: Vec<String> = c
        .prepare_cached("SELECT id FROM approval WHERE task_id = ?1 AND status = 'pending'")?
        .query_map([&id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for a in asked {
        changes.extend(withdraw(c, a.parse()?, at)?);
    }
    let (kill, more) = delivery::wind_down(c, &row, false)?;
    changes.extend(more);
    changes.push(Change {
        project_id: Some(row.data.project_id),
        entity_type: EntityType::Task,
        entity_id: id,
        action: "task.cancelled",
        data: Some(json!({ "key": key.to_string(), "reason": why })),
    });
    Ok((kill, changes))
}

/// What a cancel answers, and the sessions to close after it.
pub(crate) type Cancelled = (Value, Vec<SessionId>);

/// [`cancel`] by id or key, from wherever the task stands.
///
/// # Errors
///
/// As [`cancel`].
pub(crate) fn cancel_named(
    c: &Connection,
    name: &str,
    at: UnixMs,
) -> Result<(Cancelled, Vec<Change>)> {
    let (task, key, _, state) = find(c, name)?;
    let event = match state {
        LifecycleState::Inbox | LifecycleState::Backlog => LifecycleEvent::Reject,
        _ => LifecycleEvent::Cancel,
    };
    let (kill, changes) = cancel(c, task, event, "you cancelled it", at)?;
    Ok(((json!({ "key": key, "action": "cancel" }), kill), changes))
}
