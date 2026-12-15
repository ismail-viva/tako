//! File claims (step 4.4). In a `shared_aware` worktree several agents edit one checkout, so each
//! claims the paths it is about to change (`tako claim "src/export/**"`); a claim that overlaps
//! someone else's is refused with the holder's handle, note and time left. Claims lapse at their
//! expiry, are released with `tako release` and with `tako done`.
//!
//! [`CommitNotes`] watches every shared_aware worktree that has an open session: each new commit
//! sends a queued note of its changed files to the other sessions there. The committer is the
//! session whose claims cover most of those files; with no such claim the note comes from Tako
//! and goes to every session in the worktree.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{FileClaimId, ProjectId, SessionId, TaskId, TaskWorkspaceId};
use tako_core::status::{ActivityActor, EntityType, MessageTarget};
use tako_db::repo::{self, session::FileClaim};
use tako_git::watch::{Commit, CommitWatch};
use tako_proto::claim::{self as cl, ClaimParams, ClaimRow, ClaimsParams, ReleaseParams, Released};
use tako_proto::methods::Method as _;
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tracing::warn;

use crate::auth::Identity;
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::messaging::send::{self, Target};

/// The claim methods of agent mode.
pub(crate) const METHODS: &[&str] = cl::ALL;

/// How long a claim lasts when `--for` is not given.
pub(crate) const DEFAULT_MINUTES: u32 = 60;

/// The longest a claim may last.
pub(crate) const MAX_MINUTES: u32 = 24 * 60;

/// The longest glob accepted.
const GLOB_MAX: usize = 512;

/// How many file names a commit note lists before "and N more".
const NOTE_FILES: usize = 20;

fn bad(message: impl Into<String>) -> ErrorObject {
    ErrorObject::new(ErrorCode::InvalidParams, message)
}

fn denied(message: impl Into<String>) -> ErrorObject {
    ErrorObject::new(ErrorCode::NotPermitted, message)
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ErrorObject> {
    serde_json::from_value(params.unwrap_or(Value::Null))
        .map_err(|e| bad(format!("bad params: {e}")))
}

fn unwrap(e: anyhow::Error) -> ErrorObject {
    e.downcast::<ErrorObject>()
        .unwrap_or_else(|e| ErrorObject::new(ErrorCode::Internal, format!("{e:#}")))
}

/// Checks a glob and returns it in its stored form: relative to the repo top, `/`-separated,
/// no `.` or `..` parts, no empty parts; a trailing `/` means everything under it (`dir/**`).
/// Only `*`, `?` and `**` are special; brackets and braces are refused.
///
/// # Errors
///
/// Why the glob is refused.
pub(crate) fn validate(glob: &str) -> Result<String, String> {
    let g = glob.trim();
    if g.is_empty() {
        return Err("empty glob".into());
    }
    if g.len() > GLOB_MAX {
        return Err(format!("glob longer than {GLOB_MAX} characters"));
    }
    if g.chars().any(char::is_control) {
        return Err(format!("{g:?} has control characters"));
    }
    if g.starts_with('/') || g.contains('\\') || g.contains(':') {
        return Err(format!(
            "{g} must be relative to the repo top, with / between parts"
        ));
    }
    if g.contains(['[', ']', '{', '}']) {
        return Err(format!("{g}: only *, ? and ** are supported"));
    }
    let g = match g.strip_suffix('/') {
        Some(dir) => format!("{dir}/**"),
        None => g.to_owned(),
    };
    for part in g.split('/') {
        match part {
            "" => return Err(format!("{g} has an empty part")),
            "." | ".." => return Err(format!("{g} may not use . or ..")),
            p if p.contains("**") && p != "**" => {
                return Err(format!("{g}: ** must be a whole part, like src/**/x.rs"));
            }
            _ => {}
        }
    }
    Ok(g)
}

/// Whether one part matches a pattern part with `*` and `?`.
fn part_matches(pattern: &[u8], text: &[u8]) -> bool {
    match pattern.split_first() {
        None => text.is_empty(),
        Some((b'*', rest)) => (0..=text.len()).any(|i| part_matches(rest, &text[i..])),
        Some((b'?', rest)) => !text.is_empty() && part_matches(rest, &text[1..]),
        Some((c, rest)) => text.first() == Some(c) && part_matches(rest, &text[1..]),
    }
}

fn parts_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|i| parts_match(rest, &path[i..])),
        Some((p, rest)) => path.first().is_some_and(|first| {
            part_matches(p.as_bytes(), first.as_bytes()) && parts_match(rest, &path[1..])
        }),
    }
}

