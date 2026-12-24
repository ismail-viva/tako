//! Messaging between agents and you: [`send`] resolves recipients and writes one delivery per
//! recipient, [`lanes`] decides what is typed into a terminal and when, and [`deliver`] moves
//! copies through the delivery table as each session's actor types them.
//!
//! The agent-mode methods (`agent.send`, `agent.reply`, `agent.inbox`, `agent.ack`,
//! `agent.answers`) run here, off the async runtime, for an agent the connection identified.

pub(crate) mod deliver;
pub(crate) mod lanes;
pub(crate) mod rule;
pub(crate) mod send;

use std::sync::Mutex;

use rusqlite::{Connection, params};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tako_core::ids::DeliveryId;
use tako_core::machine::delivery::DeliveryEvent;
use tako_core::status::ActivityActor;
use tako_proto::agent::{
    Ack, AckParams, Answers, AnswersParams, Inbox, InboxItem, InboxParams, Reply, ReplyParams,
    Send, SendParams,
};
use tako_proto::methods::Method as _;
use tako_proto::rpc::{ErrorCode, ErrorObject};

use crate::auth::Identity;
use crate::bus::Bus;
use crate::command::{self, Actor};

/// The messaging methods of agent mode.
pub(crate) const METHODS: &[&str] = &[
    Send::NAME,
    Reply::NAME,
    Inbox::NAME,
    Ack::NAME,
    Answers::NAME,
];

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ErrorObject> {
    serde_json::from_value(params.unwrap_or(Value::Null))
        .map_err(|e| ErrorObject::new(ErrorCode::InvalidParams, format!("bad params: {e}")))
}

fn internal(e: impl std::fmt::Display) -> ErrorObject {
    ErrorObject::new(ErrorCode::Internal, e.to_string())
}

/// An error from a command: the [`ErrorObject`] it carries, or an internal error.
fn unwrap(e: anyhow::Error) -> ErrorObject {
    e.downcast::<ErrorObject>()
        .unwrap_or_else(|e| internal(format!("{e:#}")))
}

/// Runs one messaging method for `me`.
///
/// # Errors
///
/// As each method says; database failures are internal errors.
pub(crate) fn call(
    db: &Mutex<Connection>,
    events: &Bus,
    me: &Identity,
    method: &str,
    params: Option<Value>,
) -> Result<Value, ErrorObject> {
    let actor = Actor {
        kind: ActivityActor::Agent,
        id: Some(me.agent_id.clone()),
    };
    let value = match method {
        Send::NAME => {
            let p: SendParams = parse(params)?;
            let sent = command::run(db, events, &actor, |c| {
                let mut target = send::resolve(c, me, &p.to)?;
                let mut body = std::borrow::Cow::Borrowed(p.body.as_str());
                // You are always reachable with the permission; agents by the workflow's rule.
                if !target.sessions.is_empty() {
                    let from = me.session_id.parse()?;
                    let (kept, open) = rule::allow(c, from, std::mem::take(&mut target.sessions))?;
                    if open {
                        body = rule::wrap(c, from, &kept, &p.body)?.into();
                    }
                    target.sessions = kept;
                }
                send::send(c, me, &target, &body, p.urgent, None)
            })
            .map_err(unwrap)?;
            serde_json::to_value(sent)
        }
        Reply::NAME => {
            let p: ReplyParams = parse(params)?;
            let number = send::number(&p.message)?;
            let sent = command::run(db, events, &actor, |c| {
                let (original, target) = send::reply_target(c, me, number)?;
                let (sent, mut changes) =
                    send::send(c, me, &target, &p.body, p.urgent, Some(original))?;
                changes.extend(read(c, me, number)?);
                Ok((sent, changes))
            })
            .map_err(unwrap)?;
            serde_json::to_value(sent)
        }
        Ack::NAME => {
            let p: AckParams = parse(params)?;
            let numbers = p
                .messages
                .iter()
                .map(|m| send::number(m))
                .collect::<Result<Vec<_>, _>>()?;
            let count = command::run(db, events, &actor, |c| {
                let mut changes = Vec::new();
                for &n in &numbers {
                    if !received(c, me, n)? {
                        return Err(send::not_yours(n).into());
                    }
                    changes.extend(read(c, me, n)?);
                }
                Ok((u32::try_from(changes.len()).unwrap_or(u32::MAX), changes))
            })
            .map_err(unwrap)?;
            serde_json::to_value(count)
        }
        Inbox::NAME => {
            let p: InboxParams = parse(params)?;
            let c = command::lock(db);
            let items = match &p.message {
                Some(m) => {
                    let n = send::number(m)?;
                    let one = items(&c, me, ITEM_RECEIVED, n, true)?
                        .into_iter()
                        .chain(items(&c, me, ITEM_SENT, n, true)?)
                        .next()
                        .ok_or_else(|| send::not_yours(n))?;
                    vec![one]
                }
                None => items(&c, me, INBOX, 0, p.all)?,
            };
            serde_json::to_value(items)
        }
        Answers::NAME => {
            let p: AnswersParams = parse(params)?;
            let n = send::number(&p.message)?;
            let c = command::lock(db);
            if items(&c, me, ITEM_SENT, n, true)?.is_empty() {
                return Err(send::not_yours(n));
            }
            serde_json::to_value(items(&c, me, ANSWERS, n, true)?)
        }
        other => {
            return Err(ErrorObject::new(
                ErrorCode::NotPermitted,
                format!("not permitted: {other} is not for this caller"),
            ));
        }
    };
    value.map_err(internal)
}

