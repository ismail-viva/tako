//! Edge templates: the text a stage reads when work arrives over an edge, and the text that
//! wraps a question an Open stage sends.
//!
//! Every template kind has its own set of placeholders ([`variables`]), which the editor offers
//! as you type `{{` and publishing checks ([`check`]), and a built-in template
//! ([`default_template`]) so a new edge works at once.

use super::doc::{EdgeKind, Graph};
use super::handoff::{self, FIXED, START, Variable, passes};
use super::{Condition, Stage, StageType};
use crate::placeholder::{self, Piece};

/// What a template is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TemplateKind {
    /// What the next stage receives.
    HandOff,
    /// What is handed over, and that both sides may ask each other.
    Collaborate,
    /// The short next-step note inside a group.
    Continue,
    /// What wraps a question an Open stage sends to anyone on the task.
    Open,
}

impl From<EdgeKind> for TemplateKind {
    fn from(kind: EdgeKind) -> Self {
        match kind {
            EdgeKind::HandOff => Self::HandOff,
            EdgeKind::Collaborate => Self::Collaborate,
            EdgeKind::Continue => Self::Continue,
        }
    }
}

/// Placeholders that are names and labels: a paragraph with nothing else filled in is left out.
fn is_label(name: &str) -> bool {
    handoff::is_label(name)
        || name.starts_with("to.")
        || name.starts_with("agent.")
        || name.starts_with("next.")
        || name == "prev.stage"
}

fn var(name: &str, help: &str, sample: &str) -> Variable {
    Variable {
        name: name.to_owned(),
        help: help.to_owned(),
        sample: sample.to_owned(),
    }
}

/// What a stage or group said, under `prefix` (`prev` or `stages.KEY`).
fn said(out: &mut Vec<Variable>, prefix: &str, who: &str, stages: &[&Stage], name: &str) {
    for (field, help, sample) in [
        (name, "name", who.to_owned()),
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
            &format!("{prefix}.{field}"),
            &format!("{who}'s {help}"),
            &sample,
        ));
    }
    for stage in stages {
        for o in passes(stage).iter() {
            let name = format!("{prefix}.{}", o.key);
            if !out.iter().any(|v| v.name == name) {
                out.push(var(
                    &name,
                    &format!("{who}: {}", o.about),
                    &format!("({})", o.about),
                ));
            }
        }
    }
}

/// Every placeholder a template of `kind` can use. `from` is the node the edge leaves (or
/// [`START`]); for [`TemplateKind::Open`] it is the Open stage.
#[must_use]
pub fn variables(g: &Graph, kind: TemplateKind, from: &str) -> Vec<Variable> {
    let mut out: Vec<Variable> = FIXED.iter().map(|(n, h, s)| var(n, h, s)).collect();
    let team = "- Nova (developer, @nova) in Backend\n- Vega (tester, @vega) in Backend";
    if kind == TemplateKind::Open {
        out.extend([
            var(
                "question",
                "What the stage asks",
                "Which API version does the app call?",
            ),
            var("agent.name", "The agent asking", "Orion"),
            var("agent.handle", "The handle of the agent asking", "@orion"),
            var("agent.role", "The role of the agent asking", "reviewer"),
            var("to.agent", "The agent asked", "Nova"),
            var("to.handle", "The handle of the agent asked", "@nova"),
            var("to.role", "The role of the agent asked", "developer"),
            var(
                "to.workspace",
                "The workspace of the agent asked",
                "Frontend",
            ),
        ]);
    } else {
        out.extend([
            var("agent.name", "The agent receiving this", "Nova"),
            var("agent.handle", "Its handle", "@nova"),
            var("agent.role", "Its role", "developer"),
            var("next.stage", "The stage or group the edge enters", "Test"),
            var("next.agent", "The agent that runs it", "Vega"),
        ]);
        if from != START {
            said(
                &mut out,
                "prev",
                &g.node_name(from),
                &g.members(from),
                "stage",
            );
        }
    }
    out.extend([
        var(
            "team.workspace",
            "Every agent on this task in this workspace: role, handle, workspace",
            team,
        ),
        var(
            "team.full",
            "Every agent on this task in all its workspaces: role, handle, workspace",
            &format!("{team}\n- Lyra (developer, @lyra) in Frontend"),
        ),
    ]);
    for stage in &g.stages {
        said(
            &mut out,
            &format!("stages.{}", stage.key),
            &stage.name,
            &[stage],
            "name",
        );
    }
    out
}

