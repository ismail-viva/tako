//! Sending: recipients are resolved when the message is sent, and each gets its own delivery.
//!
//! Targets: a handle (`vega@SHOP-42.fe`), `@code` (that agent's open sessions, on the caller's
//! task when it has some there), `@task` and `@workspace:be` (everyone on the caller's task, or
//! in that workspace of it), `@lead` (the task's lead) and `@user` (your Inbox only, and only
//! with `may_message_user`). The sender's own sessions never get a copy. Sessions that are
//! stopped still get one; it waits for them to resume.
//!
//! Of the sessions a target names, only the ones the workflow lets the sender message get the
//! message ([`super::rule`]); a reply is always allowed.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_core::ids::{DeliveryId, MessageId, ProjectId, SessionId, TaskId};
use tako_core::status::{DeliveryState, EntityType, MessageKind, MessagePriority, MessageTarget};
use tako_db::repo::{
    self,
    message::{Delivery, Message},
    session::AgentSession,
};
use tako_proto::agent::Sent;
use tako_proto::rpc::{ErrorCode, ErrorObject};

use crate::auth::{Identity, Permission};
use crate::command::Change;
use crate::lifecycle::{now, random_u128};

/// Who a message goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    pub(crate) kind: MessageTarget,
    /// Code name, task key or workspace code; `None` for you.
    pub(crate) to_ref: Option<String>,
    /// Recipient sessions and their handles; empty for you.
    pub(crate) sessions: Vec<(SessionId, String)>,
}

fn unknown(text: String) -> ErrorObject {
    ErrorObject::new(ErrorCode::UnknownHandle, text)
}

fn db(e: impl std::fmt::Display) -> ErrorObject {
    ErrorObject::new(ErrorCode::Internal, e.to_string())
}

/// Open sessions in the caller's project (not the caller's own) matching `cond` (on `s`, `w`,
/// `twa` and `a`, with `?3` and `?4` bound to `third` and `fourth`), oldest first.
fn sessions(
    c: &Connection,
    me: &Identity,
    cond: &str,
    third: Option<&str>,
    fourth: Option<&str>,
) -> Result<Vec<(SessionId, String)>, ErrorObject> {
    let sql = format!(
        "SELECT s.id, s.handle FROM agent_session s
         JOIN agent a ON a.id = s.agent_id
         LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
         LEFT JOIN workspace w ON w.id = tw.workspace_id
         LEFT JOIN task_workspace_agent twa ON twa.id = s.assignment_id
         WHERE s.closed_at IS NULL AND s.project_id = ?1 AND s.token_hash <> ?2 AND ({cond})
           -- Always true: keeps ?3 and ?4 in the statement whatever `cond` uses.
           AND ifnull(?3, 1) IS NOT NULL AND ifnull(?4, 1) IS NOT NULL
         ORDER BY s.created_at, s.seq"
    );
    let mut stmt = c.prepare(&sql).map_err(db)?;
    let rows = stmt
        .query_map(params![me.project_id, me.token_hash, third, fourth], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(db)?;
    let mut out = Vec::new();
    for row in rows {
        let (id, handle) = row.map_err(db)?;
        out.push((id.parse().map_err(db)?, handle));
    }
    Ok(out)
}

/// Resolves `to` for the caller.
///
/// # Errors
///
/// [`ErrorCode::UnknownHandle`] when nobody matches, [`ErrorCode::NotAssigned`] for a task
/// target without a task, [`ErrorCode::NotPermitted`] for `@user` without the flag.
pub(crate) fn resolve(c: &Connection, me: &Identity, to: &str) -> Result<Target, ErrorObject> {
    let target = |kind, to_ref: Option<String>, sessions| Target {
        kind,
        to_ref,
        sessions,
    };
    let found = |t: Target, what: &str| {
        if t.sessions.is_empty() {
            Err(unknown(format!("unknown handle: no one but you is {what}")))
        } else {
            Ok(t)
        }
    };
    match to {
        "@user" => {
            me.require(Permission::MessageUser)?;
            Ok(target(MessageTarget::User, None, Vec::new()))
        }
        "@task" => {
            let task = me.task()?;
            let key = task_key(c, task)?;
            let s = sessions(c, me, "s.task_id = ?3", Some(task), None)?;
            found(target(MessageTarget::Task, Some(key), s), "on the task")
        }
        "@lead" => {
            let task = me.task()?;
            let s = sessions(
                c,
                me,
                "s.task_id = ?3 AND twa.is_lead = 1",
                Some(task),
                None,
            )?;
            let code = code_of(c, s.first().map(|(id, _)| *id))?;
            found(target(MessageTarget::Agent, code, s), "the task's lead")
        }
        _ if to.starts_with("@workspace:") => {
            let task = me.task()?;
            let ws = &to["@workspace:".len()..];
            let s = sessions(
                c,
                me,
                "s.task_id = ?3 AND (w.short_code = ?4 OR w.name = ?4)",
                Some(task),
                Some(ws),
            )?;
            found(
                target(MessageTarget::Workspace, Some(ws.to_owned()), s),
                &format!("in workspace {ws} on the task"),
            )
        }
        _ if to.starts_with('@') => {
            let code = &to[1..];
            let all = sessions(c, me, "a.code_name = ?4", None, Some(code))?;
            let on_task: Vec<_> = match &me.task_id {
                Some(task) => sessions(
                    c,
                    me,
                    "a.code_name = ?4 AND s.task_id = ?3",
                    Some(task),
                    Some(code),
                )?,
                None => Vec::new(),
            };
            let s = if on_task.is_empty() {
                all.last().cloned().into_iter().collect()
            } else {
                on_task
            };
            found(
                target(MessageTarget::Agent, Some(code.to_owned()), s),
                &format!("@{code}"),
            )
        }
        handle => {
            let s: Vec<_> = sessions(c, me, "s.handle = ?4", None, Some(handle))?
                .into_iter()
                .last()
                .into_iter()
                .collect();
            let code = code_of(c, s.first().map(|(id, _)| *id))?;
            found(target(MessageTarget::Agent, code, s), handle)
        }
    }
}

fn task_key(c: &Connection, task: &str) -> Result<String, ErrorObject> {
    c.query_row("SELECT key FROM task WHERE id = ?1", [task], |r| r.get(0))
        .map_err(db)
}

fn code_of(c: &Connection, session: Option<SessionId>) -> Result<Option<String>, ErrorObject> {
    let Some(session) = session else {
        return Ok(None);
    };
    c.query_row(
        "SELECT a.code_name FROM agent_session s JOIN agent a ON a.id = s.agent_id
         WHERE s.id = ?1",
        [session.to_string()],
        |r| r.get(0),
    )
    .optional()
    .map_err(db)
}

/// A message's short number (`m81` is 81).
///
/// # Errors
///
/// [`ErrorCode::InvalidParams`] for anything else.
pub(crate) fn number(short: &str) -> Result<i64, ErrorObject> {
    short
        .strip_prefix('m')
        .unwrap_or(short)
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| {
            ErrorObject::new(
                ErrorCode::InvalidParams,
                format!("{short:?} is not a message (they look like m81)"),
            )
        })
}

