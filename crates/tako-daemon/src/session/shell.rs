//! Your own shells: one per task and workspace, in the task's worktree there (the workspace's
//! repo while the task has none). They answer to the session methods under ids of their own,
//! `shell:SHOP-1:be`, so a client shows them in the same panes as agents' sessions; attaching
//! starts the shell when it isn't running. They are no sessions: nothing is stored, no agent
//! uses them, and they end with takod.
//!
//! A client only names the task and the workspace. What runs (your login shell) and where come
//! from the environment and the database.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _};
use tako_adapters::render::var;
use tako_proto::session::{SHELL_PREFIX, ShellInfo};
use tako_pty::{Pty, SpawnSpec};
use tracing::{info, warn};

/// Scrollback of a shell.
const SCROLLBACK: usize = 10_000;
/// How long an ended shell's last output may take to arrive.
const OUTPUT_GRACE: Duration = Duration::from_secs(1);

/// A running shell.
#[derive(Clone)]
struct Shell {
    pty: Arc<Pty>,
    cwd: PathBuf,
}

/// The shells that run, by id.
#[derive(Default)]
pub(crate) struct Shells {
    open: Mutex<HashMap<String, Shell>>,
}

/// Whether `id` names a shell rather than an agent's session.
pub(crate) fn is_shell(id: &str) -> bool {
    id.starts_with(SHELL_PREFIX)
}

/// The task key and workspace code of a shell's id.
fn parts(id: &str) -> Result<(&str, &str)> {
    id.strip_prefix(SHELL_PREFIX)
        .and_then(|rest| rest.rsplit_once(':'))
        .filter(|(key, code)| !key.is_empty() && !code.is_empty())
        .ok_or_else(|| anyhow!("bad shell id"))
}

/// A workspace of a task and where its shell opens.
struct Place {
    code: String,
    name: String,
    path: PathBuf,
    worktree: bool,
}

