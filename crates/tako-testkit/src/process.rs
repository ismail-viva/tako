//! A child process whose output tests can wait on.

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::{Result, TestkitError, io_error, wait_for_some};

/// Output collected from one pipe by a background thread.
type Collected = Arc<Mutex<Vec<u8>>>;

/// A child process with piped stdin, stdout and stderr.
///
/// Background threads collect stdout and stderr as they arrive, so tests
/// can wait for a prompt that has no newline yet. The process is killed on
/// drop if it is still running.
///
/// ```
/// use std::process::Command;
/// use std::time::Duration;
/// use tako_testkit::TestProcess;
///
/// # fn main() -> Result<(), tako_testkit::TestkitError> {
/// let mut git = TestProcess::spawn(Command::new("git").arg("--version"))?;
/// git.wait_for_stdout("git version", Duration::from_secs(10))?;
/// assert!(git.wait_for_exit(Duration::from_secs(10))?.success());
/// # Ok(())
/// # }
/// ```
#[derive(Debug)]
pub struct TestProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: Collected,
    stderr: Collected,
    readers: Vec<JoinHandle<()>>,
    status: Option<ExitStatus>,
}

impl TestProcess {
    /// Spawns `command` with all three pipes captured. Build the command
    /// with argv (`Command::new(program).args(...)`), never through a shell.
    pub fn spawn(command: &mut Command) -> Result<Self> {
        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io_error(format!("spawning {program}")))?;
        let stdout = Collected::default();
        let stderr = Collected::default();
        let mut readers = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            readers.push(collect(pipe, Arc::clone(&stdout)));
        }
        if let Some(pipe) = child.stderr.take() {
            readers.push(collect(pipe, Arc::clone(&stderr)));
        }
        let stdin = child.stdin.take();
        Ok(Self {
            child,
            stdin,
            stdout,
            stderr,
            readers,
            status: None,
        })
    }

    /// The process id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Writes `line` and a newline to the process's stdin.
    pub fn send_line(&mut self, line: &str) -> Result<()> {
        let stdin = self.stdin.as_mut().ok_or_else(|| TestkitError::Io {
            context: "writing to stdin".to_owned(),
            source: std::io::Error::new(std::io::ErrorKind::BrokenPipe, "stdin is closed"),
        })?;
        stdin
            .write_all(format!("{line}\n").as_bytes())
            .and_then(|()| stdin.flush())
            .map_err(io_error("writing to stdin"))
    }

    /// Closes stdin, so the process sees end of input.
    pub fn close_stdin(&mut self) {
        self.stdin = None;
    }

    /// Everything the process has written to stdout so far.
    pub fn stdout(&self) -> String {
        snapshot(&self.stdout)
    }

    /// Everything the process has written to stderr so far.
    pub fn stderr(&self) -> String {
        snapshot(&self.stderr)
    }

    /// Waits until stdout contains `needle` and returns all of stdout so far.
    pub fn wait_for_stdout(&self, needle: &str, timeout: Duration) -> Result<String> {
        wait_for_some(&format!("stdout to contain {needle:?}"), timeout, || {
            let out = self.stdout();
            out.contains(needle).then_some(out)
        })
        .map_err(|err| self.with_output(err))
    }

    /// Waits until stderr contains `needle` and returns all of stderr so far.
    pub fn wait_for_stderr(&self, needle: &str, timeout: Duration) -> Result<String> {
        wait_for_some(&format!("stderr to contain {needle:?}"), timeout, || {
            let err = self.stderr();
            err.contains(needle).then_some(err)
        })
        .map_err(|err| self.with_output(err))
    }

    /// Closes stdin, then waits for the process to exit and its output to be
    /// fully read. On timeout the process is killed and a timeout error is
    /// returned.
    pub fn wait_for_exit(&mut self, timeout: Duration) -> Result<ExitStatus> {
        self.close_stdin();
        let child = &mut self.child;
        let waited = wait_for_some("the process to exit", timeout, || {
            child.try_wait().ok().flatten()
        });
        let status = match waited {
            Ok(status) => status,
            Err(err) => {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return Err(self.with_output(err));
            }
        };
        self.status = Some(status);
        // A grandchild that kept the pipes open would hold the readers forever, so wait only
        // up to the timeout and leave any still-running reader behind.
        let readers = std::mem::take(&mut self.readers);
        let _done = wait_for_some("the output readers to finish", timeout, || {
            readers.iter().all(JoinHandle::is_finished).then_some(())
        });
        for reader in readers.into_iter().filter(JoinHandle::is_finished) {
            let _ = reader.join();
        }
        Ok(status)
    }

    /// Kills the process if it is still running and waits for it.
    pub fn kill(&mut self) -> Result<()> {
        if self.status.is_none() {
            let _ = self.child.kill();
            self.status = Some(
                self.child
                    .wait()
                    .map_err(io_error("waiting for the process"))?,
            );
        }
        Ok(())
    }

    /// Adds the output so far to a timeout error, so a failing test shows
    /// what the process did print.
    fn with_output(&self, err: TestkitError) -> TestkitError {
        match err {
            TestkitError::Timeout { what, after } => TestkitError::Timeout {
                what: format!(
                    "{what}\n--- stdout ---\n{}\n--- stderr ---\n{}",
                    self.stdout(),
                    self.stderr()
                ),
                after,
            },
            other => other,
        }
    }
}

impl Drop for TestProcess {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

fn collect(mut pipe: impl Read + Send + 'static, into: Collected) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut buf = [0_u8; 4096];
        while let Ok(read) = pipe.read(&mut buf) {
            if read == 0 {
                break;
            }
            into.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .extend_from_slice(&buf[..read]);
        }
    })
}

fn snapshot(collected: &Collected) -> String {
    let bytes = collected.lock().unwrap_or_else(PoisonError::into_inner);
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use std::process::Command;
    use std::time::Duration;

    use super::TestProcess;
    use crate::TestkitError;

    const TIMEOUT: Duration = Duration::from_secs(10);

    #[test]
    fn collects_output_and_exit_status() {
        let mut git = TestProcess::spawn(Command::new("git").arg("--version")).unwrap();
        let out = git.wait_for_stdout("git version", TIMEOUT).unwrap();
        assert!(out.starts_with("git version"));
        assert!(git.wait_for_exit(TIMEOUT).unwrap().success());
    }

    #[test]
    fn collects_stderr_and_failure() {
        let mut git = TestProcess::spawn(Command::new("git").arg("no-such-command")).unwrap();
        git.wait_for_stderr("no-such-command", TIMEOUT).unwrap();
        assert!(!git.wait_for_exit(TIMEOUT).unwrap().success());
    }

    #[test]
    fn feeds_stdin() {
        let mut git =
            TestProcess::spawn(Command::new("git").args(["hash-object", "--stdin"])).unwrap();
        git.send_line("hello").unwrap();
        assert!(git.wait_for_exit(TIMEOUT).unwrap().success());
        // `printf 'hello\n' | git hash-object --stdin`
        assert_eq!(
            git.stdout().trim(),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
        assert!(git.send_line("more").is_err());
    }

    #[test]
    fn a_wait_that_times_out_shows_the_output() {
        let git = TestProcess::spawn(Command::new("git").arg("--version")).unwrap();
        let err = git
            .wait_for_stdout("never printed", Duration::from_millis(300))
            .unwrap_err();
        match err {
            TestkitError::Timeout { what, .. } => assert!(what.contains("git version"), "{what}"),
            other => panic!("unexpected error {other}"),
        }
    }
}
