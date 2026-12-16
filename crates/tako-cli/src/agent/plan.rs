//! `tako task update`, `task workspace add`, `assign`, `unassign`, `note`, `status` and
//! `done`: shaping a task (planner or lead) and reporting on it.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::work::{
    Assign, AssignParams, Changed, Done, Note, NoteParams, Status, TaskUpdate, TaskUpdateParams,
    TaskWorkspaceAdd, TaskWorkspaceAddParams, TextParams, Unassign, UnassignParams,
};

use super::talk::body;

/// `tako task ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum TaskCmd {
    /// You: a new task from a goal; the planner takes it from there.
    New(NewArgs),
    /// Set the task's title, goal, priority, scope, acceptance criteria, definition of done and
    /// risks.
    Update(Box<UpdateArgs>),
    /// The workspaces the task touches.
    #[command(subcommand)]
    Workspace(TaskWorkspaceCmd),
}

/// `tako task workspace ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum TaskWorkspaceCmd {
    /// Add a workspace the task touches.
    Add(WorkspaceAddArgs),
}

/// `tako task new "goal" [--project SHOP] [--priority 2] [--mode M] [--workspace WS]... [--after
/// KEY]... [--plan-approval always|never]`.
#[derive(Debug, Args)]
pub(crate) struct NewArgs {
    /// What you want done, in your own words.
    pub(crate) goal: String,
    /// The project's key prefix; needed when there is more than one.
    #[arg(long)]
    pub(crate) project: Option<String>,
    /// 0 (highest) to 4.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=4))]
    pub(crate) priority: Option<u8>,
    /// The work mode's code (`task.default_work_mode` when left out).
    #[arg(long)]
    pub(crate) mode: Option<String>,
    /// A workspace the task touches (repeat for more); the planner picks when left out.
    #[arg(long = "workspace")]
    pub(crate) workspaces: Vec<String>,
    /// A task this one waits for (repeat for more).
    #[arg(long = "after")]
    pub(crate) depends_on: Vec<String>,
    /// Plan approval for this task: always or never (the work mode and policy decide when left
    /// out).
    #[arg(long, value_parser = ["always", "never"])]
    pub(crate) plan_approval: Option<String>,
}

/// `tako task update [KEY] ...`; each field takes text or a file.
#[derive(Debug, Args)]
pub(crate) struct UpdateArgs {
    /// The task's key; your own task when left out.
    pub(crate) task: Option<String>,
    /// The title.
    #[arg(long)]
    pub(crate) title: Option<String>,
    /// 0 (highest) to 4.
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=4))]
    pub(crate) priority: Option<u8>,
    /// The goal.
    #[arg(long, conflicts_with = "goal_file")]
    pub(crate) goal: Option<String>,
    /// The goal, from a file.
    #[arg(long)]
    pub(crate) goal_file: Option<PathBuf>,
    /// The scope.
    #[arg(long, conflicts_with = "scope_file")]
    pub(crate) scope: Option<String>,
    /// The scope, from a file.
    #[arg(long)]
    pub(crate) scope_file: Option<PathBuf>,
    /// The acceptance criteria.
    #[arg(long, conflicts_with = "criteria_file")]
    pub(crate) criteria: Option<String>,
    /// The acceptance criteria, from a file.
    #[arg(long)]
    pub(crate) criteria_file: Option<PathBuf>,
    /// The definition of done.
    #[arg(long, conflicts_with = "dod_file")]
    pub(crate) dod: Option<String>,
    /// The definition of done, from a file.
    #[arg(long)]
    pub(crate) dod_file: Option<PathBuf>,
    /// The risks.
    #[arg(long, conflicts_with = "risks_file")]
    pub(crate) risks: Option<String>,
    /// The risks, from a file.
    #[arg(long)]
    pub(crate) risks_file: Option<PathBuf>,
}

/// `tako task workspace add <workspace> [--mode own] [--task KEY]`.
#[derive(Debug, Args)]
pub(crate) struct WorkspaceAddArgs {
    /// The workspace's name or short code.
    pub(crate) workspace: String,
    /// own, shared or shared_aware.
    #[arg(long)]
    pub(crate) mode: Option<String>,
    /// The task's key; your own task when left out.
    #[arg(long)]
    pub(crate) task: Option<String>,
}

/// `tako assign <agent> --workspace <ws> [--role developer] [--lead] [--task KEY]`.
#[derive(Debug, Args)]
pub(crate) struct AssignArgs {
    /// The agent's code name.
    pub(crate) agent: String,
    /// A workspace the task touches.
    #[arg(long)]
    pub(crate) workspace: String,
    /// developer, tester, reviewer or lead.
    #[arg(long)]
    pub(crate) role: Option<String>,
    /// Make it the workspace's lead.
    #[arg(long)]
    pub(crate) lead: bool,
    /// The task's key; your own task when left out.
    #[arg(long)]
    pub(crate) task: Option<String>,
}

