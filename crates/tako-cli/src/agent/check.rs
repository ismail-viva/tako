//! `tako check pass|fail` and `tako approval clarify|plan|work|blocker`: check results and
//! requests for your decision (step 4.5).

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::approval::{Check, CheckParams, Request, RequestParams};

/// `tako check pass|fail --kind KIND [--criteria-file F] [--details-file F] <summary>`.
#[derive(Debug, Subcommand)]
pub(crate) enum CheckCmd {
    /// The check passed.
    Pass(CheckArgs),
    /// The check failed.
    Fail(CheckArgs),
}

/// A check's result.
#[derive(Debug, Args)]
pub(crate) struct CheckArgs {
    /// test, review, build or lint.
    #[arg(long)]
    pub(crate) kind: String,
    /// A JSON array: each acceptance criterion with whether it is met and a note.
    #[arg(long, value_name = "FILE")]
    pub(crate) criteria_file: Option<PathBuf>,
    /// Markdown with failures, findings or logs.
    #[arg(long, value_name = "FILE")]
    pub(crate) details_file: Option<PathBuf>,
    /// One line.
    #[arg(required = true, num_args = 1..)]
    pub(crate) summary: Vec<String>,
}

/// `tako approval clarify|plan|work|blocker`.
#[derive(Debug, Subcommand)]
pub(crate) enum ApprovalCmd {
    /// Ask a question (the planner, at intake); the answer arrives as a message.
    Clarify {
        /// The question.
        question: String,
        /// Choices, comma-separated.
        #[arg(long, value_delimiter = ',')]
        options: Vec<String>,
    },
    /// Submit a plan for approval; your session completes.
    Plan(BodyArgs),
    /// Submit the review summary (the lead); your session completes.
    Work(BodyArgs),
    /// Report a blocker; the answer arrives as a message.
    Blocker {
        /// Why you are stuck.
        reason: String,
    },
}

/// A summary and a body file.
#[derive(Debug, Args)]
pub(crate) struct BodyArgs {
    /// One line.
    pub(crate) summary: String,
    /// Markdown: the plan or the review.
    #[arg(long, value_name = "FILE")]
    pub(crate) body_file: Option<PathBuf>,
}

fn read(file: Option<&PathBuf>) -> Result<Option<String>> {
    file.map(|f| std::fs::read_to_string(f).with_context(|| format!("reading {}", f.display())))
        .transpose()
}

pub(crate) async fn check(client: &mut Client, cmd: &CheckCmd, json: bool) -> Result<()> {
    let (passed, a) = match cmd {
        CheckCmd::Pass(a) => (true, a),
        CheckCmd::Fail(a) => (false, a),
    };
    let criteria = read(a.criteria_file.as_ref())?
        .map(|t| serde_json::from_str::<serde_json::Value>(&t))
        .transpose()
        .context("the criteria file isn't JSON")?;
    let done = client
        .call::<Check>(&CheckParams {
            passed,
            kind: a.kind.clone(),
            summary: a.summary.join(" "),
            details: read(a.details_file.as_ref())?,
            criteria,
        })
        .await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&done)?);
    } else {
        println!(
            "{} {} {} (iteration {})",
            done.task, a.kind, done.status, done.iteration
        );
    }
    Ok(())
}

pub(crate) async fn approval(client: &mut Client, cmd: &ApprovalCmd, json: bool) -> Result<()> {
    let params = match cmd {
        ApprovalCmd::Clarify { question, options } => RequestParams {
            kind: "clarify".into(),
            title: question.clone(),
            body: None,
            options: options.clone(),
        },
        ApprovalCmd::Plan(b) | ApprovalCmd::Work(b) => RequestParams {
            kind: if matches!(cmd, ApprovalCmd::Plan(_)) {
                "plan".into()
            } else {
                "work".into()
            },
            title: b.summary.clone(),
            body: read(b.body_file.as_ref())?,
            options: Vec::new(),
        },
        ApprovalCmd::Blocker { reason } => RequestParams {
            kind: "blocker".into(),
            title: reason.clone(),
            body: None,
            options: Vec::new(),
        },
    };
    let asked = client.call::<Request>(&params).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&asked)?);
    } else if asked.completed {
        println!(
            "{} approval asked; your session is completed",
            asked.approval_type
        );
    } else {
        println!(
            "{} approval asked; the answer comes as a message",
            asked.approval_type
        );
    }
    Ok(())
}
