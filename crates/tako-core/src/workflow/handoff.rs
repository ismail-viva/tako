//! What a stage receives when it starts and what it passes on when it ends.
//!
//! Every way into a stage is a [`Route`]: from the start of the workflow, or from the node that
//! ran before it. Each route has one template, your own ([`Handoff`]) or [`default_template`],
//! and the stage gets exactly what that template shows and nothing else about the task or the
//! other stages. Templates use placeholders ([`variables`]): fields of the task, what the stage
//! before said (`{{from.summary}}`) and what any other stage said (`{{stages.plan.steps}}`).
//!
//! What a stage passes on is its summary plus named fields ([`Output`]), its own or its type's
//! ([`passes`]); its agent fills them in with `tako stage done "..." --pass key="..."`.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use super::{Condition, GraphError, Stage, StageType, WorkflowGraph, is_key};
use crate::placeholder::{self, Piece};

/// Where the first stage's handoff comes from. Not a valid stage key, so it never clashes.
pub const START: &str = "@start";

/// Names `from.` and `stages.KEY.` already have, so no field can take them.
pub(super) const RESERVED: &[&str] =
    &["name", "agent", "summary", "failure", "artifacts", "result"];

/// Your own template for one route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handoff {
    /// The stage or group before, or [`START`].
    pub from: String,
    /// The stage that receives it.
    pub to: String,
    /// What it receives, with placeholders. Empty passes nothing.
    pub template: String,
}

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

/// One way into a stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    /// The stage or group before, or [`START`].
    pub from: String,
    /// The stage it leads to.
    pub to: String,
    /// When it is taken; empty for the start, and for a template no transition uses now.
    pub on: Vec<Condition>,
    /// The workflow takes it. False for a template left over from an earlier shape.
    pub used: bool,
}

/// A placeholder a route's template can use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variable {
    /// e.g. `from.summary`.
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

/// The stages of node `node`: a group's members, or the stage itself.
fn members<'g>(g: &'g WorkflowGraph, node: &str) -> Vec<&'g Stage> {
    g.stages
        .iter()
        .filter(|s| s.key == node || g.group_of(&s.key).is_some_and(|p| p.key == node))
        .collect()
}

/// The node `stage` runs in: its group, or itself.
#[must_use]
pub fn node_of<'g>(g: &'g WorkflowGraph, stage: &'g str) -> &'g str {
    g.group_of(stage).map_or(stage, |p| p.key.as_str())
}

/// The name of a stage, a group or the start, for people.
#[must_use]
pub fn node_name(g: &WorkflowGraph, node: &str) -> String {
    if node == START {
        return "Start".to_owned();
    }
    let names: Vec<&str> = members(g, node).iter().map(|s| s.name.as_str()).collect();
    if names.is_empty() {
        node.to_owned()
    } else {
        names.join(" + ")
    }
}

/// Every way into every stage, in stage order, then your templates no transition uses now.
#[must_use]
pub fn routes(g: &WorkflowGraph) -> Vec<Route> {
    let nodes = g.nodes();
    let mut out: Vec<Route> = Vec::new();
    for stage in &g.stages {
        let node = node_of(g, &stage.key);
        if nodes.first().is_some_and(|n| n == node) {
            out.push(Route {
                from: START.to_owned(),
                to: stage.key.clone(),
                on: Vec::new(),
                used: true,
            });
        }
        // A retry of the same stage is no route: it gets what it got, plus why it failed.
        for from in nodes.iter().filter(|n| *n != node) {
            let mut on = Vec::new();
            if g.next(from, &Condition::Pass).as_deref() == Some(node) {
                on.push(Condition::Pass);
            }
            on.extend(
                g.transitions
                    .iter()
                    .filter(|t| t.from == *from && t.to == node && t.on != Condition::Pass)
                    .map(|t| t.on.clone()),
            );
            if !on.is_empty() {
                out.push(Route {
                    from: from.clone(),
                    to: stage.key.clone(),
                    on,
                    used: true,
                });
            }
        }
    }
    for h in &g.handoffs {
        if !out.iter().any(|r| r.from == h.from && r.to == h.to) {
            out.push(Route {
                from: h.from.clone(),
                to: h.to.clone(),
                on: Vec::new(),
                used: false,
            });
        }
    }
    out
}