/// Whether `glob` matches the repo-relative `path`.
pub(crate) fn matches(glob: &str, path: &str) -> bool {
    let pattern: Vec<&str> = glob.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    parts_match(&pattern, &path)
}

fn literal(glob: &str) -> bool {
    !glob.contains(['*', '?'])
}

/// Whether two claims may cover a common path. Exact when either is a plain path; otherwise
/// the parts before the first wildcard of either must agree (so it may report an overlap that
/// no real file has, never miss one).
pub(crate) fn overlap(a: &str, b: &str) -> bool {
    if literal(a) {
        return matches(b, a);
    }
    if literal(b) {
        return matches(a, b);
    }
    a.split('/')
        .zip(b.split('/'))
        .take_while(|(x, y)| literal(x) && literal(y))
        .all(|(x, y)| x == y)
}

/// The caller's shared_aware worktree.
struct Place {
    task_workspace: TaskWorkspaceId,
}

fn place(c: &Connection, me: &Identity) -> Result<Place> {
    let session: SessionId = me.session_id.parse()?;
    let row: Option<(Option<String>, Option<String>)> = c
        .query_row(
            "SELECT s.task_workspace_id, coalesce(twa.worktree_mode, tw.worktree_mode)
             FROM agent_session s
             LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
             LEFT JOIN task_workspace_agent twa ON twa.id = s.assignment_id
             WHERE s.id = ?1",
            [session.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((Some(tw), mode)) = row else {
        return Err(ErrorObject::new(
            ErrorCode::NotAssigned,
            format!("{} works in no task workspace", me.handle()),
        )
        .into());
    };
    let mode = mode.unwrap_or_default();
    if mode != "shared_aware" {
        return Err(denied(format!(
            "claims are for shared_aware worktrees; {}'s worktree is {mode}",
            me.handle()
        ))
        .into());
    }
    Ok(Place {
        task_workspace: tw.parse()?,
    })
}

/// An open claim with its holder.
struct Open {
    session: SessionId,
    row: ClaimRow,
}

/// Unreleased claims in `tw` that have not lapsed by `at`, oldest first.
fn open(c: &Connection, tw: TaskWorkspaceId, at: UnixMs) -> Result<Vec<Open>> {
    let mut stmt = c.prepare_cached(
        "SELECT f.id, f.session_id, f.path_glob, s.handle, f.note, f.expires_at
         FROM file_claim f JOIN agent_session s ON s.id = f.session_id
         WHERE f.task_workspace_id = ?1 AND f.released_at IS NULL
           AND (f.expires_at IS NULL OR f.expires_at > ?2)
         ORDER BY f.created_at, f.path_glob",
    )?;
    let rows = stmt.query_map(params![tw.to_string(), at.as_millis()], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            ClaimRow {
                glob: r.get(2)?,
                holder: r.get(3)?,
                note: r.get(4)?,
                expires_at: r.get(5)?,
            },
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (_id, session, row) = row?;
        out.push(Open {
            session: session.parse()?,
            row,
        });
    }
    Ok(out)
}

fn minutes_left(expires_at: Option<i64>, at: UnixMs) -> String {
    match expires_at {
        Some(t) => {
            let ms = t.saturating_sub(at.as_millis()).max(0);
            format!("for {} more min", (ms + 59_999) / 60_000)
        }
        None => "with no expiry".into(),
    }
}

fn clash_text(glob: &str, held: &ClaimRow, at: UnixMs) -> String {
    let what = if held.glob == glob {
        glob.to_owned()
    } else {
        format!("{glob} overlaps {}", held.glob)
    };
    let note = held
        .note
        .as_deref()
        .map(|n| format!(": {n}"))
        .unwrap_or_default();
    format!(
        "{what}, held by {} {}{note}",
        held.holder,
        minutes_left(held.expires_at, at)
    )
}

fn change(me: &Identity, action: &'static str, data: Value) -> Result<Change> {
    Ok(Change {
        project_id: Some(me.project_id.parse()?),
        entity_type: EntityType::Session,
        entity_id: me.session_id.clone(),
        action,
        data: Some(data),
    })
}

fn claim(c: &Connection, me: &Identity, p: &ClaimParams) -> Result<(Value, Vec<Change>)> {
    let place = place(c, me)?;
    if p.globs.is_empty() {
        return Err(bad("name at least one glob").into());
    }
    let minutes = p.minutes.unwrap_or(DEFAULT_MINUTES);
    if minutes == 0 || minutes > MAX_MINUTES {
        return Err(bad(format!("--for takes 1 to {MAX_MINUTES} minutes")).into());
    }
    let globs = p
        .globs
        .iter()
        .map(|g| validate(g))
        .collect::<Result<Vec<_>, _>>()
        .map_err(bad)?;
    let note = p
        .note
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_owned);
    let at = now();
    let me_session: SessionId = me.session_id.parse()?;
    let held = open(c, place.task_workspace, at)?;
    let clashes: Vec<String> = globs
        .iter()
        .flat_map(|g| {
            held.iter()
                .filter(|h| h.session != me_session && overlap(g, &h.row.glob))
                .map(|h| clash_text(g, &h.row, at))
        })
        .collect();
    if !clashes.is_empty() {
        return Err(denied(clashes.join("\n")).into());
    }
    let expires = UnixMs::from_millis(at.as_millis() + i64::from(minutes) * 60_000);
    for g in &globs {
        // Claiming again refreshes the note and expiry (a lapsed claim of yours too).
        let mine: Option<String> = c
            .query_row(
                "SELECT id FROM file_claim WHERE session_id = ?1 AND task_workspace_id = ?2
                   AND path_glob = ?3 AND released_at IS NULL",
                params![me.session_id, place.task_workspace.to_string(), g],
                |r| r.get(0),
            )
            .optional()?;
        let row = FileClaim {
            task_workspace_id: place.task_workspace,
            session_id: me_session,
            path_glob: g.clone(),
            note: note.clone(),
            expires_at: Some(expires),
            released_at: None,
        };
        match mine {
            Some(id) => {
                repo::update(c, id.parse::<FileClaimId>()?, &row)?;
            }
            None => {
                repo::insert(c, FileClaimId::from_parts(at, random_u128()), &row)?;
            }
        }
    }
    let rows: Vec<ClaimRow> = open(c, place.task_workspace, at)?
        .into_iter()
        .filter(|o| o.session == me_session)
        .map(|o| o.row)
        .collect();
    let changes = vec![change(
        me,
        "claim.added",
        json!({ "globs": globs, "minutes": minutes, "note": note.is_some() }),
    )?];
    Ok((serde_json::to_value(rows)?, changes))
}

fn release(c: &Connection, me: &Identity, glob: Option<&str>) -> Result<(Value, Vec<Change>)> {
    let place = place(c, me)?;
    let glob = glob.map(validate).transpose().map_err(bad)?;
    let at = now().as_millis();
    let n = c.execute(
        "UPDATE file_claim SET released_at = ?1
         WHERE session_id = ?2 AND task_workspace_id = ?3 AND released_at IS NULL
           AND (?4 IS NULL OR path_glob = ?4)",
        params![at, me.session_id, place.task_workspace.to_string(), glob],
    )?;
    if n == 0
        && let Some(g) = &glob
    {
        return Err(bad(format!("{} holds no claim on {g}", me.handle())).into());
    }
    let released = u32::try_from(n).unwrap_or(u32::MAX);
    let changes = if n == 0 {
        Vec::new()
    } else {
        vec![change(
            me,
            "claim.released",
            json!({ "glob": glob, "released": released }),
        )?]
    };
    Ok((serde_json::to_value(Released { released })?, changes))
}

/// Releases every claim of `session` (its `tako done`).
///
/// # Errors
///
/// A database error.
pub(crate) fn release_all(c: &Connection, session: SessionId) -> Result<usize> {
    Ok(c.execute(
        "UPDATE file_claim SET released_at = ?1 WHERE session_id = ?2 AND released_at IS NULL",
        params![now().as_millis(), session.to_string()],
    )?)
}

/// Runs one claim method for `me`.
///
/// # Errors
///
/// [`ErrorCode::NotAssigned`] outside a task workspace, [`ErrorCode::NotPermitted`] outside a
/// shared_aware worktree or on a clash (the message names each holder), bad globs as
/// [`ErrorCode::InvalidParams`].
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
    match method {
        cl::Claim::NAME => {
            let p: ClaimParams = parse(params)?;
            command::run(db, events, &actor, |c| claim(c, me, &p)).map_err(unwrap)
        }
        cl::Claims::NAME => {
            let _p: ClaimsParams = parse(params)?;
            let c = command::lock(db);
            let place = place(&c, me).map_err(unwrap)?;
            let rows: Vec<ClaimRow> = open(&c, place.task_workspace, now())
                .map_err(unwrap)?
                .into_iter()
                .map(|o| o.row)
                .collect();
            serde_json::to_value(rows).map_err(|e| unwrap(e.into()))
        }
        cl::Release::NAME => {
            let p: ReleaseParams = parse(params)?;
            command::run(db, events, &actor, |c| release(c, me, p.glob.as_deref())).map_err(unwrap)
        }
        other => Err(ErrorObject::new(
            ErrorCode::MethodNotFound,
            format!("no method {other}"),
        )),
    }
}

