//! Delivery: each live session's actor types its pending copies through the lanes
//! ([`super::lanes`]); copies live in the database, so nothing is lost across a restart, a stop
//! or a clear. Unread urgent copies also reach your Inbox after [`ESCALATE_AFTER`].

use std::time::Duration;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{DeliveryId, MessageId, ProjectId, SessionId};
use tako_core::machine::delivery::{self, DeliveryEvent};
use tako_core::status::{DeliveryState, EntityType};
use tako_db::repo::{self, message::Delivery};

use super::lanes::Pending;
use crate::command::Change;
use crate::lifecycle::now;
use crate::timer::Timer;

/// How long an urgent copy may stay unread before your Inbox gets one too.
pub(crate) const ESCALATE_AFTER: Duration = Duration::from_secs(5 * 60);
/// Pasting attempts before a copy is failed.
const MAX_ATTEMPTS: u32 = 3;

/// `session`'s copies still to type, oldest first.
///
/// # Errors
///
/// A database error.
pub(crate) fn pending(c: &Connection, session: SessionId) -> Result<Vec<Pending>> {
    let mut stmt = c.prepare_cached(
        "SELECT d.id, d.state, m.rowid,
                ifnull(fs.handle, CASE m.to_kind WHEN 'workspace' THEN 'tako' ELSE 'user' END),
                m.priority, m.created_at, m.body
         FROM delivery d JOIN message m ON m.id = d.message_id
         LEFT JOIN agent_session fs ON fs.id = m.from_session_id
         WHERE d.recipient_session_id = ?1 AND d.state IN ('queued', 'pasting')
         ORDER BY m.rowid",
    )?;
    let rows = stmt.query_map([session.to_string()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, state, number, from, priority, sent_at, body) = row?;
        out.push(Pending {
            id: id.parse()?,
            state: state.parse()?,
            number,
            // Nobody: you, or Tako's own note to a worktree (claims::CommitNotes).
            from,
            urgent: priority == "urgent",
            sent_at: UnixMs::from_millis(sent_at),
            body,
        });
    }
    Ok(out)
}

/// Moves each copy in `ids` on `event` (through the delivery table). A failed paste (`Fail`)
/// counts an attempt and only fails the copy at [`MAX_ATTEMPTS`]; until then it is queued again.
///
/// # Errors
///
/// A database error, or a move the table refuses.
pub(crate) fn mark(
    c: &Connection,
    ids: &[DeliveryId],
    event: DeliveryEvent,
    error: Option<&str>,
) -> Result<Vec<Change>> {
    let at = now();
    let mut changes = Vec::new();
    for &id in ids {
        let mut row = repo::get::<Delivery>(c, id)?.ok_or_else(|| anyhow!("no delivery {id}"))?;
        let d = &mut row.data;
        match event {
            DeliveryEvent::Paste => d.attempts += 1,
            DeliveryEvent::Pasted => d.delivered_at = Some(at),
            DeliveryEvent::Read => d.read_at = Some(at),
            DeliveryEvent::Fail | DeliveryEvent::Expire => d.error = error.map(str::to_owned),
        }
        let retry = event == DeliveryEvent::Fail && d.attempts < MAX_ATTEMPTS;
        d.state = if retry {
            DeliveryState::Queued
        } else {
            delivery::transition(d.state, event)?
        };
        repo::update(c, id, d)?;
        let project: String = c.query_row(
            "SELECT project_id FROM message WHERE id = ?1",
            [d.message_id.to_string()],
            |r| r.get(0),
        )?;
        changes.push(Change {
            project_id: Some(project.parse::<ProjectId>()?),
            entity_type: EntityType::Message,
            entity_id: d.message_id.to_string(),
            action: match (event, retry) {
                (DeliveryEvent::Paste, _) => "message.pasting",
                (DeliveryEvent::Pasted, _) => "message.delivered",
                (DeliveryEvent::Read, _) => "message.read",
                (DeliveryEvent::Fail, true) => "message.retry",
                (DeliveryEvent::Fail, false) => "message.failed",
                (DeliveryEvent::Expire, _) => "message.expired",
            },
            data: Some(json!({
                "delivery": id.to_string(),
                "session": d.recipient_session_id.map(|s| s.to_string()),
            })),
        });
    }
    Ok(changes)
}

/// After a clear: copies still to type for the closed tab go to the next one.
///
/// # Errors
///
/// A database error.
pub(crate) fn follow_clear(c: &Connection, old: SessionId, next: SessionId) -> Result<usize> {
    Ok(c.execute(
        "UPDATE delivery SET recipient_session_id = ?2, updated_at = ?3
         WHERE recipient_session_id = ?1 AND state IN ('queued', 'pasting')",
        params![old.to_string(), next.to_string(), now().as_millis()],
    )?)
}

/// Puts unread urgent copies in your Inbox too, once they have waited [`ESCALATE_AFTER`]
/// (or `after`, in tests).
pub(crate) struct Escalate {
    pub(crate) after: Duration,
}

impl Escalate {
    /// Urgent messages with a copy delivered but unread and no Inbox copy yet: (message, when
    /// its earliest unread copy was delivered).
    fn waiting(c: &Connection) -> Result<Vec<(MessageId, UnixMs)>> {
        let mut stmt = c.prepare_cached(
            "SELECT m.id, min(d.delivered_at) FROM message m
             JOIN delivery d ON d.message_id = m.id
             WHERE m.priority = 'urgent' AND d.state = 'delivered' AND d.read_at IS NULL
               AND d.recipient_session_id IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM delivery u
                               WHERE u.message_id = m.id AND u.recipient_session_id IS NULL)
             GROUP BY m.id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (id, at) = row?;
            out.push((id.parse()?, UnixMs::from_millis(at)));
        }
        Ok(out)
    }
}

impl crate::reactor::Reactor for Escalate {
    fn name(&self) -> &'static str {
        "messaging.escalate"
    }

    fn handles(&self, _action: &str) -> bool {
        false
    }

    fn handle(
        &mut self,
        _conn: &Connection,
        _event: &tako_proto::methods::ActivityEntry,
    ) -> Result<Vec<Change>> {
        Ok(Vec::new())
    }

    fn timers(&self, conn: &Connection) -> Result<Vec<Timer>> {
        Ok(Self::waiting(conn)?
            .into_iter()
            .map(|(id, at)| Timer {
                key: id.to_string(),
                at: at.checked_add(self.after).unwrap_or(at),
            })
            .collect())
    }

    fn on_timer(&mut self, conn: &Connection, timer: &Timer, now: UnixMs) -> Result<Vec<Change>> {
        let id: MessageId = timer.key.parse()?;
        let due = Self::waiting(conn)?
            .into_iter()
            .any(|(m, at)| m == id && at.checked_add(self.after).unwrap_or(at) <= now);
        if !due || !super::send::inbox_copy(conn, id)? {
            return Ok(Vec::new());
        }
        let project: String = conn.query_row(
            "SELECT project_id FROM message WHERE id = ?1",
            [&timer.key],
            |r| r.get(0),
        )?;
        Ok(vec![Change {
            project_id: Some(project.parse()?),
            entity_type: EntityType::Message,
            entity_id: timer.key.clone(),
            action: "message.escalated",
            data: None,
        }])
    }
}
