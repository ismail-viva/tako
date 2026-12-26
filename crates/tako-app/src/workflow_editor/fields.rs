//! The inspector's fields: what a selected stage, group or edge shows, and how each value is
//! stepped or typed. Pure: it reads and changes a [`Graph`].

use std::collections::BTreeMap;

use tako_core::role;
use tako_core::workflow::edge::{self, TemplateKind};
use tako_core::workflow::handoff::{self, Output, START};
use tako_core::workflow::{
    Condition, END, Edge, EdgeKind, ExecutionMode, FailureAction, Graph, MAX_LOOP_ATTEMPTS,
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
    /// What a stage or a group gets: the text of the edge its work arrives on.
    Gets,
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
            Self::Role => "Who does it",
            Self::Open => "Can ask",
            Self::OpenTemplate => "How it asks",
            Self::Mode => "Starts",
            Self::Optional => "Can be skipped",
            Self::Instructions => "What it does",
            Self::Criteria => "Done when",
            Self::Retries => "Retries",
            Self::Timeout => "Time limit",
            Self::OnFailure => "If it fails",
            Self::Gets => "What it gets",
            Self::Passes => "What it passes on",
            Self::Kind => "While working",
            Self::When => "When",
            Self::ResultName => "Result",
            Self::Tries => "How often",
            Self::Template => "What it gets",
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
                | Self::Gets
                | Self::Passes
                | Self::ResultName
                | Self::Template
        )
    }

    /// Whether its text has several lines.
    pub(crate) const fn multiline(self) -> bool {
        matches!(
            self,
            Self::OpenTemplate | Self::Instructions | Self::Gets | Self::Template
        )
    }

    /// Whether its text is a template with placeholders.
    pub(crate) const fn template(self) -> bool {
        matches!(self, Self::OpenTemplate | Self::Gets | Self::Template)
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
            Self::Built(t) => t.title().to_owned(),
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
        // Only you approve: an approval has no agent and waits for you.
        let gate = |t: StageType| t == StageType::HumanApproval;
        let was = gate(s.stage_type);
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
        if gate(s.stage_type) {
            s.role = None;
            s.mode = ExecutionMode::Manual;
        } else if was {
            s.role = Some(role_for(s.stage_type).to_owned());
            s.mode = ExecutionMode::Automatic;
        }
    }

    /// A stage's name and role when it is added as one of this type; no role is you.
    pub(crate) fn who(&self) -> Option<&'static str> {
        match self {
            Self::Built(StageType::HumanApproval) => None,
            Self::Built(t) => Some(role_for(*t)),
            Self::Yours(_) => Some(role::DEVELOPER),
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

/// The role that usually does a stage of this type.
const fn role_for(t: StageType) -> &'static str {
    match t {
        StageType::Analyze | StageType::Plan => role::LEAD,
        StageType::GenerateTests | StageType::Test | StageType::Validate => role::TESTER,
        StageType::Review => role::REVIEWER,
        StageType::Build | StageType::Fix | StageType::HumanApproval | StageType::Custom => {
            role::DEVELOPER
        }
    }
}

/// The edge the work of a stage or a group arrives on: the one from the stage before it in its
/// group, else the one taken when the node before passes, else any other into it.
pub(crate) fn arrives(g: &Graph, key: &str) -> Option<usize> {
    let find = |f: &dyn Fn(&Edge) -> bool| g.edges.iter().position(f);
    let inner = find(&|e| e.kind == EdgeKind::Continue && e.to == key);
    let node = g.node_of(key);
    let order = g.nodes();
    let place = |k: &str| order.iter().position(|n| *n == k);
    let into = |e: &Edge| e.kind != EdgeKind::Continue && e.to == node;
    let before = |e: &Edge| e.from == START || place(&e.from) < place(node);
    inner
        .or_else(|| find(&|e| into(e) && e.on == Condition::Pass && before(e)))
        .or_else(|| find(&|e| into(e) && before(e)))
        .or_else(|| find(&into))
}

/// The edge whose template `field` of `sel` is.
fn edge_of(g: &Graph, sel: &Sel, field: Field) -> Option<usize> {
    match (sel, field) {
        (Sel::Stage(key) | Sel::Group(key), Field::Gets) => arrives(g, key),
        (Sel::Edge(i), Field::Template) => Some(*i),
        _ => None,
    }
}

