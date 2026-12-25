//! Old history goes, so the database doesn't grow for ever: once a day, activity, transcripts and
//! terminal pictures of finished work, and the backups Tako made by itself, when they are older
//! than `data.keep_days`. What a running task still reads stays, tokens stay for Usage, and the
//! backups you made stay until you delete them.

use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, params};
use tako_config::lookup::{self, Context};
use tako_core::UnixMs;
use tracing::{info, warn};

use crate::command;
use crate::lifecycle::now;

/// How often it looks.
pub(crate) const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Rows per write, so nothing else waits long for the database.
const BATCH: i64 = 2000;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;

/// Activity every reactor has read, that isn't about a task still under way. The newest entry
/// always stays: the next one is numbered after it.
const ACTIVITY: &str = "DELETE FROM activity_log WHERE rowid IN (
    SELECT l.rowid FROM activity_log l
    WHERE l.created_at < ?1
      AND l.seq < (SELECT max(seq) FROM activity_log)
      AND l.seq <= ifnull((SELECT min(last_seq) FROM event_consumer), 0)
      -- The only record that a source was told its task is done.
      AND l.action <> 'source.written_back'
      AND NOT (l.entity_type = 'task' AND EXISTS (
        SELECT 1 FROM task t WHERE t.id = l.entity_id
          AND t.lifecycle_state NOT IN ('done', 'archived')))
    LIMIT ?2)";

/// Closed sessions from before the date whose task is over: the only ones whose words go.
const SESSIONS: &str = "SELECT s.id FROM agent_session s LEFT JOIN task t ON t.id = s.task_id
    WHERE s.closed_at < ?1 AND (t.id IS NULL OR t.lifecycle_state IN ('done', 'archived'))";

fn batch(c: &mut Connection, before: i64) -> Result<usize> {
    let tx = c.transaction()?;
    let mut n = tx.execute(ACTIVITY, params![before, BATCH])?;
    n += tx.execute(
        &format!(
            "DELETE FROM transcript_entry WHERE rowid IN (
               SELECT rowid FROM transcript_entry
               WHERE tokens IS NULL AND session_id IN ({SESSIONS}) LIMIT ?2)"
        ),
        params![before, BATCH],
    )?;
    // Usage adds these up: the numbers stay, the words go.
    let kept: Vec<i64> = tx
        .prepare_cached(&format!(
            "SELECT rowid FROM transcript_entry
             WHERE tokens IS NOT NULL AND (summary <> '' OR body_zstd IS NOT NULL)
               AND session_id IN ({SESSIONS}) LIMIT ?2"
        ))?
        .query_map(params![before, BATCH], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for row in &kept {
        tx.prepare_cached("DELETE FROM transcript_fts WHERE rowid = ?1")?
            .execute([row])?;
        tx.prepare_cached(
            "UPDATE transcript_entry SET summary = '', body_zstd = NULL WHERE rowid = ?1",
        )?
        .execute([row])?;
    }
    n += kept.len();
    n += tx.execute(
        &format!("DELETE FROM terminal_snapshot WHERE session_id IN ({SESSIONS})"),
        [before],
    )?;
    tx.commit()?;
    Ok(n)
}

/// The backups Tako made by itself (before a restore), by their name.
fn own_backups(dir: &Path, before: i64) -> usize {
    let Ok(read) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut gone = 0;
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let own = name.starts_with("tako-") && name.contains("-before-") && name.ends_with(".db");
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX) < before);
        if own && old {
            match std::fs::remove_file(entry.path()) {
                Ok(()) => gone += 1,
                Err(e) => warn!("deleting an old backup failed: {e}"),
            }
        }
    }
    gone
}

/// Removes what is too old by `at` (see the module docs). Answers how many rows and files went.
///
/// # Errors
///
/// A database error.
pub(crate) fn prune(db: &Mutex<Connection>, at: UnixMs) -> Result<usize> {
    let (days, dir) = {
        let c = command::lock(db);
        let days = lookup::get(&c, "data.keep_days", Context::default())?
            .value
            .as_i64()
            .unwrap_or(0);
        let dir = c
            .path()
            .and_then(|p| Path::new(p).parent())
            .map(|p| p.join("backups"));
        (days, dir)
    };
    if days <= 0 {
        return Ok(0);
    }
    let before = at.as_millis().saturating_sub(days.saturating_mul(DAY_MS));
    let mut gone = 0;
    loop {
        let n = batch(&mut command::lock(db), before)?;
        gone += n;
        if n == 0 {
            break;
        }
        // Whoever waits for the database goes first.
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(dir) = dir {
        gone += own_backups(&dir, before);
    }
    Ok(gone)
}

/// [`prune`] now, with what it did in the log.
pub(crate) fn run(db: &Mutex<Connection>) {
    match prune(db, now()) {
        Ok(0) => {}
        Ok(n) => info!(removed = n, "old history removed"),
        Err(e) => warn!("removing old history failed: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn old_history_of_finished_work_goes_and_the_rest_stays() {
        let f = crate::command::tests::fx();
        let day = |n: i64| 1_000 * DAY_MS - n * DAY_MS;
        {
            let c = f.db.lock().unwrap();
            c.execute(
                "INSERT INTO event_consumer (id, name, last_seq) VALUES ('C1', 'x', 4)",
                [],
            )
            .unwrap();
            for (seq, age, entity) in [
                (1, 200, "setting"),
                (2, 200, "task"),
                (3, 1, "setting"),
                (4, 200, "source"),
                (5, 200, "setting"),
                (6, 200, "setting"),
            ] {
                c.execute(
                    "INSERT INTO activity_log (id, seq, entity_type, entity_id, actor_type,
                                               action, created_at)
                     VALUES (?1, ?2, iif(?3 = 'source', 'task', ?3), ?4, 'daemon',
                             iif(?3 = 'source', 'source.written_back', 'x'), ?5)",
                    params![
                        format!("01ARZ3NDEKTSV4RRFFQ69G5F{seq:02}"),
                        seq,
                        entity,
                        f.task.to_string(),
                        day(age)
                    ],
                )
                .unwrap();
            }
        }
        let left = || -> Vec<i64> {
            let c = f.db.lock().unwrap();
            let mut stmt = c
                .prepare("SELECT seq FROM activity_log ORDER BY seq")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        let at = UnixMs::from_millis(1_000 * DAY_MS);
        prune(&f.db, at).unwrap();
        // 2 is about a task under way, 3 is new, 5 and 6 aren't read by every reactor yet.
        assert_eq!(left(), [2, 3, 4, 5, 6]);
        f.db.lock()
            .unwrap()
            .execute_batch(
                "UPDATE task SET lifecycle_state = 'done'; UPDATE event_consumer SET last_seq = 6;",
            )
            .unwrap();
        prune(&f.db, at).unwrap();
        assert_eq!(
            left(),
            [3, 4, 6],
            "the newest stays: the next is numbered after it"
        );
        f.db.lock()
            .unwrap()
            .execute(
                "UPDATE setting SET value_json = '0' WHERE key = 'data.keep_days'",
                [],
            )
            .unwrap();
        assert_eq!(prune(&f.db, at).unwrap(), 0, "0 keeps everything");
    }

    #[test]
    fn only_tako_made_backups_go() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "tako-20260101-000000.db",
            "tako-20260101-000000-before-restore.db",
        ] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        assert_eq!(own_backups(dir.path(), 0), 0, "new ones stay");
        assert_eq!(own_backups(dir.path(), i64::MAX), 1);
        assert!(dir.path().join("tako-20260101-000000.db").exists());
    }
}
