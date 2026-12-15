//! Execution health (step 5.3): stuck or failed work recovers without you.
//!
//! Each pass (run by the queue's loop, so it never races the assignment step) looks at every
//! session working on a planned or started task:
//!
//! - Progress signals: the agent's own commands on the task (`tako status`, work item changes,
//!   task updates), commits noted for the session, and terminal output. Output only keeps the
//!   session from counting as stalled; the other signals also reset the recovery ladder.
//! - A running or idle session with no signal for `automation.stall_minutes`, or a failed one,
//!   climbs the ladder: resume (failed: start it again; live: interrupt and nudge), then retry
//!   (a fresh start, the work item's attempt + 1), then, after `automation.max_retries`
//!   retries, reassign to another agent ranked by [`tako_core::ranking`] (a planning session is
//!   closed and the assignment step plans again with another planner).
//!
//! Then it keeps assignments and sessions in step: a closed assignment (the lead removed the
//! agent, or work was reassigned) closes its session and frees its items; a completed session
//! whose assignment has no open items closes the assignment as finished; a todo item whose
//! dependencies are all done gets one queued note to its agent; and every open assignment of a
//! started task without a session gets one (the lead added an agent).

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{AgentId, AssignmentId, ProjectId, SessionId, TaskId, WorkItemId};
use tako_core::machine::session::SessionEvent;
use tako_core::machine::work_item::WorkItemEvent;
use tako_core::machine::{self, Guards};
use tako_core::ranking::{self, Candidate};
use tako_core::status::{
    AgentRole, EntityType, MessageTarget, ProjectRole, SessionStatus, StatusChangeActor,
    StopReason, UnassignedReason, WorkItemStatus,
};
use tako_db::repo::agent::Agent;
use tako_db::repo::task::{Assignment, Task};
use tako_db::repo::work_item::WorkItem;
use tako_db::repo::{self, Record};
use tako_git::worktree::Layout;
use tracing::{info, warn};

use super::assign::{self, Planned};
use super::queue::setting;
use crate::command::{self, Actor, Change};
use crate::lifecycle::now;
use crate::messaging::send::{self, Target};
use crate::session::actor::Registry;
use crate::session::lifecycle::{self, Step};
use crate::session::recovery;

const DAEMON: Actor = Actor::daemon();

/// How often the queue's loop runs a pass when nothing else wakes it.
pub(crate) const TICK: Duration = Duration::from_secs(30);

/// Task statuses whose sessions are watched.
const WORKING: &str = "'planned', 'in_progress', 'testing', 'in_review', 'merging'";

/// The next rung of the ladder for a session in trouble.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    /// Start a failed session again, or interrupt and nudge a stalled one.
    Resume,
    /// Start the session fresh; its work item's attempt goes up by one.
    Retry,
    /// Give the work to another agent.
    Reassign,
}

/// What a pass knows about one watched session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Watched {
    pub(crate) id: SessionId,
    pub(crate) project: ProjectId,
    pub(crate) task: TaskId,
    pub(crate) agent: AgentId,
    pub(crate) assignment: Option<AssignmentId>,
    pub(crate) status: SessionStatus,
    /// The latest progress signal (or the session's creation).
    pub(crate) progress_at: UnixMs,
    /// The latest sign of life: progress, output, a start, or a health action.
    pub(crate) alive_at: UnixMs,
    /// Health actions since the latest progress signal.
    pub(crate) tries_since_progress: u32,
    /// Retries so far.
    pub(crate) retries: u32,
}

/// The rung for `w` at `now`, or `None` when it is fine.
#[must_use]
pub(crate) fn decide(
    w: &Watched,
    now: UnixMs,
    stall: Duration,
    max_retries: u32,
) -> Option<Action> {
    let stalled = matches!(w.status, SessionStatus::Running | SessionStatus::Idle)
        && now.saturating_duration_since(w.alive_at) >= stall;
    if !stalled && w.status != SessionStatus::Failed {
        return None;
    }
    Some(if w.tries_since_progress == 0 {
        Action::Resume
    } else if w.retries < max_retries {
        Action::Retry
    } else {
        Action::Reassign
    })
}

