//! One daemon per user, a heartbeat, and a clean stop told apart from a crash.
//!
//! Start takes an exclusive lock on `takod.lock` (held until the process exits, so the OS frees
//! it on a crash too), then adds a `daemon_instance` row. The previous row says how the last
//! daemon ended: a row without `clean_shutdown` is a crash. A stop sets `stopped_at` and
//! `clean_shutdown`.

use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::hash::{BuildHasher as _, RandomState};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result};
use rusqlite::{Connection, OptionalExtension as _};
use tako_core::UnixMs;
use tako_core::ids::DaemonInstanceId;
use tako_db::repo::{self, activity::DaemonInstance};

/// The held single-instance lock; dropping it (or the process ending) releases it.
#[derive(Debug)]
pub(crate) struct InstanceLock {
    _file: File,
}

/// Why the lock wasn't taken.
#[derive(Debug)]
pub(crate) enum LockError {
    /// Another takod holds it; its pid if the pid file says.
    AlreadyRunning(Option<u32>),
    /// The lock file can't be opened or locked.
    Io(std::io::Error),
}

impl fmt::Display for LockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRunning(Some(pid)) => write!(f, "takod is already running (pid {pid})"),
            Self::AlreadyRunning(None) => f.write_str("takod is already running"),
            Self::Io(e) => write!(f, "can't take the takod lock: {e}"),
        }
    }
}

impl std::error::Error for LockError {}

/// Takes the single-instance lock and writes this process's pid next to it.
///
/// # Errors
///
/// [`LockError::AlreadyRunning`] when another takod holds the lock.
pub(crate) fn acquire_lock(lock_path: &Path, pid_path: &Path) -> Result<InstanceLock, LockError> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .map_err(LockError::Io)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => {
            let pid = fs::read_to_string(pid_path)
                .ok()
                .and_then(|s| s.trim().parse().ok());
            return Err(LockError::AlreadyRunning(pid));
        }
        Err(TryLockError::Error(e)) => return Err(LockError::Io(e)),
    }
    fs::write(pid_path, std::process::id().to_string()).map_err(LockError::Io)?;
    Ok(InstanceLock { _file: file })
}

/// How the daemon before this one ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Previous {
    /// No daemon ran on this database before.
    First,
    /// It stopped cleanly.
    Clean(DaemonInstanceId),
    /// It crashed, was killed or lost power.
    Crash(DaemonInstanceId),
}

impl fmt::Display for Previous {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::First => f.write_str("none"),
            Self::Clean(id) => write!(f, "clean:{id}"),
            Self::Crash(id) => write!(f, "crash:{id}"),
        }
    }
}

/// This daemon, as recorded at start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Started {
    /// Its daemon_instance row.
    pub(crate) id: DaemonInstanceId,
    /// How the one before it ended.
    pub(crate) previous: Previous,
}

/// What the daemon_instance row records about this process.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    /// The machine name.
    pub(crate) hostname: String,
    /// The process id.
    pub(crate) pid: u32,
    /// Tako's version.
    pub(crate) version: String,
    /// The socket it listens on.
    pub(crate) socket: String,
}

/// Records this daemon's start and reports how the previous one ended. Call with the lock
/// held, so no other daemon is writing.
///
/// # Errors
///
/// When the database refuses the read or write.
pub(crate) fn start(conn: &Connection, me: &Identity, now: UnixMs) -> Result<Started> {
    let started = repo::write(conn, |c| {
        let last: Option<String> = c
            .query_row(
                "SELECT id FROM daemon_instance ORDER BY rowid DESC LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let previous = match last {
            None => Previous::First,
            Some(id) => {
                let id: DaemonInstanceId = id.parse().map_err(|e| {
                    tako_db::DbError::from(rusqlite::Error::FromSqlConversionFailure(
                        0,
                        rusqlite::types::Type::Text,
                        Box::new(e),
                    ))
                })?;
                match repo::get::<DaemonInstance>(c, id)? {
                    Some(r) if r.data.clean_shutdown => Previous::Clean(id),
                    _ => Previous::Crash(id),
                }
            }
        };
        let id = DaemonInstanceId::from_parts(now, random_u128());
        repo::insert(
            c,
            id,
            &DaemonInstance {
                hostname: me.hostname.clone(),
                pid: me.pid,
                version: me.version.clone(),
                socket_path: me.socket.clone(),
                started_at: now,
                last_heartbeat_at: now,
                stopped_at: None,
                clean_shutdown: false,
            },
        )?;
        Ok(Started { id, previous })
    })?;
    Ok(started)
}

