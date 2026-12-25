//! The inspector's fields: what a selected stage, group or edge shows, and how each value is
//! stepped or typed. Pure: it reads and changes a [`Graph`].

use std::collections::BTreeMap;

use tako_core::role;
use tako_core::workflow::edge::{self, TemplateKind};
use tako_core::workflow::handoff::{self, Output, START};
use tako_core::workflow::{
    Condition, END, EdgeKind, ExecutionMode, FailureAction, Graph, MAX_LOOP_ATTEMPTS,
    MAX_STAGE_RETRIES, Stage, StageType,
};

use super::model::Sel;
use crate::components::badge::status_label;

/// One field of the inspector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// A stage's or a group's name.
    Name,
    /// A stage's type: a built-in one or one of yours.
    Type,
    /// The role of a stage that stands alone, or of a group.
    Role,
    /// Whether a stage may ask anyone on the task.
    Open,
    /// What wraps an Open stage's questions.
    OpenTemplate,
    /// Whether a stage starts by itself.
    Mode,
    /// Whether a stage may be skipped.
    Optional,
    /// A stage's instructions.
    Instructions,
    /// A stage's success criteria.
    Criteria,
    /// A stage's retry limit.
    Retries,
    /// A stage's timeout.
    Timeout,
    /// What a failed optional stage does.
    OnFailure,
    /// What a stage passes on.
    Passes,
    /// An edge's kind.
    Kind,
    /// When an edge is taken.
    When,
    /// The named result an edge is taken on.
    ResultName,
    /// How often an edge may be taken.
    Tries,
    /// An edge's template.
    Template,
}

impl Field {
    /// Its label.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Type => "Type",
            Self::Role => "Role",
            Self::Open => "Open stage",
            Self::OpenTemplate => "Open message template",
            Self::Mode => "Starts",
            Self::Optional => "Optional",
            Self::Instructions => "Instructions",
            Self::Criteria => "Success criteria",
            Self::Retries => "Retry limit",
            Self::Timeout => "Timeout",
            Self::OnFailure => "On failure",
            Self::Passes => "Passes on",
            Self::Kind => "Kind",
            Self::When => "When",
            Self::ResultName => "Result",
            Self::Tries => "Maximum tries",
            Self::Template => "Template",
        }
    }

    /// Whether it is typed (else it is stepped).
    pub(crate) const fn text(self) -> bool {
        matches!(
            self,
            Self::Name
                | Self::OpenTemplate
                | Self::Instructions
                | Self::Criteria
                | Self::Passes
                | Self::ResultName
                | Self::Template
        )
    }

    /// Whether its text has several lines.
    pub(crate) const fn multiline(self) -> bool {
        matches!(
            self,
            Self::OpenTemplate | Self::Instructions | Self::Template
        )
    }

    /// Whether its text is a template with placeholders.
    pub(crate) const fn template(self) -> bool {
        matches!(self, Self::OpenTemplate | Self::Template)
    }
}

/// The roles and stage types a graph may name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lists {
    /// Role codes, built-in ones first.
    pub(crate) roles: Vec<String>,
    /// The codes of your stage types.
    pub(crate) kinds: Vec<String>,
    /// What a stage of each of your types passes on.
    pub(crate) passes: BTreeMap<String, Vec<Output>>,
}

/// A stage's type as the inspector lists it: a built-in one, or one of yours by code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A built-in type.
    Built(StageType),
    /// One of yours.
    Yours(String),
}

impl Kind {
    /// The type `s` has.
    pub(crate) fn of(s: &Stage) -> Self {
        match &s.kind {
            Some(code) if s.stage_type == StageType::Custom => Self::Yours(code.clone()),
            _ => Self::Built(s.stage_type),
        }
    }

    /// Its name.
    pub(crate) fn name(&self) -> String {
        match self {
            Self::Built(t) => status_label(t.as_str()),
            Self::Yours(code) => status_label(code),
        }
    }