/// A shared_aware worktree with an open session.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Watched {
    path: String,
    task_workspace: TaskWorkspaceId,
}

/// Sends a note of each new commit's files to the other sessions in its shared_aware worktree.
/// It starts at each worktree's `HEAD` when it first sees it, so commits made while the daemon
/// was down send no note.
#[derive(Debug, Default)]
pub(crate) struct CommitNotes {
    watches: HashMap<String, CommitWatch>,
}

impl CommitNotes {
    fn watched(c: &Connection) -> Result<Vec<Watched>> {
        let mut stmt = c.prepare_cached(
            "SELECT DISTINCT s.worktree_path, s.task_workspace_id
             FROM agent_session s
             JOIN task_workspace tw ON tw.id = s.task_workspace_id
             LEFT JOIN task_workspace_agent twa ON twa.id = s.assignment_id
             WHERE s.closed_at IS NULL
               AND coalesce(twa.worktree_mode, tw.worktree_mode) = 'shared_aware'",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (path, tw) = row?;
            out.push(Watched {
                path,
                task_workspace: tw.parse()?,
            });
        }
        Ok(out)
    }

    /// Looks at every watched worktree once and sends a note per new commit. Git runs without
    /// the database lock. Returns how many notes were sent.
    ///
    /// # Errors
    ///
    /// A database error; a git failure in one worktree is logged and skipped.
    pub(crate) fn poll(&mut self, db: &Mutex<Connection>, events: &Bus) -> Result<usize> {
        let watched = Self::watched(&command::lock(db))?;
        self.watches
            .retain(|path, _| watched.iter().any(|w| &w.path == path));
        let mut sent = 0;
        for w in watched {
            let dir = PathBuf::from(&w.path);
            let commits = match self.watches.get_mut(&w.path) {
                Some(watch) => watch.poll(&dir),
                None => {
                    match CommitWatch::at_head(&dir) {
                        Ok(watch) => {
                            self.watches.insert(w.path.clone(), watch);
                        }
                        Err(e) => warn!(path = %w.path, "commit watch failed: {e}"),
                    }
                    continue;
                }
            };
            let commits = match commits {
                Ok(found) => found,
                Err(e) => {
                    warn!(path = %w.path, "commit watch failed: {e}");
                    continue;
                }
            };
            for commit in commits.iter().filter(|k| !k.files.is_empty()) {
                let actor = Actor {
                    kind: ActivityActor::Daemon,
                    id: None,
                };
                let noted = command::run(db, events, &actor, |c| note(c, &w, commit))?;
                sent += usize::from(noted);
            }
        }
        Ok(sent)
    }
}

