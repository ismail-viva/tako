//! `tako check pass|fail` (step 4.5): a tester or reviewer records a result on its task, in the
//! task's current iteration, with the acceptance criteria it checked. Turning a failure into fix
//! work items is the QA reactor's (phase 5); final verification is the daemon's own check.

use anyhow::{Result, anyhow};
use rusqlite::Connection;
use serde_json::{Value, json};
use tako_core::ids::{CheckRunId, SessionId, TaskId};
use tako_core::status::{CheckKind, CheckStatus, EntityType};
use tako_db::repo::{self, check_run::CheckRun, task::Task};
use tako_proto::approval::{CheckParams, CheckRef};
use tako_proto::rpc::{ErrorCode, ErrorObject};

use crate::auth::Identity;
use crate::command::Change;
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::executor;

fn bad(message: impl Into<String>) -> anyhow::Error {
    ErrorObject::new(ErrorCode::InvalidParams, message).into()
}

/// Records a check result for the caller's task.
///
/// # Errors
///
/// No task, a bad kind, an empty summary or criteria that aren't a JSON array.
pub(crate) fn check(
    c: &Connection,
    me: &Identity,
    p: &CheckParams,
) -> Result<(Value, Vec<Change>)> {
    let task_id: TaskId = me
        .task()?
        .parse()
        .map_err(|e| anyhow!("bad task id: {e}"))?;
    let kind: CheckKind = p
        .kind
        .parse()
        .map_err(|_| bad(format!("no check kind {:?}", p.kind)))?;
    if kind == CheckKind::FinalVerification {
        return Err(bad("final verification is Tako's own check"));
    }
    let summary = p.summary.trim();
    if summary.is_empty() {
        return Err(bad("a check needs a summary"));
    }
    let criteria = match &p.criteria {
        None => None,
        Some(v @ Value::Array(_)) => Some(v.to_string()),
        Some(_) => return Err(bad("criteria must be a JSON array")),
    };
    let task = repo::get::<Task>(c, task_id)?
        .ok_or_else(|| anyhow!("no task {task_id}"))?
        .data;
    let status = if p.passed {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    let session: SessionId = me
        .session_id
        .parse()
        .map_err(|e| anyhow!("bad session id: {e}"))?;
    let id = CheckRunId::from_parts(now(), random_u128());
    repo::insert(
        c,
        id,
        &CheckRun {
            task_id,
            iteration: task.iteration,
            work_item_id: None,
            kind,
            status,
            summary: summary.to_owned(),
            details: p.details.clone().filter(|d| !d.trim().is_empty()),
            criteria_json: criteria,
            session_id: Some(session),
            stage_execution_id: executor::running_for(c, session)?.map(|s| s.id),
        },
    )?;
    let change = Change {
        project_id: Some(task.project_id),
        entity_type: EntityType::CheckRun,
        entity_id: id.to_string(),
        action: if p.passed {
            "check_run.passed"
        } else {
            "check_run.failed"
        },
        data: Some(json!({
            "kind": kind.to_string(),
            "task": task.key.to_string(),
            "iteration": task.iteration,
        })),
    };
    let answer = CheckRef {
        check: id.to_string(),
        task: task.key.to_string(),
        iteration: task.iteration,
        status: status.to_string(),
    };
    Ok((serde_json::to_value(answer)?, vec![change]))
}
