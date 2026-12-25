//! The Data and daemon pane: takod's status, its tables, and database backups. A backup is a
//! consistent copy (`VACUUM INTO`) in a `backups` folder beside the database; a restore copies
//! one back over the live database with SQLite's backup API, after backing up the current one,
//! and only while no session is live. takod is restarted afterwards (the app does it).

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context as _, Result, anyhow, bail};
use rusqlite::{Connection, MAIN_DB};
use serde_json::json;
use tako_core::status::{ActivityActor, EntityType};
use tako_proto::setup::{
    Backup, Consumer, DaemonInfo, DaemonStart, DeleteBackupParams, RestoreParams, TableCount,
};

use crate::command::{self, Actor, Change, lock};
use crate::lifecycle::now;
use crate::rpc::Shared;

/// Statuses whose session has a live process.
const LIVE: &str = "'starting', 'running', 'idle', 'waiting_approval'";

pub(super) fn status(shared: &Shared) -> Result<DaemonInfo> {
    let conn = lock(&shared.db);
    let database = db_path(&conn)?;
    let (socket, started_at): (String, i64) = conn
        .query_row(
            "SELECT socket_path, started_at FROM daemon_instance WHERE stopped_at IS NULL
             ORDER BY started_at DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap_or_default();
    // A run with no recorded stop is this one when it's the newest, else one that crashed; a
    // crashed run ended somewhere after its last heartbeat.
    let starts = conn
        .prepare(
            "SELECT started_at, stopped_at, clean_shutdown, last_heartbeat_at FROM daemon_instance
             ORDER BY rowid DESC LIMIT 5",
        )?
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Option<i64>>(1)?,
                r.get::<_, bool>(2)?,
                r.get::<_, Option<i64>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .enumerate()
        .map(|(i, (started_at, stopped, clean, beat))| {
            let (state, stopped_at) = match (stopped, clean, i) {
                (None, _, 0) => ("running", None),
                (Some(at), true, _) => ("clean", Some(at)),
                (at, _, _) => ("crash", at.or(beat).or(Some(started_at))),
            };
            DaemonStart {
                started_at,
                stopped_at,
                state: state.into(),
            }
        })
        .collect::<Vec<_>>();
    let top: i64 = conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM activity_log", [], |r| {
        r.get(0)
    })?;
    let consumers = conn
        .prepare("SELECT name, last_seq FROM event_consumer ORDER BY name")?
        .query_map([], |r| {
            let last_seq: i64 = r.get(1)?;
            Ok(Consumer {
                name: r.get(0)?,
                last_seq,
                behind: (top - last_seq).max(0),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let live_sessions = conn.query_row(
        &format!("SELECT count(*) FROM agent_session WHERE status IN ({LIVE})"),
        [],
        |r| r.get(0),
    )?;
    let tables = tables(&conn)?;
    drop(conn);
    let size = |p: &Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let wal = PathBuf::from(format!("{}-wal", database.display()));
    Ok(DaemonInfo {
        version: env!("CARGO_PKG_VERSION").into(),
        pid: std::process::id(),
        socket,
        database_bytes: size(&database) + size(&wal),
        backups_dir: backups_dir(&database).display().to_string(),
        backups: backups(&backups_dir(&database))?,
        database: database.display().to_string(),
        started_at,
        live_sessions,
        starts,
        latest_seq: top,
        consumers,
        tables,
    })
}

/// Copies the database into the backups folder.
pub(super) fn backup(shared: &Shared) -> Result<Backup> {
    let made = {
        let conn = lock(&shared.db);
        copy_out(&conn, "")?
    };
    log(shared, "data.backed_up", &made)?;
    Ok(made)
}

/// Replaces the database with the backup at `p.path`, keeping a copy of the current one.
pub(super) fn restore(shared: &Shared, p: &RestoreParams) -> Result<Backup> {
    let mut conn = lock(&shared.db);
    let source = backup_file(&conn, &p.path, "restored")?;
    let live: i64 = conn.query_row(
        &format!("SELECT count(*) FROM agent_session WHERE status IN ({LIVE})"),
        [],
        |r| r.get(0),
    )?;
    if live > 0 {
        bail!("{live} session(s) are live; stop them before restoring");
    }
    let check = Connection::open_with_flags(&source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let ok: String = check.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    if ok != "ok" {
        bail!("the backup is damaged: {ok}");
    }
    if tako_db::migrate::check(&check)? == 0 {
        bail!("{} isn't a Tako database", source.display());
    }
    drop(check);
    copy_out(&conn, "-before-restore")?;
    conn.restore(MAIN_DB, &source, None::<fn(rusqlite::backup::Progress)>)
        .context("restore")?;
    let restored = describe(&source)?;
    drop(conn);
    log(shared, "data.restored", &restored)?;
    Ok(restored)
}

/// Deletes the backup at `p.path`.
pub(super) fn delete(shared: &Shared, p: &DeleteBackupParams) -> Result<Backup> {
    let gone = {
        let conn = lock(&shared.db);
        let file = backup_file(&conn, &p.path, "deleted")?;
        let gone = describe(&file)?;
        std::fs::remove_file(&file).with_context(|| format!("delete {}", file.display()))?;
        gone
    };
    log(shared, "data.backup_deleted", &gone)?;
    Ok(gone)
}

/// The real path of the backup a client named: a `.db` file directly in the backups folder,
/// with links resolved first, so nothing outside it can be `done` to (restored, deleted).
fn backup_file(conn: &Connection, named: &str, done: &str) -> Result<PathBuf> {
    let dir = backups_dir(&db_path(conn)?);
    let file = Path::new(named)
        .canonicalize()
        .with_context(|| format!("no backup at {named}"))?;
    let inside = dir
        .canonicalize()
        .is_ok_and(|d| file.parent() == Some(d.as_path()));
    if !inside || !file.is_file() || file.extension().is_none_or(|e| e != "db") {
        bail!("only a .db file in {} can be {done}", dir.display());
    }
    Ok(file)
}

fn copy_out(conn: &Connection, suffix: &str) -> Result<Backup> {
    let dir = backups_dir(&db_path(conn)?);
    std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
    let stamp = stamp(now().as_millis());
    let mut path = dir.join(format!("tako-{stamp}{suffix}.db"));
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("tako-{stamp}{suffix}-{n}.db"));
    }
    let text = path
        .to_str()
        .ok_or_else(|| anyhow!("backup path isn't UTF-8"))?;
    conn.execute("VACUUM INTO ?1", [text]).context("backup")?;
    describe(&path)
}

fn log(shared: &Shared, action: &'static str, b: &Backup) -> Result<()> {
    let actor = Actor {
        kind: ActivityActor::User,
        id: None,
    };
    command::run(&shared.db, &shared.events, &actor, |_| {
        Ok((
            (),
            vec![Change {
                project_id: None,
                entity_type: EntityType::Setting,
                entity_id: "data".into(),
                action,
                data: Some(json!({"backup": b.name})),
            }],
        ))
    })
}

fn db_path(conn: &Connection) -> Result<PathBuf> {
    conn.path()
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("the database has no file"))
}

fn backups_dir(database: &Path) -> PathBuf {
    database
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("backups")
}

fn backups(dir: &Path) -> Result<Vec<Backup>> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "db") {
            out.push(describe(&path)?);
        }
    }
    out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.name.cmp(&a.name)));
    Ok(out)
}

fn describe(path: &Path) -> Result<Backup> {
    let meta = std::fs::metadata(path).with_context(|| format!("read {}", path.display()))?;
    let created_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    Ok(Backup {
        path: path.display().to_string(),
        name: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        bytes: meta.len(),
        created_at,
    })
}

/// Every user table and its row count (SQLite's own and full-text index tables left out).
fn tables(conn: &Connection) -> Result<Vec<TableCount>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
         AND sql NOT LIKE 'CREATE VIRTUAL%' AND name NOT LIKE '%\\_fts%' ESCAPE '\\'
         ORDER BY rowid",
    )?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    names
        .into_iter()
        .map(|name| {
            let rows = conn.query_row(&format!("SELECT count(*) FROM \"{name}\""), [], |r| {
                r.get(0)
            })?;
            Ok(TableCount { name, rows })
        })
        .collect()
}

/// `YYYYMMDD-HHMMSS` in UTC for unix ms.
fn stamp(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::stamp;

    #[test]
    fn stamps_read_as_utc_dates() {
        assert_eq!(stamp(0), "19700101-000000");
        // 2026-12-17 10:15:30 UTC.
        assert_eq!(stamp(1_797_502_530_000), "20261217-101530");
    }
}
