//! Workflow documents, format 2: what `workflow_version.graph_json` holds from now on.
//!
//! A [`WorkflowDoc`] has up to three [`Graph`]s, one per [`Profile`]; a task's profile picks the
//! graph, and a profile without a graph of its own uses the Balanced one. A graph is stages,
//! [`Group`]s and [`Edge`]s:
//!
//! - A group is two or more stages one agent runs in order in one session. It has one role, its
//!   stages have none, and only Continue edges join them.
//! - Every other move is an explicit edge between nodes (a stage outside a group, or a group):
//!   from the start ([`START`]), on pass, on fail or on a named result, to a node or the end
//!   ([`END`]). An edge is a hand-off or a Collaborate edge, may carry a maximum number of
//!   tries, and has the one template its receiver reads ([`edge`](super::edge)).
//! - An Open stage may ask anyone on the task ([`talk`](super::talk)) and has a template for
//!   those questions.
//!
//! [`Graph::problems`] is what publishing checks. Format 1 ([`WorkflowGraph`]) is still read:
//! [`WorkflowDoc::from_json`] upgrades it in memory, because published versions are never
//! rewritten.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::edge::{self, TemplateKind};
use super::handoff::{self, RESERVED, START};
use super::{
    Condition, END, ExecutionMode, FailureAction, GRAPH_FORMAT, MAX_LOOP_ATTEMPTS,
    MAX_STAGE_RETRIES, Stage, StageType, WorkflowGraph, is_key,
};

/// The document format this code writes.
pub const DOC_FORMAT: u32 = 2;

/// The role a stage without one gets when a format 1 graph is upgraded: such stages went to the
/// workspace's lead.
pub const LEAD: &str = "lead";

/// How much a task spends: which graph of its workflow runs, and which model each agent uses.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// Fewest tokens.
    Economy,
    /// The default.
    #[default]
    Balanced,
    /// Best result.
    Performance,
}

impl Profile {
    /// Every profile, cheapest first.
    pub const ALL: [Self; 3] = [Self::Economy, Self::Balanced, Self::Performance];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Economy => "economy",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    /// What people see.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Economy => "Economy",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }
}

impl fmt::Display for Profile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A profile name that is none of the three.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is not a profile: use economy, balanced or performance")]
pub struct ParseProfileError(pub String);

impl FromStr for Profile {
    type Err = ParseProfileError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|p| p.as_str() == s)
            .ok_or_else(|| ParseProfileError(s.to_owned()))
    }
}

/// What an edge allows besides moving the work on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    /// Work moves one way; no questions back.
    #[default]
    HandOff,
    /// A hand-off, and both sides may ask each other.
    Collaborate,
    /// The next stage of a group, in the same session.
    Continue,
}

impl EdgeKind {
    /// Every kind.
    pub const ALL: [Self; 3] = [Self::HandOff, Self::Collaborate, Self::Continue];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HandOff => "hand_off",
            Self::Collaborate => "collaborate",
            Self::Continue => "continue",
        }
    }

    /// What people see.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::HandOff => "Hand-off",
            Self::Collaborate => "Collaborate",
            Self::Continue => "Continue",
        }
    }
}

const fn pass() -> Condition {
    Condition::Pass
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde calls skip_serializing_if with a reference"
)]
fn is_hand_off(kind: &EdgeKind) -> bool {
    *kind == EdgeKind::HandOff
}

fn is_pass(on: &Condition) -> bool {
    *on == Condition::Pass
}

/// A move from one node to another, and what its receiver reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Edge {
    /// A stage or group key, or [`START`]. Inside a group, a member stage.
    pub from: String,
    /// A stage or group key, or [`END`]. Inside a group, the next member stage.
    pub to: String,
    /// What it allows.
    #[serde(default, skip_serializing_if = "is_hand_off")]
    pub kind: EdgeKind,
    /// When it is taken.
    #[serde(default = "pass", skip_serializing_if = "is_pass")]
    pub on: Condition,
    /// How many times it may be taken in one run; required somewhere on every loop.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tries: Option<u32>,
    /// What the receiving stage reads, with placeholders. Required unless it goes to [`END`].
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub template: String,
}

impl Edge {
    /// A hand-off on pass with no template yet.
    #[must_use]
    pub fn new(from: &str, to: &str) -> Self {
        Self {
            from: from.to_owned(),
            to: to.to_owned(),
            kind: EdgeKind::HandOff,
            on: Condition::Pass,
            max_tries: None,
            template: String::new(),
        }
    }