/// `tako unassign <agent> --workspace <ws> [--reason removed] [--task KEY]`.
#[derive(Debug, Args)]
pub(crate) struct UnassignArgs {
    /// The agent's code name.
    pub(crate) agent: String,
    /// The workspace.
    #[arg(long)]
    pub(crate) workspace: String,
    /// finished, removed, reassigned or failed.
    #[arg(long)]
    pub(crate) reason: Option<String>,
    /// The task's key; your own task when left out.
    #[arg(long)]
    pub(crate) task: Option<String>,
}

/// `tako note <text> [--decision | --feedback]`.
#[derive(Debug, Args)]
pub(crate) struct NoteArgs {
    /// The note; `-` reads it from stdin.
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
    /// A decision.
    #[arg(long, conflicts_with = "feedback")]
    pub(crate) decision: bool,
    /// Feedback.
    #[arg(long)]
    pub(crate) feedback: bool,
}

/// `tako status <text>` and `tako done <summary>`.
#[derive(Debug, Args)]
pub(crate) struct TextArgs {
    /// The text; `-` reads it from stdin.
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
}

fn field(text: Option<&String>, file: Option<&PathBuf>) -> Result<Option<String>> {
    match (text, file) {
        (Some(t), _) => Ok(Some(t.clone())),
        (None, Some(f)) => std::fs::read_to_string(f)
            .map(Some)
            .with_context(|| format!("reading {}", f.display())),
        (None, None) => Ok(None),
    }
}

pub(crate) fn print(changed: &Changed, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(changed)?);
    } else {
        println!("{}", changed.summary);
    }
    Ok(())
}

pub(crate) async fn task(client: &mut Client, cmd: &TaskCmd, json: bool) -> Result<()> {
    let changed = match cmd {
        TaskCmd::New(_) => anyhow::bail!("`tako task new` is yours, not an agent's"),
        TaskCmd::Update(a) => {
            let params = TaskUpdateParams {
                task: a.task.clone(),
                title: a.title.clone(),
                priority: a.priority,
                goal: field(a.goal.as_ref(), a.goal_file.as_ref())?,
                scope: field(a.scope.as_ref(), a.scope_file.as_ref())?,
                criteria: field(a.criteria.as_ref(), a.criteria_file.as_ref())?,
                dod: field(a.dod.as_ref(), a.dod_file.as_ref())?,
                risks: field(a.risks.as_ref(), a.risks_file.as_ref())?,
            };
            client.call::<TaskUpdate>(&params).await?
        }
        TaskCmd::Workspace(TaskWorkspaceCmd::Add(a)) => {
            client
                .call::<TaskWorkspaceAdd>(&TaskWorkspaceAddParams {
                    task: a.task.clone(),
                    workspace: a.workspace.clone(),
                    mode: a.mode.clone(),
                })
                .await?
        }
    };
    print(&changed, json)
}

pub(crate) async fn assign(client: &mut Client, a: &AssignArgs, json: bool) -> Result<()> {
    let changed = client
        .call::<Assign>(&AssignParams {
            task: a.task.clone(),
            agent: a.agent.clone(),
            workspace: a.workspace.clone(),
            role: a.role.clone(),
            lead: a.lead,
        })
        .await?;
    print(&changed, json)
}

pub(crate) async fn unassign(client: &mut Client, a: &UnassignArgs, json: bool) -> Result<()> {
    let changed = client
        .call::<Unassign>(&UnassignParams {
            task: a.task.clone(),
            agent: a.agent.clone(),
            workspace: a.workspace.clone(),
            reason: a.reason.clone(),
        })
        .await?;
    print(&changed, json)
}

pub(crate) async fn note(client: &mut Client, a: &NoteArgs, json: bool) -> Result<()> {
    let kind = if a.decision {
        Some("decision".to_owned())
    } else if a.feedback {
        Some("feedback".to_owned())
    } else {
        None
    };
    let changed = client
        .call::<Note>(&NoteParams {
            text: body(&a.text)?,
            kind,
        })
        .await?;
    print(&changed, json)
}

pub(crate) async fn status(client: &mut Client, a: &TextArgs, json: bool) -> Result<()> {
    let changed = client
        .call::<Status>(&TextParams {
            text: body(&a.text)?,
        })
        .await?;
    print(&changed, json)
}

pub(crate) async fn done(client: &mut Client, a: &TextArgs, json: bool) -> Result<()> {
    let changed = client
        .call::<Done>(&TextParams {
            text: body(&a.text)?,
        })
        .await?;
    print(&changed, json)
}
