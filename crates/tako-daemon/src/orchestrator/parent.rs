//! Step 10.6, parent orchestration: what a workflow-engine task's tracks add up to.
//!
//! [`pass`] (run by the scheduler before it picks stages) keeps each running task's progress at
//! the weighted sum of its tracks (each track weighs its graph's required stages), and when
//! every track of a run is done it closes the run as succeeded and queues the task's delivery
//! (a pending `delivery_run` the delivery pipeline, step 10.7, takes from there). The task stays
//! In Progress through delivery; a blocked track has already blocked it (the executor).
//!
//! The parent integration stage: a track whose last node is a Validate stage waits there until
//! every track of its run has reached its last node (or is done), so the validation runs over
//! all workspaces' finished work. [`at_barrier`] is that check; the scheduler applies it.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{DeliveryRunId, ExecutionRunId, TaskId, WorkspaceExecutionId};
use tako_core::status::{DeliveryRunStatus, EntityType, TrackStatus};
use tako_core::workflow::{Stage, StageType, WorkflowGraph};
use tako_db::repo::execution::DeliveryRun;
use tako_db::repo::{self, task_flow};

use super::executor;
use crate::command::Change;
use crate::lifecycle::random_u128;

/// A run's track as the parent sees it.
struct Track {
    status: TrackStatus,
    current: Option<String>,
    progress: u32,
    graph: WorkflowGraph,
}

fn tracks(c: &Connection, run: &str) -> Result<Vec<Track>> {
    let ids: Vec<String> = {
        let mut stmt =
            c.prepare("SELECT id FROM workspace_execution WHERE run_id = ?1 ORDER BY rowid")?;
        stmt.query_map([run], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    ids.into_iter()
        .map(|id| {
            let id: WorkspaceExecutionId = id.parse()?;
            let (row, graph) = executor::track_graph(c, id)?;
            Ok(Track {
                status: row.data.status,
                current: row.data.current_stage_key,
                progress: row.data.progress,
                graph,
            })
        })
        .collect()
}

/// A track's weight: its graph's required stages (at least 1).
fn weight(graph: &WorkflowGraph) -> u64 {
    graph.stages.iter().filter(|s| !s.optional).count().max(1) as u64
}

/// Whether the track is on its graph's last node, or done.
fn at_end(t: &Track) -> bool {
    t.status == TrackStatus::Done
        || (t.current.is_some() && t.current == t.graph.nodes().last().cloned())
}

/// Whether `stage` of `graph` is a parent integration stage: a Validate stage that is the
/// graph's last node.
pub(crate) fn is_integration(graph: &WorkflowGraph, stage: &Stage) -> bool {
    stage.stage_type == StageType::Validate
        && graph.group_of(&stage.key).is_none()
        && graph.nodes().last() == Some(&stage.key)
}

/// Whether every track of the run `run` has reached its last node (or is done), so an
/// integration stage may start.
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn at_barrier(c: &Connection, run: &str) -> Result<bool> {
    Ok(tracks(c, run)?.iter().all(at_end))
}

/// Updates task progress and closes finished runs into delivery (see the module docs).
/// Answers the tasks that entered delivery.
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn pass(c: &Connection, at: UnixMs) -> Result<(Vec<TaskId>, Vec<Change>)> {
    let runs: Vec<(String, String, String)> = {
        let mut stmt = c.prepare(
            "SELECT er.id, er.task_id, t.project_id FROM execution_run er
             JOIN task t ON t.id = er.task_id
             WHERE er.status = 'running' AND t.engine = 'workflow' ORDER BY er.rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut delivered, mut changes) = (Vec::new(), Vec::new());
    for (run, task, project) in runs {
        let task: TaskId = task.parse()?;
        let all = tracks(c, &run)?;
        if all.is_empty() {
            continue;
        }
        let total: u64 = all.iter().map(|t| weight(&t.graph)).sum();
        let sum: u64 = all
            .iter()
            .map(|t| weight(&t.graph) * u64::from(t.progress))
            .sum();
        let progress = u32::try_from(sum / total).unwrap_or(100);
        let Some(mut flow) = task_flow::flow(c, task)? else {
            continue;
        };
        if flow.progress != progress {
            flow.progress = progress;
            task_flow::set_flow(c, task, &flow)?;
            changes.push(Change {
                project_id: Some(project.parse()?),
                entity_type: EntityType::Task,
                entity_id: task.to_string(),
                action: "task.progress_changed",
                data: Some(json!({ "progress": progress })),
            });
        }
        if !all.iter().all(|t| t.status == TrackStatus::Done) {
            continue;
        }
        c.execute(
            "UPDATE execution_run SET status = 'succeeded', finished_at = ?2 WHERE id = ?1",
            params![run, at.as_millis()],
        )?;
        let delivery = DeliveryRunId::from_parts(at, random_u128());
        repo::insert(
            c,
            delivery,
            &DeliveryRun {
                task_id: task,
                run_id: Some(run.parse::<ExecutionRunId>()?),
                pipeline_json: "{}".to_owned(),
                status: DeliveryRunStatus::Pending,
                started_at: None,
                finished_at: None,
            },
        )?;
        changes.push(Change {
            project_id: Some(project.parse()?),
            entity_type: EntityType::Task,
            entity_id: task.to_string(),
            action: "run.succeeded",
            data: Some(json!({ "run": run, "delivery": delivery.to_string() })),
        });
        delivered.push(task);
    }
    Ok((delivered, changes))
}
