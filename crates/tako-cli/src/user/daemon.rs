//! `tako daemon status|restart|logs`.

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use serde_json::json;
use tako_client::ClientError;
use tako_proto::setup::DaemonStop;

use super::{connect, paths, try_connect};

#[derive(Debug, Subcommand)]
pub(crate) enum Daemon {
    /// Whether takod runs, its version, pid and socket.
    Status,
    /// Stops takod and the agents it runs; they resume when it starts again.
    Stop,
    /// Stops takod and starts it again.
    Restart,
    /// The end of takod's newest log file.
    Logs {
        /// How many lines.
        #[arg(long, short = 'n', default_value_t = 50)]
        lines: usize,
    },
}

/// The last 256 KiB of a file, so a big log isn't read whole.
fn tail_of(path: &std::path::Path) -> Result<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(256 * 1024)))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Stops takod and waits until it no longer answers; whether it ran.
async fn stop(paths: &tako_client::paths::Paths) -> Result<bool> {
    let Ok((mut c, _)) = try_connect(paths).await else {
        return Ok(false);
    };
    match c.call::<DaemonStop>(&()).await {
        Ok(_) | Err(ClientError::Closed | ClientError::Io(_)) => {}
        Err(e) => return Err(e.into()),
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while try_connect(paths).await.is_ok() {
        if Instant::now() > deadline {
            bail!("takod didn't stop");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(true)
}

pub(crate) async fn daemon(command: Daemon, json: bool) -> Result<()> {
    let paths = paths()?;
    match command {
        Daemon::Status => {
            let pid = std::fs::read_to_string(paths.pid()).unwrap_or_default();
            let pid = pid.trim();
            let Ok((_, hello)) = try_connect(&paths).await else {
                if json {
                    println!("{:#}", json!({"running": false, "socket": paths.socket}));
                }
                bail!("takod isn't running ({})", paths.socket);
            };
            let version = hello.daemon_version;
            if json {
                println!(
                    "{:#}",
                    json!({"running": true, "version": version, "pid": pid, "socket": paths.socket})
                );
            } else {
                println!(
                    "takod {version} running, pid {pid}, socket {}",
                    paths.socket
                );
            }
        }
        Daemon::Stop => {
            let ran = stop(&paths).await?;
            if json {
                println!("{:#}", json!({"stopped": ran}));
            } else if ran {
                println!("takod stopped");
            } else {
                println!("takod wasn't running");
            }
        }
        Daemon::Restart => {
            stop(&paths).await?;
            drop(connect().await?);
            if json {
                println!("{:#}", json!({"restarted": true}));
            } else {
                println!("takod restarted");
            }
        }
        Daemon::Logs { lines } => {
            let newest = std::fs::read_dir(&paths.log_dir)
                .with_context(|| format!("reading {}", paths.log_dir.display()))?
                .filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_file())
                .max()
                .with_context(|| format!("no log files in {}", paths.log_dir.display()))?;
            let text = tail_of(&newest)?;
            let tail: Vec<&str> = text.lines().rev().take(lines).collect();
            if json {
                let tail: Vec<&str> = tail.into_iter().rev().collect();
                println!("{:#}", json!({"file": newest, "lines": tail}));
            } else {
                tail.iter().rev().for_each(|l| println!("{l}"));
            }
        }
    }
    Ok(())
}
