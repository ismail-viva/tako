//! The user's commands. Each one is a few JSON-RPC calls to takod, started here if it isn't
//! running.

pub(crate) mod config;
pub(crate) mod daemon;
pub(crate) mod decide;
pub(crate) mod log;
pub(crate) mod setup;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use tako_client::Client;
use tako_client::paths::Paths;
use tako_proto::methods::{AgentProof, HelloParams, HelloResult};
use tako_proto::setup::{ListParams, SetupList};

use crate::Command;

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
            | Command::Approve(_)
            | Command::Retry(_)
            | Command::Cancel(_)
            | Command::Stage(_)
            | Command::Intake(_)
            | Command::Note(_)
            | Command::Status(_)
            | Command::Done(_)
            | Command::Check(_)
            | Command::Approval(_) => bail!("this is an agent-mode command"),
        }
    })
}

/// `tako` alone: opens the app, or brings it to the front, and gives the terminal back.
pub(crate) fn open_app() -> Result<()> {
    // Without a screen GPUI runs on with no window, and nobody would know.
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    if cfg!(target_os = "linux") && !set("DISPLAY") && !set("WAYLAND_DISPLAY") {
        bail!("there is no screen to open the app on; `tako --help` lists what works without it");
    }
    let path = tako_client::launch::app_path();
    let mut app = match tako_client::launch::open_app(&path) {
        Ok(app) => app,
        Err(tako_client::launch::LaunchError::Spawn { source, .. })
            if source.kind() == std::io::ErrorKind::NotFound =>
        {
            bail!("can't find tako-app, which belongs beside this `tako`; install Tako again")
        }
        Err(e) => return Err(e.into()),
    };
    // One that can't start (a library is missing) ends at once, with nobody to read why.
    std::thread::sleep(std::time::Duration::from_millis(200));
    match app.try_wait()? {
        Some(status) if !status.success() => {
            bail!(
                "the app didn't open ({status}); run {} to see why",
                path.display()
            )
        }
        _ => Ok(()),
    }
}

/// `tako task new "goal"`: a new task that the Writer picks up.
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
            mode: a.ask.then(|| "goal".to_owned()),
            priority: a.priority,
            workspaces: a.workspaces.clone(),
            depends_on: a.depends_on.clone(),
            profile: a.profile.clone(),
            autonomy: a.autonomy.clone(),
        };
        let out = c.call::<tako_proto::setup::TaskCreate>(&params).await?;
        print("task", &out, json);
        Ok(())
    })
}

/// `tako task rewrite KEY`: hands a task that hasn't started to the Writer again.
pub(crate) fn task_rewrite(a: &crate::agent::plan::RewriteArgs, json: bool) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    runtime.block_on(async {
        let mut c = connect().await?;
        let params = tako_proto::setup::TaskRewriteParams {
            id: a.key.clone(),
            note: Some(
                a.note
                    .clone()
                    .unwrap_or_else(|| "Go over the whole task again.".to_owned()),
            ),
            mode: a.ask.then(|| "goal".to_owned()),
        };
        let out = c.call::<tako_proto::setup::TaskRewrite>(&params).await?;
        print("task", &out, json);
        Ok(())
    })
}

/// `tako stage approve|reject KEY`: decides a stage that waits for you.
pub(crate) fn stage_decide(
    approve: bool,
    a: &crate::agent::stage::DecideArgs,
    json: bool,
) -> Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?;
    runtime.block_on(async {
        let mut c = connect().await?;
        crate::agent::stage::decide(&mut c, approve, a, json).await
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

/// Starts takod in the background and waits until it answers.
async fn start(paths: &Paths) -> Result<Client> {
    let client = concat!("tako-cli ", env!("CARGO_PKG_VERSION"));
    tako_client::launch::Launcher::default()
        .start(paths, || tako_client::launch::user_hello(paths, client))
        .await
        .map(|(client, _)| client)
        .map_err(anyhow::Error::from)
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
        "cli_adapter" => "code",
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
        "project" => &["key_prefix", "name"],
        "workspace" => &["short_code", "name", "path"],
        "agent" => &["code_name", "name", "role", "status"],
        "setting" => &["scope", "key", "value_json"],
        "task" => &["key", "lifecycle_state", "title"],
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