/// Writes the message and one delivery per recipient.
///
/// # Errors
///
/// A database error.
pub(crate) fn send(
    c: &Connection,
    me: &Identity,
    target: &Target,
    body: &str,
    urgent: bool,
    reply_to: Option<MessageId>,
) -> Result<(Sent, Vec<Change>)> {
    let task = me
        .task_id
        .as_deref()
        .map(str::parse::<TaskId>)
        .transpose()?;
    let from = Some(me.session_id.parse()?);
    post(
        c,
        me.project_id.parse()?,
        task,
        from,
        target,
        body,
        urgent,
        reply_to,
    )
}

/// Writes a message from `from` (a session, or nobody for you and Tako's own notes) and one
/// delivery per recipient.
///
/// # Errors
///
/// A database error.
#[allow(clippy::too_many_arguments)]
pub(crate) fn post(
    c: &Connection,
    project: ProjectId,
    task: Option<TaskId>,
    from: Option<SessionId>,
    target: &Target,
    body: &str,
    urgent: bool,
    reply_to: Option<MessageId>,
) -> Result<(Sent, Vec<Change>)> {
    write(
        c,
        project,
        task,
        from,
        target,
        body,
        urgent,
        reply_to,
        MessageKind::Message,
    )
}

/// Sends `session` a prompt or a nudge from Tako. A new prompt replaces the ones the session
/// hasn't been given yet, so it is only ever told its current job.
///
/// # Errors
///
/// A database error, or an unknown session.
pub(crate) fn prompt(
    c: &Connection,
    session: SessionId,
    kind: MessageKind,
    body: &str,
) -> Result<Vec<Change>> {
    let s = repo::get::<AgentSession>(c, session)?
        .ok_or_else(|| anyhow::anyhow!("no session {session}"))?
        .data;
    c.execute(
        "UPDATE delivery SET state = 'failed', error = ?2
         WHERE recipient_session_id = ?1 AND state = 'queued'
           AND message_id IN (SELECT id FROM message WHERE kind <> 'message')",
        [session.to_string().as_str(), tako_proto::feed::REPLACED],
    )?;
    let target = Target {
        kind: MessageTarget::Agent,
        to_ref: code_of(c, Some(session))?,
        sessions: vec![(session, s.handle)],
    };
    let (_, changes) = write(
        c,
        s.project_id,
        s.task_id,
        None,
        &target,
        body,
        false,
        None,
        kind,
    )?;
    Ok(changes)
}

