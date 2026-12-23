//! What a stage attempt changed: its worktree is compared with the commit the attempt started
//! from, while it works ([`refresh`]) and once more when it ends ([`work`]). Git runs before the
//! write, off the database lock, and a failure only leaves the list as it was.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{SessionId, StageExecutionId, StageFileId};
use tako_core::status::{EntityType, FileChangeKind, StageStatus};
use tako_db::repo::execution::{StageExecution, StageFile};
use tako_db::repo::{self, Record};
use tako_git::changes::{self, Kind};
use tracing::{debug, warn};

use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};

const DAEMON: Actor = Actor::daemon();

/// The event for a stage whose list of changed files is another one now.
pub(crate) const CHANGED: &str = "stage.files_changed";

/// How long after its end an attempt can still get its files, in ms.
pub(crate) const LEFT_MS: i64 = 10 * 60_000;

/// The state of a worktree when an attempt ended.
#[derive(Debug, Clone, Default)]
pub(crate) struct Work {
    /// The commit it was on.
    pub(crate) commit: Option<String>,
    /// Every file that differs from the attempt's start.
    pub(crate) files: Vec<changes::Change>,
}

/// Reads what the running stage of `session` changed so far. Empty without a running stage, for
/// an attempt from before Tako kept its start, or when git fails.
pub(crate) fn work(db: &Mutex<Connection>, session: SessionId) -> Work {
    let found: rusqlite::Result<Option<(Option<String>, String)>> = command::lock(db)
        .query_row(
            "SELECT s.start_commit, a.worktree_path FROM stage_execution s
             JOIN agent_session a ON a.id = s.session_id
             WHERE s.session_id = ?1 AND s.status = 'running' ORDER BY s.id DESC LIMIT 1",
            [session.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional();
    let (start, path) = match found {
        Ok(Some((Some(start), path))) => (start, path),
        Ok(_) => return Work::default(),
        Err(e) => {
            warn!(%session, "reading a stage's start failed: {e}");
            return Work::default();
        }
    };
    let path = Path::new(&path);
    Work {
        commit: tako_git::branch::resolve(path, "HEAD").ok(),
        files: changes::since(path, &start).unwrap_or_else(|e| {
            warn!(%session, "reading what a stage changed failed: {e}");
            Vec::new()
        }),
    }
}

/// Keeps `files` as what the attempt `stage` changed, in place of what was kept before. Answers
/// whether another set of files is listed now (their counts alone move all the time).
///
/// # Errors
///
/// A database error.
pub(crate) fn keep(
    c: &Connection,
    stage: StageExecutionId,
    files: &[changes::Change],
    at: UnixMs,
) -> Result<bool> {
    let mut kept: HashMap<String, Record<StageFile>> =
        repo::list_by::<StageFile>(c, "stage_execution_id", &stage)?
            .into_iter()
            .map(|r| (r.data.path.clone(), r))
            .collect();
    let mut other = false;
    for f in files {
        let data = StageFile {
            stage_execution_id: stage,
            path: f.path.clone(),
            kind: match f.kind {
                Kind::Added => FileChangeKind::Added,
                Kind::Modified => FileChangeKind::Modified,
                Kind::Deleted => FileChangeKind::Deleted,
            },
            added: f.added,
            removed: f.removed,
        };
        match kept.remove(&f.path) {
            Some(old) if old.data == data => {}
            Some(old) => {
                other |= old.data.kind != data.kind;
                repo::update(c, old.id, &data)?;
            }
            None => {
                other = true;
                repo::insert(c, StageFileId::from_parts(at, random_u128()), &data)?;
            }
        }
    }
    for gone in kept.values() {
        other = true;
        c.execute(
            "DELETE FROM stage_file WHERE id = ?1",
            [gone.id.to_string()],
        )?;
    }
    Ok(other)
}

/// An attempt whose files are due.
struct Due {
    id: StageExecutionId,
    task: String,
    start: String,
    worktree: String,
    running: bool,
}

/// The running attempts, and those that ended without `tako stage done|fail` (a timeout, a lost
/// session, a retry, a skip) while their worktree still holds what they left: nothing else has
/// started in it since.
fn due(c: &Connection, at: UnixMs) -> Result<Vec<Due>> {
    let rows = c
        .prepare(
            "SELECT s.id, tw.task_id, s.start_commit, a.worktree_path, s.status = 'running'
             FROM stage_execution s
             JOIN agent_session a ON a.id = s.session_id
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             JOIN task_workspace tw ON tw.id = we.task_workspace_id
             WHERE s.start_commit IS NOT NULL AND (s.status = 'running'
               OR (s.end_commit IS NULL AND s.finished_at > ?1 AND NOT EXISTS (
                 SELECT 1 FROM stage_execution n
                 JOIN workspace_execution nw ON nw.id = n.workspace_execution_id
                 WHERE nw.task_workspace_id = we.task_workspace_id
                   AND n.id <> s.id AND n.start_commit IS NOT NULL
                   AND (n.status = 'running' OR n.started_at >= s.finished_at))))",
        )?
        .query_map([at.as_millis() - LEFT_MS], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, task, start, worktree, running)| {
            Ok(Due {
                id: id.parse()?,
                task,
                start,
                worktree,
                running,
            })
        })
        .collect()
}

/// Brings the files of every attempt that is [`due`] up to date. The queue's loop runs it, so
/// the task page shows what a stage changes while it works.
///
/// # Errors
///
/// A database error; a worktree git can't read only leaves its attempt as it was.
pub(crate) fn refresh(db: &Mutex<Connection>, events: &Bus) -> Result<()> {
    let list = due(&command::lock(db), now())?;
    for d in list {
        let path = Path::new(&d.worktree);
        let (head, files) = match (
            tako_git::branch::resolve(path, "HEAD"),
            changes::since(path, &d.start),
        ) {
            (Ok(head), Ok(files)) => (head, files),
            (Err(e), _) | (_, Err(e)) => {
                debug!(stage = %d.id, "reading what a stage changed failed: {e}");
                continue;
            }
        };
        command::run(db, events, &DAEMON, |c| {
            let at = now();
            let Some(mut row) = repo::get::<StageExecution>(c, d.id)? else {
                return Ok(((), Vec::new()));
            };
            // It may have ended, with its own last look, while git ran.
            if row.data.end_commit.is_some()
                || (row.data.status == StageStatus::Running) != d.running
            {
                return Ok(((), Vec::new()));
            }
            let other = keep(c, d.id, &files, at)?;
            if !d.running {
                row.data.end_commit = Some(head.clone());
                repo::update(c, d.id, &row.data)?;
            }
            let changes = (other || !d.running).then(|| Change {
                project_id: None,
                entity_type: EntityType::Task,
                entity_id: d.task.clone(),
                action: CHANGED,
                data: Some(json!({
                    "stage": row.data.stage_key,
                    "attempt": row.data.attempt,
                    "files": files.len(),
                })),
            });
            Ok(((), changes.into_iter().collect()))
        })?;
    }
    Ok(())
}
