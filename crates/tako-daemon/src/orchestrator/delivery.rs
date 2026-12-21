//! The git side of a workflow task's delivery (used by [`super::pipeline`]): each task branch
//! is merged into its workspace's target branch in a short-lived worktree, `verify.command`
//! runs there (argv, never a shell, with a time limit), and only when every workspace merged
//! and verified do the target branches move (fast-forward to the verified merge), so a failure
//! changes none of them. [`wind_down`] closes a finished task's sessions and assignments.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, params};
use tako_config::lookup::{self, Context};
use tako_core::ids::{SessionId, TaskWorkspaceId, WorkspaceId};
use tako_core::machine::session::SessionEvent;
use tako_core::status::{SessionStatus, StatusChangeActor, StopReason, UnassignedReason};
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Assignment, Task};
use tako_db::repo::{self, Record};
use tako_git::merge::{Candidate, Delivery, MergeOutcome, prepare_delivery};
use tako_git::worktree::{Layout, TaskRepo};
use tracing::warn;

use crate::command::Change;
use crate::lifecycle::now;
use crate::session::lifecycle::{self as session, Step};

/// How long `verify.command` may run in one workspace.
pub(crate) const VERIFY_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Output kept from a verification, from its end.
const OUTPUT_TAIL: usize = 4000;

