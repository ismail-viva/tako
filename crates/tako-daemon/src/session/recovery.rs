//! Step 3.5: resume and recovery. Sessions survive detach, daemon restarts, crashes and reboots
//! as the data model says:
//!
//! - **Shutdown** ([`super::actor::Registry::shutdown`]): every live session is marked
//!   interrupted (stop reason shutdown) and its screen saved; the daemon then records
//!   `clean_shutdown`.
//! - **Start** ([`recover`]): sessions the previous daemon left live are interrupted (stop reason
//!   crash when it didn't stop cleanly), and pending permission approvals become stale (the CLI
//!   asks again once it runs).
//! - **Auto-resume** ([`resume_interrupted`]): only interrupted sessions (the ones that were
//!   working) start again, `resume.max_parallel` at a time; stopped, completed and failed ones
//!   wait until you attach.
//! - **Attach** to a stopped, completed or failed session resumes it ([`resume`]).
//!
//! A resume runs `resume_cmd` with the resume token in the session's worktree and environment.
//! With no token it runs `launch_cmd` and pastes the recap once the agent is idle. A session
//! whose worktree is gone isn't started: it stays as it is, watch only, and the event offers a
//! new session.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use rusqlite::Connection;
use serde_json::json;
use tako_adapters::Which;
use tako_config::lookup::{self, Context};
use tako_core::UnixMs;
use tako_core::ids::SessionId;
use tako_core::machine::session::SessionEvent;
use tako_core::status::{
    ApprovalStatus, ApprovalType, EntityType, MessageKind, SessionStatus, StopReason,
};
use tako_db::repo::{self, approval::Approval, session::AgentSession};
use tracing::{info, warn};

use super::actor::Registry;
use super::{launch, lifecycle};
use crate::command::{self, Actor, Change};
use crate::messaging::send;

/// How long a batch of resumed sessions may take to settle before the next batch starts.
const SETTLE_LIMIT: Duration = Duration::from_secs(20);
/// How often a batch is looked at while it settles.
const SETTLE_TICK: Duration = Duration::from_millis(100);

/// The `resume.*` settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Policy {
    /// `resume.on_start`: resume interrupted sessions at start.
    pub(crate) on_start: bool,
    /// `resume.max_parallel`: sessions resumed at a time.
    pub(crate) max_parallel: usize,
    /// `resume.recap`: paste a recap when there is no resume token.
    pub(crate) recap: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            on_start: true,
            max_parallel: 3,
            recap: true,
        }
    }
}

impl Policy {
    /// Reads the global `resume.*` settings; a missing or bad value keeps its default.
    pub(crate) fn read(conn: &Connection) -> Self {
        let value = |key: &str| {
            lookup::get(conn, key, Context::default())
                .ok()
                .map(|r| r.value)
        };
        let d = Self::default();
        Self {
            on_start: value("resume.on_start")
                .and_then(|v| v.as_bool())
                .unwrap_or(d.on_start),
            max_parallel: value("resume.max_parallel")
                .and_then(|v| v.as_u64())
                .and_then(|n| usize::try_from(n).ok())
                .filter(|&n| n > 0)
                .unwrap_or(d.max_parallel),
            recap: value("resume.recap")
                .and_then(|v| v.as_bool())
                .unwrap_or(d.recap),
        }
    }
}

/// What [`recover`] did at start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Recovered {
    /// Sessions left live by the previous daemon, now interrupted.
    pub(crate) interrupted: usize,
    /// Pending permission approvals now stale.
    pub(crate) stale: usize,
}

/// At start, before any session runs: interrupts every session the previous daemon left live
/// (stop reason crash when it `crashed`, shutdown otherwise) and marks every pending permission
/// approval stale, since no process holds its prompt any more. Run it inside
/// [`crate::command::run`].
///
/// # Errors
///
/// When a write fails; nothing is written then.
pub(crate) fn recover(
    conn: &Connection,
    crashed: bool,
    at: UnixMs,
) -> Result<(Recovered, Vec<Change>)> {
    let (reason, stop_reason) = if crashed {
        ("the previous daemon crashed", StopReason::Crash)
    } else {
        ("daemon start found it live", StopReason::Shutdown)
    };
    let (interrupted, mut changes) = lifecycle::interrupt_live(conn, reason, stop_reason, at)?;
    let mut stale = 0;
    let pending = repo::list_by::<Approval>(conn, "status", &ApprovalStatus::Pending)?;
    for mut a in pending
        .into_iter()
        .filter(|a| a.data.approval_type == ApprovalType::Permission)
    {
        a.data.status = ApprovalStatus::Stale;
        a.data.decided_at = Some(at);
        repo::update(conn, a.id, &a.data)?;
        stale += 1;
        changes.push(Change {
            project_id: Some(a.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: a.id.to_string(),
            action: "approval.stale",
            data: a
                .data
                .session_id
                .map(|s| json!({ "session": s.to_string() })),
        });
    }
    Ok((Recovered { interrupted, stale }, changes))
}

/// Interrupted sessions, oldest first: the ones auto-resume starts.
///
/// # Errors
///
/// When the query fails.
pub(crate) fn interrupted_ids(conn: &Connection) -> Result<Vec<SessionId>> {
    let mut stmt =
        conn.prepare("SELECT id FROM agent_session WHERE status = 'interrupted' ORDER BY rowid")?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?;
    ids.map(|id| Ok(id?.parse()?)).collect()
}

/// What [`resume`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Resumed {
    /// The program runs again: `resume_cmd`, or `launch_cmd` (with the recap queued when asked).
    Started(Which),
    /// The worktree is gone: nothing was started, the session stays watch only.
    WatchOnly,
}