/// Every watched session with its signals.
///
/// # Errors
///
/// When a query fails.
pub(crate) fn watched(conn: &Connection) -> Result<Vec<Watched>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT s.id, s.project_id, s.task_id, s.agent_id, s.assignment_id, s.status,
           max(s.created_at, coalesce(s.started_at, 0), coalesce(s.last_output_at, 0)),
           max(s.created_at,
             coalesce((SELECT max(l.created_at) FROM activity_log l
               WHERE l.actor_type = 'agent' AND l.actor_id = s.agent_id
                 AND l.created_at >= s.created_at
                 AND ((l.entity_type = 'session' AND l.entity_id = s.id)
                   OR (l.entity_type = 'task' AND l.entity_id = s.task_id)
                   OR (l.entity_type = 'work_item' AND l.entity_id IN
                        (SELECT w.id FROM work_item w WHERE w.task_id = s.task_id)))), 0),
             coalesce((SELECT max(l.created_at) FROM activity_log l
               WHERE l.entity_type = 'task' AND l.entity_id = s.task_id
                 AND l.action = 'claim.commit_noted'
                 AND json_extract(l.data_json, '$.committer') = s.id), 0))
         FROM agent_session s JOIN task t ON t.id = s.task_id
         WHERE s.status IN ('running', 'idle', 'failed') AND t.status IN ({WORKING})
         ORDER BY s.rowid"
    ))?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for (id, project, task, agent, assignment, status, alive, progress) in rows {
        let id: SessionId = id.parse()?;
        let mut acts = conn.prepare_cached(
            "SELECT action, created_at FROM activity_log
             WHERE entity_type = 'session' AND entity_id = ?1
               AND action IN ('health.resumed', 'health.retried')",
        )?;
        let acts = acts
            .query_map([id.to_string()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let last_act = acts.iter().map(|(_, at)| *at).max().unwrap_or(0);
        let since = acts.iter().filter(|(_, at)| *at > progress).count();
        let retries = acts.iter().filter(|(a, _)| a == "health.retried").count();
        out.push(Watched {
            id,
            project: project.parse()?,
            task: task.parse()?,
            agent: agent.parse()?,
            assignment: assignment.map(|a| a.parse()).transpose()?,
            status: status.parse()?,
            progress_at: UnixMs::from_millis(progress),
            alive_at: UnixMs::from_millis(alive.max(progress).max(last_act)),
            tries_since_progress: u32::try_from(since).unwrap_or(u32::MAX),
            retries: u32::try_from(retries).unwrap_or(u32::MAX),
        });
    }
    Ok(out)
}

fn int_setting(conn: &Connection, project: ProjectId, key: &str, default: u64) -> u64 {
    setting(conn, project, key)
        .ok()
        .and_then(|v| v.as_u64())
        .unwrap_or(default)
}

/// One pass at `now`: the ladder for every session in trouble, then the bookkeeping.
pub(crate) fn pass(registry: &Arc<Registry>, layout: &Layout, now: UnixMs) {
    let todo: Vec<(Watched, Action)> = {
        let conn = command::lock(registry.db());
        match watched(&conn) {
            Ok(list) => list
                .into_iter()
                .filter_map(|w| {
                    let stall = int_setting(&conn, w.project, "automation.stall_minutes", 20);
                    let max = int_setting(&conn, w.project, "automation.max_retries", 2);
                    let stall = Duration::from_secs(stall.saturating_mul(60));
                    let max = u32::try_from(max).unwrap_or(u32::MAX);
                    decide(&w, now, stall, max).map(|a| (w, a))
                })
                .collect(),
            Err(e) => {
                warn!("health: reading sessions failed: {e:#}");
                Vec::new()
            }
        }
    };
    for (w, action) in todo {
        info!(session = %w.id, ?action, "health");
        let done = match action {
            Action::Resume => resume(registry, &w),
            Action::Retry => retry(registry, &w),
            Action::Reassign => reassign(registry, &w),
        };
        if let Err(e) = done {
            warn!(session = %w.id, ?action, "health: {e:#}");
        }
    }
    if let Err(e) = keep_in_step(registry, layout) {
        warn!("health: {e:#}");
    }
}

fn entry(w: &Watched, action: &'static str, data: serde_json::Value) -> Change {
    Change {
        project_id: Some(w.project),
        entity_type: EntityType::Session,
        entity_id: w.id.to_string(),
        action,
        data: Some(data),
    }
}

/// The nudge typed into a stalled session.
const NUDGE: &str = "Tako: no progress seen for a while. Carry on with your work item, run \
                     `tako status` to say where you are, or `tako work fail` if you can't go on.";

fn resume(registry: &Arc<Registry>, w: &Watched) -> Result<()> {
    command::run(registry.db(), registry.events(), &DAEMON, |_| {
        Ok((
            (),
            vec![entry(
                w,
                "health.resumed",
                json!({ "from": w.status.to_string() }),
            )],
        ))
    })?;
    if w.status == SessionStatus::Failed {
        recovery::resume(registry, w.id, true)?;
    } else {
        // Not every CLI has interrupt keys; the nudge still goes.
        if let Err(e) = registry.interrupt(w.id) {
            info!(session = %w.id, "no interrupt: {e:#}");
        }
        registry.enqueue(w.id, NUDGE.to_owned())?;
    }
    Ok(())
}

/// Ends a session's process for good or for a fresh start, inside a transaction: live ones
/// stop (from starting they fail). Returns whether a process should be killed.
fn halt(c: &Connection, id: SessionId, why: &str) -> Result<(bool, Vec<Change>)> {
    let status = repo::get::<tako_db::repo::session::AgentSession>(c, id)?
        .ok_or_else(|| anyhow!("no session {id}"))?
        .data
        .status;
    let event = match status {
        SessionStatus::Starting => SessionEvent::Crash,
        SessionStatus::Running | SessionStatus::Idle | SessionStatus::WaitingApproval => {
            SessionEvent::Stop
        }
        _ => return Ok((false, Vec::new())),
    };
    let step = Step::new(event, StatusChangeActor::Daemon, why).stop_reason(StopReason::Error);
    Ok((true, lifecycle::transition(c, id, &step, now())?.1))
}

pub(crate) fn short(c: &Connection, item: WorkItemId) -> Result<String> {
    let n: i64 = c.query_row(
        "SELECT rowid FROM work_item WHERE id = ?1",
        [item.to_string()],
        |r| r.get(0),
    )?;
    Ok(format!("w{n}"))
}

/// Moves a work item through its table and records it.
fn move_item(
    c: &Connection,
    project: ProjectId,
    item: &mut Record<WorkItem>,
    event: WorkItemEvent,
    guards: &Guards,
) -> Result<Change> {
    let from = item.data.status;
    let to = machine::work_item::transition(from, event, guards)?;
    item.data.status = to;
    match event {
        WorkItemEvent::Fail => item.data.finished_at = Some(now()),
        WorkItemEvent::Retry | WorkItemEvent::Reassign => {
            item.data.started_at = None;
            item.data.finished_at = None;
        }
        _ => {}
    }
    if event == WorkItemEvent::Retry {
        item.data.attempt += 1;
    }
    repo::update(c, item.id, &item.data)?;
    Ok(Change {
        project_id: Some(project),
        entity_type: EntityType::WorkItem,
        entity_id: item.id.to_string(),
        action: "work_item.status_changed",
        data: Some(json!({
            "work": short(c, item.id)?, "event": event.as_str(), "from": from.to_string(),
            "to": to.to_string(), "attempt": item.data.attempt,
        })),
    })
}

fn items_of(c: &Connection, assignment: AssignmentId) -> Result<Vec<Record<WorkItem>>> {
    Ok(repo::list_by::<WorkItem>(c, "assignment_id", &assignment)?)
}

fn retry(registry: &Arc<Registry>, w: &Watched) -> Result<()> {
    let kill = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let mut changes = Vec::new();
        let mut attempts = Vec::new();
        if let Some(a) = w.assignment {
            let under = Guards::default();
            for mut item in items_of(c, a)? {
                if item.data.status == WorkItemStatus::InProgress {
                    changes.push(move_item(
                        c,
                        w.project,
                        &mut item,
                        WorkItemEvent::Fail,
                        &under,
                    )?);
                }
                if item.data.status == WorkItemStatus::Failed {
                    changes.push(move_item(
                        c,
                        w.project,
                        &mut item,
                        WorkItemEvent::Retry,
                        &under,
                    )?);
                    attempts
                        .push(json!({ "work": short(c, item.id)?, "attempt": item.data.attempt }));
                }
            }
        }
        let (kill, more) = halt(c, w.id, "retried by Tako")?;
        changes.extend(more);
        // A fresh conversation: no resume token.
        lifecycle::touch(c, w.id, |s| s.resume_token = None)?;
        changes.push(entry(
            w,
            "health.retried",
            json!({ "retry": w.retries + 1, "items": attempts }),
        ));
        Ok((kill, changes))
    })?;
    if kill {
        registry.kill(w.id);
    }
    recovery::resume(registry, w.id, true)?;
    Ok(())
}

