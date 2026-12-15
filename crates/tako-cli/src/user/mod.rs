//! The user's commands. Each one is a few JSON-RPC calls to takod, started here if it isn't
//! running.

pub(crate) mod config;
pub(crate) mod daemon;
pub(crate) mod log;
pub(crate) mod setup;

use std::path::PathBuf;
use std::process::{Command as Process, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use tako_client::Client;
use tako_client::paths::Paths;
use tako_proto::methods::{AgentProof, HelloParams, HelloResult};
use tako_proto::setup::{ListParams, SetupList};

use crate::Command;

/// How long a starting daemon gets to answer.
const START_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) fn run(command: Command, json: bool) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    runtime.block_on(async {
        match command {
            Command::Project(c) => setup::project(c, json).await,
            Command::Workspace(c) => setup::workspace(c, json).await,
            Command::Agent(c) => setup::agent(c, json).await,
            Command::Config(c) => config::config(c, json).await,
            Command::Mode(c) => config::mode(c, json).await,
            Command::Daemon(c) => daemon::daemon(c, json).await,
            Command::Log(c) => log::log(c, json).await,
            Command::Whoami(_)
            | Command::Who(_)
            | Command::Send(_)
            | Command::Ask(_)
            | Command::Inbox(_)
            | Command::Ack(_)
            | Command::Reply(_)
            | Command::Task(_)
            | Command::Work(_)
            | Command::Assign(_)
            | Command::Unassign(_)
            | Command::Note(_)
            | Command::Status(_)
            | Command::Done(_)
            | Command::Claim(_)
            | Command::Claims(_)
            | Command::Release(_)
            | Command::Check(_)
            | Command::Approval(_) => bail!("this is an agent-mode command"),
        }
    })
}

/// `tako task new "goal"`: a backlog task the planner picks up.
pub(crate) fn task_new(a: &crate::agent::plan::NewArgs, json: bool) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    runtime.block_on(async {
        let mut c = connect().await?;
        let params = tako_proto::setup::TaskCreateParams {
            project: a.project.clone(),
            goal: a.goal.clone(),
            priority: a.priority,
        };
        let out = c.call::<tako_proto::setup::TaskCreate>(&params).await?;
        print("task", &out, json);
        Ok(())
    })
}

fn paths() -> Result<Paths> {
    Paths::detect().context("finding Tako's directories")
}

/// A connection and the daemon's hello, without starting it.
async fn try_connect(paths: &Paths) -> Result<(Client, HelloResult)> {
    let agent = agent_proof(
        std::env::var_os("TAKO_SESSION_ID"),
        std::env::var_os("TAKO_TOKEN"),
    )?;
    let hello = HelloParams {
        protocol_version: tako_proto::PROTOCOL_VERSION,
        client: concat!("tako-cli ", env!("CARGO_PKG_VERSION")).into(),
        // The user's token; missing until takod has run, when the connect fails first anyway.
        user_token: agent
            .is_none()
            .then(|| std::fs::read_to_string(paths.user_token()).ok())
            .flatten()
            .map(|t| t.trim().to_owned()),
        agent,
    };
    // Inside a session the daemon gives its address as TAKO_SOCKET.
    let socket = hello
        .agent
        .is_some()
        .then(|| std::env::var("TAKO_SOCKET").ok())
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| paths.socket.clone());
    Client::connect(&socket, &hello)
        .await
        .map_err(anyhow::Error::from)
}

/// A connection to takod, starting it first if it isn't running.
pub(crate) async fn connect() -> Result<Client> {
    // Validate before trying to start takod: a partial agent identity must not turn a failed
    // connection into a user-mode daemon start.
    let agent = agent_proof(
        std::env::var_os("TAKO_SESSION_ID"),
        std::env::var_os("TAKO_TOKEN"),
    )?;
    let paths = paths()?;
    if agent.is_some() {
        return try_connect(&paths).await.map(|(client, _)| client);
    }
    if let Ok((client, _)) = try_connect(&paths).await {
        return Ok(client);
    }
    start(&paths).await
}

/// Agent mode when `TAKO_TOKEN` is set. The token alone proves the session (after a clear,
/// `TAKO_SESSION_ID` names the closed tab), so the session id is only passed along.
pub(crate) fn agent_proof(
    session_id: Option<std::ffi::OsString>,
    token: Option<std::ffi::OsString>,
) -> Result<Option<AgentProof>> {
    match (session_id, token.filter(|t| !t.is_empty())) {
        (None, None) => Ok(None),
        (session_id, Some(token)) => Ok(Some(AgentProof {
            session_id: session_id
                .map(std::ffi::OsString::into_string)
                .transpose()
                .map_err(|_| anyhow::anyhow!("TAKO_SESSION_ID isn't valid text"))?
                .unwrap_or_default(),
            token: token
                .into_string()
                .map_err(|_| anyhow::anyhow!("TAKO_TOKEN isn't valid text"))?,
        })),
        (Some(_), None) => anyhow::bail!("TAKO_SESSION_ID is set without TAKO_TOKEN"),
    }
}

