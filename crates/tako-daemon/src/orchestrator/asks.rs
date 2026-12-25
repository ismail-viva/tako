//! What Tako itself asks you, besides stages that wait for you ([`super::gates`]) and merges
//! ([`super::pipeline`]): whether to start a written task, whether a plan is right, and how a
//! blocked task goes on. Each is an approval, so Needs you, its count, the notifications and
//! `tako approve` know them all alike.
//!
//! [`pass`] keeps the questions true to the tasks: every blocked task has one, however it came
//! to be blocked, and one that no longer matters is withdrawn. [`decided`] does what you said.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{ApprovalId, ProjectId, SessionId, TaskId};
use tako_core::machine::lifecycle::{LifecycleEvent, LifecycleState};
use tako_core::status::{ApprovalStatus, ApprovalType, EntityType, TransitionActor};
use tako_core::workflow::{ExecutionMode, Stage, StageType};
use tako_db::repo::approval::Approval;
use tako_db::repo::execution::StageExecution;
use tako_db::repo::{self, Record};
use tako_proto::setup::TaskRewriteParams;

use super::parent::move_task;
use super::{autonomy, checkup, control, executor, intake};
use crate::command::Change;
use crate::lifecycle::random_u128;

/// The longest title a reason gives a card; the rest is in its body.
const TITLE_MAX: usize = 110;

/// Asks you with an approval of Tako's own on `task`.
fn ask(
    c: &Connection,
    (project, task): (ProjectId, TaskId),
    ty: ApprovalType,
    title: String,
    body: Option<String>,
    at: UnixMs,
) -> Result<(ApprovalId, Change)> {
    let id = ApprovalId::from_parts(at, random_u128());
    repo::insert(
        c,
        id,
        &Approval {
            project_id: project,
            task_id: Some(task),
            requested_by_agent_id: None,
            approval_type: ty,
            title,
            body: body.filter(|b| !b.trim().is_empty()),
            options_json: None,
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: None,
        },
    )?;
    let change = Change {
        project_id: Some(project),
        entity_type: EntityType::Approval,
        entity_id: id.to_string(),
        action: "approval.created",
        data: Some(json!({ "type": ty.to_string() })),
    };
    Ok((id, change))
}