/// Frees the open items of `from`: in progress or failed ones go back to todo; every one goes
/// to `to` (or to nobody).
fn release_items(
    c: &Connection,
    project: ProjectId,
    from: AssignmentId,
    to: Option<AssignmentId>,
) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let reassign = Guards {
        retries_at_limit: true,
        ..Guards::default()
    };
    for mut item in items_of(c, from)? {
        match item.data.status {
            WorkItemStatus::Done | WorkItemStatus::Cancelled | WorkItemStatus::Blocked => continue,
            WorkItemStatus::InProgress => {
                changes.push(move_item(
                    c,
                    project,
                    &mut item,
                    WorkItemEvent::Fail,
                    &reassign,
                )?);
                changes.push(move_item(
                    c,
                    project,
                    &mut item,
                    WorkItemEvent::Reassign,
                    &reassign,
                )?);
            }
            WorkItemStatus::Failed => {
                changes.push(move_item(
                    c,
                    project,
                    &mut item,
                    WorkItemEvent::Reassign,
                    &reassign,
                )?);
            }
            WorkItemStatus::Todo => {}
        }
        item.data.assignment_id = to;
        repo::update(c, item.id, &item.data)?;
    }
    Ok(changes)
}

fn code_name(c: &Connection, agent: AgentId) -> Result<String> {
    Ok(repo::get::<Agent>(c, agent)?
        .ok_or_else(|| anyhow!("no agent {agent}"))?
        .data
        .code_name
        .to_string())
}