    /// Whether the editor shows it as conditional: not a plain move on pass.
    #[must_use]
    pub fn is_conditional(&self) -> bool {
        self.on != Condition::Pass || self.max_tries.is_some()
    }
}

/// Stages one agent runs in order in one session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// Unique among stage and group keys.
    pub key: String,
    /// What the editor shows.
    pub name: String,
    /// The one role that runs every stage in it.
    pub role: String,
    /// The member stages in run order, at least two.
    pub stages: Vec<String>,
}

/// One profile's graph.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    /// The stages, in the order the editor lists them.
    pub stages: Vec<Stage>,
    /// Stages that share one agent and session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    /// Every move, the one from the start included.
    pub edges: Vec<Edge>,
}

/// A whole workflow version: up to three graphs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDoc {
    /// [`DOC_FORMAT`].
    pub format: u32,
    /// The Balanced graph, which the other profiles use when they have none.
    pub balanced: Graph,
    /// Economy's own graph; `None` is "same as Balanced".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub economy: Option<Graph>,
    /// Performance's own graph; `None` is "same as Balanced".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance: Option<Graph>,
}

/// A problem that stops a graph from being published. Every variant names what and where.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Problem {
    /// The JSON format is not one this code reads.
    #[error("workflow format {0} is not supported (expected {DOC_FORMAT})")]
    UnsupportedFormat(u32),
    /// The graph has no stages.
    #[error("a workflow needs at least one stage")]
    NoStages,
    /// A key has characters other than lowercase letters, digits, `_` and `-`, or is reserved.
    #[error("{0:?} is not a valid key: use lowercase letters, digits, _ and -")]
    BadKey(String),
    /// Two stages or groups share a key.
    #[error("key {0:?} is used twice")]
    DuplicateKey(String),
    /// A stage or group has no name.
    #[error("{0:?} needs a name")]
    EmptyName(String),
    /// A reference names a stage or group that does not exist.
    #[error("{place} names {key:?}, which is not a stage or group")]
    UnknownKey {
        /// Where the reference is, e.g. `edge from build`.
        place: String,
        /// The missing key.
        key: String,
    },
    /// A stage asks for more retries than allowed.
    #[error("stage {0:?} asks for more than {MAX_STAGE_RETRIES} retries")]
    TooManyRetries(String),
    /// A stage has a zero-minute timeout.
    #[error("stage {0:?} has a zero timeout")]
    ZeroTimeout(String),
    /// A required stage is set to be skipped on failure.
    #[error("stage {0:?} skips on failure but is not optional")]
    SkipNotOptional(String),
    /// A Human Approval stage names a role or runs automatically.
    #[error("approval gate {0:?} must be manual and have no role")]
    BadApprovalGate(String),
    /// A Human Approval stage is in a group.
    #[error("approval gate {0:?} can't be in a group")]
    ApprovalInGroup(String),
    /// A stage outside a group, or a group, has no role.
    #[error("{0:?} needs a role")]
    NoRole(String),
    /// A role is not a valid code.
    #[error("{node:?} names {role:?}, which can't be a role")]
    BadRole {
        /// The stage or group.
        node: String,
        /// The role text.
        role: String,
    },
    /// A stage in a group has a role of its own.
    #[error("stage {0:?} is in a group, so the group's role is its role")]
    MemberRole(String),
    /// A stage's own type code is not a valid code, or the stage isn't a custom one.
    #[error("stage {0:?} names a stage type of your own but isn't a custom stage")]
    BadKind(String),
    /// A group has fewer than two stages.
    #[error("group {0:?} needs at least two stages")]
    SmallGroup(String),
    /// A stage is in two groups, or twice in one.
    #[error("stage {0:?} is in a group twice")]
    StageInTwoGroups(String),
    /// A field a stage passes on has a bad or reserved name.
    #[error(
        "stage {stage:?} can't pass on {key:?}: use lowercase letters, digits, _ and -, and not a name every stage has"
    )]
    BadOutput {
        /// The stage.
        stage: String,
        /// The field.
        key: String,
    },
    /// A stage passes the same field on twice.
    #[error("stage {stage:?} passes on {key:?} twice")]
    DuplicateOutput {
        /// The stage.
        stage: String,
        /// The field.
        key: String,
    },
    /// No edge leaves the start.
    #[error("nothing starts the workflow: draw an edge from the start to its first stage")]
    NoStart,
    /// More than one edge leaves the start, or the one that does is not a plain hand-off.
    #[error("the start needs exactly one plain hand-off edge")]
    BadStart,
    /// An edge leaves the end, or enters the start.
    #[error("no edge can leave the end or enter the start")]
    FromEnd,
    /// A hand-off or Collaborate edge touches a single stage of a group.
    #[error("an edge touches {0:?} inside a group; draw it to the group")]
    EdgeInsideGroup(String),
    /// A Continue edge does not join one stage of a group to the next.
    #[error("the Continue edge from {from:?} to {to:?} doesn't join a group's stage to its next")]
    BadContinue {
        /// The edge's start.
        from: String,
        /// The edge's end.
        to: String,
    },
    /// Two stages that follow each other in a group have no Continue edge.
    #[error("group {group:?} has no Continue edge from {from:?} to {to:?}")]
    MissingContinue {
        /// The group.
        group: String,
        /// The earlier stage.
        from: String,
        /// The next stage.
        to: String,
    },
    /// A result condition has no name.
    #[error("an edge from {0:?} has an empty result name")]
    EmptyResult(String),
    /// Two edges leave a node on the same condition.
    #[error("{from:?} has two edges on {on}")]
    DuplicateEdge {
        /// The node.
        from: String,
        /// The repeated condition.
        on: Condition,
    },
    /// A maximum number of tries is zero or too high.
    #[error(
        "the edge from {from:?} to {to:?} has a maximum of tries outside 1 to {MAX_LOOP_ATTEMPTS}"
    )]
    BadTries {
        /// The edge's start.
        from: String,
        /// The edge's end.
        to: String,
    },
    /// An edge has no template.
    #[error("the edge from {from} to {to} has no template")]
    NoTemplate {
        /// The node before, by name.
        from: String,
        /// The receiving node, by name.
        to: String,
    },
    /// An edge's template doesn't parse or uses a placeholder its kind doesn't have.
    #[error("the template from {from} to {to}: {message}")]
    BadTemplate {
        /// The node before, by name.
        from: String,
        /// The receiving node, by name.
        to: String,
        /// What is wrong.
        message: String,
    },
    /// An Open stage has no template for its questions.
    #[error("Open stage {0:?} has no template for its questions")]
    NoOpenTemplate(String),
    /// An Open stage's template doesn't parse or uses a placeholder it doesn't have.
    #[error("the Open template of {stage}: {message}")]
    BadOpenTemplate {
        /// The stage, by name.
        stage: String,
        /// What is wrong.
        message: String,
    },
    /// A stage or group has no edge for when it passes.
    #[error("{0:?} has no edge for when it passes")]
    NoPassEdge(String),
    /// A stage or group can never run.
    #[error("{0:?} can never be reached from the start")]
    Unreachable(String),
    /// A stage or group has no way to the end.
    #[error("{0:?} has no way to the end")]
    NoWayToEnd(String),
    /// A loop has no edge with a maximum of tries.
    #[error("the loop through {0:?} has no maximum of tries")]
    UnboundedLoop(String),
}