/// takod: `TAKO_DAEMON`, else the one beside this binary, else `takod` on the PATH.
fn takod() -> PathBuf {
    if let Some(path) = std::env::var_os("TAKO_DAEMON") {
        return path.into();
    }
    let name = format!("takod{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join(&name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| name.into())
}

/// Starts takod in the background and waits until it answers. A daemon still shutting down
/// holds the lock (exit 3), so that start is retried.
async fn start(paths: &Paths) -> Result<Client> {
    let deadline = Instant::now() + START_TIMEOUT;
    let mut child = spawn()?;
    loop {
        if let Ok((client, _)) = try_connect(paths).await {
            return Ok(client);
        }
        if let Some(status) = child.try_wait()? {
            if status.code() != Some(3) {
                bail!("takod exited with {status}; see `tako daemon logs`");
            }
            child = spawn()?;
        }
        if Instant::now() > deadline {
            bail!("takod didn't answer at {} in time", paths.socket);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn spawn() -> Result<std::process::Child> {
    #[cfg(windows)]
    keep_std_handles_to_self();
    let exe = takod();
    let mut cmd = Process::new(&exe);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Its own process group, so a Ctrl-C meant for the terminal doesn't reach it.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(
            &mut cmd,
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        );
    }
    cmd.spawn()
        .with_context(|| format!("starting {}", exe.display()))
}

/// Windows children inherit every inheritable handle, so takod would hold this process's stdout
/// pipe open and whoever reads it (`tako ... | more`, a test) would wait for takod to exit.
#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "std has no safe way to clear a handle's inherit flag"
)]
fn keep_std_handles_to_self() {
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    let handles = [
        std::io::stdin().as_raw_handle(),
        std::io::stdout().as_raw_handle(),
        std::io::stderr().as_raw_handle(),
    ];
    for handle in handles {
        // SAFETY: only clears a flag on this process's own standard handle; on a null or
        // invalid handle the call fails and nothing changes.
        let _ok = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Every row of a setup table.
pub(crate) async fn list(client: &mut Client, table: &str) -> Result<Vec<Value>> {
    Ok(client
        .call::<SetupList>(&ListParams {
            table: table.into(),
        })
        .await?)
}

/// The id of a row named by its id or its natural key (a project's key prefix, an agent's
/// code name, a workspace's short code, an adapter's code).
pub(crate) async fn resolve(client: &mut Client, table: &str, name: &str) -> Result<String> {
    let column = match table {
        "project" => "key_prefix",
        "agent" => "code_name",
        "workspace" => "short_code",
        "cli_adapter" | "work_mode" => "code",
        _ => bail!("can't name a {table} row"),
    };
    let rows = list(client, table).await?;
    let hits: Vec<&Value> = rows
        .iter()
        .filter(|r| r["id"] == name || r[column] == name)
        .collect();
    match hits.as_slice() {
        [row] => row["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("{table} row without an id")),
        [] => bail!("no {table} {name:?}"),
        _ => bail!("{name:?} names more than one {table}; use its id"),
    }
}

/// Prints a result: JSON with `--json`, else one line per row of the table's main columns.
pub(crate) fn print(table: &str, value: &Value, json: bool) {
    if json {
        println!("{value:#}");
        return;
    }
    match value {
        Value::Array(rows) if rows.is_empty() => println!("no {table} rows"),
        Value::Array(rows) => rows.iter().for_each(|r| println!("{}", line(table, r))),
        row => println!("{}", line(table, row)),
    }
}

fn line(table: &str, row: &Value) -> String {
    let columns: &[&str] = match table {
        "project" => &["key_prefix", "name", "status"],
        "workspace" => &["short_code", "name", "path"],
        "agent" => &["code_name", "name", "role", "status"],
        "work_mode" => &["code", "name"],
        "setting" => &["scope", "key", "value_json"],
        "task" => &["key", "status", "title"],
        _ => &["id"],
    };
    columns
        .iter()
        .map(|c| match &row[c] {
            Value::String(s) => s.clone(),
            Value::Null => "-".into(),
            v => v.to_string(),
        })
        .collect::<Vec<_>>()
        .join("  ")
}

/// A command-line value: JSON when it parses (`3`, `true`, `["a"]`), else the text itself.
pub(crate) fn value(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.into()))
}

#[cfg(test)]
mod tests {
    use super::agent_proof;

    #[test]
    fn agent_mode_needs_the_token_only() {
        assert!(agent_proof(None, None).unwrap().is_none());
        let proof = agent_proof(Some("session".into()), Some("secret".into()))
            .unwrap()
            .unwrap();
        assert_eq!(proof.session_id, "session");
        assert_eq!(proof.token, "secret");
        assert!(agent_proof(Some("session".into()), None).is_err());
        assert!(agent_proof(Some("session".into()), Some("".into())).is_err());
        assert_eq!(
            agent_proof(None, Some("secret".into()))
                .unwrap()
                .unwrap()
                .token,
            "secret"
        );
    }
}
