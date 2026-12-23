//! `tako stage done|fail`: finish the workflow stage your session is running (step 10.3).
//! `tako stage approve|reject KEY` (you): decide a stage that waits for you, a Human Approval
//! stage or any manual one, as Needs you and the Runs tab do.

use anyhow::{Result, anyhow, bail};
use clap::{Args, Subcommand};
use serde_json::Value;
use tako_client::Client;
use tako_proto::detail::{StageActionParams, TaskRef};
use tako_proto::setup::{StageAction, TaskDetail};
use tako_proto::work::{StageDone, StageFail, StageFinishParams, StageOutcome};

use super::talk::body;

/// `tako stage ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum StageCmd {
    /// Finish your running stage.
    Done(StageArgs),
    /// Fail your running stage; the workflow retries it or moves to its failure path.
    Fail(StageArgs),
    /// You: approve a stage that waits for you (Human Approval, or a manual stage).
    Approve(DecideArgs),
    /// You: reject it; the workflow retries it, follows its fail path or blocks the task.
    Reject(DecideArgs),
}

/// `tako stage approve|reject KEY [--workspace be] [--note TEXT]`.
#[derive(Debug, Args)]
pub(crate) struct DecideArgs {
    /// The task's key, like SHOP-42.
    pub(crate) task: String,
    /// The workspace whose stage you decide; needed when more than one waits.
    #[arg(long)]
    pub(crate) workspace: Option<String>,
    /// Your note: the stage's summary when you approve, the reason when you reject.
    #[arg(long)]
    pub(crate) note: Option<String>,
}

/// `tako stage done|fail <text> [--pass KEY=TEXT]... [--result NAME] [--artifact PATH]...`.
#[derive(Debug, Args)]
pub(crate) struct StageArgs {
    /// What you did, or why it failed; `-` reads it from stdin.
    #[arg(required = true, num_args = 1..)]
    pub(crate) text: Vec<String>,
    /// A named result the workflow can branch on, e.g. needs_fix.
    #[arg(long)]
    pub(crate) result: Option<String>,
    /// A file or link you produced; repeatable.
    #[arg(long)]
    pub(crate) artifact: Vec<String>,
    /// A field the workflow has this stage pass on, e.g. how_to_test="cargo test"; repeatable.
    #[arg(long = "pass", value_name = "KEY=TEXT", value_parser = pass)]
    pub(crate) pass: Vec<(String, String)>,
}

/// Splits `KEY=TEXT` at its first `=`.
fn pass(arg: &str) -> Result<(String, String), String> {
    match arg.split_once('=') {
        Some((key, text)) if !key.trim().is_empty() => Ok((key.trim().to_owned(), text.to_owned())),
        _ => Err("write it as KEY=TEXT".to_owned()),
    }
}

/// The line printed for an outcome.
pub(crate) fn outcome_text(o: &StageOutcome) -> String {
    let next = match o.next.as_str() {
        "" => format!("track {}", o.track),
        "end" => "track done".to_owned(),
        next => format!("next {next}"),
    };
    format!("{} {} (attempt {}), {next}", o.stage, o.status, o.attempt)
}

pub(crate) async fn run(client: &mut Client, cmd: &StageCmd, json: bool) -> Result<()> {
    let (args, done) = match cmd {
        StageCmd::Done(a) => (a, true),
        StageCmd::Fail(a) => (a, false),
        StageCmd::Approve(_) | StageCmd::Reject(_) => {
            bail!("`tako stage approve|reject` is yours, not an agent's")
        }
    };
    let params = StageFinishParams {
        text: body(&args.text)?,
        result: args.result.clone(),
        artifacts: args.artifact.clone(),
        fields: args.pass.iter().cloned().collect(),
    };
    let outcome = if done {
        client.call::<StageDone>(&params).await?
    } else {
        client.call::<StageFail>(&params).await?
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        println!("{}", outcome_text(&outcome));
    }
    Ok(())
}

/// `tako stage approve|reject`: finds the track of `a.task`'s running run whose stage waits for
/// you (on `a.workspace` when given) and decides it.
pub(crate) async fn decide(
    client: &mut Client,
    approve: bool,
    a: &DecideArgs,
    json: bool,
) -> Result<()> {
    let detail = client
        .call::<TaskDetail>(&TaskRef {
            task: a.task.clone(),
        })
        .await?;
    let run = detail
        .runs
        .iter()
        .find(|r| r.status == "running")
        .ok_or_else(|| anyhow!("{} has no running workflow run", a.task))?;
    let waiting: Vec<_> = run
        .tracks
        .iter()
        .filter(|t| t.status == "waiting")
        .filter(|t| a.workspace.as_deref().is_none_or(|w| t.workspace == w))
        .filter(|t| {
            t.attempts.iter().any(|x| {
                x.status == "waiting" && Some(&x.stage_key) == t.current_stage_key.as_ref()
            })
        })
        .collect();
    let track = match waiting.as_slice() {
        [one] => *one,
        [] => bail!(
            "no stage of {} waits for you{}",
            a.task,
            a.workspace
                .as_deref()
                .map(|w| format!(" in {w}"))
                .unwrap_or_default()
        ),
        more => bail!(
            "stages wait in {}: name one with --workspace",
            more.iter()
                .map(|t| t.workspace.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let stage = track.current_stage_key.clone().unwrap_or_default();
    let answer: Value = client
        .call::<StageAction>(&StageActionParams {
            action: if approve { "approve" } else { "reject" }.to_owned(),
            track: track.id.clone(),
            stage: stage.clone(),
            agent: None,
            note: a.note.clone(),
        })
        .await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&answer)?);
    } else {
        let next = answer.get("next").and_then(Value::as_str).unwrap_or("");
        let verb = if approve { "approved" } else { "rejected" };
        match next {
            "" => println!(
                "{} {stage} in {} {verb}; the track is blocked",
                a.task, track.workspace
            ),
            "end" => println!(
                "{} {stage} in {} {verb}; the track is done",
                a.task, track.workspace
            ),
            next => println!(
                "{} {stage} in {} {verb}; next {next}",
                a.task, track.workspace
            ),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passed_fields_split_at_the_first_equals() {
        assert_eq!(pass("run=A=1 make"), Ok(("run".into(), "A=1 make".into())));
        assert!(pass("run").is_err() && pass("=x").is_err());
    }

    #[test]
    fn outcomes_read_as_one_line() {
        let mut o = StageOutcome {
            stage: "build".into(),
            attempt: 1,
            status: "passed".into(),
            next: "test".into(),
            track: "running".into(),
        };
        assert_eq!(outcome_text(&o), "build passed (attempt 1), next test");
        o.next = "end".into();
        assert_eq!(outcome_text(&o), "build passed (attempt 1), track done");
        o.next = String::new();
        o.status = "failed".into();
        o.track = "blocked".into();
        assert_eq!(outcome_text(&o), "build failed (attempt 1), track blocked");
    }
}