/// A [`Problem`] and the profile whose graph has it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{} graph: {problem}", profile.title())]
pub struct DocProblem {
    /// Whose graph.
    pub profile: Profile,
    /// What is wrong.
    pub problem: Problem,
}

/// Whether `role` can be a role's code. Whether the role exists is the daemon's check.
#[must_use]
pub fn is_role(role: &str) -> bool {
    role.parse::<crate::RoleCode>().is_ok()
}

impl Graph {
    /// A graph that runs `stages` one after the other: an edge from the start, one on pass
    /// between each two, and one to the end, each with its kind's built-in template.
    #[must_use]
    pub fn sequential(stages: Vec<Stage>) -> Self {
        let mut graph = Self {
            stages,
            groups: Vec::new(),
            edges: Vec::new(),
        };
        let keys: Vec<String> = graph.stages.iter().map(|s| s.key.clone()).collect();
        let mut from = START.to_owned();
        for key in keys {
            graph.edges.push(Edge::new(&from, &key));
            from = key;
        }
        if from != START {
            graph.edges.push(Edge::new(&from, END));
        }
        graph.fill_templates();
        graph
    }

    /// Gives every edge that needs a template and has none its kind's built-in one.
    pub fn fill_templates(&mut self) {
        for i in 0..self.edges.len() {
            let e = &self.edges[i];
            if e.template.is_empty() && e.to != END {
                let text = edge::default_template(self, e.kind.into(), &e.from, &e.to);
                self.edges[i].template = text;
            }
        }
    }

    /// The stage with `key`.
    #[must_use]
    pub fn stage(&self, key: &str) -> Option<&Stage> {
        self.stages.iter().find(|s| s.key == key)
    }

