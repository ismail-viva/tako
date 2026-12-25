//! The orchestrator's loop: whenever a task, approval, session, stage, run or delivery changes,
//! and every [`TICK`], it runs one pass of the workflow engine: the scheduler, the delivery
//! pipeline and the task sources.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value;
use tako_config::lookup::{self, Context};
use tako_core::ids::ProjectId;
use tako_git::worktree::Layout;
use tokio::sync::broadcast::error::RecvError;
use tracing::warn;

use crate::bus::{Bus, Event};
use crate::command::{self, Actor};
use crate::lifecycle::now;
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

/// The profile `task`'s next run starts on: its own, else its project's `automation.profile`
/// (which falls back to the global one, then Balanced).
///
/// # Errors
///
/// A database error, or no such task.
pub(crate) fn profile_of(conn: &Connection, task: &str) -> Result<tako_core::workflow::Profile> {
    let (own, project): (Option<String>, String) = conn.query_row(
        "SELECT profile, project_id FROM task WHERE id = ?1",
        [task],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if let Some(p) = own.and_then(|p| p.parse().ok()) {
        return Ok(p);
    }
    let value = setting(conn, project.parse()?, "automation.profile")?;
    Ok(value
        .as_str()
        .and_then(|p| p.parse().ok())
        .unwrap_or_default())
}

/// The least time between two looks at what the running stages changed: something wakes the loop
/// often, and git reads whole worktrees.
const LOOK: Duration = Duration::from_secs(10);

/// One pass: what stages changed (before the next ones start), the scheduler, then delivery,
/// what that leaves to ask you, then the sources.
fn tick(registry: &Arc<Registry>, layout: &Layout, look: bool) {
    if look && let Err(e) = super::files::refresh(registry.db(), registry.events()) {
        warn!("queue: reading what stages changed failed: {e:#}");
    }
    if look && let Err(e) = super::commits::refresh(registry.db(), registry.events()) {
        warn!("queue: reading the tasks' commits failed: {e:#}");
    }
    super::scheduler::pass(registry, layout);
    super::pipeline::pass(registry, layout);
    if let Err(e) = command::run(registry.db(), registry.events(), &Actor::daemon(), |c| {
        super::asks::pass(c, now())
    }) {
        warn!("queue: asking about stuck tasks failed: {e:#}");
    }
    super::sources::pass(registry, &super::sources::Live);
}

/// Whether `action` may let a task move or change running work (a setting change counts: the
/// scheduler reads its limits on every pass).
fn wakes(action: &str) -> bool {
    if [
        super::files::CHANGED,
        super::commits::CHANGED,
        super::commits::COMMITTED,
    ]
    .contains(&action)
    {
        return false;
    }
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
    // A stage that ended is looked at right away: the next one may start in its worktree.
    let mut ended = false;
    let mut looked: Option<Instant> = None;
    loop {
        if due {
            let (r, l) = (Arc::clone(&registry), layout.clone());
            let look = ended || looked.is_none_or(|at| at.elapsed() >= LOOK);
            if look {
                looked = Some(Instant::now());
            }
            if let Err(e) = tokio::task::spawn_blocking(move || tick(&r, &l, look)).await {
                warn!("queue: {e}");
            }
        }
        ended = false;
        due = tokio::select! {
            got = rx.recv() => match got {
                Ok(Event::Activity(e)) => {
                    ended = e.action.starts_with("stage.") || e.action.starts_with("track.");
                    wakes(&e.action)
                }
                Ok(_) => false,
                Err(RecvError::Lagged(_)) => true,
                Err(RecvError::Closed) => break,
            },
            _ = every.tick() => true,
        };
    }
}
