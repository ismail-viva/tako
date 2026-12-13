//! `activity_log`, `daemon_instance` and `event_consumer`.
//!
//! The activity log is the event order every consumer follows: [`append`] gives each entry the
//! next `seq`, and the schema refuses any seq that isn't above every stored one.

use rusqlite::{Connection, params};
use tako_core::UnixMs;
use tako_core::ids::{ActivityLogId, DaemonInstanceId, EventConsumerId, ProjectId};
use tako_core::status::{ActivityActor, EntityType};

use super::{Record, Row, read_record, select_list, table_row, write};
use crate::DbError;

table_row! {
    /// One audit and event entry.
    ActivityLog = "activity_log", id ActivityLogId {
        /// Event order, unique and always increasing.
        seq: i64,
        /// The project; null for global events.
        project_id: Option<ProjectId>,
        /// What kind of entity.
        entity_type: EntityType,
        /// Its id.
        entity_id: String,
        /// Who did it.
        actor_type: ActivityActor,
        /// Their id, when there is one.
        actor_id: Option<String>,
        /// e.g. `task.status_changed`.
        action: String,
        /// JSON: before and after values.
        data_json: Option<String>,
    }
}

table_row! {
    /// One run of the daemon.
    DaemonInstance = "daemon_instance", id DaemonInstanceId {
        /// The machine.
        hostname: String,
        /// The daemon's process id.
        pid: u32,
        /// Tako's version.
        version: String,
        /// The socket it listens on.
        socket_path: String,
        /// When it started.
        started_at: UnixMs,
        /// Last heartbeat (every 5 s).
        last_heartbeat_at: UnixMs,
        /// When it stopped.
        stopped_at: Option<UnixMs>,
        /// Whether it shut down cleanly.
        clean_shutdown: bool,
    }
}

table_row! {
    /// Where one reactor or the notifier is in the activity log.
    EventConsumer = "event_consumer", id EventConsumerId {
        /// e.g. `orchestrator.qa`, `notifier`.
        name: String,
        /// Last `activity_log.seq` handled.
        last_seq: i64,
    }
}

/// The seq the next entry takes: one above the highest stored.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn next_seq(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row(
        "SELECT ifnull(max(seq), 0) + 1 FROM activity_log",
        [],
        |r| r.get(0),
    )?)
}

/// Appends an entry with the next seq, built by `build`. Runs as one write, so concurrent
/// writers wait for each other and never share a seq.
///
/// # Errors
///
/// [`DbError`] when a constraint rejects the entry.
pub fn append(
    conn: &Connection,
    id: ActivityLogId,
    build: impl FnOnce(i64) -> ActivityLog,
) -> Result<Record<ActivityLog>, DbError> {
    write(conn, |conn| {
        let entry = build(next_seq(conn)?);
        super::insert(conn, id, &entry)
    })
}

/// Up to `limit` entries with seq above `after`, in seq order.
///
/// # Errors
///
/// [`DbError`] when the query fails or a stored value doesn't parse.
pub fn after(
    conn: &Connection,
    after: i64,
    limit: u32,
) -> Result<Vec<Record<ActivityLog>>, DbError> {
    let sql = format!(
        "SELECT {} FROM {} WHERE seq > ?1 ORDER BY seq LIMIT ?2",
        select_list::<ActivityLog>(),
        ActivityLog::TABLE
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![after, limit], read_record)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