    /// The group with `key`.
    #[must_use]
    pub fn group(&self, key: &str) -> Option<&Group> {
        self.groups.iter().find(|g| g.key == key)
    }

    /// The group a stage belongs to, if any.
    #[must_use]
    pub fn group_of(&self, stage: &str) -> Option<&Group> {
        self.groups
            .iter()
            .find(|g| g.stages.iter().any(|s| s == stage))
    }

    /// The node `stage` runs in: its group, or itself.
    #[must_use]
    pub fn node_of<'g>(&'g self, stage: &'g str) -> &'g str {
        self.group_of(stage).map_or(stage, |g| g.key.as_str())
    }

    /// The nodes in editor order: each stage outside a group, and each group at its first
    /// listed member's place.
    #[must_use]
    pub fn nodes(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for stage in &self.stages {
            let node = self.node_of(&stage.key);
            if !out.contains(&node) {
                out.push(node);
            }
        }
        out
    }

    /// The stages of `node` in run order: a group's members, or the stage itself.
    #[must_use]
    pub fn members(&self, node: &str) -> Vec<&Stage> {
        match self.group(node) {
            Some(g) => g.stages.iter().filter_map(|k| self.stage(k)).collect(),
            None => self.stage(node).into_iter().collect(),
        }
    }

    /// The stage that runs first when work arrives at `node`.
    #[must_use]
    pub fn first_stage(&self, node: &str) -> Option<&Stage> {
        self.members(node).into_iter().next()
    }

    /// The role that runs `node` (a stage or a group); `None` for an approval gate.
    #[must_use]
    pub fn role_of(&self, node: &str) -> Option<&str> {
        match self.group(node) {
            Some(g) => Some(g.role.as_str()),
            None => {
                let stage = self.stage(node)?;
                match self.group_of(&stage.key) {
                    Some(g) => Some(g.role.as_str()),
                    None => stage.role.as_deref(),
                }
            }
        }
    }

    /// The name of a stage, a group, the start or the end, for people.
    #[must_use]
    pub fn node_name(&self, node: &str) -> String {
        if node == START {
            return "Start".to_owned();
        }
        if node == END {
            return "End".to_owned();
        }
        let names: Vec<&str> = self.members(node).iter().map(|s| s.name.as_str()).collect();
        if names.is_empty() {
            node.to_owned()
        } else {
            names.join(" + ")
        }
    }

    /// The node the workflow starts at.
    #[must_use]
    pub fn start(&self) -> Option<&str> {
        self.edges
            .iter()
            .find(|e| e.from == START)
            .map(|e| e.to.as_str())
    }

    /// The edge `node` leaves on when it ends with `on`. Continue edges are not asked here.
    #[must_use]
    pub fn next(&self, node: &str, on: &Condition) -> Option<&Edge> {
        self.flow().find(|e| e.from == node && &e.on == on)
    }

    /// The stage that follows `stage` inside its group, with the Continue edge to it.
    #[must_use]
    pub fn continues(&self, stage: &str) -> Option<&Edge> {
        self.edges
            .iter()
            .find(|e| e.kind == EdgeKind::Continue && e.from == stage)
    }

    /// The edges between nodes: every edge but the Continue ones.
    pub fn flow(&self) -> impl Iterator<Item = &Edge> {
        self.edges.iter().filter(|e| e.kind != EdgeKind::Continue)
    }

    /// Where `node` goes on `on`: a node's key or [`END`].
    #[must_use]
    pub fn goes(&self, node: &str, on: &Condition) -> Option<String> {
        self.next(node, on).map(|e| e.to.clone())
    }

    /// Every role the graph names, for the check that each exists.
    #[must_use]
    pub fn roles(&self) -> BTreeSet<&str> {
        self.stages
            .iter()
            .filter_map(|s| s.role.as_deref())
            .chain(self.groups.iter().map(|g| g.role.as_str()))
            .collect()
    }

    /// Every stage type of your own the graph names, for the check that each exists.
    #[must_use]
    pub fn kinds(&self) -> BTreeSet<&str> {
        self.stages
            .iter()
            .filter_map(|s| s.kind.as_deref())
            .collect()
    }

    /// Every problem in the graph, in a stable order; empty when it can be published.
    #[must_use]
    pub fn problems(&self) -> Vec<Problem> {
        let mut out = Vec::new();
        if self.stages.is_empty() {
            out.push(Problem::NoStages);
            return out;
        }
        self.check_keys(&mut out);
        self.check_stages(&mut out);
        self.check_groups(&mut out);
        self.check_edges(&mut out);
        if out.is_empty() {
            self.check_templates(&mut out);
            self.check_flow(&mut out);
        }
        out
    }