    /// Makes `s` a stage of this type. What one of your types passes on is copied to the stage,
    /// so a published workflow is complete on its own; fields you typed yourself stay.
    pub(crate) fn set(&self, s: &mut Stage, lists: &Lists) {
        let of = |code: Option<&String>| {
            code.and_then(|k| lists.passes.get(k))
                .filter(|p| !p.is_empty())
                .cloned()
        };
        if s.passes.is_none() || s.passes == of(s.kind.as_ref()) {
            s.passes = match self {
                Self::Built(_) => None,
                Self::Yours(code) => of(Some(code)),
            };
        }
        match self {
            Self::Built(t) => {
                s.stage_type = *t;
                s.kind = None;
            }
            Self::Yours(code) => {
                s.stage_type = StageType::Custom;
                s.kind = Some(code.clone());
            }
        }
    }

    /// Every type on offer.
    pub(crate) fn all(lists: &Lists) -> Vec<Self> {
        StageType::ALL
            .iter()
            .copied()
            .map(Self::Built)
            .chain(lists.kinds.iter().cloned().map(Self::Yours))
            .collect()
    }
}

/// The fields of what is selected, in Tab order.
pub(crate) fn fields(g: &Graph, sel: &Sel) -> Vec<Field> {
    match sel {
        Sel::Stage(key) => {
            let Some(s) = g.stage(key) else {
                return Vec::new();
            };
            let mut out = vec![Field::Name, Field::Type];
            if g.group_of(key).is_none() {
                out.push(Field::Role);
            }
            out.push(Field::Open);
            if s.open {
                out.push(Field::OpenTemplate);
            }
            out.extend([
                Field::Mode,
                Field::Optional,
                Field::Instructions,
                Field::Criteria,
                Field::Retries,
                Field::Timeout,
                Field::OnFailure,
                Field::Passes,
            ]);
            out
        }
        Sel::Group(_) => vec![Field::Name, Field::Role],
        Sel::Edge(i) => {
            let Some(e) = g.edges.get(*i) else {
                return Vec::new();
            };
            let mut out = Vec::new();
            if e.kind != EdgeKind::Continue {
                if e.from != START && e.to != END {
                    out.push(Field::Kind);
                }
                if e.from != START {
                    out.push(Field::When);
                    if matches!(e.on, Condition::Result(_)) {
                        out.push(Field::ResultName);
                    }
                    out.push(Field::Tries);
                }
            }
            if e.to != END {
                out.push(Field::Template);
            }
            out
        }
    }
}

/// What kind of template `field` of `sel` is, and the node its placeholders are about.
pub(crate) fn template_of(g: &Graph, sel: &Sel, field: Field) -> Option<(TemplateKind, String)> {
    match (sel, field) {
        (Sel::Stage(key), Field::OpenTemplate) => Some((TemplateKind::Open, key.clone())),
        (Sel::Edge(i), Field::Template) => g
            .edges
            .get(*i)
            .map(|e| (TemplateKind::from(e.kind), e.from.clone())),
        _ => None,
    }
}

/// Tako's own template for `field` of `sel`.
pub(crate) fn built_in(g: &Graph, sel: &Sel, field: Field) -> Option<String> {
    match (sel, field) {
        (Sel::Stage(key), Field::OpenTemplate) => {
            Some(edge::default_template(g, TemplateKind::Open, key, key))
        }
        (Sel::Edge(i), Field::Template) => g
            .edges
            .get(*i)
            .map(|e| edge::default_template(g, e.kind.into(), &e.from, &e.to)),
        _ => None,
    }
}

fn when(on: &Condition) -> String {
    match on {
        Condition::Pass => "On pass".to_owned(),
        Condition::Fail => "On fail".to_owned(),
        Condition::Result(_) => "On result".to_owned(),
    }
}