/// The fields of what is selected, in Tab order.
pub(crate) fn fields(g: &Graph, sel: &Sel) -> Vec<Field> {
    match sel {
        Sel::Stage(key) => {
            let Some(s) = g.stage(key) else {
                return Vec::new();
            };
            let gate = s.stage_type == StageType::HumanApproval;
            let mut out = vec![Field::Name];
            if !gate && g.group_of(key).is_none() {
                out.push(Field::Role);
            }
            out.extend([Field::Type, Field::Instructions]);
            if arrives(g, key).is_some() {
                out.push(Field::Gets);
            }
            out.push(Field::Passes);
            if !gate {
                out.push(Field::Mode);
            }
            out.push(Field::Optional);
            if !gate {
                out.push(Field::Open);
                if s.open {
                    out.push(Field::OpenTemplate);
                }
            }
            out.extend([
                Field::Retries,
                Field::Timeout,
                Field::Criteria,
                Field::OnFailure,
            ]);
            out
        }
        Sel::Group(key) => {
            let mut out = vec![Field::Name, Field::Role];
            if arrives(g, key).is_some() {
                out.push(Field::Gets);
            }
            out
        }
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
    if let (Sel::Stage(key), Field::OpenTemplate) = (sel, field) {
        return Some((TemplateKind::Open, key.clone()));
    }
    let e = g.edges.get(edge_of(g, sel, field)?)?;
    Some((e.kind.into(), e.from.clone()))
}

/// Tako's own template for `field` of `sel`.
pub(crate) fn built_in(g: &Graph, sel: &Sel, field: Field) -> Option<String> {
    if let (Sel::Stage(key), Field::OpenTemplate) = (sel, field) {
        return Some(edge::default_template(g, TemplateKind::Open, key, key));
    }
    let e = g.edges.get(edge_of(g, sel, field)?)?;
    Some(edge::default_template(g, e.kind.into(), &e.from, &e.to))
}

/// When an edge is taken, after the stage or group it leaves.
fn when(g: &Graph, e: &Edge) -> String {
    let name = g.node_name(&e.from);
    match &e.on {
        Condition::Pass => format!("{name} passes"),
        Condition::Fail => format!("{name} fails"),
        Condition::Result(_) => format!("{name} says a result"),
    }
}

/// The value a field shows.
pub(crate) fn shown(g: &Graph, sel: &Sel, f: Field) -> String {
    if let Some(e) = edge_of(g, sel, f).and_then(|i| g.edges.get(i)) {
        return e.template.clone();
    }
    match sel {
        Sel::Stage(key) => g.stage(key).map_or_else(String::new, |s| match f {
            Field::Name => s.name.clone(),
            Field::Type => Kind::of(s).name(),
            Field::Role => s.role.as_deref().map(status_label).unwrap_or_default(),
            Field::Open => if s.open {
                "anyone on the task"
            } else {
                "who it works with"
            }
            .into(),
            Field::OpenTemplate => s.open_template.clone(),
            Field::Mode => match s.mode {
                ExecutionMode::Automatic => "by itself".into(),
                ExecutionMode::Manual => "when you start it".into(),
            },
            Field::Optional => if s.optional { "yes" } else { "no" }.into(),
            Field::Instructions => s.instructions.clone(),
            Field::Criteria => s.success_criteria.join("; "),
            Field::Retries => match s.max_retries {
                0 => "none".into(),
                n => n.to_string(),
            },
            Field::Timeout => minutes(s.timeout_minutes),
            Field::OnFailure => match s.on_failure {
                FailureAction::Block => "stop and ask me".into(),
                FailureAction::Skip => "skip it and go on".into(),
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
            Field::Kind => match e.kind {
                EdgeKind::Collaborate => "Can ask each other",
                EdgeKind::HandOff | EdgeKind::Continue => "Only hand over",
            }
            .to_owned(),
            Field::When => when(g, e),
            Field::ResultName => match &e.on {
                Condition::Result(name) => name.clone(),
                _ => String::new(),
            },
            Field::Tries => tries(e.max_tries),
            _ => String::new(),
        }),
    }
}

fn minutes(m: Option<u32>) -> String {
    m.map_or_else(|| "none".into(), |m| format!("{m} min"))
}

fn tries(n: Option<u32>) -> String {
    match n {
        None => "no limit".into(),
        Some(1) => "once".into(),
        Some(n) => format!("up to {n} times"),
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

/// What a time limit steps by, and the longest one on offer, in minutes.
const LIMIT: (u32, u32) = (15, 240);

/// What a choice field can be, as its list shows it, and the one it is now.
pub(crate) fn choices(g: &Graph, sel: &Sel, f: Field, lists: &Lists) -> (Vec<String>, usize) {
    let labels: Vec<String> = match f {
        Field::Role => role_codes(g, sel, lists)
            .iter()
            .map(|r| status_label(r))
            .collect(),
        Field::Type => Kind::all(lists).iter().map(Kind::name).collect(),
        Field::Retries => std::iter::once("none".to_owned())
            .chain((1..=MAX_STAGE_RETRIES).map(|n| n.to_string()))
            .collect(),
        Field::Timeout => limits(g, sel).into_iter().map(minutes).collect(),
        Field::Tries => tries_on_offer().into_iter().map(tries).collect(),
        // The rest are few: each as it reads once it is chosen.
        Field::Mode | Field::Optional | Field::Open | Field::OnFailure | Field::Kind => {
            (0..2).map(|i| chosen(g, sel, f, i, lists)).collect()
        }
        Field::When => (0..3).map(|i| chosen(g, sel, f, i, lists)).collect(),
        _ => Vec::new(),
    };
    let now = shown(g, sel, f);
    let at = labels.iter().position(|l| *l == now).unwrap_or(0);
    (labels, at)
}

/// How `f` reads once its choice number `i` is taken.
fn chosen(g: &Graph, sel: &Sel, f: Field, i: usize, lists: &Lists) -> String {
    let mut g = g.clone();
    choose(&mut g, sel, f, i, lists);
    shown(&g, sel, f)
}

/// The roles on offer, with the one it has when that is no longer one of them.
fn role_codes(g: &Graph, sel: &Sel, lists: &Lists) -> Vec<String> {
    let mut out = lists.roles.clone();
    let now = match sel {
        Sel::Stage(key) => g.stage(key).and_then(|s| s.role.clone()),
        Sel::Group(key) => g.group(key).map(|x| x.role.clone()),
        Sel::Edge(_) => None,
    };
    if let Some(now) = now.filter(|r| !r.is_empty() && !out.contains(r)) {
        out.push(now);
    }
    out
}

/// The time limits on offer, with the one the stage has.
fn limits(g: &Graph, sel: &Sel) -> Vec<Option<u32>> {
    let mut out: Vec<Option<u32>> = std::iter::once(None)
        .chain((1..=LIMIT.1 / LIMIT.0).map(|n| Some(n * LIMIT.0)))
        .collect();
    if let Sel::Stage(key) = sel
        && let Some(now) = g.stage(key).map(|s| s.timeout_minutes)
        && !out.contains(&now)
    {
        out.push(now);
        out.sort_unstable();
    }
    out
}

fn tries_on_offer() -> Vec<Option<u32>> {
    std::iter::once(None)
        .chain((1..=MAX_LOOP_ATTEMPTS).map(Some))
        .collect()
}

/// Gives a choice field the choice number `i` of [`choices`].
pub(crate) fn choose(g: &mut Graph, sel: &Sel, f: Field, i: usize, lists: &Lists) {
    match (sel, f) {
        (Sel::Stage(_) | Sel::Group(_), Field::Role) => {
            if let Some(role) = role_codes(g, sel, lists).get(i) {
                set_role(g, sel, role);
            }
        }
        (Sel::Stage(key), Field::Open) => set_open(g, key, i == 1),
        (Sel::Stage(key), _) => {
            let limit = limits(g, sel).get(i).copied().flatten();
            let grouped = g.group_of(key).is_some();
            let Some(s) = g.stages.iter_mut().find(|s| s.key == *key) else {
                return;
            };
            match f {
                Field::Type => {
                    if let Some(kind) = Kind::all(lists).get(i) {
                        // A stage in a group has the group's role.
                        let role = s.role.clone();
                        kind.set(s, lists);
                        if grouped {
                            s.role = role;
                        }
                    }
                }
                Field::Mode => {
                    s.mode = if i == 1 {
                        ExecutionMode::Manual
                    } else {
                        ExecutionMode::Automatic
                    };
                }
                Field::Optional => {
                    s.optional = i == 1;
                    if !s.optional {
                        s.on_failure = FailureAction::Block;
                    }
                }
                Field::Retries => {
                    s.max_retries = u32::try_from(i).unwrap_or(0).min(MAX_STAGE_RETRIES);
                }
                Field::Timeout => s.timeout_minutes = limit,
                Field::OnFailure => {
                    s.on_failure = if i == 1 {
                        FailureAction::Skip
                    } else {
                        FailureAction::Block
                    };
                    // Only a stage that can be skipped goes on without it.
                    s.optional |= i == 1;
                }
                _ => {}
            }
        }
        (Sel::Edge(at), Field::Kind) => {
            let kind = if i == 1 {
                EdgeKind::Collaborate
            } else {
                EdgeKind::HandOff
            };
            set_kind(g, *at, kind);
        }
        (Sel::Edge(at), Field::When) => {
            let on = match i {
                0 => Condition::Pass,
                1 => Condition::Fail,
                _ => Condition::Result("result".into()),
            };
            set_when(g, *at, on);
        }
        (Sel::Edge(at), Field::Tries) => {
            if let Some(e) = g.edges.get_mut(*at) {
                e.max_tries = tries_on_offer().get(i).copied().flatten();
            }
        }
        _ => {}
    }
}

/// Steps a choice field one way: around the ends, but for a number, which stops there.
pub(crate) fn step(g: &mut Graph, sel: &Sel, f: Field, back: bool, lists: &Lists) {
    let (all, at) = choices(g, sel, f, lists);
    let n = all.len();
    if n == 0 {
        return;
    }
    let number = matches!(f, Field::Retries | Field::Timeout | Field::Tries);
    let to = match (number, back) {
        (true, true) => at.saturating_sub(1),
        (true, false) => (at + 1).min(n - 1),
        (false, true) => (at + n - 1) % n,
        (false, false) => (at + 1) % n,
    };
    if to != at {
        choose(g, sel, f, to, lists);
    }
}

/// Writes typed text into a text field.
pub(crate) fn write(g: &mut Graph, sel: &Sel, f: Field, text: &str) {
    let text = text.trim();
    if let Some(i) = edge_of(g, sel, f) {
        if let Some(e) = g.edges.get_mut(i) {
            text.clone_into(&mut e.template);
        }
        return;
    }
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
                _ => {}
            }
        }
    }
}

/// An end of an edge, by name.
pub(crate) fn end_name(g: &Graph, key: &str) -> String {
    match key {
        START => "Start".to_owned(),
        END => "Done".to_owned(),
        _ => g
            .stage(key)
            .map_or_else(|| g.node_name(key), |s| s.name.clone()),
    }
}

/// What a text brings to its receiver, in words: one line for each kind of thing its
/// placeholders name, in the order they come. `on` is when the edge is taken: only a way back
/// says what failed.
pub(crate) fn gets(g: &Graph, edge: &Edge) -> Vec<String> {
    let used = edge::check(g, edge.kind.into(), &edge.from, &edge.template).unwrap_or_default();
    let vars = edge::variables(g, edge.kind.into(), &edge.from);
    let failed = edge.on != Condition::Pass;
    let before = end_name(g, &edge.from);
    let has = |name: &str| used.contains(&name);
    let mut out: Vec<String> = Vec::new();
    for name in &used {
        let line = match *name {
            "task.brief" => "The whole task".to_owned(),
            "task.ask" | "task.goal" if has("task.acceptance_criteria") => {
                "The goal and the acceptance criteria".to_owned()
            }
            "task.acceptance_criteria" if has("task.ask") || has("task.goal") => continue,
            "task.ask" | "task.goal" => "The goal".to_owned(),
            "task.acceptance_criteria" => "The acceptance criteria".to_owned(),
            "task.definition_of_done" => "The definition of done".to_owned(),
            "task.pinned_notes" => "Pinned notes".to_owned(),
            "workflow.others" => "Where else the task runs".to_owned(),
            "workflow.stages" => "Every stage and how it stands".to_owned(),
            "workspace.branch" | "workspace.base" => "The branch and where it started".to_owned(),
            "stage.last_failure" => "Why it failed last time, on a new try".to_owned(),
            "prev.failure" if failed => format!("Why {before} failed"),
            "prev.failure" => continue,
            "team.workspace" | "team.full" => "Who else works on the task".to_owned(),
            "task.key" | "task.title" if used.len() > 2 => continue,
            "task.key" | "task.title" => "The task's key and title".to_owned(),
            "prev.stage" | "prev.agent" | "stage.name" | "stage.attempt" => continue,
            n if n.starts_with("agent.") || n.starts_with("next.") => continue,
            n if n.starts_with("prev.") => format!("What {before} passed on"),
            n if n.starts_with("stages.") => {
                let key = n.split('.').nth(1).unwrap_or_default();
                format!("What {} passed on", end_name(g, key))
            }
            n => vars
                .iter()
                .find(|v| v.name == n)
                .map_or_else(|| n.to_owned(), |v| v.help.clone()),
        };
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out
}

/// What a stage does, and whether that is Tako's own text: its instructions when it has some,
/// else what its type says.
pub(crate) fn does(s: &Stage, guidance: Option<&str>) -> (String, bool) {
    let own = s.instructions.trim();
    if !own.is_empty() {
        return (own.to_owned(), false);
    }
    let text = match (s.stage_type, guidance.map(str::trim)) {
        (StageType::HumanApproval, _) => {
            "You look at what came before, and approve it or send it back."
        }
        (_, Some(text)) if !text.is_empty() => text,
        (t, _) => t.guidance(),
    };
    (text.to_owned(), true)
}

/// Where the work goes when a check fails, as a profile says it in a sentence.
pub(crate) fn if_fails(g: &Graph) -> String {
    let back: Vec<&Edge> = g
        .flow()
        .filter(|e| e.on == Condition::Fail && e.to != END)
        .collect();
    let side = super::layout::sides(g);
    let mut ways: Vec<String> = Vec::new();
    let mut most: Vec<Option<u32>> = Vec::new();
    for e in &back {
        let way = match side.iter().find(|(k, _)| *k == e.to) {
            Some((fix, check)) => {
                format!("{}, then {} again", end_name(g, fix), end_name(g, check))
            }
            None => format!("back to {}", end_name(g, &e.to)),
        };
        if !ways.contains(&way) {
            ways.push(way);
        }
        if !most.contains(&e.max_tries) {
            most.push(e.max_tries);
        }
    }
    if ways.is_empty() {
        return "If a check fails: the task stops and asks you".to_owned();
    }
    let often = match most.as_slice() {
        [Some(1)] => ", once".to_owned(),
        [Some(n)] => format!(", up to {n} times"),
        _ => String::new(),
    };
    format!("If a check fails: {}{often}", ways.join(", or "))
}

/// What happens when the stage `key` fails, as its facts say it.
pub(crate) fn stage_fails(g: &Graph, key: &str) -> String {
    let node = g.node_of(key);
    if let Some(e) = g.flow().find(|e| e.from == node && e.on == Condition::Fail) {
        return if e.to == END {
            "the task ends".to_owned()
        } else {
            format!("on to {}", end_name(g, &e.to))
        };
    }
    match g.stage(key).map(|s| s.on_failure) {
        Some(FailureAction::Skip) => "it is skipped".to_owned(),
        _ => "the task stops and asks you".to_owned(),
    }
}

/// What an edge says in a list: `if it fails, up to 3 times`.
pub(crate) fn edge_note(g: &Graph, i: usize) -> String {
    let Some(e) = g.edges.get(i) else {
        return String::new();
    };
    let mut out = match &e.on {
        Condition::Pass => "if it passes".to_owned(),
        Condition::Fail => "if it fails".to_owned(),
        Condition::Result(name) => format!("on {name}"),
    };
    if e.max_tries.is_some() {
        out.push_str(&format!(", {}", tries(e.max_tries)));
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
        assert_eq!(
            f[..6],
            [
                Field::Name,
                Field::Role,
                Field::Type,
                Field::Instructions,
                Field::Gets,
                Field::Passes
            ]
        );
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
            [Field::Name, Field::Role],
            "nothing leads to it here"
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
        assert_eq!(shown(&g, &sel, Field::When), "Build fails");
        step(&mut g, &sel, Field::When, false, &lists());
        write(&mut g, &sel, Field::ResultName, "needs_fix");
        assert_eq!(g.edges[1].on, Condition::Result("needs_fix".into()));
        assert_eq!(shown(&g, &sel, Field::ResultName), "needs_fix");

        assert_eq!(shown(&g, &sel, Field::Tries), "no limit");
        step(&mut g, &sel, Field::Tries, true, &lists());
        assert_eq!(g.edges[1].max_tries, None);
        step(&mut g, &sel, Field::Tries, false, &lists());
        step(&mut g, &sel, Field::Tries, false, &lists());
        assert_eq!(g.edges[1].max_tries, Some(2));
        assert_eq!(edge_note(&g, 1), "on needs_fix, up to 2 times");
        step(&mut g, &sel, Field::Tries, true, &lists());
        step(&mut g, &sel, Field::Tries, true, &lists());
        assert_eq!(g.edges[1].max_tries, None);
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
    #[test]
    fn a_stage_gets_the_text_of_the_edge_before_it() {
        let mut g = graph();
        let test = Sel::Stage("test".into());
        assert_eq!(
            (arrives(&g, "build"), arrives(&g, "test")),
            (Some(0), Some(1))
        );
        assert_eq!(shown(&g, &test, Field::Gets), g.edges[1].template);
        assert_eq!(gets(&g, &g.edges[0])[0], "The whole task");
        assert_eq!(
            gets(&g, &g.edges[1]),
            [
                "The goal and the acceptance criteria",
                "Pinned notes",
                "What Build passed on",
                "Why it failed last time, on a new try",
            ]
        );
        write(&mut g, &test, Field::Gets, "Only {{task.goal}}");
        assert_eq!(g.edges[1].template, "Only {{task.goal}}");
        assert_eq!(gets(&g, &g.edges[1]), ["The goal"]);
        let own = built_in(&g, &test, Field::Gets).unwrap();
        assert_ne!(own, g.edges[1].template);
        // A way back says what failed.
        let mut back = Edge::new("test", "build");
        back.on = Condition::Fail;
        back.template = edge::default_template(&g, TemplateKind::HandOff, "test", "build");
        assert!(gets(&g, &back).contains(&"Why Test failed".to_owned()));
        // Every built-in workflow's texts have something to say to every agent.
        for t in tako_core::workflow::templates::ALL {
            let doc = t.doc();
            for p in tako_core::workflow::Profile::ALL {
                let g = doc.graph_for(p);
                for s in g
                    .stages
                    .iter()
                    .filter(|s| s.stage_type != StageType::HumanApproval)
                {
                    let i = arrives(g, &s.key).unwrap();
                    assert!(!gets(g, &g.edges[i]).is_empty(), "{} {}", t.code, s.key);
                }
            }
        }
    }

    #[test]
    fn a_profile_says_where_failed_work_goes() {
        let mut g = graph();
        assert_eq!(
            if_fails(&g),
            "If a check fails: the task stops and asks you"
        );
        assert_eq!(stage_fails(&g, "test"), "the task stops and asks you");
        let mut back = Edge::new("test", "build");
        back.on = Condition::Fail;
        back.max_tries = Some(1);
        g.edges.push(back);
        assert_eq!(if_fails(&g), "If a check fails: back to Build, once");
        assert_eq!(stage_fails(&g, "test"), "on to Build");
        g.edges.last_mut().unwrap().max_tries = Some(3);
        assert_eq!(
            if_fails(&g),
            "If a check fails: back to Build, up to 3 times"
        );
    }

    #[test]
    fn a_choice_lists_what_it_can_be_and_takes_one() {
        let mut g = graph();
        let sel = Sel::Stage("build".into());
        let (all, at) = choices(&g, &sel, Field::OnFailure, &lists());
        assert_eq!(
            (all, at),
            (
                vec!["stop and ask me".into(), "skip it and go on".into()],
                0
            )
        );
        choose(&mut g, &sel, Field::OnFailure, 1, &lists());
        let s = g.stage("build").unwrap();
        assert!(s.optional && s.on_failure == FailureAction::Skip);
        choose(&mut g, &sel, Field::Optional, 0, &lists());
        assert_eq!(g.stage("build").unwrap().on_failure, FailureAction::Block);
        assert_eq!(choices(&g, &sel, Field::Role, &lists()).1, 1);
        choose(&mut g, &sel, Field::Timeout, 2, &lists());
        assert_eq!(g.stage("build").unwrap().timeout_minutes, Some(30));
        step(&mut g, &sel, Field::Retries, true, &lists());
        assert_eq!(
            g.stage("build").unwrap().max_retries,
            0,
            "a number stops at its end"
        );

        // An approval is yours: no agent, and it waits for you.
        let types = choices(&g, &sel, Field::Type, &lists()).0;
        let gate = types.iter().position(|t| t == "Human Approval").unwrap();
        choose(&mut g, &sel, Field::Type, gate, &lists());
        let s = g.stage("build").unwrap();
        assert_eq!((s.role.as_deref(), s.mode), (None, ExecutionMode::Manual));
        assert!(!fields(&g, &sel).contains(&Field::Role));
        choose(&mut g, &sel, Field::Type, 0, &lists());
        let s = g.stage("build").unwrap();
        assert_eq!(
            (s.role.as_deref(), s.mode),
            (Some("lead"), ExecutionMode::Automatic)
        );
    }
}
