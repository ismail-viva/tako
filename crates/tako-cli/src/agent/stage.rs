//! `tako stage done|fail`: finish the workflow stage your session is running (step 10.3).

use anyhow::Result;
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::work::{StageDone, StageFail, StageFinishParams, StageOutcome};

use super::talk::body;

/// `tako stage ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum StageCmd {
    /// Finish your running stage.
    Done(StageArgs),
    /// Fail your running stage; the workflow retries it or moves to its failure path.
    Fail(StageArgs),
}

/// `tako stage done|fail <text> [--result NAME] [--artifact PATH]...`.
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
    };
    let params = StageFinishParams {
        text: body(&args.text)?,
        result: args.result.clone(),
        artifacts: args.artifact.clone(),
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

#[cfg(test)]
mod tests {
    use super::*;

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