/// Every placeholder the template from `from` to a stage can use.
#[must_use]
pub fn variables(g: &WorkflowGraph, from: &str) -> Vec<Variable> {
    let var = |name: String, help: String, sample: String| Variable { name, help, sample };
    let mut out: Vec<Variable> = FIXED
        .iter()
        .map(|(n, h, s)| var((*n).to_owned(), (*h).to_owned(), (*s).to_owned()))
        .collect();
    let mut said = |prefix: &str, who: &str, stages: &[&Stage]| {
        for (name, help, sample) in [
            ("name", "name", who.to_owned()),
            ("agent", "agent", "Nova".to_owned()),
            ("summary", "summary", format!("What {who} did and decided")),
            (
                "failure",
                "reason for failing",
                format!("What {who} found wrong"),
            ),
            ("artifacts", "files and links", "docs/export.md".to_owned()),
            ("result", "named result", "needs_fix".to_owned()),
        ] {
            out.push(var(
                format!("{prefix}.{name}"),
                format!("{who}'s {help}"),
                sample,
            ));
        }
        for stage in stages {
            for o in passes(stage).iter() {
                let name = format!("{prefix}.{}", o.key);
                if !out.iter().any(|v| v.name == name) {
                    out.push(var(
                        name,
                        format!("{who}: {}", o.about),
                        format!("({})", o.about),
                    ));
                }
            }
        }
    };
    if from != START {
        said("from", &node_name(g, from), &members(g, from));
    }
    for stage in &g.stages {
        said(&format!("stages.{}", stage.key), &stage.name, &[stage]);
    }
    out
}

/// The stages whose words the default template adds to the one before: the stage's own
/// `inputs`. Anything else it needs, the stage before chooses to pass on.
fn sources<'g>(g: &'g WorkflowGraph, from: &str, to: &Stage) -> Vec<&'g Stage> {
    let nodes = g.nodes();
    let place = |k: &str| nodes.iter().position(|n| n == node_of(g, k));
    let mut out: Vec<&Stage> = g
        .stages
        .iter()
        .filter(|s| to.inputs.contains(&s.key))
        .collect();
    // An approval only says yes or no: what it approved comes along.
    if members(g, from)
        .iter()
        .any(|s| s.stage_type == StageType::HumanApproval)
        && let Some(before) = g
            .stages
            .iter()
            .rfind(|s| place(&s.key) < place(from) && s.stage_type != StageType::HumanApproval)
        && !out.iter().any(|s| s.key == before.key)
    {
        out.push(before);
    }
    out.retain(|s| node_of(g, &s.key) != from && s.key != to.key);
    out
}

/// A ready-made template you can pick for a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    /// The default: the goal, the criteria and what the agent before chose to pass on. The
    /// receiving agent asks for anything else.
    Collaboration,
    /// Every field of the task, and what the agent before passed on.
    WholeTask,
    /// Only what the agent before passed on.
    SummaryOnly,
}

impl Preset {
    /// Every preset, the default first.
    pub const ALL: [Self; 3] = [Self::Collaboration, Self::WholeTask, Self::SummaryOnly];

    /// Its name in the picker.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Collaboration => "Agent Collaboration",
            Self::WholeTask => "Whole task",
            Self::SummaryOnly => "Summary only",
        }
    }

    /// One line on what the stage receives.
    #[must_use]
    pub fn about(self) -> &'static str {
        match self {
            Self::Collaboration => {
                "The goal, the criteria and what the agent before chose to pass on. The agent \
                 asks the others for anything else."
            }
            Self::WholeTask => "Every field of the task, and what the agent before passed on.",
            Self::SummaryOnly => "Only what the agent before passed on.",
        }
    }
}

/// The preset a route's template is, or `None` for text of your own.
#[must_use]
pub fn preset_of(g: &WorkflowGraph, from: &str, to: &str) -> Option<Preset> {
    let (text, own) = template(g, from, to);
    if !own {
        return Some(Preset::Collaboration);
    }
    Preset::ALL
        .into_iter()
        .find(|p| preset_template(g, from, to, *p) == text.trim())
}