/// The paragraphs for what `stages` said, under `prefix`.
fn heard(out: &mut Vec<String>, prefix: &str, name: &str, stages: &[&Stage]) {
    out.push(format!(
        "From {{{{{prefix}.{name}}}}} ({{{{{prefix}.agent}}}}):\n{{{{{prefix}.summary}}}}"
    ));
    let mut seen: Vec<String> = Vec::new();
    for o in stages.iter().flat_map(|s| passes(s).into_owned()) {
        if !seen.contains(&o.key) {
            out.push(format!("{}:\n{{{{{prefix}.{}}}}}", o.about, o.key));
            seen.push(o.key);
        }
    }
    out.push(format!("Files and links: {{{{{prefix}.artifacts}}}}"));
}

/// The stages whose words the built-in template from `from` to `to` adds to the node before:
/// the receiving stage's own `inputs`, and what an approval in front of it approved. A way back
/// after a failure brings only the failure: its agent has read the rest.
fn sources<'g>(g: &'g Graph, from: &str, to: &str) -> Vec<&'g Stage> {
    let back = g
        .flow()
        .any(|e| e.from == from && e.to == to && e.on == Condition::Fail);
    let Some(stage) = g.first_stage(to).filter(|_| !back) else {
        return Vec::new();
    };
    let gate = |node: &str| {
        g.first_stage(node)
            .is_some_and(|s| s.stage_type == StageType::HumanApproval)
    };
    let mut keys: Vec<&str> = stage.inputs.iter().map(String::as_str).collect();
    if gate(from) {
        // An approval only says yes or no.
        let before = g
            .flow()
            .find(|e| e.to == from && e.on == Condition::Pass && !gate(&e.from));
        if let Some(e) = before {
            keys.extend(g.members(&e.from).iter().map(|s| s.key.as_str()));
        }
    }
    g.stages
        .iter()
        .filter(|s| keys.contains(&s.key.as_str()))
        .filter(|s| g.node_of(&s.key) != from && g.node_of(&s.key) != to)
        .collect()
}

/// A template with what the stages before `stage` in its group passed on: for an agent that goes
/// on inside a group without having run them.
#[must_use]
pub fn earlier_in_group(g: &Graph, stage: &str) -> String {
    let mut out = Vec::new();
    for key in g
        .group_of(stage)
        .iter()
        .flat_map(|group| group.stages.iter().take_while(|k| *k != stage))
    {
        if let Some(s) = g.stage(key) {
            heard(&mut out, &format!("stages.{key}"), "name", &[s]);
        }
    }
    out.join("\n\n")
}

/// What a stage of this type needs besides the goal and the criteria.
fn needs(kind: StageType) -> Vec<String> {
    match kind {
        StageType::Review => {
            vec!["The work is on {{workspace.branch}}, since commit {{workspace.base}}.".into()]
        }
        StageType::Validate => vec![
            "Definition of done:\n{{task.definition_of_done}}".into(),
            "The same task also runs in:\n{{workflow.others}}".into(),
        ],
        _ => Vec::new(),
    }
}

