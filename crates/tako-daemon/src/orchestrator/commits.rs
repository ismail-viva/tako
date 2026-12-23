//! The commits of a task in each workspace, for the task page's Git tab: where the work branch
//! started, every commit on it with its files and the stage that made it, and what isn't
//! committed yet. The queue's loop reads them ([`refresh`]) while a stage runs and shortly after,
//! and once for a task it hasn't read before. Git runs before the write, off the database lock,
//! and a failure only leaves what was kept.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_core::UnixMs;
use tako_core::ids::{
    CommitFileId, ProjectId, StageExecutionId, TaskCommitId, TaskWorkspaceId, UncommittedFileId,
};
use tako_core::status::{ActivityActor, EntityType, FileChangeKind};
use tako_db::repo::task::{CommitFile, TaskCommit, UncommittedFile};
use tako_db::repo::{self, Record};
use tako_git::changes::{self, Kind};
use tako_git::commits::{self, Commit};
use tracing::debug;

use super::files::LEFT_MS;
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};

/// The event for a new commit on a task's branch, by the agent whose stage made it.
pub(crate) const COMMITTED: &str = "task.committed";

/// The event for anything else the Git tab shows: a commit that is gone, other uncommitted files,
/// a base branch that moved on.
pub(crate) const CHANGED: &str = "task.git_changed";

/// How many task workspaces that were never read one pass takes on.
const NEW_PER_PASS: usize = 10;

/// A task workspace whose commits are due.
#[derive(Debug, Clone)]
struct Due {
    id: TaskWorkspaceId,
    task: String,
    project: ProjectId,
    name: String,
    repo: PathBuf,
    branch: String,
    base: String,
    base_branch: String,
    /// The commit that brought it into the base branch.
    merge: Option<String>,
    /// Its base commit is described already.
    known: bool,
    /// It was read before.
    read: bool,
    /// The worktree of a stage that runs in it now.
    worktree: Option<PathBuf>,
}

/// What git said about a task workspace.
#[derive(Debug, Default)]
struct Found {
    base: Option<Commit>,
    /// The commits on the branch, newest first. None: the branch isn't there.
    commits: Option<Vec<Commit>>,
    /// Every hash on the branch since the base.
    reachable: HashSet<String>,
    /// The files of the commits that weren't kept yet.
    files: HashMap<String, Vec<changes::Change>>,
    uncommitted: Vec<changes::Change>,
    moved: Option<u32>,
}