/// The value a field shows.
pub(crate) fn shown(g: &Graph, sel: &Sel, f: Field) -> String {
    match sel {
        Sel::Stage(key) => g.stage(key).map_or_else(String::new, |s| match f {
            Field::Name => s.name.clone(),
            Field::Type => Kind::of(s).name(),
            Field::Role => s.role.as_deref().map(status_label).unwrap_or_default(),
            Field::Open => if s.open { "Yes" } else { "No" }.into(),
            Field::OpenTemplate => s.open_template.clone(),
            Field::Mode => match s.mode {
                ExecutionMode::Automatic => "Automatically".into(),
                ExecutionMode::Manual => "When you start it".into(),
            },
            Field::Optional => if s.optional { "Yes" } else { "No" }.into(),
            Field::Instructions => s.instructions.clone(),
            Field::Criteria => s.success_criteria.join("; "),
            Field::Retries => match s.max_retries {
                0 => "No retries".into(),
                1 => "1 retry".into(),
                n => format!("{n} retries"),
            },
            Field::Timeout => s
                .timeout_minutes
                .map_or_else(|| "None".into(), |m| format!("{m} min")),
            Field::OnFailure => match s.on_failure {
                FailureAction::Block => "Block the task".into(),
                FailureAction::Skip => "Skip and go on".into(),
            },
            Field::Passes => handoff::passes_text(&handoff::passes(s)),
            _ => String::new(),
        }),
        Sel::Group(key) => g.group(key).map_or_else(String::new, |x| match f {
            Field::Name => x.name.clone(),
            Field::Role => status_label(&x.role),
            _ => String::new(),
        }),
        Sel::Edge(i) => g.edges.get(*i).map_or_else(String::new, |e| match f {
            Field::Kind => e.kind.title().to_owned(),
            Field::When => when(&e.on),
            Field::ResultName => match &e.on {
                Condition::Result(name) => name.clone(),
                _ => String::new(),
            },
            Field::Tries => e
                .max_tries
                .map_or_else(|| "No limit".into(), |n| n.to_string()),
            Field::Template => e.template.clone(),
            _ => String::new(),
        }),
    }
}

/// `at` moved one place in a list of `n`, around the ends.
const fn turn(at: usize, n: usize, back: bool) -> usize {
    if n == 0 {
        0
    } else if back {
        (at + n - 1) % n
    } else {
        (at + 1) % n
    }
}

/// Gives the edge at `i` another kind; a template that was Tako's own follows the kind.
pub(crate) fn set_kind(g: &mut Graph, i: usize, kind: EdgeKind) {
    let Some(e) = g.edges.get(i).cloned() else {
        return;
    };
    if e.kind == kind || e.kind == EdgeKind::Continue || kind == EdgeKind::Continue {
        return;
    }
    let own = e.template.trim() != edge::default_template(g, e.kind.into(), &e.from, &e.to).trim();
    let template = edge::default_template(g, kind.into(), &e.from, &e.to);
    if let Some(e) = g.edges.get_mut(i) {
        e.kind = kind;
        if !own {
            e.template = template;
        }
    }
}

/// Makes the edge at `i` taken on `on`.
pub(crate) fn set_when(g: &mut Graph, i: usize, on: Condition) {
    if let Some(e) = g.edges.get_mut(i) {
        e.on = on;
    }
}

/// Gives a stage that stands alone, or a group, the role `role`.
pub(crate) fn set_role(g: &mut Graph, sel: &Sel, role: &str) {
    match sel {
        Sel::Stage(key) if g.group_of(key).is_none() => {
            if let Some(s) = g.stages.iter_mut().find(|s| s.key == *key) {
                s.role = Some(role.to_owned());
            }
        }
        Sel::Group(key) => {
            if let Some(x) = g.groups.iter_mut().find(|x| x.key == *key) {
                role.clone_into(&mut x.role);
            }
        }
        _ => {}
    }
}

