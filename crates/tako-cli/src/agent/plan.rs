//! `tako task new` and `rewrite` (you), and the agent's reports on its task: `note`, `status` and `done`.

use anyhow::Result;
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::work::{Changed, Done, Note, NoteParams, Status, TextParams};

use super::talk::body;

/// `tako task ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum TaskCmd {
    /// You: a new task from your words; the Writer turns it into a complete task.
    New(NewArgs),
    /// You: have the Writer go over a task that hasn't started yet.
    Rewrite(RewriteArgs),
}

/// `tako task new "goal" [--project SHOP] [--priority 2] [--workspace WS]... [--after KEY]...`.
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
    /// Have the Analyst ask you about the goal before it writes the task.
    #[arg(long)]
    pub(crate) ask: bool,
    /// A workspace the task touches (repeat for more); the Writer picks when left out.
    #[arg(long = "workspace")]
    pub(crate) workspaces: Vec<String>,
    /// A task this one waits for (repeat for more).
    #[arg(long = "after")]
    pub(crate) depends_on: Vec<String>,
    /// The profile it runs on; the project's when left out.
    #[arg(long, value_parser = ["economy", "balanced", "performance"])]
    pub(crate) profile: Option<String>,
    /// When Tako asks you about it; the project's when left out.
    #[arg(long, value_parser = ["when_stuck", "before_merge", "every_step"])]
    pub(crate) autonomy: Option<String>,
}

/// `tako task rewrite SHOP-12 ["what to change"] [--ask]`.
#[derive(Debug, Args)]
pub(crate) struct RewriteArgs {
    /// The task's key.
    pub(crate) key: String,
    /// What to change, in your own words; the whole task when left out.
    pub(crate) note: Option<String>,
    /// Have the Analyst ask you about it first.
    #[arg(long)]
    pub(crate) ask: bool,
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

pub(crate) fn print(changed: &Changed, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(changed)?);
    } else {
        println!("{}", changed.summary);
    }
    Ok(())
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
