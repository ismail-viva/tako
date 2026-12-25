//! What a stage receives when it starts and what it passes on when it ends.
//!
//! Work arrives at a stage over an edge, and the stage gets exactly what that edge's template
//! ([`edge`](super::edge)) shows and nothing else about the task or the other stages. This
//! module has the parts every template shares: the placeholders for the task's own fields and
//! how a template is filled in.
//!
//! What a stage passes on is its summary plus named fields ([`Output`]), its own or its type's
//! ([`passes`]); its agent fills them in with `tako stage done "..." --pass key="..."`.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{Stage, StageType};
use crate::placeholder::{self, Piece};

/// Where the edge into the first stage comes from. Not a valid stage key, so it never clashes.
pub const START: &str = "@start";

/// Names `prev.` and `stages.KEY.` already have, so no field can take them.
pub(super) const RESERVED: &[&str] =
    &["name", "agent", "summary", "failure", "artifacts", "result"];

/// A named field a stage passes on next to its summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Output {
    /// Its name in templates and on the command line, e.g. `how_to_test`.
    pub key: String,
    /// What the agent should write in it.
    pub about: String,
    /// The stage can't pass without it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

/// A placeholder a template can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    /// e.g. `prev.summary`.
    pub name: String,
    /// What it stands for.
    pub help: String,
    /// What the preview shows for it.
    pub sample: String,
}

/// The placeholders that don't depend on the workflow: name, help, sample.
pub(super) const FIXED: &[(&str, &str, &str)] = &[
    ("task.key", "The task's key", "SHOP-42"),
    ("task.title", "The task's title", "Add CSV export"),
    (
        "task.ask",
        "What the task asks for: its goals, or its description when it has none",
        "Accountants can export the reports page",
    ),
    (
        "task.description",
        "The task's description",
        "Accountants copy the report by hand today.",
    ),
    (
        "task.goal",
        "The task's goals",
        "Accountants can export the reports page",
    ),
    (
        "task.scope",
        "What is in and out of scope",
        "The monthly report only",
    ),
    (
        "task.acceptance_criteria",
        "The task's acceptance criteria",
        "- CSV has one row per order\n- Totals match the report",
    ),
    (
        "task.definition_of_done",
        "The task's definition of done",
        "- Tests added and passing",
    ),
    (
        "task.risks",
        "Risks found when the task was written",
        "Large reports may time out",
    ),
    (
        "task.pinned_notes",
        "Notes pinned on the task",
        "- Use the existing money formatter",
    ),
    ("task.type", "The task's type", "Feature"),
    ("task.priority", "The task's priority", "normal"),
    (
        "task.brief",
        "The whole task: every field above in one text",
        "SHOP-42: Add CSV export\nType: Feature. Priority: normal.\n\n(every filled field of the task)",
    ),
    ("project.name", "The project's name", "Shop"),
    ("workspace.name", "The workspace's name", "Backend"),
    (
        "workspace.path",
        "The task's worktree",
        "~/.tako/wt/SHOP-42/be",
    ),
    ("workspace.branch", "The task branch", "tako/shop-42"),
    (
        "workspace.base",
        "The commit the task branch started from",
        "4f1c2ab",
    ),
    (
        "workflow.stages",
        "Every stage, who runs it and how it stands",
        "1. Analyze (lead, orion) - done\n2. Build (developer, nova) <- you are here",
    ),
    (
        "workflow.others",
        "The task's other workspaces and how they stand",
        "- fe (Frontend): running, at build",
    ),
    ("stage.name", "This stage's name", "Build"),
    ("stage.attempt", "This stage's attempt number", "1"),
    (
        "stage.last_failure",
        "Why this stage failed last time",
        "The export test times out",
    ),
];

/// A name that only labels other text, so a paragraph with nothing else to show is left out.
#[must_use]
pub fn is_label(name: &str) -> bool {
    name.ends_with(".name")
        || name.ends_with(".agent")
        || name.starts_with("workspace.")
        || matches!(name, "task.key" | "stage.attempt")
}

fn output(key: &str, about: &str) -> Output {
    Output {
        key: key.to_owned(),
        about: about.to_owned(),
        required: false,
    }
}