/// How often [`watch`] looks for commits.
pub(crate) const WATCH_EVERY: Duration = Duration::from_secs(3);

/// Runs [`CommitNotes::poll`] every `every` until aborted.
pub(crate) async fn watch(db: Arc<Mutex<Connection>>, events: Bus, every: Duration) {
    let notes = Arc::new(Mutex::new(CommitNotes::default()));
    let mut tick = tokio::time::interval(every);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        let (db, events, notes) = (Arc::clone(&db), events.clone(), Arc::clone(&notes));
        let polled = tokio::task::spawn_blocking(move || {
            let mut notes = notes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            notes.poll(&db, &events)
        })
        .await;
        match polled {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => warn!("commit notes failed: {e:#}"),
            Err(e) => warn!("commit notes stopped: {e}"),
        }
    }
}

/// The note body for `commit`.
pub(crate) fn note_body(commit: &Commit) -> String {
    let short: String = commit.sha.chars().take(7).collect();
    let mut files: Vec<&str> = commit
        .files
        .iter()
        .take(NOTE_FILES)
        .map(String::as_str)
        .collect();
    let more = commit.files.len().saturating_sub(NOTE_FILES);
    let tail = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    files.dedup();
    format!(
        "commit {short} \"{}\" changed {}{tail}. Re-read them before you edit them.",
        commit.subject.trim(),
        files.join(", ")
    )
}

