//! What a task's delivery (see [`super::pipeline`]) is made of: its workspaces ([`targets`]),
//! the commands it runs in them ([`command`]: argv, never a shell, with a time limit), and the
//! end of a finished or cancelled task's sessions and assignments ([`wind_down`]).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use rusqlite::Connection;
use tako_config::lookup::{self, Context};
use tako_core::ids::{SessionId, TaskWorkspaceId, WorkspaceId};
use tako_core::machine::session::SessionEvent;
use tako_core::status::{SessionStatus, StatusChangeActor, StopReason, UnassignedReason};
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Assignment, Task};
use tako_db::repo::{self, Record};

use crate::command::Change;
use crate::lifecycle::now;
use crate::session::lifecycle::{self as session, Step};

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
        "task cancelled"
    };
    for (s, status) in rows {
        let s: SessionId = s.parse()?;
        match status.parse::<SessionStatus>()? {
            SessionStatus::Completed => {}
            SessionStatus::Running | SessionStatus::Idle if done => {
                let step = Step::new(SessionEvent::Submitted, StatusChangeActor::Daemon, why);
                changes.extend(session::transition(c, s, &step, now())?.1);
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

/// Closes a session for good. Returns whether a process should be killed.
pub(crate) fn close(c: &Connection, id: SessionId, why: &str) -> Result<(bool, Vec<Change>)> {
    let (kill, mut changes) = halt(c, id, why)?;
    let step = Step::new(SessionEvent::Unassign, StatusChangeActor::Daemon, why);
    changes.extend(session::transition(c, id, &step, now())?.1);
    Ok((kill, changes))
}

/// One workspace of a task being delivered.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    pub(crate) tw: TaskWorkspaceId,
    pub(crate) workspace: WorkspaceId,
    pub(crate) repo: PathBuf,
    pub(crate) short: String,
    pub(crate) name: String,
    pub(crate) branch: String,
    pub(crate) into: String,
    /// The `verify.command` that is set; empty when Tako looks for one in the repository.
    pub(crate) verify: String,
}

/// The task's workspaces as they are delivered, in insert order.
///
/// # Errors
///
/// A database error.
pub(crate) fn targets(c: &Connection, task: &Record<Task>) -> Result<Vec<Target>> {
    type Row = (String, String, String, String, String, String, String, bool);
    let rows: Vec<Row> = {
        let mut stmt = c.prepare(
            "SELECT tw.id, w.id, w.path, w.short_code, w.name, tw.branch,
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
                r.get(7)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    rows.into_iter()
        .map(|(tw, ws, path, short, name, branch, mut into, task_set)| {
            let workspace: WorkspaceId = ws.parse()?;
            let ctx = Context {
                project: Some(task.data.project_id),
                workspace: Some(workspace),
                ..Context::default()
            };
            // The task's own target wins, then `delivery.target_branch` (step 11.7).
            if !task_set {
                let set = lookup::get(c, "delivery.target_branch", ctx)?.value;
                if let Some(b) = set.as_str().map(str::trim).filter(|b| !b.is_empty()) {
                    b.clone_into(&mut into);
                }
            }
            let verify = lookup::get(c, "verify.command", ctx)?.value;
            Ok(Target {
                tw: tw.parse()?,
                workspace,
                repo: PathBuf::from(path),
                short,
                name,
                branch,
                into,
                verify: verify.as_str().unwrap_or_default().trim().to_owned(),
            })
        })
        .collect()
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

/// Why a command didn't pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    /// It ran and said no: the work has to change. What it was, and the end of its output.
    Work(String, String),
    /// It couldn't run or didn't end: nothing the agents built can fix that by itself.
    Cant(String),
}

impl Fault {
    /// One line on what went wrong.
    pub(crate) fn summary(&self) -> &str {
        match self {
            Self::Work(s, _) | Self::Cant(s) => s,
        }
    }
}

/// Runs `command` (argv, no shell) in `dir` for the workspace `short` of the task whose folder
/// is `folder`, killing it at `limit` or once `stop` says so. `what` names it in the log's file
/// name and in what went wrong.
#[allow(clippy::too_many_arguments)]
pub(crate) fn command(
    folder: &Path,
    short: &str,
    command: &str,
    what: &str,
    dir: &Path,
    limit: Duration,
    env: &[(&str, &str)],
    stop: &dyn Fn() -> bool,
) -> Result<(), Fault> {
    let words = argv(command).map_err(|e| Fault::Cant(format!("{what} `{command}`: {e:#}")))?;
    let Some((program, args)) = words.split_first() else {
        return Ok(());
    };
    let log = folder.join(format!(
        ".{}-{}.log",
        what.split(' ').next().unwrap_or("run"),
        tako_git::branch::slug(short, 60)
    ));
    let result = run_logged(program, args, dir, &log, limit, env, stop);
    let output = tail(&std::fs::read(&log).unwrap_or_default());
    let _ = std::fs::remove_file(&log);
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(Fault::Work(format!("{what} `{command}` failed"), output)),
        Err(e) => Err(Fault::Cant(format!("{what} `{command}`: {e:#}"))),
    }
}

/// Runs `program args` in `dir` (no shell) with `env` set after Tako's own variables are removed,
/// its output in `log`; true when it exits 0.
pub(crate) fn run_logged(
    program: &str,
    args: &[String],
    dir: &Path,
    log: &Path,
    limit: Duration,
    env: &[(&str, &str)],
    stop: &dyn Fn() -> bool,
) -> Result<bool> {
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // The folder is the task's, where agents work: a link left under this name isn't followed.
    let _gone = std::fs::remove_file(log);
    let file = File::create_new(log)?;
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
    tako_git::hide_own_vars(&mut cmd);
    for (var, value) in env {
        cmd.env(var, value);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("can't run {program}: {e}"))?;
    let deadline = Instant::now() + limit;
    let mut asked = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        let late = Instant::now() >= deadline;
        // `stop` reads the database, so it is asked once a second.
        let stopped = !late && asked.elapsed() >= Duration::from_secs(1) && {
            asked = Instant::now();
            stop()
        };
        if late || stopped {
            let _ = child.kill();
            let _ = child.wait();
            if stopped {
                bail!("stopped");
            }
            bail!("timed out after {} minutes", limit.as_secs() / 60);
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

    #[cfg(unix)]
    #[test]
    fn a_link_under_the_logs_name_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let (mine, log) = (dir.path().join("mine"), dir.path().join(".verify-be.log"));
        std::fs::write(&mine, "keep").unwrap();
        std::os::unix::fs::symlink(&mine, &log).unwrap();
        let args = ["--version".to_owned()];
        let ok = run_logged(
            "git",
            &args,
            dir.path(),
            &log,
            Duration::from_secs(20),
            &[],
            &|| false,
        )
        .unwrap();
        assert!(ok);
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "keep");
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .contains("git version")
        );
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
