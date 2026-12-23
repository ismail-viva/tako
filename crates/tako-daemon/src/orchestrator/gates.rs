//! Manual stages: a Human Approval stage, or any stage set to manual, waits for you instead of
//! an agent.
//!
//! When a track reaches one, [`open`] (run by the scheduler's pass) opens its waiting attempt
//! ([`executor::open_manual`]) and asks you with one approval of type `work` linked to that
//! attempt (`approval.stage_execution_id`), so it shows in Needs you and in the Runs tab. Your
//! decision ends the attempt ([`executor::settle`]): approve passes the stage and the track
//! goes on; request changes or reject fail it, and the track retries it, follows its fail path
//! or blocks. You decide from Needs you (`approval.decide`, [`decided`]), from the Runs tab or
//! with `tako stage approve|reject` (`stage.action`, [`decide`]). An approval whose attempt
//! ended another way (retried, skipped, reassigned, its run superseded) is withdrawn
//! ([`withdraw`]).

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{ApprovalId, ProjectId, TaskId, WorkspaceExecutionId};
use tako_core::machine::approval::{self as machine, ApprovalEvent};
use tako_core::status::{ApprovalStatus, ApprovalType, EntityType, StageStatus};
use tako_core::workflow::{Stage, StageType, WorkflowGraph};
use tako_db::repo::approval::Approval;
use tako_db::repo::execution::StageExecution;
use tako_db::repo::{self, Record};

use super::executor;
use crate::command::Change;
use crate::lifecycle::random_u128;

/// Where the track waits: its task, project and the workspace's short code.
pub(crate) struct At<'a> {
    pub(crate) project: ProjectId,
    pub(crate) task: TaskId,
    pub(crate) task_key: &'a str,
    pub(crate) workspace: &'a str,
}

/// Opens `stage`'s waiting attempt on `track` and the approval that asks you for it.
///
/// # Errors
///
/// A database error.
pub(crate) fn open(
    c: &Connection,
    track: WorkspaceExecutionId,
    graph: &WorkflowGraph,
    stage: &Stage,
    at: &At<'_>,
    now: UnixMs,
) -> Result<Vec<Change>> {
    let attempt = executor::open_manual(c, track, graph, stage, now)?;
    let title = if stage.stage_type == StageType::HumanApproval {
        format!(
            "Approve {} on {} of {}",
            stage.name, at.workspace, at.task_key
        )
    } else {
        format!(
            "Finish {} on {} of {} by hand",
            stage.name, at.workspace, at.task_key
        )
    };
    let mut body: Vec<String> = Vec::new();
    if !stage.instructions.trim().is_empty() {
        body.push(stage.instructions.trim().to_owned());
    }
    if !stage.success_criteria.is_empty() {
        body.push("Done when:".to_owned());
        body.extend(stage.success_criteria.iter().map(|c| format!("- {c}")));
    }
    if !attempt.data.received.is_empty() {
        if !body.is_empty() {
            body.push(String::new());
        }
        body.push(attempt.data.received.clone());
    }
    let approval = ApprovalId::from_parts(now, random_u128());
    repo::insert(
        c,
        approval,
        &Approval {
            project_id: at.project,
            task_id: Some(at.task),
            requested_by_agent_id: None,
            approval_type: ApprovalType::Work,
            title,
            body: (!body.is_empty()).then(|| body.join("\n")),
            options_json: None,
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: None,
        },
    )?;
    c.execute(
        "UPDATE approval SET stage_execution_id = ?2 WHERE id = ?1",
        params![approval.to_string(), attempt.id.to_string()],
    )?;
    Ok(vec![
        Change {
            project_id: Some(at.project),
            entity_type: EntityType::Task,
            entity_id: at.task.to_string(),
            action: "stage.waiting",
            data: Some(json!({
                "stage": stage.key,
                "attempt": attempt.data.attempt,
                "workspace": at.workspace,
            })),
        },
        Change {
            project_id: Some(at.project),
            entity_type: EntityType::Approval,
            entity_id: approval.to_string(),
            action: "approval.created",
            data: Some(json!({ "type": ApprovalType::Work.to_string(), "stage": stage.key })),
        },
    ])
}