/// What a stage passes on besides its summary: its own list, else what its type usually has.
#[must_use]
pub fn passes(stage: &Stage) -> Cow<'_, [Output]> {
    if let Some(own) = &stage.passes {
        return Cow::Borrowed(own);
    }
    Cow::Owned(match stage.stage_type {
        StageType::Analyze => vec![
            output("files", "Files to change"),
            output("must_not_break", "What must not break"),
        ],
        StageType::Plan => vec![
            output("steps", "Steps, in order"),
            output("tests", "Tests that prove each criterion"),
        ],
        StageType::GenerateTests => vec![output("tests", "Tests and how to run them")],
        StageType::Build | StageType::Fix => vec![
            output("changes", "What changed, by file"),
            output("how_to_test", "How to check it"),
        ],
        StageType::Test => vec![output("checked", "What was checked and how")],
        StageType::Review => vec![output("notes", "Points for the next stage")],
        StageType::Validate | StageType::HumanApproval | StageType::Custom => Vec::new(),
    })
}

/// The template's paragraphs: runs of lines with no blank line between them.
fn paragraphs(template: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for line in template.lines() {
        if line.trim().is_empty() {
            open = false;
        } else if let Some(last) = out.last_mut().filter(|_| open) {
            last.push('\n');
            last.push_str(line);
        } else {
            out.push(line.to_owned());
            open = true;
        }
    }
    out
}

/// Fills in a template. A paragraph whose placeholders are all empty is left out, heading and
/// all (one with only names and labels, as `label` says, stays), so a stage never reads an empty
/// section. A name `value` doesn't know counts as empty.
///
/// # Errors
///
/// An unclosed `{{`.
pub(super) fn render_by(
    template: &str,
    label: fn(&str) -> bool,
    mut value: impl FnMut(&str) -> Option<String>,
) -> Result<String, placeholder::Unclosed> {
    // The whole text first: an unclosed one may only show across paragraphs.
    placeholder::parse(template)?;
    let mut out: Vec<String> = Vec::new();
    for p in paragraphs(template) {
        let (mut text, mut content, mut filled) = (String::new(), false, false);
        for piece in placeholder::parse(&p)? {
            match piece {
                Piece::Text(t) => text.push_str(t),
                Piece::Var { name, .. } => {
                    let v = value(name).unwrap_or_default();
                    let v = v.trim();
                    if !label(name) {
                        content = true;
                        filled |= !v.is_empty();
                    }
                    text.push_str(v);
                }
            }
        }
        if filled || !content {
            out.push(text.trim_end().to_owned());
        }
    }
    Ok(out.join("\n\n"))
}

/// Reads a field list as you type it: `key: what to write; other!: ...`, where `!` makes one
/// required.
#[must_use]
pub fn parse_passes(text: &str) -> Vec<Output> {
    text.split(';')
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(|item| {
            let (key, about) = item.split_once(':').unwrap_or((item, ""));
            let key = key.trim();
            let (key, required) = key.strip_suffix('!').map_or((key, false), |k| (k, true));
            let key = key.trim().to_lowercase().replace([' ', '-'], "_");
            let about = match about.trim() {
                "" => key.replace('_', " "),
                a => a.to_owned(),
            };
            Output {
                key,
                about,
                required,
            }
        })
        .collect()
}

/// A field list as [`parse_passes`] reads it.
#[must_use]
pub fn passes_text(outputs: &[Output]) -> String {
    outputs
        .iter()
        .map(|o| {
            let must = if o.required { "!" } else { "" };
            format!("{}{must}: {}", o.key, o.about)
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Checks the fields a passing stage reported against what it passes on.
///
/// # Errors
///
/// A message for the agent: a field the stage doesn't have, or a required one left out.
pub fn check_passed(
    stage: &Stage,
    given: &std::collections::BTreeMap<String, String>,
    passed: bool,
) -> Result<(), String> {
    let outputs = passes(stage);
    if let Some(key) = given.keys().find(|k| !outputs.iter().any(|o| o.key == **k)) {
        let known: Vec<&str> = outputs.iter().map(|o| o.key.as_str()).collect();
        return Err(if known.is_empty() {
            format!("{} passes on only its summary, not {key:?}", stage.name)
        } else {
            format!(
                "{} doesn't pass on {key:?}; it has {}",
                stage.name,
                known.join(", ")
            )
        });
    }
    let missing: Vec<String> = outputs
        .iter()
        .filter(|o| o.required && given.get(&o.key).is_none_or(|v| v.trim().is_empty()))
        .map(|o| format!("--pass {}=\"{}\"", o.key, o.about))
        .collect();
    if passed && !missing.is_empty() {
        return Err(format!(
            "{} must also pass on: {}",
            stage.name,
            missing.join(" ")
        ));
    }
    Ok(())
}
