//! `tako task new` (you), and the agent's reports on its task: `note`, `status` and `done`.

use anyhow::Result;
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::work::{Changed, Done, Note, NoteParams, Status, TextParams};

use super::talk::body;

/// `tako task ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum TaskCmd {
    /// You: a new task from a goal; intake takes it from there.
    New(NewArgs),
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
    /// A workspace the task touches (repeat for more); the planner picks when left out.
    #[arg(long = "workspace")]
    pub(crate) workspaces: Vec<String>,
    /// A task this one waits for (repeat for more).
    #[arg(long = "after")]
    pub(crate) depends_on: Vec<String>,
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
