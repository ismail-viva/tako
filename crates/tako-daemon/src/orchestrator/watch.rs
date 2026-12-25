//! Keeps agents moving, so a task never stalls in silence.
//!
//! - [`Watch`], a reactor on timers: an agent that goes quiet at its prompt before it finished
//!   its job is reminded ([`MAX_NUDGES`] times, [`NUDGE_AFTER`] apart), and then you are asked.
//!   A prompt that a CLI hasn't taken after [`UNTAKEN_AFTER`] (it may be waiting at a sign-in
//!   or trust screen) asks you too. These approvals go away by themselves once the agent moves.
//! - [`revive`], run by the scheduler's pass: a session that ended with its stage still running
//!   starts again and gets its whole prompt again; after [`MAX_STARTS`] the stage fails, and
//!   the workflow retries it, follows its fail path or blocks the task.
//!
//! An agent's job is its running stage, or for a session that writes a task, submitting it.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, params};
use serde_json::json;
use tako_adapters::Which;
use tako_core::UnixMs;
use tako_core::ids::{ApprovalId, SessionId, StageExecutionId, TaskId};
use tako_core::machine::approval::{self as machine, ApprovalEvent};
use tako_core::status::{ApprovalStatus, ApprovalType, EntityType, MessageKind};
use tako_db::repo::approval::Approval;
use tako_db::repo::execution::StageExecution;
use tako_db::repo::session::AgentSession;
use tako_db::repo::{self};
use tracing::warn;

use super::{brief, executor};
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::messaging::send;
use crate::session::actor::Registry;
use crate::session::recovery::{self, Resumed};
use crate::timer::Timer;

/// How long an agent may sit at its prompt with its job open before it is reminded.
pub(crate) const NUDGE_AFTER: Duration = Duration::from_secs(3 * 60);
/// Reminders per job before you are asked.
pub(crate) const MAX_NUDGES: u32 = 2;
/// How long a prompt may wait for a quiet CLI before you are asked to look.
pub(crate) const UNTAKEN_AFTER: Duration = Duration::from_secs(2 * 60);
/// How often a session is started for one stage before the stage fails.
const MAX_STARTS: u32 = 3;

/// Sessions with an open job: a running stage, or a task they were asked to write and haven't
/// submitted since. `s` is the session, `st` its running stage.
const JOB: &str = "FROM agent_session s
    LEFT JOIN stage_execution st ON st.session_id = s.id AND st.status = 'running'
    WHERE (st.id IS NOT NULL OR (
        s.task_id IS NOT NULL AND s.task_workspace_id IS NULL AND s.assignment_id IS NULL
        AND EXISTS (SELECT 1 FROM task t WHERE t.id = s.task_id
                    AND t.lifecycle_state IN ('inbox', 'backlog'))
        AND NOT EXISTS (SELECT 1 FROM activity_log l
            WHERE l.entity_type = 'task' AND l.entity_id = s.task_id
              AND l.action = 'intake.submitted' AND l.created_at >= s.created_at)))";

/// What a session with an open job needs next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Need {
    /// Its prompt still waits.
    Untaken,
    /// It is idle with its job open.
    Idle,
}

struct Due {
    session: SessionId,
    need: Need,
    at: UnixMs,
}

