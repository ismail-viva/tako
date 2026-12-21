//! `tako project`, `tako workspace` and `tako agent`.

use anyhow::{Result, anyhow};
use clap::Subcommand;
use serde_json::Value;
use tako_client::Client;
use tako_proto::setup::{
    AgentCreate, AgentRetire, AgentUpdate, CreateParams, Fields, IdParams, ProjectArchive,
    ProjectCreate, ProjectUpdate, UpdateParams, WorkspaceAdd, WorkspaceAddParams,
};

use super::{connect, list, print, resolve, value};

/// Fields that name another row, and that row's table.
const REFS: &[(&str, &str)] = &[
    ("project_id", "project"),
    ("lead_agent_id", "agent"),
    ("reports_to_agent_id", "agent"),
    ("agent_id", "agent"),
    ("cli_adapter_id", "cli_adapter"),
    ("workspace_id", "workspace"),
];

#[derive(Debug, Subcommand)]
pub(crate) enum Project {
    /// Every project.
    List,
    /// A new project, e.g. `tako project create name=Shop key_prefix=SHOP`.
    Create {
        /// `column=value` pairs; `max_parallel_tasks=N` sets the project's limit.
        #[arg(required = true, value_name = "FIELD=VALUE")]
        fields: Vec<String>,
    },
    /// Changes a project, named by its key prefix or id.
    Update {
        project: String,
        #[arg(required = true, value_name = "FIELD=VALUE")]
        fields: Vec<String>,
    },
    /// Archives a project.
    Archive { project: String },
}

#[derive(Debug, Subcommand)]
pub(crate) enum Workspace {
    /// Every workspace, or one project's.
    List {
        #[arg(long)]
        project: Option<String>,
    },
    /// Adds a git repo's top folder to a project.
    Add {
        /// The repo's top folder.
        path: String,
        #[arg(long)]
        project: String,
        #[arg(long)]
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        /// Defaults to one made from the name, e.g. `bac`.
        #[arg(long)]
        short_code: Option<String>,
        /// Defaults to the next palette colour.
        #[arg(long)]
        color: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum Agent {
    /// Every agent.
    List,
    /// A new agent, e.g. `tako agent create name=Nova code_name=nova role=developer rank=1
    /// cli_adapter_id=claude default_worktree_mode=shared`.
    Create {
        #[arg(required = true, value_name = "FIELD=VALUE")]
        fields: Vec<String>,
    },
    /// Changes an agent, named by its code name or id.
    Update {
        agent: String,
        #[arg(required = true, value_name = "FIELD=VALUE")]
        fields: Vec<String>,
    },
    /// Retires an agent for good.
    Retire { agent: String },
}

pub(crate) async fn project(command: Project, json: bool) -> Result<()> {
    let mut c = connect().await?;
    let out = match command {
        Project::List => Value::Array(list(&mut c, "project").await?),
        Project::Create { fields } => {
            let fields = fields_of(&mut c, &fields).await?;
            c.call::<ProjectCreate>(&CreateParams { fields }).await?
        }
        Project::Update { project, fields } => {
            let id = resolve(&mut c, "project", &project).await?;
            let fields = fields_of(&mut c, &fields).await?;
            c.call::<ProjectUpdate>(&UpdateParams { id, fields })
                .await?
        }
        Project::Archive { project } => {
            let id = resolve(&mut c, "project", &project).await?;
            c.call::<ProjectArchive>(&IdParams { id }).await?
        }
    };
    print("project", &out, json);
    Ok(())
}

pub(crate) async fn workspace(command: Workspace, json: bool) -> Result<()> {
    let mut c = connect().await?;
    let out = match command {
        Workspace::List { project } => {
            let mut rows = list(&mut c, "workspace").await?;
            if let Some(project) = project {
                let id = resolve(&mut c, "project", &project).await?;
                rows.retain(|r| r["project_id"] == id.as_str());
            }
            Value::Array(rows)
        }
        Workspace::Add {
            path,
            project,
            name,
            description,
            short_code,
            color,
        } => {
            let path = std::path::absolute(&path)?.display().to_string();
            let project_id = resolve(&mut c, "project", &project).await?;
            let params = WorkspaceAddParams {
                project_id,
                path,
                name,
                description,
                short_code,
                color,
                default_branch: None,
                verify_command: None,
            };
            c.call::<WorkspaceAdd>(&params).await?
        }
    };
    print("workspace", &out, json);
    Ok(())
}

pub(crate) async fn agent(command: Agent, json: bool) -> Result<()> {
    let mut c = connect().await?;
    let out = match command {
        Agent::List => Value::Array(list(&mut c, "agent").await?),
        Agent::Create { fields } => {
            let fields = fields_of(&mut c, &fields).await?;
            c.call::<AgentCreate>(&CreateParams { fields }).await?
        }
        Agent::Update { agent, fields } => {
            let id = resolve(&mut c, "agent", &agent).await?;
            let fields = fields_of(&mut c, &fields).await?;
            c.call::<AgentUpdate>(&UpdateParams { id, fields }).await?
        }
        Agent::Retire { agent } => {
            let id = resolve(&mut c, "agent", &agent).await?;
            c.call::<AgentRetire>(&IdParams { id }).await?
        }
    };
    print("agent", &out, json);
    Ok(())
}

/// `column=value` pairs as fields; a field naming another row takes its name or id.
async fn fields_of(c: &mut Client, pairs: &[String]) -> Result<Fields> {
    let mut fields = Fields::new();
    for pair in pairs {
        let (key, text) = pair
            .split_once('=')
            .ok_or_else(|| anyhow!("{pair:?} isn't FIELD=VALUE"))?;
        let v = match REFS.iter().find(|(k, _)| *k == key) {
            Some((_, table)) if !text.is_empty() => Value::String(resolve(c, table, text).await?),
            _ => value(text),
        };
        fields.insert(key.to_owned(), v);
    }
    Ok(fields)
}
