//! Session scoping for workflow stages (plan step 10.2): one session per task + workspace +
//! agent.
//!
//! The same agent running several stages of one task in one workspace keeps one session (one
//! tab, one context); a different agent, a different workspace or a different task gets its own.
//! [`lookup_or_create`] runs inside the caller's write transaction: it reuses the live session
//! for the scope, or creates one. The partial unique index `agent_session_live_scope` backs it,
//! so if two stages race to create the same session, the second insert is refused and it takes
//! the session the first one made.
//!
//! A session that stopped or failed (a crash) is still the scope's session: the caller resumes
//! it with the adapter's resume command. After `/clear` or a closed session, the next stage
//! starts a new one and gets the closed one's id as `previous`, so its prompt can carry a
//! handoff summary (the session's recap).

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_core::UnixMs;
use tako_core::ids::{AgentId, SessionId, TaskId, TaskWorkspaceId};
use tako_core::status::SessionStatus;
use tako_db::repo::{self, Record, session::AgentSession};
use tako_db::{Constraint, DbError};

use super::lifecycle::{self, NewSession};
use crate::command::Change;

/// The key a stage's session is found by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Scope {
    pub(crate) task_id: TaskId,
    pub(crate) task_workspace_id: TaskWorkspaceId,
    pub(crate) agent_id: AgentId,
}

impl Scope {
    /// The scope a new session row belongs to, when it has a task workspace.
    pub(crate) fn of(new: &NewSession) -> Option<Self> {
        Some(Self {
            task_id: new.task_id?,
            task_workspace_id: new.task_workspace_id?,
            agent_id: new.agent_id,
        })
    }
}

/// What [`lookup_or_create`] found or made.
#[derive(Debug)]
pub(crate) enum Scoped {
    /// The scope's live session. `resume` is true when it has no process (stopped, failed or
    /// interrupted) and the caller must resume it before pasting the stage prompt.
    Reuse {
        session: Record<AgentSession>,
        resume: bool,
    },
    /// A new session row in `starting`. `previous` is the scope's last closed session, if any,
    /// whose recap becomes the handoff summary.
    Created {
        session: Record<AgentSession>,
        previous: Option<SessionId>,
        changes: Vec<Change>,
    },
}

impl Scoped {
    /// The session either way.
    pub(crate) fn session(&self) -> &Record<AgentSession> {
        match self {
            Self::Reuse { session, .. } | Self::Created { session, .. } => session,
        }
    }
}

/// The scope's live (not closed) session.
///
/// # Errors
///
/// A database error.
pub(crate) fn live(conn: &Connection, scope: Scope) -> Result<Option<Record<AgentSession>>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM agent_session WHERE task_id = ?1 AND task_workspace_id = ?2 \
             AND agent_id = ?3 AND closed_at IS NULL",
            params![
                scope.task_id.to_string(),
                scope.task_workspace_id.to_string(),
                scope.agent_id.to_string()
            ],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => Ok(repo::get::<AgentSession>(conn, id.parse()?)?),
        None => Ok(None),
    }
}

/// The scope's most recently closed session.
fn last_closed(conn: &Connection, scope: Scope) -> Result<Option<SessionId>> {
    let id: Option<String> = conn
        .query_row(
            "SELECT id FROM agent_session WHERE task_id = ?1 AND task_workspace_id = ?2 \
             AND agent_id = ?3 AND closed_at IS NOT NULL ORDER BY closed_at DESC, id DESC LIMIT 1",
            params![
                scope.task_id.to_string(),
                scope.task_workspace_id.to_string(),
                scope.agent_id.to_string()
            ],
            |r| r.get(0),
        )
        .optional()?;
    Ok(id.map(|id| id.parse()).transpose()?)
}

fn reuse(session: Record<AgentSession>) -> Scoped {
    let resume =
        !lifecycle::is_live(session.data.status) && session.data.status != SessionStatus::Closed;
    Scoped::Reuse { session, resume }
}

/// Reuses the live session for `new`'s task + workspace + agent, or creates one. Run it inside
/// the caller's write transaction ([`crate::command::run`]).
///
/// # Errors
///
/// When `new` has no task or task workspace (stage sessions always have both), or a write
/// fails for any reason other than a racing twin.
pub(crate) fn lookup_or_create(conn: &Connection, new: &NewSession, at: UnixMs) -> Result<Scoped> {
    let Some(scope) = Scope::of(new) else {
        bail!("a stage session needs a task and a task workspace");
    };
    if let Some(session) = live(conn, scope)? {
        return Ok(reuse(session));
    }
    let previous = last_closed(conn, scope)?;
    match lifecycle::create(conn, new, at) {
        Ok((session, changes)) => Ok(Scoped::Created {
            session,
            previous,
            changes,
        }),
        Err(e) if is_unique(&e) => match live(conn, scope)? {
            // Another stage made the scope's session between the lookup and the insert.
            Some(session) => Ok(reuse(session)),
            None => Err(e),
        },
        Err(e) => Err(e),
    }
}

fn is_unique(e: &anyhow::Error) -> bool {
    e.downcast_ref::<DbError>()
        .and_then(DbError::constraint)
        .or_else(|| {
            e.downcast_ref::<rusqlite::Error>()
                .and_then(|s| DbError::from(clone_sqlite(s)).constraint())
        })
        == Some(Constraint::Unique)
}

/// `rusqlite::Error` isn't `Clone`; keep only what `constraint()` reads.
fn clone_sqlite(e: &rusqlite::Error) -> rusqlite::Error {
    match e {
        rusqlite::Error::SqliteFailure(code, msg) => {
            rusqlite::Error::SqliteFailure(*code, msg.clone())
        }
        _ => rusqlite::Error::InvalidQuery,
    }
}