/// Whether an agent whose own role is `own` can take a stage for `role`. The lead plans, so an
/// agent with either role does for the other, as takod picks them.
pub(crate) fn fits(role: &str, own: &str) -> bool {
    let leads = |r: &str| r == role::LEAD || r == role::PLANNER;
    own == role || (leads(role) && leads(own))
}

/// Switches a stage's Open on or off. Switching it on gives it Tako's own template when it
/// has none.
pub(crate) fn set_open(g: &mut Graph, key: &str, open: bool) {
    let template = edge::default_template(g, TemplateKind::Open, key, key);
    if let Some(s) = g.stages.iter_mut().find(|s| s.key == key) {
        s.open = open;
        if open && s.open_template.trim().is_empty() {
            s.open_template = template;
        }
    }
}

/// Steps a choice field one way.
pub(crate) fn step(g: &mut Graph, sel: &Sel, f: Field, back: bool, lists: &Lists) {
    match sel {
        Sel::Stage(key) => {
            match f {
                Field::Role => {
                    let now = g.stage(key).and_then(|s| s.role.clone());
                    let at = lists.roles.iter().position(|r| Some(r) == now.as_ref());
                    let next = at.map_or(0, |at| turn(at, lists.roles.len(), back));
                    if let Some(role) = lists.roles.get(next) {
                        set_role(g, sel, role);
                    }
                    return;
                }
                Field::Open => {
                    let open = g.stage(key).is_some_and(|s| s.open);
                    set_open(g, key, !open);
                    return;
                }
                _ => {}
            }
            let Some(s) = g.stages.iter_mut().find(|s| s.key == *key) else {
                return;
            };
            match f {
                Field::Type => {
                    let all = Kind::all(lists);
                    let at = all.iter().position(|k| *k == Kind::of(s)).unwrap_or(0);
                    if let Some(kind) = all.get(turn(at, all.len(), back)) {
                        kind.set(s, lists);
                    }
                }
                Field::Mode => {
                    s.mode = match s.mode {
                        ExecutionMode::Automatic => ExecutionMode::Manual,
                        ExecutionMode::Manual => ExecutionMode::Automatic,
                    };
                }
                Field::Optional => {
                    s.optional = !s.optional;
                    if !s.optional {
                        s.on_failure = FailureAction::Block;
                    }
                }
                Field::Retries => {
                    s.max_retries = if back {
                        s.max_retries.saturating_sub(1)
                    } else {
                        (s.max_retries + 1).min(MAX_STAGE_RETRIES)
                    };
                }
                Field::Timeout => {
                    let m = s.timeout_minutes.unwrap_or(0);
                    let next = if back { m.saturating_sub(15) } else { m + 15 };
                    s.timeout_minutes = (next > 0).then_some(next);
                }
                Field::OnFailure if s.optional => {
                    s.on_failure = match s.on_failure {
                        FailureAction::Block => FailureAction::Skip,
                        FailureAction::Skip => FailureAction::Block,
                    };
                }
                _ => {}
            }
        }
        Sel::Group(key) => {
            if f == Field::Role {
                let now = g.group(key).map(|x| x.role.clone());
                let at = lists.roles.iter().position(|r| Some(r) == now.as_ref());
                let next = at.map_or(0, |at| turn(at, lists.roles.len(), back));
                if let Some(role) = lists.roles.get(next) {
                    set_role(g, sel, role);
                }
            }
        }
        Sel::Edge(i) => {
            let Some(e) = g.edges.get(*i) else {
                return;
            };
            match f {
                Field::Kind => {
                    let kind = match e.kind {
                        EdgeKind::HandOff => EdgeKind::Collaborate,
                        EdgeKind::Collaborate => EdgeKind::HandOff,
                        EdgeKind::Continue => return,
                    };
                    set_kind(g, *i, kind);
                }
                Field::When => {
                    let all = [
                        Condition::Pass,
                        Condition::Fail,
                        Condition::Result("result".into()),
                    ];
                    let at = match e.on {
                        Condition::Pass => 0,
                        Condition::Fail => 1,
                        Condition::Result(_) => 2,
                    };
                    set_when(g, *i, all[turn(at, 3, back)].clone());
                }
                Field::Tries => {
                    let next = match (e.max_tries, back) {
                        (None, false) => Some(1),
                        (None, true) | (Some(1), true) => None,
                        (Some(n), false) => Some((n + 1).min(MAX_LOOP_ATTEMPTS)),
                        (Some(n), true) => Some(n - 1),
                    };
                    if let Some(e) = g.edges.get_mut(*i) {
                        e.max_tries = next;
                    }
                }
                _ => {}
            }
        }
    }
}