fn ms(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// The reactor that reminds agents and asks you (see the module docs).
pub(crate) struct Watch {
    pub(crate) nudge_after: Duration,
    pub(crate) untaken_after: Duration,
}

impl Default for Watch {
    fn default() -> Self {
        Self {
            nudge_after: NUDGE_AFTER,
            untaken_after: UNTAKEN_AFTER,
        }
    }
}

impl Watch {
    /// Every session that will need a reminder or your eyes if nothing moves, and when. One
    /// that already asked you something waits for your answer instead.
    fn due(&self, c: &Connection) -> Result<Vec<Due>> {
        let mut stmt = c.prepare_cached(&format!(
            "SELECT s.id, s.status,
               (SELECT max(ch.created_at) FROM session_status_change ch WHERE ch.session_id = s.id),
               s.last_output_at,
               (SELECT max(m.created_at) FROM delivery d JOIN message m ON m.id = d.message_id
                WHERE d.recipient_session_id = s.id AND d.state = 'queued' AND m.kind = 'prompt')
             {JOB} AND s.status IN ('running', 'idle')
               AND NOT EXISTS (SELECT 1 FROM approval a
                               WHERE a.session_id = s.id AND a.status = 'pending')"
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, Option<i64>>(4)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, status, moved, output, queued) = row?;
            let (need, at) = match (queued, status.as_str()) {
                // Quiet for as long as it waited: a CLI still printing is still working.
                (Some(sent), _) => (
                    Need::Untaken,
                    sent.max(output.unwrap_or(0)) + ms(self.untaken_after),
                ),
                (None, "idle") => (Need::Idle, moved.unwrap_or(0) + ms(self.nudge_after)),
                _ => continue,
            };
            out.push(Due {
                session: id.parse()?,
                need,
                at: UnixMs::from_millis(at),
            });
        }
        Ok(out)
    }
}

/// The stage name and workspace, or that it writes the task: what the session is on.
fn job_name(c: &Connection, session: SessionId) -> Result<String> {
    let key: String = c.query_row(
        "SELECT ifnull((SELECT key FROM task WHERE id = s.task_id), '') FROM agent_session s
         WHERE s.id = ?1",
        [session.to_string()],
        |r| r.get(0),
    )?;
    let Some(stage) = executor::running_for(c, session)? else {
        return Ok(format!("writing {key}"));
    };
    let (_, graph) = executor::track_graph(c, stage.data.workspace_execution_id)?;
    let name = executor::stage_of(&graph, &stage.data.stage_key)?
        .name
        .clone();
    Ok(format!("{name} on {key}"))
}

/// Reminders this session got for its current job.
fn nudges(c: &Connection, session: SessionId) -> Result<u32> {
    Ok(c.query_row(
        "SELECT count(*) FROM delivery d JOIN message m ON m.id = d.message_id
         WHERE d.recipient_session_id = ?1 AND m.kind = 'nudge' AND m.rowid > ifnull(
           (SELECT max(p.rowid) FROM delivery pd JOIN message p ON p.id = pd.message_id
            WHERE pd.recipient_session_id = ?1 AND p.kind = 'prompt'), 0)",
        [session.to_string()],
        |r| r.get(0),
    )?)
}

/// Asks you about `session` with a blocker of Tako's own (no agent asked it).
///
/// # Errors
///
/// A database error.
pub(crate) fn ask(
    c: &Connection,
    session: SessionId,
    title: String,
    body: String,
) -> Result<Vec<Change>> {
    let Some(s) = repo::get::<AgentSession>(c, session)?.map(|s| s.data) else {
        return Ok(Vec::new());
    };
    let id = ApprovalId::from_parts(now(), random_u128());
    repo::insert(
        c,
        id,
        &Approval {
            project_id: s.project_id,
            task_id: s.task_id,
            requested_by_agent_id: None,
            approval_type: ApprovalType::Blocker,
            title,
            body: Some(body),
            options_json: None,
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: Some(session),
        },
    )?;
    Ok(vec![Change {
        project_id: Some(s.project_id),
        entity_type: EntityType::Approval,
        entity_id: id.to_string(),
        action: "approval.created",
        data: Some(json!({ "type": "blocker", "session": session.to_string() })),
    }])
}

/// Withdraws Tako's own blockers whose session moved on: it works again, or its job is over.
fn withdraw(c: &Connection) -> Result<Vec<Change>> {
    let ids: Vec<String> = c
        .prepare_cached(&format!(
            "SELECT a.id FROM approval a
             WHERE a.status = 'pending' AND a.type = 'blocker'
               AND a.requested_by_agent_id IS NULL AND a.session_id IS NOT NULL
               AND NOT EXISTS (SELECT 1 {JOB} AND s.id = a.session_id AND (
                   s.status NOT IN ('running', 'waiting_approval')
                   OR EXISTS (SELECT 1 FROM delivery d JOIN message m ON m.id = d.message_id
                              WHERE d.recipient_session_id = s.id AND d.state = 'queued'
                                AND m.kind = 'prompt')))"
        ))?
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
            continue;
        };
        row.data.status = to;
        row.data.decided_at = Some(now());
        repo::update(c, id, &row.data)?;
        changes.push(Change {
            project_id: Some(row.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: id.to_string(),
            action: "approval.decided",
            data: Some(json!({ "type": "blocker", "status": to.to_string() })),
        });
    }
    Ok(changes)
}