fn pending(c: &Connection, task: TaskId, ty: ApprovalType) -> Result<Vec<ApprovalId>> {
    let ids: Vec<String> = c
        .prepare_cached(
            "SELECT id FROM approval WHERE task_id = ?1 AND type = ?2 AND status = 'pending'",
        )?
        .query_map(params![task.to_string(), ty.as_str()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.iter().map(|i| Ok(i.parse()?)).collect()
}

/// Withdraws what is asked about whether `task` starts: it is written again.
///
/// # Errors
///
/// A database error.
pub(crate) fn forget_task(c: &Connection, task: TaskId, at: UnixMs) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    for id in pending(c, task, ApprovalType::Task)? {
        changes.extend(control::withdraw(c, id, at)?);
    }
    Ok(changes)
}

/// Asks you whether the written `task` starts, with its `questions` when it has some.
///
/// # Errors
///
/// A database error.
pub(crate) fn task(
    c: &Connection,
    project: ProjectId,
    task: TaskId,
    questions: &[String],
    at: UnixMs,
) -> Result<Vec<Change>> {
    let mut changes = forget_task(c, task, at)?;
    let (key, title, about): (String, String, Option<String>) = c.query_row(
        "SELECT key, title, description FROM task WHERE id = ?1",
        [task.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let head = if questions.is_empty() {
        format!("Start {key}? {title}")
    } else {
        format!("{key} has questions before it starts: {title}")
    };
    let mut body: Vec<String> = questions
        .iter()
        .map(|q| format!("- {}", q.trim()))
        .collect();
    if let Some(about) = about.filter(|a| !a.trim().is_empty()) {
        if !body.is_empty() {
            body.push(String::new());
        }
        body.push(about);
    }
    let body = Some(body.join("\n"));
    changes.push(ask(c, (project, task), ApprovalType::Task, head, body, at)?.1);
    Ok(changes)
}

/// Holds a track whose Plan stage just passed until you have seen the plan, where the task's
/// autonomy asks for that.
///
/// # Errors
///
/// A database error.
pub(crate) fn plan(
    c: &Connection,
    attempt: &Record<StageExecution>,
    stage: &Stage,
    summary: &str,
    at: UnixMs,
) -> Result<Vec<Change>> {
    if stage.stage_type != StageType::Plan || stage.mode == ExecutionMode::Manual {
        return Ok(Vec::new());
    }
    let track = attempt.data.workspace_execution_id.to_string();
    let (task, project, key, ws): (String, String, String, String) = c.query_row(
        "SELECT t.id, t.project_id, t.key, w.name FROM workspace_execution we
         JOIN task_workspace tw ON tw.id = we.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id JOIN task t ON t.id = tw.task_id
         WHERE we.id = ?1",
        [&track],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if !autonomy::gates(c, &task)?.plan {
        return Ok(Vec::new());
    }
    // Only when something is built from it: a plan that ends the workflow has nothing to hold.
    let held = c.execute(
        "UPDATE workspace_execution SET status = 'waiting' WHERE id = ?1 AND status = 'running'",
        [&track],
    )?;
    if held == 0 {
        return Ok(Vec::new());
    }
    let (id, change) = ask(
        c,
        (project.parse()?, task.parse()?),
        ApprovalType::Plan,
        format!("Approve the plan for {key} in {ws}?"),
        Some(summary.to_owned()),
        at,
    )?;
    c.execute(
        "UPDATE approval SET stage_execution_id = ?2 WHERE id = ?1",
        params![id.to_string(), attempt.id.to_string()],
    )?;
    Ok(vec![change])
}

/// Splits why a task is blocked into a card's title and body.
fn headline(key: &str, reason: &str) -> (String, String) {
    let first = reason.lines().next().unwrap_or_default().trim();
    let mut short: String = first.chars().take(TITLE_MAX).collect();
    let cut = short.chars().count() < first.chars().count();
    if cut {
        short.push('…');
    }
    let rest = if cut {
        reason
    } else {
        reason.split_once('\n').map_or("", |(_, r)| r)
    };
    (format!("{key} is stuck: {short}"), rest.trim().to_owned())
}

/// Asks about every blocked task and withdraws what no longer matters (see the module docs).
///
/// # Errors
///
/// A database error.
pub(crate) fn pass(c: &Connection, at: UnixMs) -> Result<((), Vec<Change>)> {
    let stuck: Vec<(String, String, String, Option<String>)> = c
        .prepare_cached(
            "SELECT t.id, t.project_id, t.key,
               (SELECT x.reason FROM task_transition x WHERE x.task_id = t.id
                  AND x.to_state = 'blocked' ORDER BY x.created_at DESC, x.rowid DESC LIMIT 1)
             FROM task t WHERE t.lifecycle_state = 'blocked'
               AND NOT EXISTS (SELECT 1 FROM approval a WHERE a.task_id = t.id
                               AND a.type = 'problem' AND a.status = 'pending')
             ORDER BY t.rowid",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut changes = Vec::new();
    for (task, project, key, reason) in stuck {
        let reason = reason.unwrap_or_else(|| "it was blocked".to_owned());
        let (title, body) = headline(&key, &reason);
        let whose = (project.parse()?, task.parse()?);
        changes.push(ask(c, whose, ApprovalType::Problem, title, Some(body), at)?.1);
    }
    let over: Vec<String> = c
        .prepare_cached(
            "SELECT a.id FROM approval a JOIN task t ON t.id = a.task_id
             LEFT JOIN stage_execution s ON s.id = a.stage_execution_id
             LEFT JOIN workspace_execution we ON we.id = s.workspace_execution_id
             LEFT JOIN execution_run r ON r.id = we.run_id
             WHERE a.status = 'pending' AND (
               (a.type = 'problem' AND t.lifecycle_state <> 'blocked')
               OR (a.type = 'task' AND t.lifecycle_state NOT IN ('inbox', 'backlog'))
               OR (a.type = 'plan' AND (ifnull(we.status, '') <> 'waiting'
                                        OR ifnull(r.status, '') <> 'running')))
             ORDER BY a.rowid",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for id in over {
        changes.extend(control::withdraw(c, id.parse()?, at)?);
    }
    for id in checkup::settled(c)? {
        changes.extend(control::withdraw(c, id, at)?);
    }
    Ok(((), changes))
}

/// What is left to do once your decision is written: git, processes and terminals can't be
/// touched inside the transaction.
#[derive(Debug, Default)]
pub(crate) struct After {
    /// Sessions whose process ends.
    pub(crate) kill: Vec<SessionId>,
    /// A task to write again.
    pub(crate) rewrite: Option<intake::Asked>,
}

/// Does what you decided on a task, plan or problem (its approval `id` is written already).
///
/// # Errors
///
/// When the task moved on meanwhile, or a write fails.
pub(crate) fn decided(
    c: &Connection,
    id: ApprovalId,
    a: &Approval,
    at: UnixMs,
) -> Result<(After, Vec<Change>)> {
    use ApprovalStatus as S;
    let mut after = After::default();
    let Some(task) = a.task_id else {
        return Ok((after, Vec::new()));
    };
    let name = task.to_string();
    let note = a.decision_note.as_deref().unwrap_or_default();
    let changes = match (a.approval_type, a.status) {
        (ApprovalType::Problem, S::Approved) => control::retry(c, &name, None, at)?.1,
        (ApprovalType::Problem, S::ChangesRequested) => control::send_back(c, &name, note, at)?.1,
        (ApprovalType::Problem, S::Rejected) => {
            let ((_, kill), changes) = control::cancel_named(c, &name, at)?;
            after.kill = kill;
            changes
        }
        (ApprovalType::Task, S::Approved) => start(c, task, at)?,
        (ApprovalType::Task, S::Rejected) => {
            let ((_, kill), changes) = control::cancel_named(c, &name, at)?;
            after.kill = kill;
            changes
        }
        (ApprovalType::Task, S::ChangesRequested) => {
            let p = TaskRewriteParams {
                id: name,
                mode: None,
                note: Some(note.to_owned()),
            };
            let (asked, changes) = intake::rewrite(c, &p)?;
            after.rewrite = Some(asked);
            changes
        }
        (ApprovalType::Plan, S::Approved) => {
            let (track, _) = planned(c, id)?;
            c.execute(
                "UPDATE workspace_execution SET status = 'running'
                 WHERE id = ?1 AND status = 'waiting'",
                [&track],
            )?;
            vec![plan_change(a, task, "track.resumed")]
        }
        (ApprovalType::Plan, S::ChangesRequested) => {
            let (track, stage) = planned(c, id)?;
            executor::reopen(c, track.parse()?, &stage, note, at)?;
            vec![plan_change(a, task, "track.resumed")]
        }
        _ => Vec::new(),
    };
    Ok((after, changes))
}

fn plan_change(a: &Approval, task: TaskId, action: &'static str) -> Change {
    Change {
        project_id: Some(a.project_id),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action,
        data: Some(json!({ "plan": a.status.to_string() })),
    }
}

/// The track and stage a plan's approval is about, checked to still wait for it.
fn planned(c: &Connection, id: ApprovalId) -> Result<(String, String)> {
    let row: Option<(String, String, String)> = c
        .query_row(
            "SELECT we.id, s.stage_key, we.status FROM approval a
             JOIN stage_execution s ON s.id = a.stage_execution_id
             JOIN workspace_execution we ON we.id = s.workspace_execution_id WHERE a.id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    match row {
        Some((track, stage, status)) if status == "waiting" => Ok((track, stage)),
        _ => bail!("this plan isn't waiting for you any more"),
    }
}

/// Your yes to a written task: it goes to Ready, and its open questions count as answered.
fn start(c: &Connection, task: TaskId, at: UnixMs) -> Result<Vec<Change>> {
    let state: String = c.query_row(
        "SELECT lifecycle_state FROM task WHERE id = ?1",
        [task.to_string()],
        |r| r.get(0),
    )?;
    let change = move_task(
        c,
        task,
        LifecycleEvent::Approve,
        TransitionActor::Human,
        "you approved it",
        at,
    )?
    .ok_or_else(|| {
        let state = state
            .parse::<LifecycleState>()
            .map_or(state.clone(), |s| s.title().to_owned());
        anyhow!("the task can't start from {state}")
    })?;
    c.execute(
        "UPDATE task SET needs_answer = 0 WHERE id = ?1",
        [task.to_string()],
    )?;
    Ok(vec![change])
}
