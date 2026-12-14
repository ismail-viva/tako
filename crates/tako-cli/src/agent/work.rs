//! `tako work add|list|start|done|fail`: a task's work items, with short ids like `w12`.

use std::fmt::Write as _;

use anyhow::Result;
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::work::{
    WorkAdd, WorkAddParams, WorkDone, WorkFail, WorkItem, WorkList, WorkListParams, WorkParams,
    WorkRef, WorkStart, WorkTextParams,
};

use super::talk::body;

/// `tako work ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum WorkCmd {
    /// Add a work item (planner or lead).
    Add(AddArgs),
    /// The task's work items.
    List(ListArgs),
    /// Start a work item once its dependencies are done.
    Start(StartArgs),
    /// Finish your work item.
    Done(FinishArgs),
    /// Fail your work item; it is retried or reassigned.
    Fail(FinishArgs),
}

/// `tako work add <title> [--kind implement] [--workspace be] [--assign nova] [--after w12]`.
#[derive(Debug, Args)]
pub(crate) struct AddArgs {
    /// The title.
    pub(crate) title: String,
    /// implement, test, review, fix or verify.
    #[arg(long)]
    pub(crate) kind: Option<String>,
    /// A workspace the task touches.
    #[arg(long)]
    pub(crate) workspace: Option<String>,
    /// More detail.
    #[arg(long)]
    pub(crate) description: Option<String>,
    /// The code name of an agent assigned in that workspace (needs may_assign).
    #[arg(long)]
    pub(crate) assign: Option<String>,
    /// A work item that must be done first; repeatable.
    #[arg(long)]
    pub(crate) after: Vec<String>,
    /// The task's key; your own task when left out.
    #[arg(long)]
    pub(crate) task: Option<String>,
}

/// `tako work list [--mine] [--task KEY]`.
#[derive(Debug, Args)]
pub(crate) struct ListArgs {
    /// Only your items.
    #[arg(long)]
    pub(crate) mine: bool,
    /// The task's key; your own task when left out.
    #[arg(long)]
    pub(crate) task: Option<String>,
}

/// `tako work start <w12>`.
#[derive(Debug, Args)]
pub(crate) struct StartArgs {
    /// Like w12.
    pub(crate) work: String,
}

/// `tako work done|fail <w12> <text>`.
#[derive(Debug, Args)]
pub(crate) struct FinishArgs {
    /// Like w12.
    pub(crate) work: String,
    /// The summary, or why it failed; `-` reads it from stdin.
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
}

fn print_ref(r: &WorkRef, json: bool) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string_pretty(r)?);
    } else {
        println!("{} {}", r.work, r.status);
    }
    Ok(())
}

pub(crate) async fn run(client: &mut Client, cmd: &WorkCmd, json: bool) -> Result<()> {
    let r = match cmd {
        WorkCmd::Add(a) => {
            client
                .call::<WorkAdd>(&WorkAddParams {
                    task: a.task.clone(),
                    title: a.title.clone(),
                    kind: a.kind.clone(),
                    workspace: a.workspace.clone(),
                    description: a.description.clone(),
                    assign: a.assign.clone(),
                    after: a.after.clone(),
                })
                .await?
        }
        WorkCmd::List(a) => {
            let items = client
                .call::<WorkList>(&WorkListParams {
                    task: a.task.clone(),
                    mine: a.mine,
                })
                .await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                print!("{}", list_text(&items));
            }
            return Ok(());
        }
        WorkCmd::Start(a) => {
            client
                .call::<WorkStart>(&WorkParams {
                    work: a.work.clone(),
                })
                .await?
        }
        WorkCmd::Done(a) => {
            client
                .call::<WorkDone>(&WorkTextParams {
                    work: a.work.clone(),
                    text: body(&a.text)?,
                })
                .await?
        }
        WorkCmd::Fail(a) => {
            client
                .call::<WorkFail>(&WorkTextParams {
                    work: a.work.clone(),
                    text: body(&a.text)?,
                })
                .await?
        }
    };
    print_ref(&r, json)
}

fn list_text(items: &[WorkItem]) -> String {
    if items.is_empty() {
        return "no work items\n".into();
    }
    let mut out = String::new();
    for i in items {
        let ws = i
            .workspace
            .as_deref()
            .map(|w| format!(" {w}"))
            .unwrap_or_default();
        let who = i
            .assignee
            .as_deref()
            .map(|a| format!(" @{a}"))
            .unwrap_or_default();
        let after = if i.after.is_empty() {
            String::new()
        } else {
            format!(" (after {})", i.after.join(", "))
        };
        let _ = writeln!(
            out,
            "{} [{}] {}{ws}{who}{after}  {}",
            i.work, i.status, i.kind, i.title
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_lines() {
        let item = WorkItem {
            work: "w2".into(),
            title: "Export UI".into(),
            kind: "implement".into(),
            status: "todo".into(),
            workspace: Some("fe".into()),
            assignee: Some("kai".into()),
            after: vec!["w1".into()],
            result: None,
        };
        assert_eq!(
            list_text(&[item]),
            "w2 [todo] implement fe @kai (after w1)  Export UI\n"
        );
        assert_eq!(list_text(&[]), "no work items\n");
    }
}