fn task_change(
    task: TaskId,
    project: ProjectId,
    action: &'static str,
    data: serde_json::Value,
) -> Change {
    Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action,
        data: Some(data),
    }
}

/// The best other agent for assignment `a`'s role in its task workspace: not the one there
/// now, not one already in it, not one this work was taken from before.
fn successor(c: &Connection, w: &Watched, a: &Assignment) -> Result<Option<AgentId>> {
    let (ws_id, ws_text): (String, String) = c.query_row(
        "SELECT w.id, w.name || ' ' || w.short_code || ' ' || w.description
         FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id WHERE tw.id = ?1",
        [a.task_workspace_id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let taken: BTreeSet<AgentId> = {
        let mut stmt = c.prepare(
            "SELECT agent_id FROM task_workspace_agent WHERE task_workspace_id = ?1
               AND (unassigned_at IS NULL OR unassigned_reason IN ('reassigned', 'failed'))",
        )?;
        let rows = stmt
            .query_map([a.task_workspace_id.to_string()], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|s| s.parse())
            .collect::<Result<_, _>>()?
    };
    let task = repo::get::<Task>(c, w.task)?.ok_or_else(|| anyhow!("no task {}", w.task))?;
    let items: Vec<String> =
        repo::list_by::<WorkItem>(c, "task_workspace_id", &a.task_workspace_id)?
            .into_iter()
            .map(|r| r.data.title)
            .collect();
    let words = ranking::words(&format!(
        "{ws_text} {} {}",
        task.data.title,
        items.join(" ")
    ));
    let role = a.role.as_str();
    let load = assign::load(c)?;
    let cands: Vec<Candidate> = assign::candidates(
        c,
        w.project,
        Some(&ws_id),
        role.parse::<ProjectRole>()?,
        &load,
    )?
    .into_iter()
    .filter(|cand| !taken.contains(&cand.agent))
    .collect();
    Ok(
        ranking::rank(&cands, Some(role.parse::<AgentRole>()?), &words)
            .into_iter()
            .next()
            .map(|r| r.agent),
    )
}

fn reassign(registry: &Arc<Registry>, w: &Watched) -> Result<()> {
    let kill = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let mut changes = Vec::new();
        if let Some(old) = w.assignment {
            let mut row =
                repo::get::<Assignment>(c, old)?.ok_or_else(|| anyhow!("no assignment {old}"))?;
            let Some(next) = successor(c, w, &row.data)? else {
                // Said once per stall; the work waits until an agent has room.
                let said: bool = c
                    .query_row(
                        "SELECT 1 FROM activity_log WHERE entity_type = 'session'
                           AND entity_id = ?1 AND action = 'health.reassign_waiting'
                           AND created_at >= ?2",
                        params![w.id.to_string(), w.alive_at.as_millis()],
                        |_| Ok(true),
                    )
                    .optional()?
                    .unwrap_or(false);
                if !said {
                    changes.push(entry(
                        w,
                        "health.reassign_waiting",
                        json!({ "reason": "no agent with room" }),
                    ));
                }
                return Ok((false, changes));
            };
            row.data.unassigned_at = Some(now());
            row.data.unassigned_reason = Some(UnassignedReason::Reassigned);
            repo::update(c, old, &row.data)?;
            let new = assign::assign(
                c,
                row.data.task_workspace_id,
                next,
                row.data.role,
                row.data.is_lead,
            )?;
            if row.data.is_lead {
                let mut task = repo::get::<Task>(c, w.task)?.ok_or_else(|| anyhow!("no task"))?;
                task.data.lead_agent_id = Some(next);
                repo::update(c, w.task, &task.data)?;
            }
            changes.extend(release_items(c, w.project, old, Some(new))?);
            let (from, to) = (code_name(c, row.data.agent_id)?, code_name(c, next)?);
            changes.push(task_change(
                w.task,
                w.project,
                "task.agent_unassigned",
                json!({
                    "agent": from, "reason": UnassignedReason::Reassigned.to_string(),
                }),
            ));
            changes.push(task_change(
                w.task,
                w.project,
                "task.agent_assigned",
                json!({
                    "agent": to, "role": row.data.role.to_string(), "lead": row.data.is_lead,
                }),
            ));
            changes.push(entry(
                w,
                "health.reassigned",
                json!({ "from": from, "to": to }),
            ));
        } else {
            changes.push(entry(w, "health.reassigned", json!({ "planning": true })));
        }
        let (kill, more) = close(c, w.id, "reassigned by Tako")?;
        changes.extend(more);
        Ok((kill, changes))
    })?;
    if kill {
        registry.kill(w.id);
    }
    Ok(())
}

