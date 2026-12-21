//! `tako config` and `tako mode`.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::{Args, Subcommand};
use serde_json::json;
use tako_client::Client;
use tako_proto::setup::{
    ConfigExport, ConfigImport, ConfigImportParams, SettingGet, SettingGetParams, SettingSet,
    SettingSetParams,
};

use super::{connect, print, resolve, value};

#[derive(Debug, Subcommand)]
pub(crate) enum Config {
    /// A setting's value and the scope it comes from.
    Get {
        key: String,
        #[command(flatten)]
        scope: Scope,
    },
    /// Sets a setting, globally or for one project, workspace or agent.
    Set {
        key: String,
        /// JSON when it parses (`3`, `true`), else text.
        value: String,
        #[command(flatten)]
        scope: Scope,
    },
    /// Writes keybindings, themes, templates and policy as TOML to stdout.
    Export,
    /// Checks a TOML config file and applies it.
    Import {
        file: PathBuf,
        /// Show what would change; write nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

/// At most one scope; none means global.
#[derive(Debug, Args)]
#[group(multiple = false)]
pub(crate) struct Scope {
    /// A project's key prefix or id.
    #[arg(long)]
    project: Option<String>,
    /// A workspace's short code or id.
    #[arg(long)]
    workspace: Option<String>,
    /// An agent's code name or id.
    #[arg(long)]
    agent: Option<String>,
}

pub(crate) async fn config(command: Config, json: bool) -> Result<()> {
    let mut c = connect().await?;
    match command {
        Config::Get { key, scope } => {
            let mut params = SettingGetParams {
                key,
                ..SettingGetParams::default()
            };
            if let Some((table, name)) = scope.named() {
                let id = Some(resolve(&mut c, table, name).await?);
                match table {
                    "project" => params.project_id = id,
                    "workspace" => params.workspace_id = id,
                    _ => params.agent_id = id,
                }
            }
            let got = c.call::<SettingGet>(&params).await?;
            if json {
                println!("{:#}", json!(got));
            } else {
                let from = got.from.as_deref().unwrap_or("default");
                println!("{}  ({from})", got.value);
            }
        }
        Config::Set {
            key,
            value: text,
            scope,
        } => {
            let (scope, scope_id) = match scope.named() {
                Some((table, name)) => (table, Some(resolve(&mut c, table, name).await?)),
                None => ("global", None),
            };
            let params = SettingSetParams {
                key,
                scope: scope.into(),
                scope_id,
                value: value(&text),
            };
            print("setting", &c.call::<SettingSet>(&params).await?, json);
        }
        Config::Export => {
            let text = c.call::<ConfigExport>(&()).await?;
            if json {
                println!("{:#}", json!({ "toml": text }));
            } else {
                print!("{text}");
            }
        }
        Config::Import { file, dry_run } => {
            let text = std::fs::read_to_string(&file)
                .with_context(|| format!("reading {}", file.display()))?;
            import(&mut c, text, dry_run, json).await?;
        }
    }
    Ok(())
}

impl Scope {
    fn named(&self) -> Option<(&'static str, &str)> {
        let Self {
            project,
            workspace,
            agent,
        } = self;
        project
            .as_deref()
            .map(|n| ("project", n))
            .or_else(|| workspace.as_deref().map(|n| ("workspace", n)))
            .or_else(|| agent.as_deref().map(|n| ("agent", n)))
    }
}

async fn import(c: &mut Client, text: String, dry_run: bool, json: bool) -> Result<()> {
    let done = c
        .call::<ConfigImport>(&ConfigImportParams { text, dry_run })
        .await?;
    if json {
        println!("{:#}", json!(done));
    } else {
        print!("{}", done.diff);
    }
    Ok(())
}
