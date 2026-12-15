//! The app's link to takod: a background thread with its own tokio runtime that connects (and
//! starts takod if it isn't running), subscribes to the activity topic, reads the dashboard
//! counts, and reports everything as [`Update`]s on a channel the window reads.
//!
//! When the connection drops (takod killed, restarted or stopped) the thread reconnects,
//! starting takod again, with a short back-off between failed tries. It ends once the window
//! side drops the receiver.

use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde_json::Value;
use tako_client::launch::Launcher;
use tako_client::paths::Paths;
use tako_client::{Client, ClientError};
use tako_proto::methods::{ActivityFilter, Subscribe, SubscribeParams, topics};
use tako_proto::setup::{Counts, DashboardCounts};

use crate::store::{Update, affects_counts};

/// The name the app gives in its hello.
pub(crate) const CLIENT: &str = concat!("tako-app ", env!("CARGO_PKG_VERSION"));

/// Waits between failed tries: the first retry is immediate (a killed daemon is restarted at
/// once), then it backs off.
const BACKOFF_MS: &[u64] = &[0, 250, 500, 1000, 2000];

/// Starts the connection thread; its updates arrive on the returned receiver.
///
/// # Errors
///
/// When the OS refuses a thread.
pub(crate) fn spawn(
    paths: Paths,
    launcher: Launcher,
) -> std::io::Result<UnboundedReceiver<Update>> {
    let (tx, rx) = unbounded();
    std::thread::Builder::new()
        .name("tako-connection".into())
        .spawn(move || run(&paths, &launcher, &tx))?;
    Ok(rx)
}

fn run(paths: &Paths, launcher: &Launcher, tx: &UnboundedSender<Update>) {
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _gone = tx.unbounded_send(Update::Disconnected {
                error: format!("can't start the connection runtime: {e}"),
            });
            return;
        }
    };
    runtime.block_on(async {
        let mut failures = 0usize;
        loop {
            if tx.unbounded_send(Update::Connecting).is_err() {
                return;
            }
            let (was_live, error) = session(paths, launcher, tx).await;
            if was_live {
                failures = 0;
            }
            tracing::info!(%error, "takod connection lost");
            if tx.unbounded_send(Update::Disconnected { error }).is_err() {
                return;
            }
            let wait = BACKOFF_MS[failures.min(BACKOFF_MS.len() - 1)];
            failures += 1;
            tokio::time::sleep(Duration::from_millis(wait)).await;
        }
    });
}

/// One connection, until it fails: whether it got live, and why it ended.
async fn session(
    paths: &Paths,
    launcher: &Launcher,
    tx: &UnboundedSender<Update>,
) -> (bool, String) {
    let (mut client, hello) = match launcher.connect_or_start(paths, CLIENT).await {
        Ok(ok) => ok,
        Err(e) => return (false, e.to_string()),
    };
    let subscribed = client
        .call::<Subscribe>(&SubscribeParams {
            topic: topics::ACTIVITY.into(),
            filter: ActivityFilter::default(),
        })
        .await;
    if let Err(e) = subscribed {
        return (false, e.to_string());
    }
    // Counted after subscribing, so a change between the two shows up as an event.
    let counts = match read_counts(&mut client).await {
        Ok(c) => c,
        Err(e) => return (false, e.to_string()),
    };
    let connected = Update::Connected {
        daemon_version: hello.daemon_version,
        counts,
    };
    if tx.unbounded_send(connected).is_err() {
        return (true, "the window closed".into());
    }
    loop {
        let event = match client.next_event().await {
            Ok(e) => e,
            Err(e) => return (true, e.to_string()),
        };
        if !needs_recount(&event.data) {
            continue;
        }
        match read_counts(&mut client).await {
            Ok(c) => {
                if tx.unbounded_send(Update::Counts(c)).is_err() {
                    return (true, "the window closed".into());
                }
            }
            Err(e) => return (true, e.to_string()),
        }
    }
}

async fn read_counts(client: &mut Client) -> Result<Counts, ClientError> {
    client.call::<DashboardCounts>(&()).await
}