/// The workspaces of `task` (its key or id), in the order they were added.
fn places(c: &Connection, task: &str) -> Result<(String, Vec<Place>)> {
    let (id, key): (String, String) = c
        .query_row(
            "SELECT id, key FROM task WHERE id = ?1 OR key = ?1",
            [task],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .with_context(|| format!("no task {task}"))?;
    let mut stmt = c.prepare(
        "SELECT w.short_code, w.name, w.path, tw.shared_worktree_path,
                (SELECT s.worktree_path FROM agent_session s
                 WHERE s.task_workspace_id = tw.id ORDER BY s.closed_at IS NULL DESC, s.rowid DESC
                 LIMIT 1)
         FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         WHERE tw.task_id = ?1 ORDER BY tw.rowid",
    )?;
    let rows = stmt.query_map([&id], |r| {
        let repo: String = r.get(2)?;
        let worktree = [r.get::<_, Option<String>>(3)?, r.get(4)?]
            .into_iter()
            .flatten()
            .filter(|p| *p != repo)
            .map(PathBuf::from)
            .find(|p| p.is_dir());
        Ok(Place {
            code: r.get(0)?,
            name: r.get(1)?,
            worktree: worktree.is_some(),
            path: worktree.unwrap_or_else(|| repo.into()),
        })
    })?;
    Ok((key, rows.collect::<rusqlite::Result<_>>()?))
}

/// Your shell: `$SHELL`, a login shell on a Mac (as its terminals do: an app started from the
/// Dock has a bare PATH), or PowerShell on Windows.
fn program(shell: Option<&OsStr>) -> Vec<OsString> {
    if cfg!(windows) {
        return vec!["powershell.exe".into(), "-NoLogo".into()];
    }
    let shell = shell
        .filter(|s| Path::new(s).is_absolute() && Path::new(s).is_file())
        .map_or_else(|| "/bin/sh".into(), OsStr::to_owned);
    if cfg!(target_os = "macos") {
        vec![shell, "-l".into()]
    } else {
        vec![shell]
    }
}

impl Shells {
    fn locked(&self) -> MutexGuard<'_, HashMap<String, Shell>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn running(&self, id: &str) -> Option<Shell> {
        self.locked()
            .get(id)
            .filter(|s| s.pty.exit_status().is_none())
            .cloned()
    }

    /// The running shell `id`.
    ///
    /// # Errors
    ///
    /// When it doesn't run.
    pub(crate) fn require(&self, id: &str) -> Result<Arc<Pty>> {
        self.running(id)
            .map(|s| s.pty)
            .ok_or_else(|| anyhow!("this terminal isn't open any more"))
    }

    /// `task`'s workspaces, with each one's shell.
    ///
    /// # Errors
    ///
    /// An unknown task, or a failed query.
    pub(crate) fn list(&self, db: &Mutex<Connection>, task: &str) -> Result<Vec<ShellInfo>> {
        let (key, places) = places(&crate::command::lock(db), task)?;
        Ok(places
            .into_iter()
            .map(|p| {
                let session = format!("{SHELL_PREFIX}{key}:{}", p.code);
                let running = self.running(&session);
                ShellInfo {
                    handle: format!("terminal@{key}.{}", p.code),
                    workspace: p.name,
                    path: running
                        .as_ref()
                        .map_or(p.path, |s| s.cwd.clone())
                        .display()
                        .to_string(),
                    worktree: p.worktree,
                    running: running.is_some(),
                    session,
                }
            })
            .collect())
    }

    /// The shell `id`, started when it doesn't run.
    ///
    /// # Errors
    ///
    /// An unknown task or workspace, a folder that is gone, or a shell that can't start.
    pub(crate) fn open(
        self: &Arc<Self>,
        db: &Mutex<Connection>,
        socket: &str,
        id: &str,
    ) -> Result<Arc<Pty>> {
        let (key, code) = parts(id)?;
        // Read before the shells are locked: the two locks are never held together.
        let (_, places) = places(&crate::command::lock(db), key)?;
        let place = places
            .into_iter()
            .find(|p| p.code == code)
            .with_context(|| format!("{key} has no workspace {code}"))?;
        let mut open = self.locked();
        if let Some(s) = open.get(id).filter(|s| s.pty.exit_status().is_none()) {
            return Ok(Arc::clone(&s.pty));
        }
        anyhow::ensure!(place.path.is_dir(), "{} is gone", place.path.display());
        // None of an agent's identity: in here `tako` is you.
        let env = var::ALL
            .iter()
            .filter(|v| **v != var::SOCKET)
            .map(|&v| (v.into(), OsString::new()))
            .chain([(var::SOCKET.into(), socket.into())])
            .collect();
        let pty = Arc::new(Pty::spawn(SpawnSpec {
            argv: program(std::env::var_os("SHELL").as_deref()),
            env,
            cwd: place.path.clone(),
            cols: 80,
            rows: 24,
            scrollback: SCROLLBACK,
        })?);
        open.insert(
            id.to_owned(),
            Shell {
                pty: Arc::clone(&pty),
                cwd: place.path,
            },
        );
        drop(open);
        info!(shell = %id, pid = ?pty.pid(), "shell started");
        let (shells, id, ended) = (Arc::clone(self), id.to_owned(), Arc::clone(&pty));
        tokio::spawn(async move {
            gone(&ended).await;
            let mut open = shells.locked();
            if open.get(&id).is_some_and(|s| Arc::ptr_eq(&s.pty, &ended)) {
                open.remove(&id);
            }
        });
        Ok(pty)
    }

    /// Ends the shell `id`; one that doesn't run is no error.
    pub(crate) fn stop(&self, id: &str) {
        let shell = self.locked().remove(id);
        if let Some(s) = shell {
            end(id, &s);
        }
    }

    /// Ends the shells in the folders `inside` says yes to, before those are removed: a program
    /// in a folder keeps Windows from deleting it.
    pub(crate) fn stop_in(&self, inside: impl Fn(&Path) -> bool) {
        let ended: Vec<(String, Shell)> = self.locked().extract_if(|_, s| inside(&s.cwd)).collect();
        for (id, s) in ended {
            end(&id, &s);
        }
    }
}

fn end(id: &str, s: &Shell) {
    if let Err(e) = s.pty.kill() {
        warn!(shell = %id, "ending the shell failed: {e}");
    }
}

/// Waits until `pty`'s program has ended and its last output is read. Something it left running
/// in the background may keep the terminal open; that isn't waited for.
pub(crate) async fn gone(pty: &Pty) {
    pty.wait_exit().await;
    let _ = tokio::time::timeout(OUTPUT_GRACE, pty.wait_output_done()).await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn ids_name_a_task_and_a_workspace() {
        assert_eq!(parts("shell:SHOP-1:be").unwrap(), ("SHOP-1", "be"));
        for bad in ["shell:SHOP-1", "shell::be", "shell:SHOP-1:", "SHOP-1:be"] {
            assert!(parts(bad).is_err(), "{bad}");
        }
        assert!(is_shell("shell:SHOP-1:be"));
        assert!(!is_shell("01MAFC81Y1ANC6YEMFTC0CQ000"));
    }

    #[cfg(unix)]
    #[test]
    fn the_shell_is_yours_or_the_systems() {
        assert_eq!(program(None)[0], "/bin/sh");
        assert_eq!(program(Some(OsStr::new("fish; rm -rf ~")))[0], "/bin/sh");
        assert_eq!(program(Some(OsStr::new("/no/such/shell")))[0], "/bin/sh");
        assert_eq!(program(Some(OsStr::new("/bin/sh")))[0], "/bin/sh");
    }
}