/// The waiting attempt `approval` asks about, if it is a stage's approval.
fn attempt_of(c: &Connection, approval: ApprovalId) -> Result<Option<Record<StageExecution>>> {
    let id: Option<String> = c
        .query_row(
            "SELECT stage_execution_id FROM approval WHERE id = ?1",
            [approval.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    match id {
        Some(id) => Ok(repo::get::<StageExecution>(c, id.parse()?)?),
        None => Ok(None),
    }
}

/// Your decision on `approval` (already written) ends its stage, if it asks about one that is
/// still waiting. Run it in the decision's transaction.
///
/// # Errors
///
/// A database error.
pub(crate) fn decided(
    c: &Connection,
    approval: ApprovalId,
    status: ApprovalStatus,
    note: Option<&str>,
    now: UnixMs,
) -> Result<Vec<Change>> {
    let Some(attempt) = attempt_of(c, approval)? else {
        return Ok(Vec::new());
    };
    if attempt.data.status != StageStatus::Waiting {
        return Ok(Vec::new());
    }
    let passed = match status {
        ApprovalStatus::Approved => true,
        ApprovalStatus::ChangesRequested | ApprovalStatus::Rejected => false,
        _ => return Ok(Vec::new()),
    };
    let text = note.map_or_else(|| default_text(passed).to_owned(), str::to_owned);
    Ok(executor::settle(c, attempt, passed, &text, now)?.1)
}

fn default_text(passed: bool) -> &'static str {
    if passed {
        "approved by you"
    } else {
        "rejected by you"
    }
}

/// `stage.action` approve or reject: decides the pending approval of `stage`'s waiting attempt
/// on `track` and ends the attempt.
///
/// # Errors
///
/// When the stage isn't waiting for you, or a write fails.
pub(crate) fn decide(
    c: &Connection,
    track: WorkspaceExecutionId,
    stage: &str,
    approve: bool,
    note: Option<&str>,
    now: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let attempt = repo::list_by::<StageExecution>(c, "workspace_execution_id", &track)?
        .into_iter()
        .filter(|s| s.data.stage_key == stage && s.data.status == StageStatus::Waiting)
        .max_by_key(|s| s.data.attempt)
        .ok_or_else(|| anyhow!("{stage} isn't waiting for you"))?;
    let pending: Option<String> = c
        .query_row(
            "SELECT id FROM approval WHERE stage_execution_id = ?1 AND status = 'pending'",
            [attempt.id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let mut changes = Vec::new();
    if let Some(id) = pending {
        let id: ApprovalId = id.parse()?;
        let mut row = repo::get::<Approval>(c, id)?.ok_or_else(|| anyhow!("no approval {id}"))?;
        let event = if approve {
            ApprovalEvent::Approve
        } else {
            ApprovalEvent::Reject
        };
        let to = machine::transition(row.data.approval_type, row.data.status, event)
            .map_err(|e| anyhow!("{e}"))?;
        row.data.status = to;
        row.data.decision_note = note.map(str::to_owned);
        row.data.decided_at = Some(now);
        repo::update(c, id, &row.data)?;
        changes.push(Change {
            project_id: Some(row.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: id.to_string(),
            action: "approval.decided",
            data: Some(
                json!({ "type": row.data.approval_type.to_string(), "status": to.to_string() }),
            ),
        });
    }
    let text = note.map_or_else(|| default_text(approve).to_owned(), str::to_owned);
    let (answer, more) = executor::settle(c, attempt, approve, &text, now)?;
    changes.extend(more);
    Ok((answer, changes))
}

/// Withdraws every pending stage approval whose attempt no longer waits (retried, skipped,
/// reassigned, or its run ended).
///
/// # Errors
///
/// A database error.
pub(crate) fn withdraw(c: &Connection, now: UnixMs) -> Result<Vec<Change>> {
    let ids: Vec<String> = c
        .prepare(
            "SELECT a.id FROM approval a JOIN stage_execution s ON s.id = a.stage_execution_id
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             JOIN execution_run r ON r.id = we.run_id
             WHERE a.status = 'pending' AND (s.status <> 'waiting' OR r.status <> 'running')
             ORDER BY a.rowid",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut changes = Vec::new();
    for id in ids {
        let id: ApprovalId = id.parse()?;
        let Some(mut row) = repo::get::<Approval>(c, id)? else {
            continue;
        };
        let Ok(to) = machine::transition(
            row.data.approval_type,
            row.data.status,
            ApprovalEvent::Cancel,
        ) else {
            bail!("approval {id} can't be withdrawn");
        };
        row.data.status = to;
        row.data.decided_at = Some(now);
        repo::update(c, id, &row.data)?;
        changes.push(Change {
            project_id: Some(row.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: id.to_string(),
            action: "approval.decided",
            data: Some(
                json!({ "type": row.data.approval_type.to_string(), "status": to.to_string() }),
            ),
        });
    }
    Ok(changes)
}