/// Closes a session for good (its claims go too). Returns whether a process should be killed.
pub(crate) fn close(c: &Connection, id: SessionId, why: &str) -> Result<(bool, Vec<Change>)> {
    let (kill, mut changes) = halt(c, id, why)?;
    let step = Step::new(SessionEvent::Unassign, StatusChangeActor::Daemon, why);
    changes.extend(lifecycle::transition(c, id, &step, now())?.1);
    crate::claims::release_all(c, id)?;
    Ok((kill, changes))
}

/// Closed assignments close their sessions and free their items; finished assignments close;
/// unblocked items get a note; started tasks get sessions for new assignments.
fn keep_in_step(registry: &Arc<Registry>, layout: &Layout) -> Result<()> {
    let kills = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let mut kills = Vec::new();
        let mut changes = Vec::new();
        // Sessions of closed assignments (a completed one keeps its row as it is).
        let gone: Vec<(String, String, String)> = {
            let mut stmt = c.prepare(
                "SELECT s.id, s.assignment_id, s.project_id FROM agent_session s
                 JOIN task_workspace_agent twa ON twa.id = s.assignment_id
                 WHERE twa.unassigned_at IS NOT NULL AND s.closed_at IS NULL
                   AND s.status <> 'completed'",
            )?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        for (s, _, _) in &gone {
            let id: SessionId = s.parse()?;
            let (kill, more) = close(c, id, "unassigned")?;
            changes.extend(more);
            if kill {
                kills.push(id);
            }
        }
        // Items still held by closed assignments go back to nobody.
        let held: Vec<(String, String)> = {
            let mut stmt = c.prepare(
                "SELECT DISTINCT twa.id, t.project_id FROM work_item w
                 JOIN task_workspace_agent twa ON twa.id = w.assignment_id
                 JOIN task t ON t.id = w.task_id
                 WHERE twa.unassigned_at IS NOT NULL
                   AND w.status IN ('todo', 'in_progress', 'failed')",
            )?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?
        };
        for (a, project) in held {
            changes.extend(release_items(c, project.parse()?, a.parse()?, None)?);
        }
        changes.extend(close_finished(c)?);
        changes.extend(note_unblocked(c)?);
        Ok((kills, changes))
    })?;
    for id in kills {
        registry.kill(id);
    }
    let started: Vec<Planned> = {
        let conn = command::lock(registry.db());
        let mut stmt = conn.prepare(
            "SELECT id, project_id, key FROM task WHERE status = 'in_progress' ORDER BY rowid",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(id, project, key)| {
                Ok(Planned {
                    id: id.parse()?,
                    project: project.parse()?,
                    key,
                })
            })
            .collect::<Result<_>>()?
    };
    for t in started {
        if let Err(e) = assign::staff(registry, layout, &t) {
            warn!(task = %t.key, "health: adding sessions failed: {e:#}");
        }
    }
    Ok(())
}