/// Whether one of the caller's tabs got message `number`.
fn received(c: &Connection, me: &Identity, number: i64) -> anyhow::Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM delivery d
                        JOIN message m ON m.id = d.message_id
                        JOIN agent_session rs ON rs.id = d.recipient_session_id
                        WHERE m.rowid = ?1 AND rs.token_hash = ?2)",
        params![number, me.token_hash],
        |r| r.get(0),
    )?)
}

/// Marks the caller's unread copies of message `number` read.
fn read(c: &Connection, me: &Identity, number: i64) -> anyhow::Result<Vec<crate::command::Change>> {
    let mut stmt = c.prepare(
        "SELECT d.id FROM delivery d
         JOIN message m ON m.id = d.message_id
         JOIN agent_session rs ON rs.id = d.recipient_session_id
         WHERE m.rowid = ?1 AND rs.token_hash = ?2 AND d.state IN ('queued', 'delivered')",
    )?;
    let ids = stmt
        .query_map(params![number, me.token_hash], |r| r.get::<_, String>(0))?
        .map(|id| Ok(id?.parse::<DeliveryId>()?))
        .collect::<anyhow::Result<Vec<_>>>()?;
    deliver::mark(c, &ids, DeliveryEvent::Read, None)
}

/// The columns of an [`InboxItem`]; `{state}` and `{where}` are filled per query.
const ITEM: &str = "SELECT m.rowid, fs.handle, m.priority, m.created_at, {state}, r.rowid, m.body
     FROM message m
     LEFT JOIN agent_session fs ON fs.id = m.from_session_id
     LEFT JOIN message r ON r.id = m.reply_to_id
     {where}
     ORDER BY m.rowid";
/// The caller's copies (`?3` all, or unread only).
const INBOX: (&str, &str) = (
    "d.state",
    "JOIN delivery d ON d.message_id = m.id
     JOIN agent_session rs ON rs.id = d.recipient_session_id
     WHERE rs.token_hash = ?1 AND ?2 = ?2 AND (?3 OR d.read_at IS NULL)",
);
/// Message `?2` as one of the caller's tabs got it.
const ITEM_RECEIVED: (&str, &str) = (
    "d.state",
    "JOIN delivery d ON d.message_id = m.id
     JOIN agent_session rs ON rs.id = d.recipient_session_id
     WHERE rs.token_hash = ?1 AND m.rowid = ?2 AND ?3 = ?3",
);
/// Message `?2` as one of the caller's tabs sent it.
const ITEM_SENT: (&str, &str) = (
    "'sent'",
    "JOIN agent_session ss ON ss.id = m.from_session_id
     WHERE ss.token_hash = ?1 AND m.rowid = ?2 AND ?3 = ?3",
);
/// The replies to message `?2`, which one of the caller's tabs sent.
const ANSWERS: (&str, &str) = (
    "'sent'",
    "JOIN message q ON q.id = m.reply_to_id
     JOIN agent_session qs ON qs.id = q.from_session_id
     WHERE qs.token_hash = ?1 AND q.rowid = ?2 AND ?3 = ?3",
);

fn items(
    c: &Connection,
    me: &Identity,
    (state, filter): (&str, &str),
    number: i64,
    all: bool,
) -> Result<Vec<InboxItem>, ErrorObject> {
    let sql = ITEM.replace("{state}", state).replace("{where}", filter);
    let mut stmt = c.prepare(&sql).map_err(internal)?;
    let rows = stmt
        .query_map(params![me.token_hash, number, all], |r| {
            Ok(InboxItem {
                message: format!("m{}", r.get::<_, i64>(0)?),
                from: r
                    .get::<_, Option<String>>(1)?
                    .unwrap_or_else(|| "user".into()),
                priority: r.get(2)?,
                sent_at: r.get(3)?,
                state: r.get(4)?,
                reply_to: r.get::<_, Option<i64>>(5)?.map(|n| format!("m{n}")),
                body: r.get(6)?,
            })
        })
        .map_err(internal)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(internal)
}