impl crate::reactor::Reactor for Watch {
    fn name(&self) -> &'static str {
        "orchestrator.watch"
    }

    fn handles(&self, action: &str) -> bool {
        action == "message.delivered"
            || action == "session.status_changed"
            || action == "intake.submitted"
            || action.starts_with("stage.")
    }

    fn handle(
        &mut self,
        conn: &Connection,
        _event: &tako_proto::methods::ActivityEntry,
    ) -> Result<Vec<Change>> {
        withdraw(conn)
    }

    fn timers(&self, conn: &Connection) -> Result<Vec<Timer>> {
        Ok(self
            .due(conn)?
            .into_iter()
            .map(|d| Timer {
                key: d.session.to_string(),
                at: d.at,
            })
            .collect())
    }

    fn on_timer(&mut self, conn: &Connection, timer: &Timer, now: UnixMs) -> Result<Vec<Change>> {
        let session: SessionId = timer.key.parse()?;
        let Some(due) = self
            .due(conn)?
            .into_iter()
            .find(|d| d.session == session && d.at <= now)
        else {
            return Ok(Vec::new());
        };
        let job = job_name(conn, session)?;
        let handle = repo::get::<AgentSession>(conn, session)?
            .map(|s| s.data.handle)
            .unwrap_or_default();
        if due.need == Need::Untaken {
            return ask(
                conn,
                session,
                format!("{handle} hasn't started {job}"),
                "Its CLI isn't at its prompt yet. Open the session: it may be waiting at a \
                 sign-in, trust or update screen. Tako types the job as soon as the CLI is ready."
                    .to_owned(),
            );
        }
        if nudges(conn, session)? >= MAX_NUDGES {
            return ask(
                conn,
                session,
                format!("{handle} stopped before finishing {job}"),
                "It was reminded and is still idle. Open the session to see where it stands; an \
                 answer here is typed to it."
                    .to_owned(),
            );
        }
        let how = if executor::running_for(conn, session)?.is_some() {
            "Run `tako stage done \"summary\"` if it is finished, or `tako stage fail \"why\"` if \
             it can't be. If you need the user, ask with `tako approval clarify \"question\"`. \
             Otherwise carry on."
        } else {
            "Submit it with `tako intake submit -` as your prompt says. If you need the user, ask \
             with `tako approval clarify \"question\"`. Otherwise carry on."
        };
        send::prompt(
            conn,
            session,
            MessageKind::Nudge,
            &format!("You are still on {job}, and nobody is watching this terminal. {how}"),
        )
    }
}

/// A running stage whose session has no process and won't come back by itself.
struct Lost {
    stage: StageExecutionId,
    session: SessionId,
    closed: bool,
    starts: u32,
}