/// Moves this daemon's heartbeat to `now`.
///
/// # Errors
///
/// When the write fails.
pub(crate) fn heartbeat(conn: &Connection, id: DaemonInstanceId, now: UnixMs) -> Result<()> {
    conn.execute(
        "UPDATE daemon_instance SET last_heartbeat_at = ?2 WHERE id = ?1",
        rusqlite::params![id.to_string(), i64::from(now)],
    )
    .context("heartbeat")?;
    Ok(())
}

/// Records a clean stop.
///
/// # Errors
///
/// When the write fails.
pub(crate) fn stop(conn: &Connection, id: DaemonInstanceId, now: UnixMs) -> Result<()> {
    conn.execute(
        "UPDATE daemon_instance SET last_heartbeat_at = ?2, stopped_at = ?2, clean_shutdown = 1 \
         WHERE id = ?1",
        rusqlite::params![id.to_string(), i64::from(now)],
    )
    .context("recording the stop")?;
    Ok(())
}

/// The wall clock as unix milliseconds.
#[must_use]
pub(crate) fn now() -> UnixMs {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    UnixMs::from_millis(ms)
}

/// 128 random bits for ids: std's per-process random hash keys over a counter.
#[must_use]
pub(crate) fn random_u128() -> u128 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let state = RandomState::new();
    let hi = state.hash_one((n, std::process::id(), 0u8));
    let lo = state.hash_one((n, std::process::id(), 1u8));
    (u128::from(hi) << 64) | u128::from(lo)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me() -> Identity {
        Identity {
            hostname: "box".into(),
            pid: 42,
            version: "0.0.0".into(),
            socket: "/tmp/takod.sock".into(),
        }
    }

    #[test]
    fn start_stop_and_crash_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let conn = tako_db::open(&dir.path().join("t.db")).unwrap();
        let t = UnixMs::from_millis(1_800_000_000_000);
        let first = start(&conn, &me(), t).unwrap();
        assert_eq!(first.previous, Previous::First);
        heartbeat(&conn, first.id, UnixMs::from_millis(1_800_000_005_000)).unwrap();
        let row = repo::get::<DaemonInstance>(&conn, first.id)
            .unwrap()
            .unwrap();
        assert_eq!(i64::from(row.data.last_heartbeat_at), 1_800_000_005_000);
        stop(&conn, first.id, UnixMs::from_millis(1_800_000_006_000)).unwrap();

        let second = start(&conn, &me(), t).unwrap();
        assert_eq!(second.previous, Previous::Clean(first.id));
        // Second never stops: the next start sees a crash.
        let third = start(&conn, &me(), t).unwrap();
        assert_eq!(third.previous, Previous::Crash(second.id));
        let row = repo::get::<DaemonInstance>(&conn, second.id)
            .unwrap()
            .unwrap();
        assert!(!row.data.clean_shutdown && row.data.stopped_at.is_none());
    }

    #[test]
    fn the_lock_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let (lock, pid) = (dir.path().join("l"), dir.path().join("p"));
        let held = acquire_lock(&lock, &pid).unwrap();
        let err = acquire_lock(&lock, &pid).unwrap_err();
        assert_eq!(
            err.to_string(),
            format!("takod is already running (pid {})", std::process::id())
        );
        drop(held);
        assert!(acquire_lock(&lock, &pid).is_ok());
    }

    #[test]
    fn random_ids_differ() {
        assert_ne!(random_u128(), random_u128());
    }
}