    fn has_node(&self, key: &str) -> bool {
        self.stage(key).is_some() || self.group(key).is_some()
    }

    fn check_keys(&self, out: &mut Vec<Problem>) {
        let mut seen = BTreeSet::new();
        let keys = self
            .stages
            .iter()
            .map(|s| &s.key)
            .chain(self.groups.iter().map(|g| &g.key));
        for key in keys {
            if !is_key(key) {
                out.push(Problem::BadKey(key.clone()));
            } else if !seen.insert(key.as_str()) {
                out.push(Problem::DuplicateKey(key.clone()));
            }
        }
    }

    fn check_stages(&self, out: &mut Vec<Problem>) {
        for stage in &self.stages {
            let key = || stage.key.clone();
            let grouped = self.group_of(&stage.key).is_some();
            let gate = stage.stage_type == StageType::HumanApproval;
            if stage.name.trim().is_empty() {
                out.push(Problem::EmptyName(key()));
            }
            if stage.max_retries > MAX_STAGE_RETRIES {
                out.push(Problem::TooManyRetries(key()));
            }
            if stage.timeout_minutes == Some(0) {
                out.push(Problem::ZeroTimeout(key()));
            }
            if stage.on_failure == FailureAction::Skip && !stage.optional {
                out.push(Problem::SkipNotOptional(key()));
            }
            if gate && (stage.role.is_some() || stage.mode != ExecutionMode::Manual) {
                out.push(Problem::BadApprovalGate(key()));
            }
            if gate && grouped {
                out.push(Problem::ApprovalInGroup(key()));
            }
            match &stage.role {
                Some(_) if grouped => out.push(Problem::MemberRole(key())),
                Some(role) if !gate && !is_role(role) => out.push(Problem::BadRole {
                    node: key(),
                    role: role.clone(),
                }),
                None if !gate && !grouped => out.push(Problem::NoRole(key())),
                _ => {}
            }
            if let Some(kind) = &stage.kind
                && (stage.stage_type != StageType::Custom || !is_key(kind))
            {
                out.push(Problem::BadKind(key()));
            }
            for input in &stage.inputs {
                if self.stage(input).is_none() {
                    out.push(Problem::UnknownKey {
                        place: format!("stage {} inputs", stage.key),
                        key: input.clone(),
                    });
                }
            }
            let mut seen: Vec<&str> = Vec::new();
            for o in stage.passes.iter().flatten() {
                if !is_key(&o.key) || RESERVED.contains(&o.key.as_str()) || o.key == "stage" {
                    out.push(Problem::BadOutput {
                        stage: key(),
                        key: o.key.clone(),
                    });
                } else if seen.contains(&o.key.as_str()) {
                    out.push(Problem::DuplicateOutput {
                        stage: key(),
                        key: o.key.clone(),
                    });
                }
                seen.push(&o.key);
            }
            if stage.open && stage.open_template.trim().is_empty() {
                out.push(Problem::NoOpenTemplate(key()));
            }
        }
    }

    fn check_groups(&self, out: &mut Vec<Problem>) {
        let mut member_of: BTreeSet<&str> = BTreeSet::new();
        for group in &self.groups {
            if group.name.trim().is_empty() {
                out.push(Problem::EmptyName(group.key.clone()));
            }
            if group.role.is_empty() {
                out.push(Problem::NoRole(group.key.clone()));
            } else if !is_role(&group.role) {
                out.push(Problem::BadRole {
                    node: group.key.clone(),
                    role: group.role.clone(),
                });
            }
            if group.stages.len() < 2 {
                out.push(Problem::SmallGroup(group.key.clone()));
            }
            for stage in &group.stages {
                if self.stage(stage).is_none() {
                    out.push(Problem::UnknownKey {
                        place: format!("group {}", group.key),
                        key: stage.clone(),
                    });
                } else if !member_of.insert(stage) {
                    out.push(Problem::StageInTwoGroups(stage.clone()));
                }
            }
            for pair in group.stages.windows(2) {
                let joined = self
                    .edges
                    .iter()
                    .any(|e| e.kind == EdgeKind::Continue && e.from == pair[0] && e.to == pair[1]);
                if !joined {
                    out.push(Problem::MissingContinue {
                        group: group.key.clone(),
                        from: pair[0].clone(),
                        to: pair[1].clone(),
                    });
                }
            }
        }
    }

    /// Whether a Continue edge joins a group's stage to the one after it.
    fn is_continue(&self, e: &Edge) -> bool {
        self.group_of(&e.from).is_some_and(|g| {
            g.stages
                .windows(2)
                .any(|pair| pair[0] == e.from && pair[1] == e.to)
        })
    }