/// Open assignments whose session completed (`tako done`) and that hold no open items close as
/// finished.
fn close_finished(c: &Connection) -> Result<Vec<Change>> {
    let rows: Vec<(String, String, String, String)> = {
        let mut stmt = c.prepare(
            "SELECT twa.id, t.id, t.project_id, a.code_name FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id
             JOIN task t ON t.id = tw.task_id JOIN agent a ON a.id = twa.agent_id
             WHERE twa.unassigned_at IS NULL
               AND EXISTS (SELECT 1 FROM agent_session s WHERE s.assignment_id = twa.id
                           AND s.closed_at IS NULL AND s.status = 'completed')
               AND NOT EXISTS (SELECT 1 FROM work_item w WHERE w.assignment_id = twa.id
                               AND w.status IN ('todo', 'in_progress', 'blocked', 'failed'))",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut changes = Vec::new();
    for (a, task, project, code) in rows {
        let a: AssignmentId = a.parse()?;
        let mut row = repo::get::<Assignment>(c, a)?.ok_or_else(|| anyhow!("no assignment {a}"))?;
        row.data.unassigned_at = Some(now());
        row.data.unassigned_reason = Some(UnassignedReason::Finished);
        repo::update(c, a, &row.data)?;
        changes.push(task_change(
            task.parse()?,
            project.parse()?,
            "task.agent_unassigned",
            json!({
                "agent": code, "reason": UnassignedReason::Finished.to_string(),
            }),
        ));
    }
    Ok(changes)
}

/// A todo item ready to start and its agent's session.
struct Unblocked {
    item: String,
    number: i64,
    title: String,
    task: String,
    project: String,
    session: String,
    handle: String,
    code: String,
}

/// One queued note per todo item whose dependencies are now all done, to its agent's session.
fn note_unblocked(c: &Connection) -> Result<Vec<Change>> {
    let rows: Vec<Unblocked> = {
        let mut stmt = c.prepare(
            "SELECT w.id, w.rowid, w.title, t.id, t.project_id, s.id, s.handle, a.code_name
             FROM work_item w JOIN task t ON t.id = w.task_id
             JOIN agent_session s ON s.assignment_id = w.assignment_id
               AND s.status IN ('starting', 'running', 'idle', 'waiting_approval')
             JOIN agent a ON a.id = s.agent_id
             WHERE w.status = 'todo'
               AND EXISTS (SELECT 1 FROM work_item_dependency d WHERE d.work_item_id = w.id)
               AND NOT EXISTS (SELECT 1 FROM work_item_dependency d
                               JOIN work_item x ON x.id = d.depends_on_work_item_id
                               WHERE d.work_item_id = w.id AND x.status <> 'done')
               AND NOT EXISTS (SELECT 1 FROM activity_log l WHERE l.entity_type = 'work_item'
                               AND l.entity_id = w.id AND l.action = 'work_item.unblocked')",
        )?;
        stmt.query_map([], |r| {
            Ok(Unblocked {
                item: r.get(0)?,
                number: r.get(1)?,
                title: r.get(2)?,
                task: r.get(3)?,
                project: r.get(4)?,
                session: r.get(5)?,
                handle: r.get(6)?,
                code: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut changes = Vec::new();
    for u in rows {
        let Unblocked {
            item,
            number: n,
            title,
            task,
            project,
            session,
            handle,
            code,
        } = u;
        let project: ProjectId = project.parse()?;
        let target = Target {
            kind: MessageTarget::Agent,
            to_ref: Some(code),
            sessions: vec![(session.parse()?, handle)],
        };
        let body = format!(
            "Tako: w{n} \"{title}\" is unblocked; everything it waits on is done. \
             Start it with `tako work start w{n}`."
        );
        let (_, more) = send::post(
            c,
            project,
            Some(task.parse()?),
            None,
            &target,
            &body,
            false,
            None,
        )?;
        changes.extend(more);
        changes.push(Change {
            project_id: Some(project),
            entity_type: EntityType::WorkItem,
            entity_id: item,
            action: "work_item.unblocked",
            data: Some(json!({ "work": format!("w{n}") })),
        });
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const MIN: i64 = 60_000;

    fn w(status: SessionStatus, alive_min: i64, tries: u32, retries: u32) -> Watched {
        Watched {
            id: SessionId::from_parts(UnixMs::from_millis(1), 1),
            project: ProjectId::from_parts(UnixMs::from_millis(1), 2),
            task: TaskId::from_parts(UnixMs::from_millis(1), 3),
            agent: AgentId::from_parts(UnixMs::from_millis(1), 4),
            assignment: None,
            status,
            progress_at: UnixMs::from_millis(0),
            alive_at: UnixMs::from_millis(alive_min * MIN),
            tries_since_progress: tries,
            retries,
        }
    }

    /// Fake clock: every path of the ladder at stall_minutes 20, max_retries 2.
    #[test]
    fn the_ladder_on_a_fake_clock() {
        use Action::*;
        use SessionStatus::*;
        let stall = Duration::from_secs(20 * 60);
        let at = |min: i64| UnixMs::from_millis(min * MIN);
        let cases = [
            // (session, now in minutes, want)
            (w(Running, 0, 0, 0), 19, None),
            (w(Running, 0, 0, 0), 20, Some(Resume)),
            (w(Idle, 0, 0, 0), 25, Some(Resume)),
            // Output after the nudge: still alive.
            (w(Running, 30, 1, 0), 40, None),
            (w(Running, 30, 1, 0), 50, Some(Retry)),
            (w(Idle, 60, 2, 1), 80, Some(Retry)),
            (w(Idle, 90, 3, 2), 110, Some(Reassign)),
            // Real progress since the last try starts the ladder again (retries stay counted).
            (w(Running, 90, 0, 2), 110, Some(Resume)),
            // Failed: no waiting.
            (w(Failed, 0, 0, 0), 0, Some(Resume)),
            (w(Failed, 0, 1, 0), 0, Some(Retry)),
            (w(Failed, 0, 3, 2), 0, Some(Reassign)),
            // Waiting on you, stopped, completed or interrupted: not health's.
            (w(WaitingApproval, 0, 0, 0), 500, None),
            (w(Stopped, 0, 0, 0), 500, None),
            (w(Completed, 0, 0, 0), 500, None),
            (w(Interrupted, 0, 0, 0), 500, None),
        ];
        for (session, now, want) in cases {
            assert_eq!(
                decide(&session, at(now), stall, 2),
                want,
                "{session:?} at {now}"
            );
        }
        // max_retries 0: straight from resume to reassign.
        assert_eq!(decide(&w(Failed, 0, 1, 0), at(0), stall, 0), Some(Reassign));
    }
}