fn lost(c: &Connection) -> Result<Vec<Lost>> {
    let mut stmt = c.prepare(
        "SELECT st.id, s.id, s.status = 'closed',
           (SELECT count(*) FROM delivery d JOIN message m ON m.id = d.message_id
            WHERE d.recipient_session_id = s.id AND m.kind = 'prompt'
              AND m.created_at >= st.started_at)
         FROM stage_execution st JOIN agent_session s ON s.id = st.session_id
         JOIN workspace_execution we ON we.id = st.workspace_execution_id
         JOIN execution_run er ON er.id = we.run_id AND er.status = 'running'
         JOIN task t ON t.id = er.task_id AND t.lifecycle_state = 'in_progress'
         WHERE st.status = 'running'
           -- One you stopped waits for you; an interrupted one resumes with the daemon.
           AND (s.status IN ('failed', 'completed', 'closed')
                OR (s.status = 'stopped' AND s.stop_reason <> 'user'))
         ORDER BY st.rowid",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, bool>(2)?,
            r.get::<_, u32>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (stage, session, closed, starts) = row?;
        out.push(Lost {
            stage: stage.parse()?,
            session: session.parse()?,
            closed,
            starts,
        });
    }
    Ok(out)
}

/// Starts again every session that ended with its stage still running (see the module docs).
pub(crate) fn revive(registry: &Arc<Registry>) {
    let found = match lost(&command::lock(registry.db())) {
        Ok(found) => found,
        Err(e) => {
            warn!("watch: listing lost sessions failed: {e:#}");
            return;
        }
    };
    for l in found {
        let started = if l.closed {
            Err("its session was closed".to_owned())
        } else if l.starts >= MAX_STARTS {
            Err(format!("its session ended {} times", l.starts))
        } else {
            match recovery::resume(registry, l.session, false) {
                Ok(Resumed::Started(which)) => Ok(which == Which::Launch),
                Ok(Resumed::WatchOnly) => Err("its worktree is gone".to_owned()),
                Err(e) => Err(format!("its session didn't start again: {e:#}")),
            }
        };
        let done =
            command::run(
                registry.db(),
                registry.events(),
                &Actor::daemon(),
                |c| match &started {
                    Ok(afresh) => {
                        let text = brief::stage(c, l.stage, *afresh)?;
                        Ok(((), send::prompt(c, l.session, MessageKind::Prompt, &text)?))
                    }
                    Err(why) => match repo::get::<StageExecution>(c, l.stage)? {
                        Some(stage) => Ok(((), executor::lose(c, stage, why, now())?.1)),
                        None => Ok(((), Vec::new())),
                    },
                },
            );
        if let Err(e) = done {
            warn!(session = %l.session, "watch: reviving a stage failed: {e:#}");
        }
    }
}

/// Asks you about every session that ended before it submitted the task it was writing.
///
/// # Errors
///
/// A database error.
pub(crate) fn unwritten(c: &Connection) -> Result<((), Vec<Change>)> {
    let rows: Vec<(String, String, String)> = c
        .prepare_cached(&format!(
            "SELECT s.id, s.handle, s.task_id {JOB} AND st.id IS NULL
               AND (s.status IN ('failed', 'completed')
                    OR (s.status = 'stopped' AND s.stop_reason <> 'user'))
               -- Asked once, and only about the newest try.
               AND NOT EXISTS (SELECT 1 FROM approval a WHERE a.session_id = s.id
                               AND a.type = 'blocker' AND a.requested_by_agent_id IS NULL)
               AND NOT EXISTS (SELECT 1 FROM agent_session n WHERE n.task_id = s.task_id
                               AND n.task_workspace_id IS NULL AND n.rowid > s.rowid)"
        ))?
        .query_map(params![], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut changes = Vec::new();
    for (session, handle, task) in rows {
        let task: TaskId = task.parse()?;
        let key: String = c.query_row(
            "SELECT key FROM task WHERE id = ?1",
            [task.to_string()],
            |r| r.get(0),
        )?;
        changes.extend(ask(
            c,
            session.parse()?,
            format!("{handle} stopped before {key} was written"),
            "Open the session to see why: its CLI may not be installed or signed in. Then ask the \
             Writer again from the task, or fill the task in yourself."
                .to_owned(),
        )?);
    }
    Ok(((), changes))
}