    fn check_edges(&self, out: &mut Vec<Problem>) {
        let mut seen: BTreeSet<(&str, &Condition, bool)> = BTreeSet::new();
        let starts: Vec<&Edge> = self.edges.iter().filter(|e| e.from == START).collect();
        match starts.as_slice() {
            [] => out.push(Problem::NoStart),
            [one]
                if one.kind == EdgeKind::HandOff
                    && one.on == Condition::Pass
                    && one.max_tries.is_none()
                    && one.to != END => {}
            _ => out.push(Problem::BadStart),
        }
        for e in &self.edges {
            if e.from == END || e.to == START {
                out.push(Problem::FromEnd);
                continue;
            }
            let continues = e.kind == EdgeKind::Continue;
            let mut known = true;
            for (place, key) in [("from", &e.from), ("to", &e.to)] {
                if (place == "from" && key == START) || (place == "to" && key == END) {
                    continue;
                }
                if !self.has_node(key) {
                    known = false;
                    out.push(Problem::UnknownKey {
                        place: format!("edge {place}"),
                        key: key.clone(),
                    });
                } else if !continues && self.group_of(key).is_some() {
                    known = false;
                    out.push(Problem::EdgeInsideGroup(key.clone()));
                }
            }
            if !known {
                continue;
            }
            if continues
                && (!self.is_continue(e) || e.on != Condition::Pass || e.max_tries.is_some())
            {
                out.push(Problem::BadContinue {
                    from: e.from.clone(),
                    to: e.to.clone(),
                });
            }
            if matches!(&e.on, Condition::Result(name) if name.trim().is_empty()) {
                out.push(Problem::EmptyResult(e.from.clone()));
            }
            if !seen.insert((&e.from, &e.on, continues)) {
                out.push(Problem::DuplicateEdge {
                    from: e.from.clone(),
                    on: e.on.clone(),
                });
            }
            if let Some(n) = e.max_tries
                && !(1..=MAX_LOOP_ATTEMPTS).contains(&n)
            {
                out.push(Problem::BadTries {
                    from: e.from.clone(),
                    to: e.to.clone(),
                });
            }
        }
    }

    fn check_templates(&self, out: &mut Vec<Problem>) {
        for e in &self.edges {
            if e.to == END {
                continue;
            }
            let (from, to) = (self.node_name(&e.from), self.node_name(&e.to));
            if e.template.trim().is_empty() {
                out.push(Problem::NoTemplate { from, to });
            } else if let Err(message) = edge::check(self, e.kind.into(), &e.from, &e.template) {
                out.push(Problem::BadTemplate { from, to, message });
            }
        }
        for stage in self.stages.iter().filter(|s| s.open) {
            if let Err(message) =
                edge::check(self, TemplateKind::Open, &stage.key, &stage.open_template)
            {
                out.push(Problem::BadOpenTemplate {
                    stage: stage.name.clone(),
                    message,
                });
            }
        }
    }

    fn check_flow(&self, out: &mut Vec<Problem>) {
        let nodes = self.nodes();
        let edges: Vec<&Edge> = self.flow().collect();
        for node in &nodes {
            if self.next(node, &Condition::Pass).is_none() {
                out.push(Problem::NoPassEdge((*node).to_owned()));
            }
        }

        // Reachable from the start.
        let mut reached: BTreeSet<&str> = BTreeSet::new();
        let mut stack = vec![START];
        while let Some(node) = stack.pop() {
            if reached.insert(node) {
                stack.extend(
                    edges
                        .iter()
                        .filter(|e| e.from == node)
                        .map(|e| e.to.as_str()),
                );
            }
        }
        for node in &nodes {
            if !reached.contains(node) {
                out.push(Problem::Unreachable((*node).to_owned()));
            }
        }

        // Every node reaches the end (walking edges backwards from it).
        let mut ends: BTreeSet<&str> = BTreeSet::from([END]);
        loop {
            let before = ends.len();
            for e in &edges {
                if ends.contains(e.to.as_str()) {
                    ends.insert(&e.from);
                }
            }
            if ends.len() == before {
                break;
            }
        }
        for node in &nodes {
            if reached.contains(node) && !ends.contains(node) {
                out.push(Problem::NoWayToEnd((*node).to_owned()));
            }
        }

        // Loops: with the edges that have a maximum removed, what is left must have no cycle.
        let unbounded: Vec<&&Edge> = edges.iter().filter(|e| e.max_tries.is_none()).collect();
        let mut remaining: BTreeSet<&str> = nodes.iter().copied().collect();
        loop {
            let sinks: Vec<&str> = remaining
                .iter()
                .copied()
                .filter(|n| {
                    !unbounded
                        .iter()
                        .any(|e| e.from == *n && remaining.contains(e.to.as_str()))
                })
                .collect();
            if sinks.is_empty() {
                break;
            }
            for sink in sinks {
                remaining.remove(sink);
            }
        }
        if let Some(node) = nodes.iter().find(|n| remaining.contains(*n)) {
            out.push(Problem::UnboundedLoop((*node).to_owned()));
        }
    }
}

