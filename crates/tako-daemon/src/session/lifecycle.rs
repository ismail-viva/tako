//! Session rows: creating them, moving their status through tako-core's session table (with a
//! `session_status_change` row each time), heartbeats in batches, terminal snapshots, marking
//! live sessions interrupted when the daemon stops or after a crash, and failure detection.
//!
//! Every function here runs on the single writer: status moves inside [`command::run`], so they
//! commit with their activity entries; heartbeats and snapshots are plain writes under the lock.

use std::time::Duration;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{
    AgentId, AssignmentId, ProjectId, SessionId, SessionStatusChangeId, TaskId, TaskWorkspaceId,
    TerminalSnapshotId,
};
use tako_core::machine::{self, Guards, session::SessionEvent};
use tako_core::status::{
    CloseReason, EntityType, SessionStatus, StatusChangeActor, StopReason, WorktreeMode,
};
use tako_core::workflow::Profile;
use tako_db::repo::{
    self, Record,
    session::{AgentSession, SessionStatusChange, TerminalSnapshot},
};
use tracing::warn;

use crate::command::Change;
use crate::lifecycle::random_u128;
use crate::timer::Timer;

/// Statuses with a process (or one on its way).
pub(crate) const LIVE: [SessionStatus; 4] = [
    SessionStatus::Starting,
    SessionStatus::Running,
    SessionStatus::Idle,
    SessionStatus::WaitingApproval,
];

/// Whether `status` has (or is about to have) a process.
pub(crate) fn is_live(status: SessionStatus) -> bool {
    LIVE.contains(&status)
}

/// What a new session row holds before it starts.
#[derive(Debug, Clone)]
pub(crate) struct NewSession {
    pub(crate) assignment_id: Option<AssignmentId>,
    pub(crate) project_id: ProjectId,
    pub(crate) agent_id: AgentId,
    pub(crate) task_id: Option<TaskId>,
    pub(crate) task_workspace_id: Option<TaskWorkspaceId>,
    /// e.g. `nova@SHOP-42.be`.
    pub(crate) handle: String,
    pub(crate) worktree_mode: WorktreeMode,
    pub(crate) worktree_path: String,
    pub(crate) branch: String,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
    /// sha-256 of the session's `TAKO_TOKEN`.
    pub(crate) token_hash: String,
}

/// One status move and why.
#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub(crate) event: SessionEvent,
    pub(crate) actor: StatusChangeActor,
    /// e.g. `shutdown`, `idle_pattern`, `tako done`.
    pub(crate) reason: Option<String>,
    /// For a move to stopped or failed; defaults to user (stop), crash (failed) or shutdown
    /// (interrupted).
    pub(crate) stop_reason: Option<StopReason>,
}

impl Step {
    pub(crate) fn new(event: SessionEvent, actor: StatusChangeActor, reason: &str) -> Self {
        Self {
            event,
            actor,
            reason: Some(reason.to_owned()),
            stop_reason: None,
        }
    }

    pub(crate) fn stop_reason(mut self, reason: StopReason) -> Self {
        self.stop_reason = Some(reason);
        self
    }
}

