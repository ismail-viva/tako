//! `tako intake submit`: the intake agent's structured proposal for its task (step 10.8).

use anyhow::{Context as _, Result};
use clap::{Args, Subcommand};
use tako_client::Client;
use tako_proto::work::{IntakeOutcome, IntakeProposal, IntakeSubmit};

use super::talk::body;

/// `tako intake ...`.
#[derive(Debug, Subcommand)]
pub(crate) enum IntakeCmd {
    /// Submit your intake proposal as JSON (the shape your intake prompt shows).
    Submit(SubmitArgs),
}

/// `tako intake submit <json>`.
#[derive(Debug, Args)]
pub(crate) struct SubmitArgs {
    /// The proposal as one JSON object; `-` reads it from stdin.
    // Not `json`: that name is the global `--json` flag's, and clap panics on the clash.
    #[arg(required = true, num_args = 1.., value_name = "JSON")]
    pub(crate) proposal: Vec<String>,
}

/// The line printed for an outcome.
pub(crate) fn outcome_text(o: &IntakeOutcome) -> String {
    format!("{}: {} ({})", o.task, o.route, o.workspaces.join(", "))
}

pub(crate) async fn run(client: &mut Client, cmd: &IntakeCmd, json: bool) -> Result<()> {
    let IntakeCmd::Submit(args) = cmd;
    let text = body(&args.proposal)?;
    let proposal: IntakeProposal =
        serde_json::from_str(&text).context("the proposal isn't valid intake JSON")?;
    let outcome = client.call::<IntakeSubmit>(&proposal).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&outcome)?);
    } else {
        println!("{}", outcome_text(&outcome));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn outcomes_read_as_one_line() {
        let o = IntakeOutcome {
            task: "SHOP-7".into(),
            route: "inbox".into(),
            workspaces: vec!["be".into(), "fe".into()],
        };
        assert_eq!(outcome_text(&o), "SHOP-7: inbox (be, fe)");
    }

    #[test]
    fn the_prompt_example_parses() {
        let p: IntakeProposal = serde_json::from_str(
            r#"{"type": "feature", "type_reason": "...", "workspaces": [{"workspace": "be",
                "reason": "...", "workflow": null, "agents": {"developer": "nova"},
                "depends_on": null}], "acceptance_criteria": ["..."], "priority": 2,
                "depends_on": [], "open_questions": [], "confidence": 80}"#,
        )
        .unwrap();
        assert_eq!(p.workspaces[0].agents["developer"], "nova");
    }
}