#[allow(clippy::too_many_arguments)]
fn write(
    c: &Connection,
    project: ProjectId,
    task: Option<TaskId>,
    from: Option<SessionId>,
    target: &Target,
    body: &str,
    urgent: bool,
    reply_to: Option<MessageId>,
    kind: MessageKind,
) -> Result<(Sent, Vec<Change>)> {
    let at = now();
    let message = Message {
        project_id: project,
        task_id: task,
        from_session_id: from,
        to_kind: target.kind,
        to_ref: target.to_ref.clone(),
        priority: if urgent {
            MessagePriority::Urgent
        } else {
            MessagePriority::Normal
        },
        body: body.to_owned(),
        reply_to_id: reply_to,
        kind,
    };
    let id = repo::insert(c, MessageId::from_parts(at, random_u128()), &message)?.id;
    let mut to = Vec::new();
    if target.kind == MessageTarget::User {
        inbox_copy(c, id)?;
        to.push("user".to_owned());
    }
    for (session, handle) in &target.sessions {
        let copy = Delivery {
            message_id: id,
            recipient_session_id: Some(*session),
            state: DeliveryState::Queued,
            attempts: 0,
            delivered_at: None,
            read_at: None,
            error: None,
        };
        repo::insert(c, DeliveryId::from_parts(at, random_u128()), &copy)?;
        to.push(handle.clone());
    }
    let number: i64 = c.query_row(
        "SELECT rowid FROM message WHERE id = ?1",
        [id.to_string()],
        |r| r.get(0),
    )?;
    let change = Change {
        project_id: Some(project),
        entity_type: EntityType::Message,
        entity_id: id.to_string(),
        action: "message.sent",
        data: Some(json!({
            "number": number,
            "priority": message.priority.to_string(),
            "to_kind": target.kind.to_string(),
            "recipients": to.len(),
        })),
    };
    Ok((
        Sent {
            message: format!("m{number}"),
            to,
        },
        vec![change],
    ))
}

/// Puts a copy of `message` in your Inbox (delivered: nothing is pasted for it). Returns false
/// when it is there already.
///
/// # Errors
///
/// A database error.
pub(crate) fn inbox_copy(c: &Connection, message: MessageId) -> Result<bool> {
    let there: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM delivery
                        WHERE message_id = ?1 AND recipient_session_id IS NULL)",
        [message.to_string()],
        |r| r.get(0),
    )?;
    if there {
        return Ok(false);
    }
    let copy = Delivery {
        message_id: message,
        recipient_session_id: None,
        state: DeliveryState::Delivered,
        attempts: 0,
        delivered_at: Some(now()),
        read_at: None,
        error: None,
    };
    repo::insert(c, DeliveryId::from_parts(now(), random_u128()), &copy)?;
    Ok(true)
}

/// The target for a reply to message `number`, which the caller must have received: its sender's
/// session now (the new tab after a clear), or you.
///
/// # Errors
///
/// [`ErrorCode::InvalidParams`] when the caller didn't get that message,
/// [`ErrorCode::UnknownHandle`] when the sender has no open session.
pub(crate) fn reply_target(
    c: &Connection,
    me: &Identity,
    number: i64,
) -> Result<(MessageId, Target), ErrorObject> {
    let found: Option<(String, Option<String>)> = c
        .query_row(
            "SELECT m.id, fs.token_hash FROM message m
             JOIN delivery d ON d.message_id = m.id
             JOIN agent_session rs ON rs.id = d.recipient_session_id
             LEFT JOIN agent_session fs ON fs.id = m.from_session_id
             WHERE m.rowid = ?1 AND rs.token_hash = ?2",
            params![number, me.token_hash],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db)?;
    let Some((id, sender)) = found else {
        return Err(not_yours(number));
    };
    let id: MessageId = id.parse().map_err(db)?;
    let Some(sender) = sender else {
        // From you: a reply needs no flag.
        return Ok((
            id,
            Target {
                kind: MessageTarget::User,
                to_ref: None,
                sessions: Vec::new(),
            },
        ));
    };
    let s: Vec<_> = sessions(c, me, "s.token_hash = ?4", None, Some(&sender))?
        .into_iter()
        .last()
        .into_iter()
        .collect();
    let code = code_of(c, s.first().map(|(id, _)| *id))?;
    if s.is_empty() {
        return Err(unknown(format!(
            "unknown handle: the sender of m{number} has no open session"
        )));
    }
    Ok((
        id,
        Target {
            kind: MessageTarget::Agent,
            to_ref: code,
            sessions: s,
        },
    ))
}

/// The error for a message the caller didn't send or get.
pub(crate) fn not_yours(number: i64) -> ErrorObject {
    ErrorObject::new(
        ErrorCode::InvalidParams,
        format!("no message m{number} for you"),
    )
}
