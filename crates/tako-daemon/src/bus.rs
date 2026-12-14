//! The in-process event bus: a tokio broadcast channel that commands publish to after commit,
//! and the forwarding of its events to each client subscription as JSON-RPC notifications.

use std::sync::Arc;

use rusqlite::Connection;
use serde_json::json;
use tako_core::UnixMs;
use tako_db::repo::{self, Record, activity::ActivityLog};
use tako_proto::methods::{
    ActivityEntry, ActivityFilter, ActivitySince, ActivitySinceParams, ActivitySinceResult, EVENT,
    EventParams, SubscriptionId, topics,
};
use tako_proto::rpc::{Request, Version};
use tokio::sync::{broadcast, mpsc};

/// Events a slow reader may fall behind by before it lags.
pub(crate) const CAPACITY: usize = 1024;

/// One published event.
#[derive(Debug, Clone)]
pub(crate) enum Event {
    /// The daemon's heartbeat.
    Heartbeat(UnixMs),
    /// A committed `activity_log` entry.
    Activity(Arc<ActivityEntry>),
    /// Transcript entries were stored.
    Transcript(Arc<tako_proto::transcript::Stored>),
}

/// The bus every publisher and subscriber shares.
pub(crate) type Bus = broadcast::Sender<Event>;

/// A new bus.
pub(crate) fn new(capacity: usize) -> Bus {
    broadcast::channel(capacity).0
}

/// An activity row as clients see it.
pub(crate) fn entry(r: &Record<ActivityLog>) -> ActivityEntry {
    ActivityEntry {
        seq: r.data.seq,
        id: r.id.to_string(),
        project_id: r.data.project_id.map(|p| p.to_string()),
        entity_type: r.data.entity_type.to_string(),
        entity_id: r.data.entity_id.clone(),
        actor_type: r.data.actor_type.to_string(),
        actor_id: r.data.actor_id.clone(),
        action: r.data.action.clone(),
        data_json: r.data.data_json.clone(),
        created_at: r.created_at.into(),
    }
}

/// Answers `activity.since`: scans up to `limit` rows after `after` and keeps the matching ones.
///
/// # Errors
///
/// When the query fails.
pub(crate) fn since(
    conn: &Connection,
    p: &ActivitySinceParams,
) -> Result<ActivitySinceResult, tako_db::DbError> {
    let limit = p
        .limit
        .unwrap_or(ActivitySince::MAX)
        .clamp(1, ActivitySince::MAX);
    let rows = repo::activity::after(conn, p.after, limit)?;
    let until = rows.last().map_or(p.after, |r| r.data.seq);
    let entries = rows
        .iter()
        .map(entry)
        .filter(|e| p.filter.matches(e))
        .collect();
    Ok(ActivitySinceResult { entries, until })
}

/// Sends `topic`'s events that pass `filter` to `out` as [`EVENT`] notifications, until the bus
/// or the connection closes. A lag is reported once as `{"lagged": n}` so the client resyncs.
pub(crate) async fn forward(
    mut events: broadcast::Receiver<Event>,
    id: SubscriptionId,
    topic: &'static str,
    filter: ActivityFilter,
    out: mpsc::Sender<Vec<u8>>,
    allowed: impl Fn() -> bool + Send + 'static,
) {
    loop {
        let data = match events.recv().await {
            Ok(Event::Heartbeat(at)) if topic == topics::DAEMON_HEARTBEAT => {
                json!({ "at": at.as_millis() })
            }
            Ok(Event::Activity(e)) if topic == topics::ACTIVITY && filter.matches(&e) => {
                match serde_json::to_value(&*e) {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            }
            Ok(Event::Transcript(t)) if topic == topics::TRANSCRIPT => {
                match serde_json::to_value(&*t) {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            }
            Ok(_) => continue,
            Err(broadcast::error::RecvError::Lagged(n)) if topic == topics::ACTIVITY => {
                json!({ "lagged": n })
            }
            // A missed heartbeat needs no catch-up.
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(broadcast::error::RecvError::Closed) => break,
        };
        // An agent whose session closed gets nothing more.
        if !allowed() {
            break;
        }
        let note = Request {
            jsonrpc: Version::V2,
            id: None,
            method: EVENT.to_owned(),
            params: serde_json::to_value(EventParams {
                subscription: id,
                topic: topic.to_owned(),
                data,
            })
            .ok(),
        };
        let Ok(bytes) = serde_json::to_vec(&note) else {
            continue;
        };
        if out.send(bytes).await.is_err() {
            break;
        }
    }
}