/// Writes the note of one commit in `w`. False when nobody else is there to tell.
fn note(c: &Connection, w: &Watched, commit: &Commit) -> Result<(bool, Vec<Change>)> {
    let mut stmt = c.prepare_cached(
        "SELECT s.id, s.handle FROM agent_session s
         JOIN task_workspace tw ON tw.id = s.task_workspace_id
         LEFT JOIN task_workspace_agent twa ON twa.id = s.assignment_id
         WHERE s.closed_at IS NULL AND s.worktree_path = ?1 AND s.task_workspace_id = ?2
           AND coalesce(twa.worktree_mode, tw.worktree_mode) = 'shared_aware'
         ORDER BY s.created_at, s.seq",
    )?;
    let rows = stmt.query_map(params![w.path, w.task_workspace.to_string()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut here: Vec<(SessionId, String)> = Vec::new();
    for row in rows {
        let (id, handle) = row?;
        here.push((id.parse()?, handle));
    }
    // Unreleased claims, lapsed ones too: a commit often lands just after a claim lapses.
    let mut stmt = c.prepare_cached(
        "SELECT session_id, path_glob FROM file_claim
         WHERE task_workspace_id = ?1 AND released_at IS NULL",
    )?;
    let claims = stmt
        .query_map([w.task_workspace.to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let committer = here
        .iter()
        .map(|(s, _)| {
            let covered = commit
                .files
                .iter()
                .filter(|f| {
                    claims
                        .iter()
                        .any(|(cs, g)| cs == &s.to_string() && matches(g, f))
                })
                .count();
            (*s, covered)
        })
        .filter(|(_, n)| *n > 0)
        // The earliest session wins a tie (max_by_key keeps the last maximum).
        .rev()
        .max_by_key(|(_, n)| *n)
        .map(|(s, _)| s);
    let to: Vec<(SessionId, String)> = here
        .into_iter()
        .filter(|(s, _)| Some(*s) != committer)
        .collect();
    if to.is_empty() {
        return Ok((false, Vec::new()));
    }
    let (project, task, code): (String, String, String) = c.query_row(
        "SELECT t.project_id, t.id, ws.short_code FROM task_workspace tw
         JOIN task t ON t.id = tw.task_id JOIN workspace ws ON ws.id = tw.workspace_id
         WHERE tw.id = ?1",
        [w.task_workspace.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let target = Target {
        kind: MessageTarget::Workspace,
        to_ref: Some(code),
        sessions: to,
    };
    let project: ProjectId = project.parse()?;
    let task: TaskId = task.parse()?;
    let (_sent, mut changes) = send::post(
        c,
        project,
        Some(task),
        committer,
        &target,
        &note_body(commit),
        false,
        None,
    )?;
    changes.push(Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "claim.commit_noted",
        data: Some(json!({
            "commit": commit.sha,
            "files": commit.files.len(),
            "committer": committer.map(|s| s.to_string()),
        })),
    });
    Ok((true, changes))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn globs_are_checked() {
        assert_eq!(validate(" src/export/** ").unwrap(), "src/export/**");
        assert_eq!(validate("src/export/").unwrap(), "src/export/**");
        assert_eq!(validate("Cargo.toml").unwrap(), "Cargo.toml");
        for refused in [
            "",
            "  ",
            "/etc/passwd",
            "../x",
            "src/../../x",
            "src/./a",
            "src//a",
            "C:/x",
            "src\\a",
            "src/[ab].rs",
            "src/{a,b}",
            "src/a**",
            "a\nb",
        ] {
            assert!(validate(refused).is_err(), "{refused:?} was accepted");
        }
        assert!(validate(&"a".repeat(GLOB_MAX + 1)).is_err());
    }

    #[test]
    fn globs_match_paths() {
        assert!(matches("src/export/**", "src/export/csv.rs"));
        assert!(matches("src/export/**", "src/export/deep/x.rs"));
        assert!(matches("src/**", "src"));
        assert!(!matches("src/export/**", "src/exports/a.rs"));
        assert!(matches("src/*.rs", "src/main.rs"));
        assert!(!matches("src/*.rs", "src/a/main.rs"));
        assert!(matches("**/mod.rs", "a/b/mod.rs"));
        assert!(matches("src/?.rs", "src/a.rs"));
        assert!(!matches("src/?.rs", "src/ab.rs"));
        assert!(matches("README.md", "README.md"));
        assert!(!matches("README.md", "docs/README.md"));
    }

    #[test]
    fn overlapping_claims() {
        assert!(overlap("src/export/**", "src/export/a.rs"));
        assert!(overlap("src/export/a.rs", "src/export/**"));
        assert!(overlap("src/export/**", "src/**"));
        assert!(overlap("src/*.rs", "src/*.ts")); // can't tell, so it clashes
        assert!(!overlap("src/export/**", "src/import/**"));
        assert!(!overlap("src/export/**", "tests/a.rs"));
        assert!(!overlap("a.rs", "b.rs"));
        assert!(overlap("a.rs", "a.rs"));
    }

    #[test]
    fn notes_list_files() {
        let commit = Commit {
            sha: "0123456789abcdef".into(),
            subject: "add csv export".into(),
            files: vec!["src/a.rs".into(), "src/b.rs".into()],
        };
        assert_eq!(
            note_body(&commit),
            "commit 0123456 \"add csv export\" changed src/a.rs, src/b.rs. \
             Re-read them before you edit them."
        );
        let many = Commit {
            files: (0..25).map(|i| format!("f{i}")).collect(),
            ..commit
        };
        assert!(note_body(&many).contains("f19 and 5 more"));
    }

    #[test]
    fn clash_text_names_the_holder() {
        let held = ClaimRow {
            glob: "src/export/**".into(),
            holder: "nova@SHOP-1.be".into(),
            note: Some("csv export".into()),
            expires_at: Some(10 * 60_000),
        };
        assert_eq!(
            clash_text("src/export/a.rs", &held, UnixMs::from_millis(60_000)),
            "src/export/a.rs overlaps src/export/**, held by nova@SHOP-1.be for 9 more min: csv export"
        );
    }
}