impl WorkflowDoc {
    /// A document whose three profiles all use `balanced`.
    #[must_use]
    pub const fn new(balanced: Graph) -> Self {
        Self {
            format: DOC_FORMAT,
            balanced,
            economy: None,
            performance: None,
        }
    }

    /// The graph `profile` runs: its own, else the Balanced one.
    #[must_use]
    pub fn graph_for(&self, profile: Profile) -> &Graph {
        self.own(profile).unwrap_or(&self.balanced)
    }

    /// `profile`'s own graph; `None` when it is "same as Balanced". Balanced always has one.
    #[must_use]
    pub const fn own(&self, profile: Profile) -> Option<&Graph> {
        match profile {
            Profile::Economy => self.economy.as_ref(),
            Profile::Balanced => Some(&self.balanced),
            Profile::Performance => self.performance.as_ref(),
        }
    }

    /// Gives `profile` its own graph (`Some`) or makes it "same as Balanced" (`None`). Balanced
    /// can't be without one, so `None` for it changes nothing.
    pub fn set(&mut self, profile: Profile, graph: Option<Graph>) {
        match (profile, graph) {
            (Profile::Economy, g) => self.economy = g,
            (Profile::Performance, g) => self.performance = g,
            (Profile::Balanced, Some(g)) => self.balanced = g,
            (Profile::Balanced, None) => {}
        }
    }

    /// The document as stored JSON.
    ///
    /// # Errors
    ///
    /// Never in practice; serde only fails on maps with non-string keys.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Reads stored JSON without validating it. A format 1 graph is upgraded ([`upgrade`]).
    ///
    /// # Errors
    ///
    /// When the JSON is malformed or has unknown fields.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        #[derive(Deserialize)]
        struct Probe {
            format: u32,
        }
        let probe: Probe = serde_json::from_str(json)?;
        if probe.format == GRAPH_FORMAT {
            Ok(Self::new(upgrade(&WorkflowGraph::from_json(json)?)))
        } else {
            serde_json::from_str(json)
        }
    }

    /// Every problem in every graph the document holds, Balanced first; empty when it can be
    /// published.
    #[must_use]
    pub fn problems(&self) -> Vec<DocProblem> {
        if self.format != DOC_FORMAT {
            return vec![DocProblem {
                profile: Profile::Balanced,
                problem: Problem::UnsupportedFormat(self.format),
            }];
        }
        [Profile::Balanced, Profile::Economy, Profile::Performance]
            .into_iter()
            .filter_map(|p| Some((p, self.own(p)?)))
            .flat_map(|(profile, g)| {
                g.problems()
                    .into_iter()
                    .map(move |problem| DocProblem { profile, problem })
            })
            .collect()
    }

    /// Checks the document.
    ///
    /// # Errors
    ///
    /// The first problem [`WorkflowDoc::problems`] finds.
    pub fn validate(&self) -> Result<(), DocProblem> {
        self.problems().into_iter().next().map_or(Ok(()), Err)
    }
}

/// A format 1 template in format 2's words: `from.name` is `prev.stage`, and every other
/// `from.` is `prev.`. Text that doesn't parse is kept as it is.
fn reword(template: &str) -> String {
    let Ok(pieces) = crate::placeholder::parse(template) else {
        return template.to_owned();
    };
    let mut out = String::new();
    for piece in pieces {
        match piece {
            crate::placeholder::Piece::Text(t) => out.push_str(t),
            crate::placeholder::Piece::Var { name, .. } => {
                let name = match name.strip_prefix("from.") {
                    Some("name") => "prev.stage".to_owned(),
                    Some(rest) => format!("prev.{rest}"),
                    None => name.to_owned(),
                };
                out.push_str("{{");
                out.push_str(&name);
                out.push_str("}}");
            }
        }
    }
    out
}