/// The built-in template for a template of `kind` from `from` to `to`. Only the first stage of a
/// workflow gets the whole task; a later one gets the goal, the criteria it is checked against,
/// what its type needs, what the node before chose to pass on and what the stages it names as
/// inputs said. A paragraph with nothing to say is left out when the text is rendered, so one
/// template serves a first try, a retry and a way back.
#[must_use]
pub fn default_template(g: &Graph, kind: TemplateKind, from: &str, to: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    match kind {
        TemplateKind::Open => {
            out.push(
                "{{agent.name}} ({{agent.role}}, {{agent.handle}}) asks you, {{to.agent}}:".into(),
            );
            out.push("{{question}}".into());
            out.push(
                "Answer what is asked; you may reply even if you could not ask them yourself."
                    .into(),
            );
            out.push("Everyone on {{task.key}}:\n{{team.full}}".into());
            return out.join("\n\n");
        }
        TemplateKind::Continue => {
            out.push("Go on with {{stage.name}}, in this same session.".into());
            if let Some(stage) = g.stage(to) {
                out.extend(needs(stage.stage_type));
            }
            out.push("Your last attempt failed:\n{{stage.last_failure}}".into());
            return out.join("\n\n");
        }
        TemplateKind::HandOff | TemplateKind::Collaborate => {}
    }
    let type_of = |node: &str| g.first_stage(node).map(|s| s.stage_type);
    let gate = type_of(to) == Some(StageType::HumanApproval);
    // The first agent to work on the task: only you, if anyone, came before it.
    let first = from == START
        || (type_of(from) == Some(StageType::HumanApproval) && g.start() == Some(from));
    if gate {
        // A gate is yours and you know the task; the request names it. With nothing before
        // it there is nothing else to say, and every edge needs a template.
        if from == START {
            out.push("{{task.key}}: {{task.title}}".into());
        }
    } else if first {
        out.push("{{task.brief}}".into());
        out.push("The same task also runs in:\n{{workflow.others}}".into());
    } else {
        out.push("{{task.key}}: {{task.title}}".into());
        out.push("Goal:\n{{task.ask}}".into());
        out.push("Acceptance criteria:\n{{task.acceptance_criteria}}".into());
        out.push("Pinned notes:\n{{task.pinned_notes}}".into());
        out.extend(type_of(to).map(needs).unwrap_or_default());
    }
    for stage in sources(g, from, to) {
        heard(&mut out, &format!("stages.{}", stage.key), "name", &[stage]);
    }
    if from != START {
        heard(&mut out, "prev", "stage", &g.members(from));
        out.push("{{prev.stage}} failed, and that is why you are here:\n{{prev.failure}}".into());
    }
    if kind == TemplateKind::Collaborate {
        out.push(
            "You and {{prev.agent}} may ask each other about this work while it is open.".into(),
        );
    }
    if !gate {
        out.push("Your last attempt failed:\n{{stage.last_failure}}".into());
    }
    out.join("\n\n")
}

/// Checks a template of `kind` and answers the placeholders it uses, in order of first use.
///
/// # Errors
///
/// An unclosed `{{`, or a placeholder the kind doesn't have, with the nearest one that it has.
pub fn check<'t>(
    g: &Graph,
    kind: TemplateKind,
    from: &str,
    template: &'t str,
) -> Result<Vec<&'t str>, String> {
    let known = variables(g, kind, from);
    let mut used = Vec::new();
    for piece in placeholder::parse(template).map_err(|e| e.to_string())? {
        if let Piece::Var { name, .. } = piece {
            if !known.iter().any(|v| v.name == name) {
                let hint = placeholder::nearest(name, known.iter().map(|v| v.name.as_str()))
                    .map_or_else(String::new, |n| format!(" (did you mean {{{{{n}}}}}?)"));
                return Err(format!(
                    "{{{{{name}}}}} is not something this template can use{hint}"
                ));
            }
            if !used.contains(&name) {
                used.push(name);
            }
        }
    }
    Ok(used)
}

/// Fills in a template: a paragraph whose placeholders are all
/// empty is left out, heading and all.
///
/// # Errors
///
/// An unclosed `{{`.
pub fn render(
    template: &str,
    value: impl FnMut(&str) -> Option<String>,
) -> Result<String, placeholder::Unclosed> {
    handoff::render_by(template, is_label, value)
}

/// The template as its receiver would read it, with sample values.
///
/// # Errors
///
/// As [`check`].
pub fn preview(
    g: &Graph,
    kind: TemplateKind,
    from: &str,
    template: &str,
) -> Result<String, String> {
    check(g, kind, from, template)?;
    let known = variables(g, kind, from);
    render(template, |name| {
        known
            .iter()
            .find(|v| v.name == name)
            .map(|v| v.sample.clone())
    })
    .map_err(|e| e.to_string())
}
