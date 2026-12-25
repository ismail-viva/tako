//! Opening the database the Tako way: WAL, foreign keys on, a busy timeout, then migrations.

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::{DbError, migrate};

/// How long a statement waits for a lock before it gives up.
pub const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Opens (or creates) the database at `path` and brings its schema up to date.
///
/// The connection uses WAL journaling, `synchronous = NORMAL` (safe with WAL), foreign keys on
/// and [`BUSY_TIMEOUT`].
///
/// # Errors
///
/// [`DbError`] when the file can't be opened, another build made it ([`migrate::check`]), a
/// pragma fails, or a migration fails.
pub fn open(path: &Path) -> Result<Connection, DbError> {
    let mut conn = Connection::open(path)?;
    // Before anything is written: a database this build can't open stays as it is.
    migrate::check(&conn)?;
    configure(&conn)?;
    migrate::migrate(&mut conn)?;
    Ok(conn)
}

/// Applies Tako's connection settings to an open connection.
///
/// # Errors
///
/// [`DbError::Sqlite`] when a pragma fails, or [`DbError::NotWal`] when SQLite won't use WAL
/// for this file (for example on some network file systems).
pub fn configure(conn: &Connection) -> Result<(), DbError> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.set_prepared_statement_cache_capacity(64);
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "wal", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(DbError::NotWal { mode });
    }
    conn.pragma_update(None, "synchronous", "normal")?;
    conn.pragma_update(None, "foreign_keys", true)?;
    Ok(())
}
