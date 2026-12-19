//! Step 5.2, the queue: a `todo` task with `queued_at` starts when its project has a free slot
//! (`automation.max_parallel_tasks`) and every task it depends on is done. Due tasks go highest
//! priority first (0 is urgent), then oldest `queued_at`, and move to `planned` in one
//! transaction, so two passes can't overfill a project. [`run`] drives this and the assignment
//! steps in [`super::assign`] whenever a task, session or approval changes.
//!
//! A task holds its slot from `planned` until it is done, cancelled or archived; `blocked` and
//! `awaiting_approval` tasks keep theirs, so a task coming back never finds its slot taken.

use std::sync::Arc;

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::Value;
use tako_config::lookup::{self, Context};
use tako_core::ids::{ProjectId, TaskId};
use tako_core::machine::Guards;
use tako_core::machine::task::TaskEvent;
use tako_core::status::TaskStatus;
use tako_git::worktree::Layout;
use tokio::sync::broadcast::error::RecvError;
use tracing::{info, warn};

use crate::bus::{Bus, Event};
use crate::command::{self, Actor, Change};
use crate::session::actor::Registry;

/// Statuses that hold one of a project's slots.
pub(crate) const RUNNING: [TaskStatus; 7] = [
    TaskStatus::Planned,
    TaskStatus::InProgress,
    TaskStatus::Testing,
    TaskStatus::InReview,
    TaskStatus::AwaitingApproval,
    TaskStatus::Merging,
    TaskStatus::Blocked,
];

const DAEMON: Actor = Actor::daemon();

/// A project setting as JSON.
pub(crate) fn setting(conn: &Connection, project: ProjectId, key: &str) -> Result<Value> {
    let ctx = Context {
        project: Some(project),
        ..Context::default()
    };
    Ok(lookup::get(conn, key, ctx)?.value)
}

fn quoted(statuses: &[TaskStatus]) -> String {
    statuses
        .iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The tasks to plan now in `project`: as many as it has free slots, in queue order.
pub(crate) fn due(conn: &Connection, project: ProjectId) -> Result<Vec<TaskId>> {
    let max = setting(conn, project, "automation.max_parallel_tasks")?
        .as_i64()
        .unwrap_or(0);
    let running: i64 = conn.query_row(
        &format!(
            "SELECT count(*) FROM task WHERE project_id = ?1 AND status IN ({})",
            quoted(&RUNNING)
        ),
        [project.to_string()],
        |r| r.get(0),
    )?;
    let free = max.saturating_sub(running);
    if free <= 0 {
        return Ok(Vec::new());
    }
    let mut stmt = conn.prepare(
        "SELECT t.id FROM task t
         WHERE t.project_id = ?1 AND t.engine = 'legacy' AND t.status = 'todo'
           AND t.queued_at IS NOT NULL
           AND NOT EXISTS (
             SELECT 1 FROM task_dependency d JOIN task dt ON dt.id = d.depends_on_task_id
             WHERE d.task_id = t.id
               AND NOT (dt.status = 'done'
                        OR (dt.status = 'archived' AND dt.completed_at IS NOT NULL)))
         ORDER BY t.priority, t.queued_at, t.rowid
         LIMIT ?2",
    )?;
    let ids = stmt
        .query_map(params![project.to_string(), free], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ids.iter().map(|s| Ok(s.parse()?)).collect()
}

/// Moves every due task of every active project to `planned`.
///
/// # Errors
///
/// When a setting can't be read or a write fails.
pub(crate) fn admit(conn: &Connection) -> Result<(Vec<TaskId>, Vec<Change>)> {
    let projects: Vec<String> = {
        let mut stmt =
            conn.prepare("SELECT id FROM project WHERE archived_at IS NULL ORDER BY rowid")?;
        stmt.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    let guards = Guards {
        dependencies_done: true,
        ..Guards::default()
    };
    let (mut planned, mut changes) = (Vec::new(), Vec::new());
    for project in projects {
        for task in due(conn, project.parse()?)? {
            let (_, more) = command::transition_task(conn, task, TaskEvent::Plan, &guards)?;
            changes.extend(more);
            planned.push(task);
        }
    }
    Ok((planned, changes))
}

/// One pass: admit due tasks, look after the health of running work, move tasks through QA and
/// delivery, move every planned task on, then run the workflow engine's scheduler.
fn tick(registry: &Arc<Registry>, layout: &Layout) {
    match command::run(registry.db(), registry.events(), &DAEMON, admit) {
        Ok(planned) if !planned.is_empty() => info!(tasks = planned.len(), "planning started"),
        Ok(_) => {}
        Err(e) => warn!("queue: admitting tasks failed: {e:#}"),
    }
    super::health::pass(registry, layout, crate::lifecycle::now());
    super::qa::pass(registry);
    super::delivery::pass(registry, layout);
    super::assign::advance(registry, layout);
    super::scheduler::pass(registry, layout);
    super::pipeline::pass(registry, layout);
    super::sources::pass(registry, &super::sources::GhCli);
}

/// Whether `action` may let a queued or planned task move, or change running work (a setting
/// change counts: the queue reads its limits on every pass).
fn wakes(action: &str) -> bool {
    action.starts_with("task.")
        || action.starts_with("approval.")
        || action == "session.status_changed"
        || action == "work_item.status_changed"
        || action.starts_with("check_run.")
        // A changed limit (automation.max_parallel_tasks, plan approval, ...) applies at once.
        || action == "setting.changed"
        // The scheduler starts the next stage when one ends or a run opens.
        || action.starts_with("stage.")
        || action.starts_with("run.")
        || action.starts_with("delivery.")
}

/// Runs the queue now, whenever a task, approval, session or work item status changes, and
/// every [`super::health::TICK`] (stalls show up only with time).
pub(crate) async fn run(registry: Arc<Registry>, events: Bus, layout: Layout) {
    let mut rx = events.subscribe();
    let mut every = tokio::time::interval(super::health::TICK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    every.tick().await;
    let mut due = true;
    loop {
        if due {
            let (r, l) = (Arc::clone(&registry), layout.clone());
            if let Err(e) = tokio::task::spawn_blocking(move || tick(&r, &l)).await {
                warn!("queue: {e}");
            }
        }
        due = tokio::select! {
            got = rx.recv() => match got {
                Ok(Event::Activity(e)) => wakes(&e.action),
                Ok(_) => false,
                Err(RecvError::Lagged(_)) => true,
                Err(RecvError::Closed) => break,
            },
            _ = every.tick() => true,
        };
    }
}