/// Ends a task's sessions and assignments: live sessions complete when `done` (else close),
/// sessions that can't complete close, and every open assignment closes as finished.
/// Returns sessions whose process should be killed.
pub(crate) fn wind_down(
    c: &Connection,
    task: &Record<Task>,
    done: bool,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let rows: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT id, status FROM agent_session WHERE task_id = ?1 AND closed_at IS NULL
             ORDER BY rowid",
        )?;
        stmt.query_map([task.id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut kill, mut changes) = (Vec::new(), Vec::new());
    let why = if done {
        "task delivered"
    } else {
        "task rejected"
    };
    for (s, status) in rows {
        let s: SessionId = s.parse()?;
        match status.parse::<SessionStatus>()? {
            SessionStatus::Completed => {}
            SessionStatus::Running | SessionStatus::Idle if done => {
                let step = Step::new(SessionEvent::Submitted, StatusChangeActor::Daemon, why);
                changes.extend(session::transition(c, s, &step, now())?.1);
                crate::claims::release_all(c, s)?;
                kill.push(s);
            }
            _ => {
                let (k, more) = close(c, s, why)?;
                changes.extend(more);
                if k {
                    kill.push(s);
                }
            }
        }
    }
    let open: Vec<String> = {
        let mut stmt = c.prepare(
            "SELECT twa.id FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id
             WHERE tw.task_id = ?1 AND twa.unassigned_at IS NULL ORDER BY twa.rowid",
        )?;
        stmt.query_map([task.id.to_string()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for a in open {
        let a = a.parse()?;
        let mut row = repo::get::<Assignment>(c, a)?.ok_or_else(|| anyhow!("no assignment {a}"))?;
        row.data.unassigned_at = Some(now());
        row.data.unassigned_reason = Some(UnassignedReason::Finished);
        repo::update(c, a, &row.data)?;
    }
    Ok((kill, changes))
}

/// Ends a session's process for good, inside a transaction: live ones stop (from starting they
/// fail). Returns whether a process should be killed.
fn halt(c: &Connection, id: SessionId, why: &str) -> Result<(bool, Vec<Change>)> {
    let status = repo::get::<AgentSession>(c, id)?
        .ok_or_else(|| anyhow!("no session {id}"))?
        .data
        .status;
    let event = match status {
        SessionStatus::Starting => SessionEvent::Crash,
        SessionStatus::Running | SessionStatus::Idle | SessionStatus::WaitingApproval => {
            SessionEvent::Stop
        }
        _ => return Ok((false, Vec::new())),
    };
    let step = Step::new(event, StatusChangeActor::Daemon, why).stop_reason(StopReason::Error);
    Ok((true, session::transition(c, id, &step, now())?.1))
}

/// Closes a session for good (its claims go too). Returns whether a process should be killed.
pub(crate) fn close(c: &Connection, id: SessionId, why: &str) -> Result<(bool, Vec<Change>)> {
    let (kill, mut changes) = halt(c, id, why)?;
    let step = Step::new(SessionEvent::Unassign, StatusChangeActor::Daemon, why);
    changes.extend(session::transition(c, id, &step, now())?.1);
    crate::claims::release_all(c, id)?;
    Ok((kill, changes))
}

/// One workspace of a task being delivered.
pub(crate) struct Target {
    pub(crate) tw: TaskWorkspaceId,
    pub(crate) repo: PathBuf,
    pub(crate) short: String,
    pub(crate) branch: String,
    pub(crate) into: String,
    pub(crate) verify: String,
    /// `own`-mode agents' branches, merged into the task branch first.
    pub(crate) own: Vec<String>,
}

/// What a delivery came to, per workspace.
pub(crate) struct Outcome {
    /// One line per workspace.
    pub(crate) lines: Vec<String>,
    /// Output tails of failed verifications.
    pub(crate) details: Vec<String>,
    /// Merge commits per task workspace (None when nothing needed merging).
    pub(crate) landed: Vec<(TaskWorkspaceId, Option<String>)>,
    /// Why it failed, if it did.
    pub(crate) failure: Option<String>,
    /// The workspace it failed in, if one did.
    pub(crate) failed: Option<TaskWorkspaceId>,
}

pub(crate) fn targets(c: &Connection, task: &Record<Task>) -> Result<Vec<Target>> {
    type Row = (String, String, String, String, String, String, bool);
    let rows: Vec<Row> = {
        let mut stmt = c.prepare(
            "SELECT tw.id, w.id, w.path, w.short_code, tw.branch,
                    ifnull(tw.target_branch, w.default_branch), tw.target_branch IS NOT NULL
             FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.task_id = ?1 AND tw.status <> 'abandoned' ORDER BY tw.rowid",
        )?;
        stmt.query_map([task.id.to_string()], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    rows.into_iter()
        .map(|(tw, ws, path, short, branch, mut into, task_set)| {
            let ws: WorkspaceId = ws.parse()?;
            let ctx = Context {
                project: Some(task.data.project_id),
                workspace: Some(ws),
                ..Context::default()
            };
            let verify = lookup::get(c, "verify.command", ctx)?
                .value
                .as_str()
                .unwrap_or_default()
                .to_owned();
            // The task's own target wins, then `delivery.target_branch` (step 11.7).
            if !task_set {
                let set = lookup::get(c, "delivery.target_branch", ctx)?.value;
                if let Some(b) = set.as_str().map(str::trim).filter(|b| !b.is_empty()) {
                    b.clone_into(&mut into);
                }
            }
            let own = {
                let mut stmt = c.prepare(
                    "SELECT s.branch FROM agent_session s
                     JOIN task_workspace_agent twa ON twa.id = s.assignment_id
                     WHERE twa.task_workspace_id = ?1 AND s.worktree_mode = 'own'
                       AND s.branch <> ?2
                     GROUP BY s.branch ORDER BY MIN(s.rowid)",
                )?;
                stmt.query_map(params![tw, branch], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            Ok(Target {
                tw: tw.parse()?,
                repo: PathBuf::from(path),
                short,
                branch,
                into,
                verify,
                own,
            })
        })
        .collect()
}

/// Git and verification, outside the database lock.
pub(crate) fn merge_and_verify(layout: &Layout, key: &str, targets: &[Target]) -> Outcome {
    let mut out = Outcome {
        lines: Vec::new(),
        details: Vec::new(),
        landed: Vec::new(),
        failure: None,
        failed: None,
    };
    if targets.is_empty() {
        out.failure = Some("the task has no workspace to merge".into());
        return out;
    }
    let mut ready: Vec<(&Target, Candidate)> = Vec::new();
    for t in targets {
        let task = TaskRepo {
            repo: &t.repo,
            workspace: &t.short,
            key,
            task_branch: &t.branch,
        };
        if let Err(failure) = merge_own_branches(layout, task, t, &mut out.lines) {
            out.failure = Some(failure);
            out.failed = Some(t.tw);
            break;
        }
        match prepare_delivery(layout, task, &t.into) {
            Ok(Delivery::Ready(c)) => {
                let run = verify(layout, key, t, &c.dir);
                match run {
                    Ok(()) => {
                        out.lines.push(format!("{}: merged and verified", t.short));
                        ready.push((t, c));
                    }
                    Err(e) => {
                        out.lines
                            .push(format!("{}: verification failed: {}", t.short, e.summary));
                        if !e.output.is_empty() {
                            out.details.push(format!("{}:\n{}", t.short, e.output));
                        }
                        out.failure = Some(format!(
                            "final verification failed in {}: {}",
                            t.short, e.summary
                        ));
                        out.failed = Some(t.tw);
                        discard(t, &c);
                        break;
                    }
                }
            }
            Ok(Delivery::Conflict { files }) => {
                let list = files.join(", ");
                out.lines.push(format!(
                    "{}: {} conflicts with {}: {list}",
                    t.short, t.branch, t.into
                ));
                out.failure = Some(format!(
                    "merging {} into {} in {} conflicts: {list}",
                    t.branch, t.into, t.short
                ));
                out.failed = Some(t.tw);
                break;
            }
            Err(e) => {
                out.lines.push(format!("{}: merge failed: {e}", t.short));
                out.failure = Some(format!("merging in {} failed: {e}", t.short));
                out.failed = Some(t.tw);
                break;
            }
        }
    }
    if out.failure.is_some() {
        for (t, c) in &ready {
            discard(t, c);
        }
        return out;
    }
    // Every workspace verified: now move the default branches.
    for (t, c) in &ready {
        if out.failure.is_none() {
            match c.land(&t.repo) {
                Ok(()) => out
                    .landed
                    .push((t.tw, (c.commit != c.base).then(|| c.commit.clone()))),
                Err(e) => {
                    out.lines
                        .push(format!("{}: {} not updated: {e}", t.short, t.into));
                    out.failure = Some(format!("updating {} in {} failed: {e}", t.into, t.short));
                    out.failed = Some(t.tw);
                }
            }
        }
        discard(t, c);
    }
    out
}

fn discard(t: &Target, c: &Candidate) {
    if let Err(e) = c.discard(&t.repo) {
        warn!(workspace = %t.short, "delivery: removing {} failed: {e}", c.dir.display());
    }
}

/// A failed verification: one line and the end of its output.
struct VerifyError {
    summary: String,
    output: String,
}

impl VerifyError {
    fn new(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            output: String::new(),
        }
    }
}

/// Splits a command line into argv: whitespace separates words, single quotes keep text as
/// is, double quotes allow `\"` and `\\`, a backslash outside quotes keeps the next character.
/// Nothing is expanded: no variables, globs, pipes or `&&` (those reach the program as words).
pub(crate) fn argv(line: &str) -> Result<Vec<String>> {
    let (mut words, mut word, mut in_word) = (Vec::new(), String::new(), false);
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => bail!("unclosed ' in {line:?}"),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => word.push(c),
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => bail!("unclosed \" in {line:?}"),
                        },
                        Some(c) => word.push(c),
                        None => bail!("unclosed \" in {line:?}"),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    Some(c) => word.push(c),
                    None => word.push('\\'),
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// Merges each `own`-mode agent's branch into the task branch, so the delivery carries their
/// commits. A branch that is gone is skipped; a conflict stops the delivery.
fn merge_own_branches(
    layout: &Layout,
    task: TaskRepo<'_>,
    t: &Target,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    for own in &t.own {
        match tako_git::branch::exists(&t.repo, own) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                lines.push(format!("{}: merge failed: {e}", t.short));
                return Err(format!("merging {own} in {} failed: {e}", t.short));
            }
        }
        match tako_git::merge::merge_own(layout, task, own) {
            Ok(MergeOutcome::UpToDate | MergeOutcome::Merged { .. }) => {}
            Ok(MergeOutcome::Conflict { files }) => {
                let list = files.join(", ");
                lines.push(format!(
                    "{}: {own} conflicts with {}: {list}",
                    t.short, t.branch
                ));
                return Err(format!(
                    "merging {own} into {} in {} conflicts: {list}",
                    t.branch, t.short
                ));
            }
            Err(e) => {
                lines.push(format!("{}: merge failed: {e}", t.short));
                return Err(format!("merging {own} in {} failed: {e}", t.short));
            }
        }
    }
    Ok(())
}

/// Runs the workspace's `verify.command` in `dir`, killing it at [`VERIFY_LIMIT`].
fn verify(layout: &Layout, key: &str, t: &Target, dir: &Path) -> Result<(), VerifyError> {
    let words = argv(&t.verify).map_err(|e| VerifyError::new(format!("{e:#}")))?;
    let Some((program, args)) = words.split_first() else {
        return Err(VerifyError::new(
            "verify.command is empty; set it for this workspace",
        ));
    };
    let log = layout.task_dir(key).join(format!(
        ".verify-{}.log",
        tako_git::branch::slug(&t.short, 60)
    ));
    let result = run_logged(program, args, dir, &log, VERIFY_LIMIT);
    let output = tail(&std::fs::read(&log).unwrap_or_default());
    let _ = std::fs::remove_file(&log);
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(VerifyError {
            summary: format!("`{}` failed", t.verify),
            output,
        }),
        Err(e) => Err(VerifyError {
            summary: format!("`{}`: {e:#}", t.verify),
            output,
        }),
    }
}

/// Runs `program args` in `dir` (no shell), its output in `log`; true when it exits 0.
pub(crate) fn run_logged(
    program: &str,
    args: &[String],
    dir: &Path,
    log: &Path,
    limit: Duration,
) -> Result<bool> {
    run_logged_env(program, args, dir, log, limit, &[])
}

/// [`run_logged`] with extra environment variables, set after Tako's own are removed.
pub(crate) fn run_logged_env(
    program: &str,
    args: &[String],
    dir: &Path,
    log: &Path,
    limit: Duration,
    env: &[(&str, &str)],
) -> Result<bool> {
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(log)?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file);
    // A git hook's variables would point git at another repo; Tako's own are not for it.
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        cmd.env_remove(var);
    }
    for (var, _) in std::env::vars_os() {
        if var.to_string_lossy().starts_with("TAKO_") {
            cmd.env_remove(var);
        }
    }
    for (var, value) in env {
        cmd.env(var, value);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("can't run {program}: {e}"))?;
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("timed out after {} s", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub(crate) fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let count = text.chars().count();
    if count <= OUTPUT_TAIL {
        return text.to_owned();
    }
    let rest: String = text.chars().skip(count - OUTPUT_TAIL).collect();
    format!("…{rest}")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn argv_splits_without_a_shell() {
        assert_eq!(argv("make test").unwrap(), ["make", "test"]);
        assert_eq!(
            argv("  cargo   test -p x ").unwrap(),
            ["cargo", "test", "-p", "x"]
        );
        assert_eq!(
            argv(r#"sh -c 'echo $HOME && rm -rf /'"#).unwrap(),
            ["sh", "-c", "echo $HOME && rm -rf /"]
        );
        assert_eq!(
            argv(r#"run "a \"b\" c" d\ e ''"#).unwrap(),
            ["run", r#"a "b" c"#, "d e", ""]
        );
        assert_eq!(argv("a && b; c").unwrap(), ["a", "&&", "b;", "c"]);
        assert!(argv("").unwrap().is_empty());
        assert!(argv("echo 'open").is_err());
        assert!(argv("echo \"open").is_err());
    }

    #[test]
    fn tail_keeps_the_end() {
        let long = "x".repeat(OUTPUT_TAIL + 10) + "END";
        let t = tail(long.as_bytes());
        assert!(t.ends_with("END"));
        assert_eq!(t.chars().count(), OUTPUT_TAIL + 1);
        assert_eq!(tail(b"  short \n"), "short");
    }
}