/// The template a route has until you pick another or write your own: Agent Collaboration.
/// Only the first agent of a workflow gets the whole task; every later stage gets the goal and
/// the criteria it is checked against, what the stage before chose to pass on, and the earlier
/// stages it names as inputs.
#[must_use]
pub fn default_template(g: &WorkflowGraph, from: &str, to: &str) -> String {
    preset_template(g, from, to, Preset::Collaboration)
}

/// The template `preset` gives the route from `from` to `to`.
#[must_use]
pub fn preset_template(g: &WorkflowGraph, from: &str, to: &str, preset: Preset) -> String {
    let Some(stage) = g.stages.iter().find(|s| s.key == to) else {
        return String::new();
    };
    let nodes = g.nodes();
    let place = |k: &str| nodes.iter().position(|n| n == node_of(g, k));
    let gate = stage.stage_type == StageType::HumanApproval;
    let first = from == START
        || (members(g, from)
            .iter()
            .all(|s| s.stage_type == StageType::HumanApproval)
            && !g
                .stages
                .iter()
                .any(|s| s.stage_type != StageType::HumanApproval && place(&s.key) < place(to)));
    let others = "The same task also runs in:\n{{workflow.others}}";
    let mut out: Vec<String> = Vec::new();
    if gate || preset == Preset::SummaryOnly {
        // A gate is yours and you know the task; the request names it.
    } else if first || preset == Preset::WholeTask {
        out.push("{{task.brief}}".into());
        out.push(others.into());
    } else {
        out.push("{{task.key}}: {{task.title}}".into());
        out.push("Goal:\n{{task.ask}}".into());
        out.push("Acceptance criteria:\n{{task.acceptance_criteria}}".into());
        out.push("Pinned notes:\n{{task.pinned_notes}}".into());
        match stage.stage_type {
            StageType::Review => {
                out.push(
                    "The work is on {{workspace.branch}}, since commit {{workspace.base}}.".into(),
                );
            }
            StageType::Validate => {
                out.push("Definition of done:\n{{task.definition_of_done}}".into());
                out.push(others.into());
            }
            _ => {}
        }
    }
    let mut said = |prefix: &str, stages: &[&Stage]| {
        out.push(format!(
            "From {{{{{prefix}.name}}}} ({{{{{prefix}.agent}}}}):\n{{{{{prefix}.summary}}}}"
        ));
        let mut seen: Vec<String> = Vec::new();
        for o in stages.iter().flat_map(|s| passes(s).into_owned()) {
            if !seen.contains(&o.key) {
                out.push(format!("{}:\n{{{{{prefix}.{}}}}}", o.about, o.key));
                seen.push(o.key);
            }
        }
        out.push(format!("Files and links: {{{{{prefix}.artifacts}}}}"));
    };
    for s in sources(g, from, stage) {
        said(&format!("stages.{}", s.key), &[s]);
    }
    if from != START {
        let before = members(g, from);
        said("from", &before);
        // A stage that can only be left by passing has no failure to hand over.
        let can_fail = before
            .iter()
            .any(|s| s.on_failure == super::FailureAction::Skip)
            || g.transitions
                .iter()
                .any(|t| t.from == from && t.to == node_of(g, to) && t.on != Condition::Pass);
        if can_fail {
            out.push(
                "{{from.name}} failed, and that is why you are here:\n{{from.failure}}".to_owned(),
            );
        }
    }
    if !gate {
        out.push("Your last attempt failed:\n{{stage.last_failure}}".into());
    }
    out.join("\n\n")
}

/// The template a route uses, and whether it is your own.
#[must_use]
pub fn template<'g>(g: &'g WorkflowGraph, from: &str, to: &str) -> (Cow<'g, str>, bool) {
    match g.handoffs.iter().find(|h| h.from == from && h.to == to) {
        Some(h) => (Cow::Borrowed(&h.template), true),
        None => (Cow::Owned(default_template(g, from, to)), false),
    }
}