/// A format 1 graph as a format 2 graph that runs the same way.
///
/// - The stage order, the transitions and the hand-off templates become edges; a route without
///   a template of its own gets the text it had by default.
/// - A stage without a role gets [`LEAD`], who ran it before.
/// - A "run together" group becomes a group when its stages share a role; otherwise its stages
///   stay separate and run in order, as they did.
/// - An edge between two stages is a Collaborate edge: before, every agent on a task could ask
///   any other, and the ones that hand work to each other still can.
/// - A template no transition used is dropped.
#[must_use]
pub fn upgrade(old: &WorkflowGraph) -> Graph {
    let mut graph = Graph {
        stages: old.stages.clone(),
        groups: Vec::new(),
        edges: Vec::new(),
    };
    for stage in &mut graph.stages {
        if stage.role.is_none() && stage.stage_type != StageType::HumanApproval {
            stage.role = Some(LEAD.to_owned());
        }
    }
    // Where an old node is entered and left in the new graph.
    let mut entry: BTreeMap<&str, String> = BTreeMap::new();
    let mut exit: BTreeMap<&str, String> = BTreeMap::new();
    for p in &old.parallel {
        let members: Vec<String> = graph
            .stages
            .iter()
            .filter(|s| p.stages.contains(&s.key))
            .map(|s| s.key.clone())
            .collect();
        let (Some(first), Some(last)) = (members.first(), members.last()) else {
            continue;
        };
        let roles: BTreeSet<Option<&str>> = members
            .iter()
            .filter_map(|k| graph.stage(k))
            .map(|s| s.role.as_deref())
            .collect();
        let role = match roles.iter().next() {
            Some(Some(role)) if roles.len() == 1 && members.len() >= 2 => Some((*role).to_owned()),
            _ => None,
        };
        let kind = if role.is_some() {
            EdgeKind::Continue
        } else {
            EdgeKind::HandOff
        };
        for pair in members.windows(2) {
            graph.edges.push(Edge {
                kind,
                ..Edge::new(&pair[0], &pair[1])
            });
        }
        if let Some(role) = role {
            for stage in &mut graph.stages {
                if members.contains(&stage.key) {
                    stage.role = None;
                }
            }
            entry.insert(&p.key, p.key.clone());
            exit.insert(&p.key, p.key.clone());
            graph.groups.push(Group {
                key: p.key.clone(),
                name: p.name.clone(),
                role,
                stages: members,
            });
        } else {
            entry.insert(&p.key, first.clone());
            exit.insert(&p.key, last.clone());
        }
    }
    let enter = |node: &str| entry.get(node).cloned().unwrap_or_else(|| node.to_owned());
    let leave = |node: &str| exit.get(node).cloned().unwrap_or_else(|| node.to_owned());
    let tries = |from: &str, to: &str, on: &Condition| {
        old.transitions
            .iter()
            .find(|t| t.from == from && t.to == to && &t.on == on)
            .and_then(|t| t.max_attempts)
    };
    for route in handoff::routes(old).into_iter().filter(|r| r.used) {
        let node = handoff::node_of(old, &route.to);
        // Every stage of an old group had this route; the one that runs first carries it.
        let first = old
            .stages
            .iter()
            .find(|s| handoff::node_of(old, &s.key) == node)
            .is_some_and(|s| s.key == route.to);
        if !first {
            continue;
        }
        let template = reword(&handoff::template(old, &route.from, &route.to).0);
        if route.from == START {
            graph.edges.push(Edge {
                template,
                ..Edge::new(START, &enter(node))
            });
            continue;
        }
        for on in &route.on {
            graph.edges.push(Edge {
                // Agents on a task could always ask each other: neighbours still can.
                kind: EdgeKind::Collaborate,
                on: on.clone(),
                max_tries: tries(&route.from, node, on),
                template: template.clone(),
                ..Edge::new(&leave(&route.from), &enter(node))
            });
        }
    }
    for node in old.nodes() {
        // A node that sends itself round again, and the ways to the end.
        for t in old.transitions.iter().filter(|t| t.from == node) {
            if t.to == node || (t.to == END && t.on != Condition::Pass) {
                let to = if t.to == END {
                    END.to_owned()
                } else {
                    enter(&node)
                };
                graph.edges.push(Edge {
                    on: t.on.clone(),
                    max_tries: t.max_attempts,
                    ..Edge::new(&leave(&node), &to)
                });
            }
        }
        if old.next(&node, &Condition::Pass).as_deref() == Some(END) {
            graph.edges.push(Edge {
                max_tries: tries(&node, END, &Condition::Pass),
                ..Edge::new(&leave(&node), END)
            });
        }
    }
    graph.fill_templates();
    graph
}