/// Whether an activity event can change the counts: an entry about a counted entity, or a
/// `lagged` notice (entries were skipped, so any of them might have).
fn needs_recount(data: &Value) -> bool {
    if data.get("lagged").is_some() {
        return true;
    }
    data.get("entity_type")
        .and_then(Value::as_str)
        .is_some_and(affects_counts)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::OnceLock;
    use std::time::Instant;

    use serde_json::json;
    use tako_client::launch::user_hello;
    use tako_proto::setup::{TaskCreate, TaskCreateParams};

    use super::*;

    #[test]
    fn recounts_on_counted_entities_and_lag_only() {
        assert!(needs_recount(&json!({"entity_type": "task"})));
        assert!(needs_recount(&json!({"lagged": 4})));
        assert!(!needs_recount(&json!({"entity_type": "message"})));
        assert!(!needs_recount(&json!({})));
    }

    /// takod, built by cargo (a no-op when it's fresh); cargo names the binary, wherever the
    /// target directory is.
    fn takod() -> PathBuf {
        static TAKOD: OnceLock<PathBuf> = OnceLock::new();
        TAKOD
            .get_or_init(|| {
                let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
                let out = Command::new(cargo)
                    .args([
                        "build",
                        "-p",
                        "tako-daemon",
                        "--bin",
                        "takod",
                        "--message-format=json",
                    ])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "building takod");
                String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                    .find_map(|m| Some(PathBuf::from(m.get("executable")?.as_str()?)))
                    .expect("cargo names takod")
            })
            .clone()
    }

    /// The next update, or a panic after `secs`.
    fn next(rx: &mut UnboundedReceiver<Update>, secs: u64) -> Update {
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            match rx.try_recv() {
                Ok(u) => return u,
                Err(futures::channel::mpsc::TryRecvError::Closed) => {
                    panic!("connection thread ended")
                }
                Err(_) => {
                    assert!(Instant::now() < deadline, "no update in {secs}s");
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }

    fn until_connected(rx: &mut UnboundedReceiver<Update>) -> Counts {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            assert!(Instant::now() < deadline, "never connected");
            if let Update::Connected { counts, .. } = next(rx, 20) {
                return counts;
            }
        }
    }

    fn create_task(paths: &Paths, project_id: &str) {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (mut c, _) = Client::connect(&paths.socket, &user_hello(paths, "test"))
                    .await
                    .unwrap();
                c.call::<TaskCreate>(&TaskCreateParams {
                    project: Some(project_id.into()),
                    goal: "Export orders as CSV".into(),
                    priority: None,
                })
                .await
                .unwrap();
            });
    }

    fn create_project(paths: &Paths) -> String {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let (mut c, _) = Client::connect(&paths.socket, &user_hello(paths, "test"))
                    .await
                    .unwrap();
                let mut fields = serde_json::Map::new();
                fields.insert("name".into(), json!("Shop"));
                fields.insert("key_prefix".into(), json!("SHOP"));
                let row = c
                    .call::<tako_proto::setup::ProjectCreate>(&tako_proto::setup::CreateParams {
                        fields,
                    })
                    .await
                    .unwrap();
                row["id"].as_str().unwrap().to_owned()
            })
    }

    fn stop(paths: &Paths) {
        let pid = std::fs::read_to_string(paths.pid()).unwrap_or_default();
        let pid = pid.trim();
        if pid.is_empty() {
            return;
        }
        #[cfg(unix)]
        let _ = Command::new("kill").args(["-9", pid]).status();
        #[cfg(windows)]
        let _ = Command::new("taskkill").args(["/F", "/PID", pid]).status();
    }

    /// Starts takod, shows live counts that change when a task is created, and comes back when
    /// takod is killed (starting it again).
    #[test]
    fn starts_takod_counts_live_and_recovers_after_a_kill() {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let launcher = Launcher {
            takod: takod(),
            home: Some(home.path().to_path_buf()),
        };
        let mut rx = spawn(paths.clone(), launcher).unwrap();

        let first = until_connected(&mut rx);
        assert_eq!(first.total_tasks(), 0);

        let project = create_project(&paths);
        create_task(&paths, &project);
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Update::Counts(c) = next(&mut rx, 20)
                && c.total_tasks() >= 1
            {
                assert_eq!(c.projects, 1);
                break;
            }
            assert!(Instant::now() < deadline, "task never counted");
        }

        let old_pid = std::fs::read_to_string(paths.pid()).unwrap();
        stop(&paths);
        loop {
            if let Update::Disconnected { .. } = next(&mut rx, 20) {
                break;
            }
        }
        let back = until_connected(&mut rx);
        assert!(back.total_tasks() >= 1, "data survives the restart");
        let new_pid = std::fs::read_to_string(paths.pid()).unwrap();
        assert_ne!(old_pid.trim(), new_pid.trim(), "takod was started again");

        drop(rx);
        stop(&paths);
    }
}