/// Checks a template for a route from `from` and answers the placeholders it uses, in order of
/// first use.
///
/// # Errors
///
/// An unclosed `{{`, or a name the workflow doesn't have there.
pub fn check<'t>(g: &WorkflowGraph, from: &str, template: &'t str) -> Result<Vec<&'t str>, String> {
    let known = variables(g, from);
    let mut used = Vec::new();
    for piece in placeholder::parse(template).map_err(|e| e.to_string())? {
        if let Piece::Var { name, .. } = piece {
            if !known.iter().any(|v| v.name == name) {
                return Err(format!("{{{{{name}}}}} is not something it can receive"));
            }
            if !used.contains(&name) {
                used.push(name);
            }
        }
    }
    Ok(used)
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
/// all (one with only names and labels stays), so a stage never reads an empty section. A name
/// `value` doesn't know counts as empty.
///
/// # Errors
///
/// An unclosed `{{`.
pub fn render(
    template: &str,
    value: impl FnMut(&str) -> Option<String>,
) -> Result<String, placeholder::Unclosed> {
    render_by(template, is_label, value)
}

/// [`render`], with `label` saying which placeholders are names and labels.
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

/// The template as a stage would read it, with sample values.
///
/// # Errors
///
/// As [`check`].
pub fn preview(g: &WorkflowGraph, from: &str, template: &str) -> Result<String, String> {
    check(g, from, template)?;
    let known = variables(g, from);
    render(template, |name| {
        known
            .iter()
            .find(|v| v.name == name)
            .map(|v| v.sample.clone())
    })
    .map_err(|e| e.to_string())
}

/// Adds placeholder `v` to `template` as its own paragraph, or takes out every paragraph that
/// shows nothing else. `None` when it shares a paragraph with other placeholders, which only an
/// edit of the text can take apart.
#[must_use]
pub fn toggle(template: &str, v: &Variable) -> Option<String> {
    let vars = |p: &str| -> Vec<String> {
        placeholder::parse(p)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|x| match x {
                Piece::Var { name, .. } => Some(name.to_owned()),
                Piece::Text(_) => None,
            })
            .collect()
    };
    let mut all = paragraphs(template);
    if !all.iter().any(|p| vars(p).contains(&v.name)) {
        all.push(format!("{}:\n{{{{{}}}}}", v.help, v.name));
        return Some(all.join("\n\n"));
    }
    let shared = all.iter().any(|p| {
        let names = vars(p);
        names.contains(&v.name) && names.iter().any(|n| *n != v.name && !is_label(n))
    });
    if shared {
        return None;
    }
    all.retain(|p| !vars(p).contains(&v.name));
    Some(all.join("\n\n"))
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

impl WorkflowGraph {
    pub(super) fn check_handoffs(&self, errors: &mut Vec<GraphError>) {
        for stage in &self.stages {
            let mut seen: Vec<&str> = Vec::new();
            for o in stage.passes.iter().flatten() {
                if !is_key(&o.key) || RESERVED.contains(&o.key.as_str()) {
                    errors.push(GraphError::BadOutput {
                        stage: stage.key.clone(),
                        key: o.key.clone(),
                    });
                } else if seen.contains(&o.key.as_str()) {
                    errors.push(GraphError::DuplicateOutput {
                        stage: stage.key.clone(),
                        key: o.key.clone(),
                    });
                }
                seen.push(&o.key);
            }
        }
        for (i, h) in self.handoffs.iter().enumerate() {
            let missing = if h.from != START && !self.has_node(&h.from) {
                Some(&h.from)
            } else if !self.has_stage(&h.to) {
                Some(&h.to)
            } else {
                None
            };
            if let Some(key) = missing {
                errors.push(GraphError::UnknownKey {
                    place: "handoff".to_owned(),
                    key: key.clone(),
                });
                continue;
            }
            if self.handoffs[..i]
                .iter()
                .any(|o| o.from == h.from && o.to == h.to)
            {
                errors.push(GraphError::DuplicateHandoff {
                    from: h.from.clone(),
                    to: h.to.clone(),
                });
            }
            if let Err(message) = check(self, &h.from, &h.template) {
                errors.push(GraphError::BadHandoff {
                    from: node_name(self, &h.from),
                    to: node_name(self, &h.to),
                    message,
                });
            }
        }
    }
}