/// Inserts a session in `starting` with the next tab number for its assignment (or project) and
/// the first `session_status_change` row. Run it inside [`crate::command::run`].
///
/// The model a new session's CLI is started with: its agent's model for the profile of the
/// task's newest run (of the task itself before it has run), else the agent's Balanced model,
/// else none, which is the CLI's own default. A session without a task is on Balanced.
fn model_for(conn: &Connection, new: &NewSession) -> Result<Option<String>> {
    let agent = repo::get::<tako_db::repo::agent::Agent>(conn, new.agent_id)?
        .ok_or_else(|| anyhow::anyhow!("no agent {}", new.agent_id))?
        .data;
    let profile = match new.task_id {
        Some(task) => {
            let run: Option<String> = conn
                .query_row(
                    "SELECT profile FROM execution_run WHERE task_id = ?1
                     ORDER BY run_no DESC LIMIT 1",
                    [task.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            match run {
                Some(name) => name.parse().unwrap_or_default(),
                None => crate::orchestrator::queue::profile_of(conn, &task.to_string())?,
            }
        }
        None => Profile::default(),
    };
    let own = match profile {
        Profile::Economy => agent.model_economy,
        Profile::Balanced => None,
        Profile::Performance => agent.model_performance,
    };
    let filled = |m: Option<String>| m.filter(|m| !m.trim().is_empty());
    Ok(filled(own).or_else(|| filled(agent.model)))
}

/// # Errors
///
/// When the handle or assignment already has a live session, or the write fails.
pub(crate) fn create(
    conn: &Connection,
    new: &NewSession,
    at: UnixMs,
) -> Result<(Record<AgentSession>, Vec<Change>)> {
    let seq: u32 = conn.query_row(
        "SELECT ifnull(max(seq), 0) + 1 FROM agent_session
         WHERE ifnull(assignment_id, '') = ifnull(?1, '') AND project_id = ?2",
        params![
            new.assignment_id.map(|a| a.to_string()),
            new.project_id.to_string()
        ],
        |r| r.get(0),
    )?;
    let id = SessionId::from_parts(at, random_u128());
    let model = model_for(conn, new)?;
    let row = repo::insert(
        conn,
        id,
        &AgentSession {
            assignment_id: new.assignment_id,
            project_id: new.project_id,
            agent_id: new.agent_id,
            task_id: new.task_id,
            task_workspace_id: new.task_workspace_id,
            seq,
            handle: new.handle.clone(),
            status: machine::session::TABLE.initial,
            stop_reason: None,
            worktree_mode: new.worktree_mode,
            worktree_path: new.worktree_path.clone(),
            branch: new.branch.clone(),
            pid: None,
            cols: Some(u32::from(new.cols)),
            rows: Some(u32::from(new.rows)),
            resume_token: None,
            transcript_path: None,
            transcript_offset: 0,
            token_hash: new.token_hash.clone(),
            last_output_at: None,
            last_heartbeat_at: None,
            last_attached_at: None,
            started_at: None,
            stopped_at: None,
            completed_at: None,
            closed_at: None,
            closed_reason: None,
            model,
        },
    )?;
    record_change(
        conn,
        id,
        None,
        row.data.status,
        None,
        StatusChangeActor::Daemon,
        at,
    )?;
    let change = Change {
        project_id: Some(new.project_id),
        entity_type: EntityType::Session,
        entity_id: id.to_string(),
        action: "session.created",
        data: Some(json!({ "handle": new.handle, "seq": seq })),
    };
    Ok((row, vec![change]))
}

/// Moves a session through the session table and records the move. Run it inside
/// [`crate::command::run`].
///
/// # Errors
///
/// When the session doesn't exist, the table has no such move, or the write fails.
pub(crate) fn transition(
    conn: &Connection,
    id: SessionId,
    step: &Step,
    at: UnixMs,
) -> Result<(SessionStatus, Vec<Change>)> {
    let mut row = repo::get::<AgentSession>(conn, id)?.ok_or_else(|| anyhow!("no session {id}"))?;
    let from = row.data.status;
    let to =
        machine::session::transition(from, step.event, &Guards::default()).inspect_err(|e| {
            warn!(session = %id, "refused: {e}");
        })?;
    let s = &mut row.data;
    s.status = to;
    match to {
        SessionStatus::Starting => {
            s.stop_reason = None;
            s.stopped_at = None;
            s.pid = None;
            // A relaunch counts as a heartbeat: the failure watch gives it its full window
            // instead of judging it by the heartbeat from before it stopped.
            s.last_heartbeat_at = Some(at);
        }
        SessionStatus::Running if from == SessionStatus::Starting => {
            s.started_at = Some(at);
        }
        SessionStatus::Stopped | SessionStatus::Failed | SessionStatus::Interrupted => {
            s.stop_reason = Some(step.stop_reason.unwrap_or(match to {
                SessionStatus::Stopped => StopReason::User,
                SessionStatus::Failed => StopReason::Crash,
                _ => StopReason::Shutdown,
            }));
            s.stopped_at = Some(at);
            s.pid = None;
        }
        SessionStatus::Completed => s.completed_at = Some(at),
        SessionStatus::Closed => {
            s.closed_at = Some(at);
            s.pid = None;
            s.closed_reason = Some(match step.event {
                SessionEvent::Unassign => CloseReason::Unassigned,
                SessionEvent::ArchiveTask => CloseReason::TaskFinished,
                _ => CloseReason::Cleared,
            });
        }
        _ => {}
    }
    repo::update(conn, id, &row.data)?;
    record_change(
        conn,
        id,
        Some(from),
        to,
        step.reason.clone(),
        step.actor,
        at,
    )?;
    let change = Change {
        project_id: Some(row.data.project_id),
        entity_type: EntityType::Session,
        entity_id: id.to_string(),
        action: "session.status_changed",
        data: Some(json!({
            "event": step.event.as_str(),
            "from": from.to_string(),
            "to": to.to_string(),
            "reason": step.reason,
        })),
    };
    Ok((to, vec![change]))
}

fn record_change(
    conn: &Connection,
    id: SessionId,
    from: Option<SessionStatus>,
    to: SessionStatus,
    reason: Option<String>,
    actor: StatusChangeActor,
    at: UnixMs,
) -> Result<()> {
    repo::insert(
        conn,
        SessionStatusChangeId::from_parts(at, random_u128()),
        &SessionStatusChange {
            session_id: id,
            from_status: from,
            to_status: to,
            reason,
            actor_type: actor,
        },
    )?;
    Ok(())
}

/// Sets fields that change without a status move (pid, size, last attach).
///
/// # Errors
///
/// When the session doesn't exist or the write fails.
pub(crate) fn touch(
    conn: &Connection,
    id: SessionId,
    f: impl FnOnce(&mut AgentSession),
) -> Result<()> {
    let mut row = repo::get::<AgentSession>(conn, id)?.ok_or_else(|| anyhow!("no session {id}"))?;
    f(&mut row.data);
    repo::update(conn, id, &row.data)?;
    Ok(())
}

/// One live session's heartbeat.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Beat {
    pub(crate) id: SessionId,
    pub(crate) at: UnixMs,
    /// Last PTY output, if any.
    pub(crate) last_output: Option<UnixMs>,
}

/// Writes a batch of heartbeats in one transaction.
///
/// # Errors
///
/// When the write fails; nothing is written then.
pub(crate) fn heartbeat(conn: &mut Connection, beats: &[Beat]) -> Result<()> {
    if beats.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    {
        let mut stmt = tx.prepare(
            "UPDATE agent_session
             SET last_heartbeat_at = ?2, last_output_at = ifnull(?3, last_output_at)
             WHERE id = ?1",
        )?;
        for b in beats {
            stmt.execute(params![
                b.id.to_string(),
                b.at.as_millis(),
                b.last_output.map(UnixMs::as_millis)
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

/// Saves a session's last screen, replacing the one before.
///
/// # Errors
///
/// When the write fails.
pub(crate) fn save_snapshot(
    conn: &Connection,
    id: SessionId,
    cols: u16,
    rows: u16,
    grid_zstd: Vec<u8>,
    at: UnixMs,
) -> Result<()> {
    let data = TerminalSnapshot {
        session_id: id,
        cols: u32::from(cols),
        rows: u32::from(rows),
        grid_zstd,
    };
    match snapshot_row(conn, id)? {
        Some(old) => {
            repo::update(conn, old.id, &data)?;
        }
        None => {
            repo::insert(
                conn,
                TerminalSnapshotId::from_parts(at, random_u128()),
                &data,
            )?;
        }
    }
    Ok(())
}

fn snapshot_row(conn: &Connection, id: SessionId) -> Result<Option<Record<TerminalSnapshot>>> {
    Ok(repo::list_by::<TerminalSnapshot>(conn, "session_id", &id)?
        .into_iter()
        .next())
}

/// A session's saved screen, if any.
///
/// # Errors
///
/// When the read fails or the snapshot doesn't decode.
pub(crate) fn load_snapshot(conn: &Connection, id: SessionId) -> Result<Option<tako_pty::Screen>> {
    snapshot_row(conn, id)?
        .map(|r| tako_pty::Screen::from_zstd(&r.data.grid_zstd).map_err(Into::into))
        .transpose()
}

/// The ids of sessions with a live status.
///
/// # Errors
///
/// When the query fails.
pub(crate) fn live_ids(conn: &Connection) -> Result<Vec<SessionId>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM agent_session
         WHERE status IN ('starting', 'running', 'idle', 'waiting_approval') ORDER BY rowid",
    )?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?;
    ids.map(|id| Ok(id?.parse()?)).collect()
}

/// Moves every live session to `interrupted` (stop reason shutdown at a stop, crash after a
/// crash): at a clean stop, and at start, for sessions the previous daemon left live. Run it inside
/// [`crate::command::run`].
///
/// # Errors
///
/// When a write fails; nothing is written then.
pub(crate) fn interrupt_live(
    conn: &Connection,
    reason: &str,
    stop_reason: StopReason,
    at: UnixMs,
) -> Result<(usize, Vec<Change>)> {
    let ids = live_ids(conn)?;
    let mut changes = Vec::new();
    for id in &ids {
        let step = Step::new(SessionEvent::Interrupt, StatusChangeActor::Daemon, reason)
            .stop_reason(stop_reason);
        changes.extend(transition(conn, *id, &step, at)?.1);
    }
    Ok((ids.len(), changes))
}

/// When each live session counts as failed if it neither heartbeats nor has a process: its last
/// heartbeat (or start, or creation) plus `after`. The key is the session id.
///
/// # Errors
///
/// When the query fails.
pub(crate) fn failure_timers(conn: &Connection, after: Duration) -> Result<Vec<Timer>> {
    let after = i64::try_from(after.as_millis()).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT id, coalesce(last_heartbeat_at, started_at, created_at) FROM agent_session
         WHERE status IN ('starting', 'running', 'idle', 'waiting_approval')",
    )?;
    let timers = stmt.query_map([], |r| {
        Ok(Timer {
            key: r.get(0)?,
            at: UnixMs::from_millis(r.get::<_, i64>(1)?.saturating_add(after)),
        })
    })?;
    Ok(timers.collect::<rusqlite::Result<_>>()?)
}

/// What to do about a session whose failure timer is due.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Not live, or it heartbeat since: nothing.
    Fine,
    /// Its process is alive though the heartbeat is late: heartbeat it now.
    Alive,
    /// No heartbeat for `after` and no process: it failed.
    Failed,
}

/// Judges a due failure timer at `now`. `has_process` says whether the daemon holds a running
/// process for the session.
///
/// # Errors
///
/// When the read fails.
pub(crate) fn judge(
    conn: &Connection,
    id: SessionId,
    now: UnixMs,
    after: Duration,
    has_process: bool,
) -> Result<Verdict> {
    let last: Option<(String, i64)> = conn
        .query_row(
            "SELECT status, coalesce(last_heartbeat_at, started_at, created_at)
             FROM agent_session WHERE id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((status, last)) = last else {
        return Ok(Verdict::Fine);
    };
    let status: SessionStatus = status.parse()?;
    let late = now.saturating_duration_since(UnixMs::from_millis(last)) >= after;
    Ok(match (is_live(status), late, has_process) {
        (true, true, false) => Verdict::Failed,
        (true, true, true) => Verdict::Alive,
        _ => Verdict::Fine,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeSet;

    use tako_core::machine::session::TABLE;

    use super::*;
    use crate::bus;
    use crate::command::{self, tests::USER};
    use crate::session::tests::{fx, new_session};

    fn status_history(
        conn: &Connection,
        id: SessionId,
    ) -> Vec<(Option<SessionStatus>, SessionStatus)> {
        repo::list_by::<SessionStatusChange>(conn, "session_id", &id)
            .unwrap()
            .into_iter()
            .map(|r| (r.data.from_status, r.data.to_status))
            .collect()
    }

    /// Every edge of the session table moves a row and writes its history and activity entry.
    #[test]
    fn every_edge_of_the_session_table_moves_the_row() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let mut seen = BTreeSet::new();
        for (n, edge) in TABLE.edges.iter().enumerate() {
            let mut new = new_session(&f);
            new.handle = format!("nova@SHOP-1.e{n}");
            let at = UnixMs::from_millis(1_000);
            let id = command::run(&f.db, &events, &USER, |c| {
                let (row, ch) = create(c, &new, at)?;
                Ok((row.id, ch))
            })
            .unwrap();
            // Put the row at the edge's start the quick way, then take the edge for real.
            command::lock(&f.db)
                .execute(
                    "UPDATE agent_session SET status = ?2 WHERE id = ?1",
                    params![id.to_string(), edge.from.to_string()],
                )
                .unwrap();
            let step = Step::new(edge.event, StatusChangeActor::User, edge.label);
            let to = command::run(&f.db, &events, &USER, |c| {
                transition(c, id, &step, UnixMs::from_millis(2_000))
            })
            .unwrap();
            assert_eq!(to, edge.to, "{edge:?}");
            let conn = command::lock(&f.db);
            let row = repo::get::<AgentSession>(&conn, id).unwrap().unwrap();
            assert_eq!(row.data.status, edge.to);
            assert_eq!(
                status_history(&conn, id).last(),
                Some(&(Some(edge.from), edge.to))
            );
            match edge.to {
                SessionStatus::Closed => assert!(row.data.closed_at.is_some()),
                SessionStatus::Stopped | SessionStatus::Failed | SessionStatus::Interrupted => {
                    assert!(row.data.stopped_at.is_some() && row.data.stop_reason.is_some());
                }
                SessionStatus::Completed => assert!(row.data.completed_at.is_some()),
                _ => {}
            }
            seen.insert((edge.from.to_string(), edge.event.as_str()));
        }
        assert_eq!(seen.len(), TABLE.edges.len());
    }

    #[test]
    fn moves_the_table_lacks_are_refused_and_write_nothing() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let new = new_session(&f);
        let id = command::run(&f.db, &events, &USER, |c| {
            let (row, ch) = create(c, &new, UnixMs::from_millis(1))?;
            Ok((row.id, ch))
        })
        .unwrap();
        let step = Step::new(SessionEvent::IdleMatched, StatusChangeActor::Daemon, "x");
        command::run(&f.db, &events, &USER, |c| {
            transition(c, id, &step, UnixMs::from_millis(2))
        })
        .unwrap_err();
        let conn = command::lock(&f.db);
        assert_eq!(status_history(&conn, id), [(None, SessionStatus::Starting)]);
    }

    #[test]
    fn tab_numbers_count_up_per_assignment_or_project() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let mut seqs = Vec::new();
        for n in 0..3 {
            let mut new = new_session(&f);
            new.handle = format!("nova@SHOP-1.s{n}");
            seqs.push(
                command::run(&f.db, &events, &USER, |c| {
                    let (row, ch) = create(c, &new, UnixMs::from_millis(1))?;
                    Ok((row.data.seq, ch))
                })
                .unwrap(),
            );
        }
        assert_eq!(seqs, [1, 2, 3]);
    }

    /// Failure detection with a fake clock: late and processless fails, late with a process
    /// heartbeats, on time is fine.
    #[test]
    fn no_heartbeat_for_30_s_and_no_process_means_failed() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let new = new_session(&f);
        let t0 = UnixMs::from_millis(1_000_000);
        let id = command::run(&f.db, &events, &USER, |c| {
            let (row, ch) = create(c, &new, t0)?;
            Ok((row.id, ch))
        })
        .unwrap();
        let after = Duration::from_secs(30);
        let launched = Step::new(
            SessionEvent::Launched,
            StatusChangeActor::Daemon,
            "launched",
        );
        command::run(&f.db, &events, &USER, |c| transition(c, id, &launched, t0)).unwrap();
        heartbeat(
            &mut command::lock(&f.db),
            &[Beat {
                id,
                at: t0,
                last_output: None,
            }],
        )
        .unwrap();
        let conn = command::lock(&f.db);
        let timers = failure_timers(&conn, after).unwrap();
        assert_eq!(timers.len(), 1);
        assert_eq!(timers[0].at.as_millis(), t0.as_millis() + 30_000);
        let at = |ms: i64| UnixMs::from_millis(t0.as_millis() + ms);
        assert_eq!(
            judge(&conn, id, at(29_999), after, false).unwrap(),
            Verdict::Fine
        );
        assert_eq!(
            judge(&conn, id, at(30_000), after, true).unwrap(),
            Verdict::Alive
        );
        assert_eq!(
            judge(&conn, id, at(30_000), after, false).unwrap(),
            Verdict::Failed
        );
    }

    /// A session started again long after its last heartbeat isn't judged failed at once.
    #[test]
    fn starting_again_counts_as_a_heartbeat() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let new = new_session(&f);
        let t0 = UnixMs::from_millis(1_000_000);
        let id = command::run(&f.db, &events, &USER, |c| {
            let (row, ch) = create(c, &new, t0)?;
            Ok((row.id, ch))
        })
        .unwrap();
        let after = Duration::from_secs(30);
        let step = |e: SessionEvent| Step::new(e, StatusChangeActor::Daemon, "test");
        for (e, at) in [(SessionEvent::Launched, t0), (SessionEvent::Interrupt, t0)] {
            command::run(&f.db, &events, &USER, |c| transition(c, id, &step(e), at)).unwrap();
        }
        let later = UnixMs::from_millis(t0.as_millis() + 3_600_000);
        command::run(&f.db, &events, &USER, |c| {
            transition(c, id, &step(SessionEvent::DaemonStart), later)
        })
        .unwrap();
        let conn = command::lock(&f.db);
        let soon = UnixMs::from_millis(later.as_millis() + 1_000);
        assert_eq!(judge(&conn, id, soon, after, false).unwrap(), Verdict::Fine);
        let timers = failure_timers(&conn, after).unwrap();
        assert_eq!(timers[0].at.as_millis(), later.as_millis() + 30_000);
    }

    #[test]
    fn heartbeats_land_in_one_batch_and_snapshots_replace_each_other() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let mut ids = Vec::new();
        for n in 0..3 {
            let mut new = new_session(&f);
            new.handle = format!("nova@SHOP-1.h{n}");
            ids.push(
                command::run(&f.db, &events, &USER, |c| {
                    let (row, ch) = create(c, &new, UnixMs::from_millis(1))?;
                    Ok((row.id, ch))
                })
                .unwrap(),
            );
        }
        let beats: Vec<Beat> = ids
            .iter()
            .map(|&id| Beat {
                id,
                at: UnixMs::from_millis(5_000),
                last_output: Some(UnixMs::from_millis(4_000)),
            })
            .collect();
        heartbeat(&mut command::lock(&f.db), &beats).unwrap();
        let conn = command::lock(&f.db);
        for &id in &ids {
            let row = repo::get::<AgentSession>(&conn, id).unwrap().unwrap();
            assert_eq!(row.data.last_heartbeat_at, Some(UnixMs::from_millis(5_000)));
            assert_eq!(row.data.last_output_at, Some(UnixMs::from_millis(4_000)));
        }
        let mut grid = tako_pty::Grid::new(20, 4, 100);
        grid.advance(b"first");
        save_snapshot(
            &conn,
            ids[0],
            20,
            4,
            grid.screen().to_zstd().unwrap(),
            UnixMs::from_millis(1),
        )
        .unwrap();
        grid.advance(b"\r\nsecond");
        save_snapshot(
            &conn,
            ids[0],
            20,
            4,
            grid.screen().to_zstd().unwrap(),
            UnixMs::from_millis(2),
        )
        .unwrap();
        let screen = load_snapshot(&conn, ids[0]).unwrap().unwrap();
        assert!(screen.contains("second"));
        assert_eq!(repo::list::<TerminalSnapshot>(&conn).unwrap().len(), 1);
        assert!(load_snapshot(&conn, ids[1]).unwrap().is_none());
    }

    #[test]
    fn interrupt_live_moves_only_live_sessions() {
        let f = fx();
        let events = bus::new(bus::CAPACITY);
        let mut ids = Vec::new();
        for (n, status) in ["starting", "running", "idle", "waiting_approval", "stopped"]
            .iter()
            .enumerate()
        {
            let mut new = new_session(&f);
            new.handle = format!("nova@SHOP-1.i{n}");
            let id = command::run(&f.db, &events, &USER, |c| {
                let (row, ch) = create(c, &new, UnixMs::from_millis(1))?;
                Ok((row.id, ch))
            })
            .unwrap();
            command::lock(&f.db)
                .execute(
                    "UPDATE agent_session SET status = ?2 WHERE id = ?1",
                    params![id.to_string(), status],
                )
                .unwrap();
            ids.push(id);
        }
        let moved = command::run(&f.db, &events, &USER, |c| {
            interrupt_live(
                c,
                "daemon shutdown",
                StopReason::Shutdown,
                UnixMs::from_millis(9),
            )
        })
        .unwrap();
        assert_eq!(moved, 4);
        let conn = command::lock(&f.db);
        let statuses: Vec<SessionStatus> = ids
            .iter()
            .map(|&id| {
                repo::get::<AgentSession>(&conn, id)
                    .unwrap()
                    .unwrap()
                    .data
                    .status
            })
            .collect();
        assert_eq!(
            statuses,
            [
                SessionStatus::Interrupted,
                SessionStatus::Interrupted,
                SessionStatus::Interrupted,
                SessionStatus::Interrupted,
                SessionStatus::Stopped
            ]
        );
    }
}