/// The task workspaces with a stage at work or just ended, and those never read. A merged one is
/// done: its branch holds nothing the base branch doesn't.
fn due(c: &Connection, at: UnixMs) -> Result<Vec<Due>> {
    let rows = c
        .prepare(
            "SELECT tw.id, tw.task_id, t.project_id, w.name, w.path, tw.branch, tw.base_commit,
                    ifnull(tw.base_branch, w.default_branch), tw.merge_commit,
                    tw.base_subject IS NOT NULL, tw.commits_read_at IS NOT NULL,
                    (SELECT a.worktree_path FROM stage_execution s
                     JOIN workspace_execution we ON we.id = s.workspace_execution_id
                     JOIN agent_session a ON a.id = s.session_id
                     WHERE we.task_workspace_id = tw.id AND s.status = 'running'
                     ORDER BY s.rowid DESC LIMIT 1)
             FROM task_workspace tw
             JOIN task t ON t.id = tw.task_id
             JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.commits_read_at IS NULL
                OR (tw.merged_at IS NULL AND EXISTS (
                      SELECT 1 FROM stage_execution s
                      JOIN workspace_execution we ON we.id = s.workspace_execution_id
                      WHERE we.task_workspace_id = tw.id
                        AND (s.status IN ('running', 'waiting') OR s.finished_at > ?1)))
             ORDER BY tw.commits_read_at IS NULL, tw.rowid DESC",
        )?
        .query_map([at.as_millis() - LEFT_MS], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
                (r.get::<_, bool>(9)?, r.get::<_, bool>(10)?),
                r.get::<_, Option<String>>(11)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut new = 0;
    let mut out = Vec::new();
    for (id, task, project, name, repo, branch, base, base_branch, merge, (known, read), tree) in
        rows
    {
        if !read {
            new += 1;
            if new > NEW_PER_PASS {
                break;
            }
        }
        out.push(Due {
            id: id.parse()?,
            task,
            project: project.parse()?,
            name,
            repo: repo.into(),
            branch,
            base,
            base_branch,
            merge,
            known,
            read,
            worktree: tree.map(Into::into),
        });
    }
    Ok(out)
}

/// Asks git. What it can't answer stays empty: the branch may not exist yet, or be cleaned up.
fn look(d: &Due, kept: &HashSet<String>) -> Found {
    let quiet = |what: &str, e: tako_git::GitError| {
        debug!(workspace = %d.id, "reading {what} failed: {e}");
    };
    let mut found = Found::default();
    if !d.known {
        found.base = commits::one(&d.repo, &d.base)
            .map_err(|e| quiet("a base commit", e))
            .ok();
    }
    // Once merged the branch itself may be deleted; the merge's second parent was its tip.
    let (tip, without) = match &d.merge {
        Some(m) => (format!("{m}^2"), format!("{m}^1")),
        None => (d.branch.clone(), d.base_branch.clone()),
    };
    match commits::since(&d.repo, &d.base, &tip, Some(&without)) {
        Ok(list) => {
            for c in list.iter().filter(|c| !kept.contains(&c.sha)) {
                match commits::files(&d.repo, &c.sha) {
                    Ok(files) => drop(found.files.insert(c.sha.clone(), files)),
                    Err(e) => quiet("a commit's files", e),
                }
            }
            found.commits = Some(list);
            found.reachable = commits::reachable(&d.repo, &d.base, &tip).unwrap_or_default();
        }
        Err(e) => quiet("a branch", e),
    }
    if d.merge.is_none() {
        found.moved = commits::moved(&d.repo, &d.base, &d.base_branch, Some(&d.branch))
            .map_err(|e| quiet("a base branch", e))
            .ok();
    }
    if let Some(tree) = &d.worktree {
        found.uncommitted = changes::since(Path::new(tree), "HEAD").unwrap_or_else(|e| {
            quiet("a worktree", e);
            Vec::new()
        });
    }
    found
}

fn kind(k: Kind) -> FileChangeKind {
    match k {
        Kind::Added => FileChangeKind::Added,
        Kind::Modified => FileChangeKind::Modified,
        Kind::Deleted => FileChangeKind::Deleted,
    }
}

/// The attempt that was running in `tw` at `at`: the one that started last when stages run at the
/// same time. Git's times are whole seconds, so an attempt counts from the second it began.
fn stage_at(
    c: &Connection,
    tw: TaskWorkspaceId,
    at: UnixMs,
) -> Result<Option<(StageExecutionId, Option<String>)>> {
    let row: Option<(String, Option<String>)> = c
        .query_row(
            "SELECT s.id, s.agent_id FROM stage_execution s
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             WHERE we.task_workspace_id = ?1 AND s.start_commit IS NOT NULL
               AND s.started_at / 1000 * 1000 <= ?2
               AND (s.finished_at IS NULL OR s.finished_at >= ?2)
             ORDER BY s.started_at DESC, s.rowid DESC LIMIT 1",
            params![tw.to_string(), at.as_millis()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    row.map(|(id, agent)| Ok((id.parse()?, agent))).transpose()
}

/// What [`keep`] did.
struct Kept {
    /// New commits, oldest first: the agent whose stage made it, its hash and first line.
    new: Vec<(Option<String>, String, String)>,
    /// Something else is another one now.
    other: bool,
}

fn keep(c: &Connection, d: &Due, found: &Found, at: UnixMs) -> Result<Kept> {
    let mut kept = Kept {
        new: Vec::new(),
        other: false,
    };
    let rows = repo::list_by::<TaskCommit>(c, "task_workspace_id", &d.id)?;
    let mut named: HashSet<(String, String)> = rows
        .iter()
        .map(|r| (r.data.author.clone(), r.data.subject.clone()))
        .collect();
    if let Some(list) = &found.commits {
        for mut row in rows.iter().cloned() {
            let gone = !found.reachable.contains(&row.data.sha);
            if gone != row.data.dropped_at.is_some() {
                row.data.dropped_at = gone.then_some(at);
                repo::update(c, row.id, &row.data)?;
                kept.other = true;
            }
        }
        let have: HashSet<&str> = rows.iter().map(|r| r.data.sha.as_str()).collect();
        // Oldest first, so that the rows' order is the branch's.
        for commit in list.iter().rev().filter(|x| !have.contains(x.sha.as_str())) {
            let made = UnixMs::from_millis(commit.committed_at.saturating_mul(1000));
            let stage = stage_at(c, d.id, made)?;
            let id = TaskCommitId::from_parts(at, random_u128());
            repo::insert(
                c,
                id,
                &TaskCommit {
                    task_workspace_id: d.id,
                    stage_execution_id: stage.as_ref().map(|(s, _)| *s),
                    sha: commit.sha.clone(),
                    parents: commit.parents.join(" "),
                    subject: commit.subject.clone(),
                    body: commit.body.clone(),
                    author: commit.author.clone(),
                    committed_at: made,
                    dropped_at: None,
                },
            )?;
            for f in found.files.get(&commit.sha).into_iter().flatten() {
                repo::insert(
                    c,
                    CommitFileId::from_parts(at, random_u128()),
                    &CommitFile {
                        task_commit_id: id,
                        path: f.path.clone(),
                        kind: kind(f.kind),
                        added: f.added,
                        removed: f.removed,
                    },
                )?;
            }
            // A rebase makes every commit again; that isn't news.
            if d.read && named.insert((commit.author.clone(), commit.subject.clone())) {
                kept.new.push((
                    stage.and_then(|(_, agent)| agent),
                    commit.sha.clone(),
                    commit.subject.clone(),
                ));
            } else {
                kept.other = true;
            }
        }
    }
    kept.other |= keep_uncommitted(c, d.id, &found.uncommitted, at)?;
    if let Some(b) = &found.base {
        c.execute(
            "UPDATE task_workspace SET base_subject = ?2, base_author = ?3,
               base_committed_at = ?4 WHERE id = ?1",
            params![
                d.id.to_string(),
                b.subject,
                b.author,
                b.committed_at.saturating_mul(1000)
            ],
        )?;
        kept.other = true;
    }
    if let Some(n) = found.moved {
        kept.other |= c.execute(
            "UPDATE task_workspace SET base_moved = ?2 WHERE id = ?1 AND base_moved <> ?2",
            params![d.id.to_string(), n],
        )? > 0;
    }
    c.execute(
        "UPDATE task_workspace SET base_branch = ifnull(base_branch, ?2), commits_read_at = ?3
         WHERE id = ?1",
        params![d.id.to_string(), d.base_branch, at.as_millis()],
    )?;
    Ok(kept)
}

/// Keeps `files` as what isn't committed; answers whether another set of files is listed now
/// (their counts alone move all the time).
fn keep_uncommitted(
    c: &Connection,
    tw: TaskWorkspaceId,
    files: &[changes::Change],
    at: UnixMs,
) -> Result<bool> {
    let mut kept: HashMap<String, Record<UncommittedFile>> =
        repo::list_by::<UncommittedFile>(c, "task_workspace_id", &tw)?
            .into_iter()
            .map(|r| (r.data.path.clone(), r))
            .collect();
    let mut other = false;
    for f in files {
        let data = UncommittedFile {
            task_workspace_id: tw,
            path: f.path.clone(),
            kind: kind(f.kind),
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
                repo::insert(c, UncommittedFileId::from_parts(at, random_u128()), &data)?;
            }
        }
    }
    for gone in kept.values() {
        other = true;
        c.execute(
            "DELETE FROM uncommitted_file WHERE id = ?1",
            [gone.id.to_string()],
        )?;
    }
    Ok(other)
}

/// Brings the commits of every task workspace that is [`due`] up to date.
///
/// # Errors
///
/// A database error; a repo git can't read only leaves its task workspace as it was.
pub(crate) fn refresh(db: &Mutex<Connection>, events: &Bus) -> Result<()> {
    let list = due(&command::lock(db), now())?;
    for d in list {
        let kept: HashSet<String> =
            repo::list_by::<TaskCommit>(&command::lock(db), "task_workspace_id", &d.id)?
                .into_iter()
                .map(|r| r.data.sha)
                .collect();
        let found = look(&d, &kept);
        let kept = command::run(db, events, &Actor::daemon(), |c| {
            // It may have merged, or gone, while git ran: what it saw then may be empty.
            let same: Option<bool> = c
                .query_row(
                    "SELECT merge_commit IS ?2 FROM task_workspace WHERE id = ?1",
                    params![d.id.to_string(), d.merge],
                    |r| r.get(0),
                )
                .optional()?;
            if same != Some(true) {
                return Ok((Vec::new(), Vec::new()));
            }
            let kept = keep(c, &d, &found, now())?;
            let changes = kept.other.then(|| Change {
                project_id: Some(d.project),
                entity_type: EntityType::Task,
                entity_id: d.task.clone(),
                action: CHANGED,
                data: Some(json!({ "workspace": d.name })),
            });
            Ok((kept.new, changes.into_iter().collect()))
        })?;
        // Each under the name of the agent that made it.
        for (agent, sha, subject) in kept {
            let actor = Actor {
                kind: agent
                    .as_ref()
                    .map_or(ActivityActor::Daemon, |_| ActivityActor::Agent),
                id: agent,
            };
            command::run(db, events, &actor, |_| {
                let change = Change {
                    project_id: Some(d.project),
                    entity_type: EntityType::Task,
                    entity_id: d.task.clone(),
                    action: COMMITTED,
                    data: Some(json!({ "workspace": d.name, "sha": sha, "subject": subject })),
                };
                Ok(((), vec![change]))
            })?;
        }
    }
    Ok(())
}
