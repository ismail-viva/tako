//! The orchestrator's loop: whenever a task, approval, session, stage, run or delivery changes,
//! and every [`TICK`], it runs one pass of the workflow engine: the scheduler, the delivery
//! pipeline and the task sources.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value;
use tako_config::lookup::{self, Context};
use tako_core::ids::ProjectId;
use tako_git::worktree::Layout;
use tokio::sync::broadcast::error::RecvError;
use tracing::warn;

use crate::bus::{Bus, Event};
use crate::session::actor::Registry;

/// How often the loop runs a pass when nothing else wakes it (stage timeouts and source syncs
/// show up only with time).
pub(crate) const TICK: Duration = Duration::from_secs(30);

/// A project setting as JSON.
pub(crate) fn setting(conn: &Connection, project: ProjectId, key: &str) -> Result<Value> {
    let ctx = Context {
        project: Some(project),
        ..Context::default()
    };
    Ok(lookup::get(conn, key, ctx)?.value)
}

/// One pass: the scheduler, then delivery, then the sources.
fn tick(registry: &Arc<Registry>, layout: &Layout) {
    super::scheduler::pass(registry, layout);
    super::pipeline::pass(registry, layout);
    super::sources::pass(registry, &super::sources::Live);
}

/// Whether `action` may let a task move or change running work (a setting change counts: the
/// scheduler reads its limits on every pass).
fn wakes(action: &str) -> bool {
    action.starts_with("task.")
        || action.starts_with("approval.")
        || action == "session.status_changed"
        || action.starts_with("check_run.")
        || action == "setting.changed"
        // The scheduler starts the next stage when one ends or a run opens.
        || action.starts_with("stage.")
        || action.starts_with("run.")
        || action.starts_with("delivery.")
}

/// Runs a pass now, whenever something [`wakes`] it, and every [`TICK`].
pub(crate) async fn run(registry: Arc<Registry>, events: Bus, layout: Layout) {
    let mut rx = events.subscribe();
    let mut every = tokio::time::interval(TICK);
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