/// The move that starts a session with `status` again: daemon start for an interrupted one,
/// attach for a stopped, completed or failed one; `None` for any other.
pub(crate) fn event_for(status: SessionStatus) -> Option<SessionEvent> {
    match status {
        SessionStatus::Interrupted => Some(SessionEvent::DaemonStart),
        SessionStatus::Stopped | SessionStatus::Completed | SessionStatus::Failed => {
            Some(SessionEvent::Attach)
        }
        _ => None,
    }
}

/// Starts a session with no process again in its worktree, through its adapter. With no resume
/// token the CLI starts fresh and, when `recap` is on and the session has a task, the recap is
/// delivered once it is first idle. A missing worktree starts nothing.
///
/// # Errors
///
/// When the session can't be started again from its status, or a row, the adapter or the recap
/// is bad.
pub(crate) fn resume(registry: &Arc<Registry>, id: SessionId, recap: bool) -> Result<Resumed> {
    let (status, worktree) = {
        let conn = command::lock(registry.db());
        let s = repo::get::<AgentSession>(&conn, id)?
            .ok_or_else(|| anyhow!("no session {id}"))?
            .data;
        (s.status, s.worktree_path)
    };
    let event = event_for(status).ok_or_else(|| {
        anyhow!("session {id} is {status}; only a session with no process resumes")
    })?;
    if !Path::new(&worktree).is_dir() {
        command::run(registry.db(), registry.events(), &Actor::daemon(), |c| {
            let project = repo::get::<AgentSession>(c, id)?.map(|r| r.data.project_id);
            Ok((
                (),
                vec![Change {
                    project_id: project,
                    entity_type: EntityType::Session,
                    entity_id: id.to_string(),
                    action: "session.worktree_missing",
                    data: Some(json!({ "worktree": worktree, "offer": "new_session" })),
                }],
            ))
        })?;
        warn!(session = %id, "the worktree is gone; the session stays watch only");
        return Ok(Resumed::WatchOnly);
    }
    let which = registry.resume(id, event)?;
    if which == Which::Launch && recap {
        command::run(registry.db(), registry.events(), &Actor::daemon(), |c| {
            let changes = match launch::recap(c, id)? {
                Some(text) => send::prompt(c, id, MessageKind::Prompt, &text)?,
                None => Vec::new(),
            };
            Ok(((), changes))
        })?;
    }
    Ok(Resumed::Started(which))
}

/// What [`resume_interrupted`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Summary {
    /// Sessions started again.
    pub(crate) resumed: usize,
    /// Sessions left watch only (their worktree is gone).
    pub(crate) watch_only: usize,
    /// Sessions that couldn't start.
    pub(crate) failed: usize,
}

/// At start: resumes every interrupted session, `policy.max_parallel` at a time. Each batch
/// starts once the one before has settled (idle, asking for approval or ended) or after
/// [`SETTLE_LIMIT`].
pub(crate) async fn resume_interrupted(registry: Arc<Registry>, policy: Policy) -> Summary {
    let ids = match interrupted_ids(&command::lock(registry.db())) {
        Ok(ids) => ids,
        Err(e) => {
            warn!("listing interrupted sessions failed: {e:#}");
            return Summary::default();
        }
    };
    let mut summary = Summary::default();
    for batch in ids.chunks(policy.max_parallel.max(1)) {
        let mut started = Vec::new();
        for &id in batch {
            let one = Arc::clone(&registry);
            let done = tokio::task::spawn_blocking(move || resume(&one, id, policy.recap)).await;
            match done {
                Ok(Ok(Resumed::Started(_))) => {
                    summary.resumed += 1;
                    started.push(id);
                }
                Ok(Ok(Resumed::WatchOnly)) => summary.watch_only += 1,
                Ok(Err(e)) => {
                    summary.failed += 1;
                    warn!(session = %id, "resuming failed: {e:#}");
                }
                Err(e) => {
                    summary.failed += 1;
                    warn!(session = %id, "resuming failed: {e}");
                }
            }
        }
        settle(&registry, &started).await;
    }
    info!(
        resumed = summary.resumed,
        watch_only = summary.watch_only,
        failed = summary.failed,
        "resumed interrupted sessions"
    );
    summary
}

/// Waits until every session in `ids` is past its start: no longer starting or running, or
/// without a process.
async fn settle(registry: &Registry, ids: &[SessionId]) {
    let deadline = Instant::now() + SETTLE_LIMIT;
    while Instant::now() < deadline {
        let busy = ids.iter().any(|&id| {
            registry.has_process(id)
                && matches!(
                    registry.status(id),
                    Ok(SessionStatus::Starting | SessionStatus::Running)
                )
        });
        if !busy {
            return;
        }
        tokio::time::sleep(SETTLE_TICK).await;
    }
}
