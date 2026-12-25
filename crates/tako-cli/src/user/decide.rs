//! Deciding from a terminal: `tako approve KEY`, `tako retry KEY` and `tako cancel KEY`.

use anyhow::{Result, anyhow, bail};
use clap::Args;
use serde_json::json;
use tako_client::Client;
use tako_proto::approval::{ApprovalRow, Decide, DecideParams, List, ListParams};
use tako_proto::setup::{IdParams, TaskCancel, TaskRetry, TaskRetryParams};

/// A task by its key.
#[derive(Debug, Args)]
pub(crate) struct Key {
    /// The task's key, e.g. SHOP-12.
    key: String,
}

/// `tako approve KEY [--changes NOTE | --reject]`.
#[derive(Debug, Args)]
pub(crate) struct Approve {
    /// The task's key, e.g. SHOP-12.
    key: String,
    /// Send it back with what must change instead of approving it.
    #[arg(long, value_name = "NOTE", conflicts_with = "reject")]
    changes: Option<String>,
    /// Turn it down: a merge, a task and a stuck task are cancelled.
    #[arg(long)]
    reject: bool,
    /// Which one, when the task asks more than one thing: its number in the list.
    #[arg(long, value_name = "N")]
    pick: Option<usize>,
}

fn block<F: Future<Output = Result<()>>>(f: F) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .enable_time()
        .build()?
        .block_on(f)
}

/// What each kind of approval asks, in a word or two.
fn kind(row: &ApprovalRow) -> &str {
    match row.approval_type.as_str() {
        "task" => "start",
        "work" => "stage",
        "problem" => "stuck",
        other => other,
    }
}

/// The task's pending approvals that a yes, a note or a no settles, oldest first.
fn open<'a>(rows: &'a [ApprovalRow], key: &str) -> Vec<&'a ApprovalRow> {
    let mut mine: Vec<&ApprovalRow> = rows
        .iter()
        .filter(|r| {
            r.task
                .as_deref()
                .is_some_and(|t| t.eq_ignore_ascii_case(key))
        })
        .filter(|r| !matches!(r.approval_type.as_str(), "clarification" | "blocker"))
        .collect();
    mine.sort_by_key(|r| r.created_at);
    mine
}

/// The one approval `a` means.
fn choose<'a>(rows: &'a [ApprovalRow], a: &Approve) -> Result<&'a ApprovalRow> {
    let mine = open(rows, &a.key);
    match (mine.as_slice(), a.pick) {
        ([], _) => bail!("{} asks nothing you can approve", a.key),
        ([one], None) => Ok(one),
        (many, Some(n)) => n
            .checked_sub(1)
            .and_then(|i| many.get(i).copied())
            .ok_or_else(|| anyhow!("{} asks {} things: pick 1 to {0}", a.key, many.len())),
        (many, None) => {
            let list: Vec<String> = many
                .iter()
                .enumerate()
                .map(|(i, r)| format!("  {}. {}: {}", i + 1, kind(r), r.title))
                .collect();
            bail!(
                "{} asks more than one thing; say which with --pick:\n{}",
                a.key,
                list.join("\n")
            )
        }
    }
}

async fn pending(c: &mut Client) -> Result<Vec<ApprovalRow>> {
    Ok(c.call::<List>(&ListParams::default()).await?)
}

/// `tako approve KEY`.
pub(crate) fn approve(a: &Approve, json: bool) -> Result<()> {
    block(async {
        let mut c = super::connect().await?;
        let rows = pending(&mut c).await?;
        let row = choose(&rows, a)?;
        let decision = match (&a.changes, a.reject) {
            (Some(_), _) => "request_changes",
            (None, true) => "reject",
            (None, false) => "approve",
        };
        let done = c
            .call::<Decide>(&DecideParams {
                approval: row.id.clone(),
                decision: decision.to_owned(),
                answer: None,
                note: a.changes.clone(),
            })
            .await?;
        if json {
            println!("{:#}", json!(done));
        } else {
            println!(
                "{}  {}  {}",
                a.key,
                done.status.replace('_', " "),
                done.title
            );
        }
        Ok(())
    })
}

/// `tako retry KEY`.
pub(crate) fn retry(a: &Key, json: bool) -> Result<()> {
    block(async {
        let mut c = super::connect().await?;
        let p = TaskRetryParams {
            id: a.key.clone(),
            ..TaskRetryParams::default()
        };
        let out = c.call::<TaskRetry>(&p).await?;
        say(&out, "tried again", json);
        Ok(())
    })
}

/// `tako cancel KEY`.
pub(crate) fn cancel(a: &Key, json: bool) -> Result<()> {
    block(async {
        let mut c = super::connect().await?;
        let id = IdParams { id: a.key.clone() };
        let out = c.call::<TaskCancel>(&id).await?;
        say(&out, "cancelled", json);
        Ok(())
    })
}

fn say(out: &serde_json::Value, what: &str, json: bool) {
    if json {
        println!("{out:#}");
    } else {
        println!("{}  {what}", out["key"].as_str().unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn row(id: &str, task: &str, ty: &str, at: i64) -> ApprovalRow {
        serde_json::from_value(json!({
            "id": id, "project_id": "p", "task": task, "approval_type": ty, "status": "pending",
            "title": format!("{ty} {task}"), "body": null, "options": [], "session": null,
            "answer": null, "decision_note": null, "created_at": at, "notified_at": null,
            "decided_at": null,
        }))
        .unwrap()
    }

    fn ask(key: &str, pick: Option<usize>) -> Approve {
        Approve {
            key: key.into(),
            changes: None,
            reject: false,
            pick,
        }
    }

    #[test]
    fn approve_finds_the_one_thing_a_task_asks() {
        let rows = [
            row("a", "SHOP-1", "merge", 1),
            row("b", "SHOP-2", "plan", 9),
            row("c", "SHOP-2", "work", 3),
            row("d", "SHOP-1", "clarification", 0),
        ];
        assert_eq!(choose(&rows, &ask("shop-1", None)).unwrap().id, "a");
        let many = choose(&rows, &ask("SHOP-2", None)).unwrap_err().to_string();
        assert!(
            many.contains("1. stage") && many.contains("2. plan"),
            "{many}"
        );
        assert_eq!(choose(&rows, &ask("SHOP-2", Some(2))).unwrap().id, "b");
        assert!(choose(&rows, &ask("SHOP-2", Some(3))).is_err());
        assert!(choose(&rows, &ask("SHOP-3", None)).is_err());
    }
}