/// Writes typed text into a text field.
pub(crate) fn write(g: &mut Graph, sel: &Sel, f: Field, text: &str) {
    let text = text.trim();
    match sel {
        Sel::Stage(key) => {
            let Some(s) = g.stages.iter_mut().find(|s| s.key == *key) else {
                return;
            };
            match f {
                Field::Name if !text.is_empty() => text.clone_into(&mut s.name),
                Field::OpenTemplate => text.clone_into(&mut s.open_template),
                Field::Instructions => text.clone_into(&mut s.instructions),
                Field::Criteria => {
                    s.success_criteria = text
                        .split(';')
                        .map(str::trim)
                        .filter(|x| !x.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
                Field::Passes => {
                    // The type's own list stays the type's, so it follows a change of type.
                    s.passes = None;
                    let typed = handoff::parse_passes(text);
                    if *handoff::passes(s) != *typed {
                        s.passes = Some(typed);
                    }
                }
                _ => {}
            }
        }
        Sel::Group(key) => {
            if f == Field::Name
                && !text.is_empty()
                && let Some(x) = g.groups.iter_mut().find(|x| x.key == *key)
            {
                text.clone_into(&mut x.name);
            }
        }
        Sel::Edge(i) => {
            let Some(e) = g.edges.get_mut(*i) else {
                return;
            };
            match f {
                Field::ResultName if !text.is_empty() => {
                    e.on = Condition::Result(text.to_owned());
                }
                Field::Template => text.clone_into(&mut e.template),
                _ => {}
            }
        }
    }
}

/// What an edge is called: `Analyze → Build`, with the roles.
pub(crate) fn edge_title(g: &Graph, i: usize) -> String {
    let Some(e) = g.edges.get(i) else {
        return String::new();
    };
    let name = |key: &str| match key {
        START => "Start".to_owned(),
        END => "End".to_owned(),
        _ => {
            let role = if e.kind == EdgeKind::Continue {
                None
            } else {
                g.role_of(key)
            };
            match role {
                Some(role) => format!("{} ({})", g.node_name(key), status_label(role)),
                None => g
                    .stage(key)
                    .map_or_else(|| g.node_name(key), |s| s.name.clone()),
            }
        }
    };
    let arrow = match e.kind {
        EdgeKind::Collaborate => "↔",
        _ => "→",
    };
    format!("{} {arrow} {}", name(&e.from), name(&e.to))
}

/// What an edge says in a list: `on fail, 3 tries`.
pub(crate) fn edge_note(g: &Graph, i: usize) -> String {
    let Some(e) = g.edges.get(i) else {
        return String::new();
    };
    let mut out = match &e.on {
        Condition::Pass => "on pass".to_owned(),
        Condition::Fail => "on fail".to_owned(),
        Condition::Result(name) => format!("on {name}"),
    };
    match e.max_tries {
        Some(1) => out.push_str(", 1 try"),
        Some(n) => out.push_str(&format!(", {n} tries")),
        None => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use tako_core::workflow::Group;

    use super::*;

    fn staged(key: &str, name: &str, role: &str) -> Stage {
        let mut s = Stage::new(key, name, StageType::Build);
        s.role = Some(role.to_owned());
        s
    }

    fn graph() -> Graph {
        Graph::sequential(vec![
            staged("build", "Build", "developer"),
            staged("test", "Test", "tester"),
        ])
    }

    fn lists() -> Lists {
        Lists {
            roles: vec!["lead".into(), "developer".into(), "tester".into()],
            kinds: vec!["spike".into()],
            passes: BTreeMap::from([(
                "spike".into(),
                handoff::parse_passes("finding!: What you learned"),
            )]),
        }
    }

    #[test]
    fn the_fields_follow_what_is_selected() {
        let mut g = graph();
        let stage = Sel::Stage("build".into());
        let f = fields(&g, &stage);
        assert_eq!(f[..4], [Field::Name, Field::Type, Field::Role, Field::Open]);
        assert!(!f.contains(&Field::OpenTemplate));
        step(&mut g, &stage, Field::Open, false, &lists());
        assert!(fields(&g, &stage).contains(&Field::OpenTemplate));
        assert!(!g.stage("build").unwrap().open_template.is_empty());

        // The start edge has only its template, the end edge no template.
        assert_eq!(fields(&g, &Sel::Edge(0)), [Field::Template]);
        assert_eq!(
            fields(&g, &Sel::Edge(1)),
            [Field::Kind, Field::When, Field::Tries, Field::Template]
        );
        assert_eq!(fields(&g, &Sel::Edge(2)), [Field::When, Field::Tries]);
        set_when(&mut g, 1, Condition::Result("needs_fix".into()));
        assert!(fields(&g, &Sel::Edge(1)).contains(&Field::ResultName));

        // A grouped stage has no role of its own; its group has.
        for s in &mut g.stages {
            s.role = None;
        }
        g.groups.push(Group {
            key: "g".into(),
            name: "Group".into(),
            role: "developer".into(),
            stages: vec!["build".into(), "test".into()],
        });
        assert!(!fields(&g, &stage).contains(&Field::Role));
        assert_eq!(
            fields(&g, &Sel::Group("g".into())),
            [Field::Name, Field::Role]
        );
        assert!(fields(&g, &Sel::Stage("gone".into())).is_empty());
    }

    #[test]
    fn the_built_in_lead_does_for_a_lead_stage() {
        assert!(fits("lead", "planner") && fits("planner", "lead") && fits("tester", "tester"));
        assert!(!fits("lead", "developer") && !fits("tester", "planner"));
    }

    #[test]
    fn a_stage_steps_through_roles_and_types_of_yours() {
        let mut g = graph();
        let sel = Sel::Stage("build".into());
        step(&mut g, &sel, Field::Role, false, &lists());
        assert_eq!(g.stage("build").unwrap().role.as_deref(), Some("tester"));
        step(&mut g, &sel, Field::Role, false, &lists());
        assert_eq!(shown(&g, &sel, Field::Role), "Lead");
        // Back from the first built-in type is the last of yours.
        let first = Kind::all(&lists())[0].clone();
        let at = g.stages.iter().position(|s| s.key == "build").unwrap();
        first.set(&mut g.stages[at], &lists());
        step(&mut g, &sel, Field::Type, true, &lists());
        let s = g.stage("build").unwrap();
        assert_eq!(
            (s.stage_type, s.kind.as_deref()),
            (StageType::Custom, Some("spike"))
        );
        assert_eq!(shown(&g, &sel, Field::Type), "Spike");
        // The stage passes on what the type says, until it has another type.
        assert_eq!(shown(&g, &sel, Field::Passes), "finding!: What you learned");
        step(&mut g, &sel, Field::Type, false, &lists());
        assert_eq!(g.stage("build").unwrap().kind, None);
        assert_eq!(g.stage("build").unwrap().passes, None);
        // Fields you typed yourself stay.
        write(&mut g, &sel, Field::Passes, "mine: My own");
        Kind::Yours("spike".into()).set(&mut g.stages[at], &lists());
        assert_eq!(shown(&g, &sel, Field::Passes), "mine: My own");
        first.set(&mut g.stages[at], &lists());

        write(&mut g, &sel, Field::Name, "  Make it ");
        write(&mut g, &sel, Field::Criteria, "tests pass; no warnings;");
        let s = g.stage("build").unwrap();
        assert_eq!(s.name, "Make it");
        assert_eq!(s.success_criteria, ["tests pass", "no warnings"]);
        write(&mut g, &sel, Field::Name, " ");
        assert_eq!(g.stage("build").unwrap().name, "Make it");
    }

    #[test]
    fn an_edge_changes_kind_when_and_tries() {
        let mut g = graph();
        let sel = Sel::Edge(1);
        let own = g.edges[1].template.clone();
        step(&mut g, &sel, Field::Kind, false, &lists());
        assert_eq!(g.edges[1].kind, EdgeKind::Collaborate);
        assert_ne!(
            g.edges[1].template, own,
            "Tako's own template follows the kind"
        );
        write(&mut g, &sel, Field::Template, "Mine: {{prev.summary}}");
        step(&mut g, &sel, Field::Kind, false, &lists());
        assert_eq!(g.edges[1].kind, EdgeKind::HandOff);
        assert_eq!(g.edges[1].template, "Mine: {{prev.summary}}", "yours stays");
        assert_eq!(
            built_in(&g, &sel, Field::Template).unwrap(),
            edge::default_template(&g, TemplateKind::HandOff, "build", "test")
        );

        step(&mut g, &sel, Field::When, false, &lists());
        assert_eq!(shown(&g, &sel, Field::When), "On fail");
        step(&mut g, &sel, Field::When, false, &lists());
        write(&mut g, &sel, Field::ResultName, "needs_fix");
        assert_eq!(g.edges[1].on, Condition::Result("needs_fix".into()));
        assert_eq!(shown(&g, &sel, Field::ResultName), "needs_fix");

        assert_eq!(shown(&g, &sel, Field::Tries), "No limit");
        step(&mut g, &sel, Field::Tries, true, &lists());
        assert_eq!(g.edges[1].max_tries, None);
        step(&mut g, &sel, Field::Tries, false, &lists());
        step(&mut g, &sel, Field::Tries, false, &lists());
        assert_eq!(g.edges[1].max_tries, Some(2));
        assert_eq!(edge_note(&g, 1), "on needs_fix, 2 tries");
        step(&mut g, &sel, Field::Tries, true, &lists());
        step(&mut g, &sel, Field::Tries, true, &lists());
        assert_eq!(g.edges[1].max_tries, None);
        assert_eq!(edge_title(&g, 1), "Build (Developer) → Test (Tester)");
        assert_eq!(edge_title(&g, 0), "Start → Build (Developer)");
    }

    #[test]
    fn templates_know_their_kind_and_whose_placeholders_they_use() {
        let mut g = graph();
        assert_eq!(
            template_of(&g, &Sel::Edge(1), Field::Template),
            Some((TemplateKind::HandOff, "build".into()))
        );
        set_open(&mut g, "test", true);
        assert_eq!(
            template_of(&g, &Sel::Stage("test".into()), Field::OpenTemplate),
            Some((TemplateKind::Open, "test".into()))
        );
        assert_eq!(template_of(&g, &Sel::Edge(1), Field::Kind), None);
        // Switching Open off keeps the text for when it is switched on again.
        write(
            &mut g,
            &Sel::Stage("test".into()),
            Field::OpenTemplate,
            "Q: {{question}}",
        );
        set_open(&mut g, "test", false);
        set_open(&mut g, "test", true);
        assert_eq!(g.stage("test").unwrap().open_template, "Q: {{question}}");
    }
}
