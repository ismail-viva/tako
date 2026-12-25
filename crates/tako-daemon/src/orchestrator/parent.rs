//! Step 10.6, parent orchestration: what a task's tracks add up to.
//!
//! [`pass`] (run by the scheduler before it picks stages) keeps each running task's progress at
//! the weighted sum of its tracks (each track weighs its graph's required stages), and when
//! every track of a run is done it closes the run as succeeded and queues the task's delivery
//! (a pending `delivery_run` the delivery pipeline, step 10.7, takes from there). The task stays
//! In Progress through delivery; a blocked track has already blocked it (the executor).
//!
//! The parent integration stage: a track whose last stage is a Validate stage waits there until
//! every track of its run has reached its last stage (or is done), so the validation runs over
//! all workspaces' finished work. A track that waits for this one to finish first (its workspace
//! dependency, direct or through another) can't get there before it, so it isn't waited for: it
//! validates the whole when its own turn comes. [`at_barrier`] is that check; the scheduler
//! applies it.

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{
    DeliveryRunId, ExecutionRunId, TaskId, TaskTransitionId, WorkspaceExecutionId,
};
use tako_core::machine::Guards;
use tako_core::machine::lifecycle::{self, LifecycleEvent};
use tako_core::status::{DeliveryRunStatus, EntityType, TrackStatus, TransitionActor};
use tako_core::workflow::{Condition, END, Graph, Stage, StageType};
use tako_db::repo::execution::{DeliveryRun, WorkspaceExecution};
use tako_db::repo::task_flow::TaskTransition;
use tako_db::repo::{self, Record, task_flow};
use tracing::warn;

use super::executor;
use crate::command::Change;
use crate::lifecycle::random_u128;

/// A run's track as the parent sees it.
struct Track {
    id: String,
    status: TrackStatus,
    /// It is on its graph's last stage, or done.
    at_end: bool,
    progress: u32,
    graph: Graph,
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
            let (row, graph) = executor::track_graph(c, id.parse()?)?;
            Ok(Track {
                id,
                status: row.data.status,
                at_end: at_end(c, &row, &graph)?,
                progress: row.data.progress,
                graph,
            })
        })
        .collect()
}

/// A track's weight: its graph's required stages (at least 1).
fn weight(graph: &Graph) -> u64 {
    graph.stages.iter().filter(|s| !s.optional).count().max(1) as u64
}

/// Whether `node` is a last node of `graph`: when it passes, the workflow ends.
fn last(graph: &Graph, node: &str) -> bool {
    graph
        .next(node, &Condition::Pass)
        .is_some_and(|e| e.to == END)
}

/// Whether the track is on its graph's last stage, or done. In a last group that is its last
/// stage, once the ones before it are done.
fn at_end(c: &Connection, row: &Record<WorkspaceExecution>, graph: &Graph) -> Result<bool> {
    if row.data.status == TrackStatus::Done {
        return Ok(true);
    }
    let Some(node) = row.data.current_stage_key.as_deref() else {
        return Ok(false);
    };
    // The track waits on the group's key, or on one of its stages once that has started.
    let own = graph.node_of(node);
    if !last(graph, own) {
        return Ok(false);
    }
    let Some(group) = graph.group(own) else {
        return Ok(true);
    };
    let history = executor::counted(c, row.id, graph)?;
    let done = executor::done_in_group(graph, group, &history);
    let before = group.stages.split_last().map_or(&[][..], |(_, b)| b);
    Ok(before.iter().all(|k| done.contains(&k.as_str())))
}

/// Whether `stage` of `graph` is a parent integration stage: a Validate stage that is the
/// graph's last stage, on its own or at the end of the last group.
pub(crate) fn is_integration(graph: &Graph, stage: &Stage) -> bool {
    stage.stage_type == StageType::Validate
        && last(graph, graph.node_of(&stage.key))
        && graph
            .group_of(&stage.key)
            .is_none_or(|g| g.stages.last() == Some(&stage.key))
}

/// Whether every track of the run `run` that `track` can wait for has reached its last stage
/// (or is done), so its integration stage may start.
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn at_barrier(c: &Connection, track: WorkspaceExecutionId, run: &str) -> Result<bool> {
    let behind: Vec<String> = c
        .prepare_cached(
            "WITH RECURSIVE behind (tw) AS (
               SELECT task_workspace_id FROM workspace_execution WHERE id = ?1
               UNION
               SELECT tw.id FROM task_workspace tw
                 JOIN behind ON tw.depends_on_task_workspace_id = behind.tw)
             SELECT we.id FROM workspace_execution we JOIN behind ON behind.tw = we.task_workspace_id
             WHERE we.run_id = ?2",
        )?
        .query_map(params![track.to_string(), run], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(tracks(c, run)?
        .iter()
        .all(|t| t.at_end || behind.contains(&t.id)))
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
             WHERE er.status = 'running' ORDER BY er.rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut delivered, mut changes) = (Vec::new(), Vec::new());
    for (run, task, project) in runs {
        let task: TaskId = task.parse()?;
        let all = match tracks(c, &run) {
            Ok(all) => all,
            // The scheduler blocks that task; the others go on.
            Err(e) => {
                warn!(%task, "summing a run up failed: {e:#}");
                continue;
            }
        };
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

/// Moves a task's lifecycle by `event` with a transition row (Block remembers
/// the state it left). `None` when the event doesn't apply in the task's state.
///
/// # Errors
///
/// A database error.
pub(crate) fn move_task(
    c: &Connection,
    task: TaskId,
    event: LifecycleEvent,
    actor: TransitionActor,
    reason: &str,
    at: UnixMs,
) -> Result<Option<Change>> {
    let Some(mut flow) = task_flow::flow(c, task)? else {
        return Ok(None);
    };
    let from = flow.lifecycle_state;
    let guards = Guards {
        dependencies_done: true,
    };
    let Ok(to) = lifecycle::transition(from, event, &guards) else {
        return Ok(None);
    };
    flow.lifecycle_state = to;
    if event == LifecycleEvent::Block {
        flow.blocked_from_state = Some(from);
    }
    task_flow::set_flow(c, task, &flow)?;
    repo::insert(
        c,
        TaskTransitionId::from_parts(at, random_u128()),
        &TaskTransition {
            task_id: task,
            from_state: Some(from),
            to_state: to,
            event: event.as_str().to_owned(),
            actor_kind: actor,
            actor_id: None,
            reason: Some(reason.to_owned()),
        },
    )?;
    Ok(Some(Change {
        project_id: None,
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "task.lifecycle_changed",
        // Agents of the project read events: what a command printed stays in the transition.
        data: Some(json!({
            "from": from.as_str(),
            "to": to.as_str(),
            "reason": reason.lines().next().unwrap_or_default(),
        })),
    }))
}
