//! Step 2.1: takod runs once per user, records a clean stop, and sees a killed daemon as a
//! crash on its next start. Each test runs the real binary with its own TAKO_HOME.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::io::{BufRead as _, BufReader, Read as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tako_db::repo::{self, activity::DaemonInstance};

const WAIT: Duration = Duration::from_secs(60);

struct Daemon {
    child: Child,
    ready: String,
}

impl Daemon {
    fn start(home: &Path) -> Self {
        let mut child = spawn(home);
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _n = BufReader::new(stdout).read_line(&mut line);
            let _sent = tx.send(line);
        });
        let ready = rx.recv_timeout(WAIT).expect("takod never said ready");
        assert!(ready.starts_with("ready "), "takod said {ready:?}");
        Self { child, ready }
    }

    fn field(&self, name: &str) -> String {
        self.ready
            .split_whitespace()
            .find_map(|kv| kv.strip_prefix(&format!("{name}=")))
            .unwrap()
            .to_owned()
    }

    /// Stops it the cross-platform way: close stdin.
    fn stop(mut self) {
        drop(self.child.stdin.take());
        let status = wait(&mut self.child);
        assert!(status.success(), "takod exited with {status}");
    }
}

fn spawn(home: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_takod"))
        .arg("--exit-on-stdin-close")
        .env("TAKO_HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

fn wait(child: &mut Child) -> std::process::ExitStatus {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status;
        }
        assert!(Instant::now() < deadline, "takod didn't exit");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn instances(home: &Path) -> Vec<DaemonInstance> {
    let conn = tako_db::open(&home.join("tako.db")).unwrap();
    repo::list::<DaemonInstance>(&conn)
        .unwrap()
        .into_iter()
        .map(|r| r.data)
        .collect()
}

#[test]
fn a_stop_records_a_clean_shutdown() {
    let home = tempfile::tempdir().unwrap();
    let first = Daemon::start(home.path());
    assert_eq!(first.field("previous"), "none");
    let id = first.field("instance");
    first.stop();

    let rows = instances(home.path());
    assert_eq!(rows.len(), 1);
    assert!(rows[0].clean_shutdown);
    assert!(rows[0].stopped_at.is_some());

    let second = Daemon::start(home.path());
    assert_eq!(second.field("previous"), format!("clean:{id}"));
    second.stop();

    let logs: Vec<_> = std::fs::read_dir(home.path().join("logs"))
        .unwrap()
        .collect();
    assert!(!logs.is_empty(), "no log file");
}

#[cfg(unix)]
#[test]
fn sigterm_and_sigint_stop_cleanly() {
    for signal in ["-TERM", "-INT"] {
        let home = tempfile::tempdir().unwrap();
        let mut daemon = Daemon::start(home.path());
        let pid = daemon.field("pid");
        let killed = Command::new("kill").args([signal, &pid]).status().unwrap();
        assert!(killed.success());
        assert!(wait(&mut daemon.child).success(), "{signal}");
        assert!(instances(home.path())[0].clean_shutdown, "{signal}");
    }
}

#[test]
fn a_killed_daemon_is_a_crash_on_the_next_start() {
    let home = tempfile::tempdir().unwrap();
    let mut first = Daemon::start(home.path());
    let id = first.field("instance");
    first.child.kill().unwrap();
    let _status = wait(&mut first.child);

    let second = Daemon::start(home.path());
    assert_eq!(second.field("previous"), format!("crash:{id}"));
    second.stop();
    let rows = instances(home.path());
    assert!(!rows[0].clean_shutdown && rows[0].stopped_at.is_none());
    assert!(rows[1].clean_shutdown);
}

#[test]
fn a_second_instance_refuses_to_start() {
    let home = tempfile::tempdir().unwrap();
    let first = Daemon::start(home.path());
    let mut second = spawn(home.path());
    let status = wait(&mut second);
    assert_eq!(status.code(), Some(3));
    let mut err = String::new();
    second
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut err)
        .unwrap();
    assert!(
        err.contains(&format!(
            "takod is already running (pid {})",
            first.field("pid")
        )),
        "{err}"
    );
    // The first one is untouched and still stops cleanly.
    first.stop();
    assert_eq!(instances(home.path()).len(), 1);
}

/// A database an earlier build made stops takod with a code of its own and a message that names
/// the file, which stays as it was.
#[test]
fn a_database_from_an_earlier_build_stops_the_start() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("tako.db");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch("CREATE TABLE task (id TEXT)").unwrap();
    old.pragma_update(None, "user_version", 33).unwrap();
    drop(old);
    let before = std::fs::read(&path).unwrap();

    let mut child = spawn(home.path());
    assert_eq!(wait(&mut child).code(), Some(4));
    let mut said = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert!(
        said.contains("tako.db was made by an earlier build"),
        "{said}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);

    // With the file out of the way it starts fresh.
    std::fs::remove_file(&path).unwrap();
    Daemon::start(home.path()).stop();
}
