//! Workflow graphs: the data-driven blueprint a workspace track runs (plan step 9.2).
//!
//! A workflow version stores one [`WorkflowGraph`] as JSON (`workflow_version.graph_json`). The
//! graph lists stages in order; a stage without a pass transition goes on to the next node in
//! that order, so a plain list is a sequential workflow. Transitions add branches (on pass, on
//! fail, on a condition) and loops; a loop must carry `max_attempts`. Parallel groups run their
//! stages together and continue once all of them finish.
//!
//! Format 2 ([`doc`]) holds up to three graphs per workflow, one per [`Profile`], with groups,
//! explicit edges and one template per edge ([`edge`]); [`talk`] is the rule for who may message
//! whom. A stored format 1 graph is upgraded when it is read ([`WorkflowDoc::from_json`]).
//!
//! [`WorkflowGraph::validate`] is the one checker the builder, the CLI and the daemon share; it
//! is pure and returns every problem as a named [`GraphError`]. [`templates`] holds the built-in
//! workflow templates.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::status::AgentRole;

pub use handoff::{Handoff, Output};

/// The graph JSON format this code writes and reads.
pub const GRAPH_FORMAT: u32 = 1;
/// The most retries a stage may ask for.
pub const MAX_STAGE_RETRIES: u32 = 10;
/// The most attempts a loop edge may ask for.
pub const MAX_LOOP_ATTEMPTS: u32 = 20;

/// What a stage does; it picks the prompt template and the default agent role.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageType {
    /// Read the task and the code, write down what is needed.
    Analyze,
    /// Split the work and decide the approach.
    Plan,
    /// Write tests before the code.
    GenerateTests,
    /// Write the code.
    Build,
    /// Run the tests and checks.
    Test,
    /// Fix what a test or review found.
    Fix,
    /// Review the changes.
    Review,
    /// Check the result against the acceptance criteria.
    Validate,
    /// Wait for your approval; no agent runs.
    HumanApproval,
    /// Anything else, driven only by the stage instructions (e.g. Reproduce, Investigate).
    Custom,
}

impl StageType {
    /// Every built-in stage type, in builder order.
    pub const ALL: &'static [Self] = &[
        Self::Analyze,
        Self::Plan,
        Self::GenerateTests,
        Self::Build,
        Self::Test,
        Self::Fix,
        Self::Review,
        Self::Validate,
        Self::HumanApproval,
        Self::Custom,
    ];

    /// The stored text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Analyze => "analyze",
            Self::Plan => "plan",
            Self::GenerateTests => "generate_tests",
            Self::Build => "build",
            Self::Test => "test",
            Self::Fix => "fix",
            Self::Review => "review",
            Self::Validate => "validate",
            Self::HumanApproval => "human_approval",
            Self::Custom => "custom",
        }
    }

    /// The label the builder shows.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Analyze => "Analyze",
            Self::Plan => "Plan",
            Self::GenerateTests => "Generate Tests",
            Self::Build => "Build",
            Self::Test => "Test",
            Self::Fix => "Fix",
            Self::Review => "Review",
            Self::Validate => "Validate",
            Self::HumanApproval => "Human Approval",
            Self::Custom => "Custom",
        }
    }
}

impl fmt::Display for StageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a stage starts by itself or waits for you to start it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    /// The scheduler starts it as soon as its inputs are met.
    #[default]
    Automatic,
    /// It waits until you start it.
    Manual,
}

/// What a stage does once its retries are used up and no fail transition matches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureAction {
    /// The track blocks (the task moves to Blocked).
    #[default]
    Block,
    /// Skip the stage and go on (optional stages only).
    Skip,
}

/// One step of a workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stage {
    /// Unique within the graph: lowercase letters, digits, `_` and `-`.
    pub key: String,
    /// What the builder and the Run tab show.
    pub name: String,
    /// What the stage does.
    #[serde(rename = "type")]
    pub stage_type: StageType,
    /// Extra instructions pasted into the stage prompt.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub instructions: String,
    /// The agent role that runs it when no agent is assigned (e.g. `developer`, `reviewer`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// Starts by itself or waits for you.
    #[serde(default, skip_serializing_if = "is_default")]
    pub mode: ExecutionMode,
    /// The track may finish without it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub optional: bool,
    /// What must be true for the stage to pass.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub success_criteria: Vec<String>,
    /// Retries with the same agent before the stage fails.
    #[serde(default, skip_serializing_if = "is_default")]
    pub max_retries: u32,
    /// Minutes before a running attempt counts as failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_minutes: Option<u32>,
    /// What happens after the last retry when no fail transition matches.
    #[serde(default, skip_serializing_if = "is_default")]
    pub on_failure: FailureAction,
    /// Stages whose outputs go into this stage's prompt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<String>,
    /// The named fields it passes on besides its summary; `None` uses its type's
    /// ([`handoff::passes`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passes: Option<Vec<Output>>,
    /// Format 2: your own stage type's code, on a [`StageType::Custom`] stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Format 2: an Open stage may ask anyone on the task ([`talk`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub open: bool,
    /// Format 2: what wraps a question an Open stage sends; required when `open`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_template: String,
}

impl Stage {
    /// A stage with the defaults: automatic, required, no retries, no timeout.
    #[must_use]
    pub fn new(key: &str, name: &str, stage_type: StageType) -> Self {
        Self {
            key: key.to_owned(),
            name: name.to_owned(),
            stage_type,
            instructions: String::new(),
            role: None,
            mode: ExecutionMode::Automatic,
            optional: false,
            success_criteria: Vec::new(),
            max_retries: 0,
            timeout_minutes: None,
            on_failure: FailureAction::Block,
            inputs: Vec::new(),
            passes: None,
            kind: None,
            open: false,
            open_template: String::new(),
        }
    }
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// When a transition is taken.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Condition {
    /// The stage passed.
    Pass,
    /// The stage failed (after its retries).
    Fail,
    /// A named result the stage reports (`tako stage done --result NAME`), e.g. `needs_fix`.
    Result(String),
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pass => f.write_str("pass"),
            Self::Fail => f.write_str("fail"),
            Self::Result(name) => write!(f, "result {name}"),
        }
    }
}

/// Where a transition goes: a stage, a parallel group, or the end of the track.
pub const END: &str = "end";

/// A move from one node to another.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// A stage or group key.
    pub from: String,
    /// A stage or group key, or [`END`].
    pub to: String,
    /// When it is taken.
    pub on: Condition,
    /// How many times this edge may be taken in one run; required on loops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_attempts: Option<u32>,
}

/// Stages that start together and join before the track goes on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParallelGroup {
    /// Unique among stage and group keys.
    pub key: String,
    /// What the builder shows.
    pub name: String,
    /// The member stages, at least two.
    pub stages: Vec<String>,
}

/// A whole workflow: what `workflow_version.graph_json` holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowGraph {
    /// [`GRAPH_FORMAT`].
    pub format: u32,
    /// The stages in builder order; the first node starts the track.
    pub stages: Vec<Stage>,
    /// Branches and loops on top of the stage order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<Transition>,
    /// Stages that run together.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parallel: Vec<ParallelGroup>,
    /// Your own handoff templates; a route without one uses
    /// [`handoff::default_template`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub handoffs: Vec<Handoff>,
}

/// A problem in a workflow graph. Every variant names what is wrong and where.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GraphError {
    /// The JSON format is not one this code reads.
    #[error("workflow format {0} is not supported (expected {GRAPH_FORMAT})")]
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
    /// A stage has no name.
    #[error("stage {0:?} needs a name")]
    EmptyName(String),
    /// A reference names a stage or group that does not exist.
    #[error("{place} names {key:?}, which is not a stage or group")]
    UnknownKey {
        /// Where the reference is, e.g. `transition from build`.
        place: String,
        /// The missing key.
        key: String,
    },
    /// A stage reads the output of a stage that never runs before it.
    #[error("stage {stage:?} takes input from {input:?}, which never runs before it")]
    InputNotBefore {
        /// The reading stage.
        stage: String,
        /// The input it names.
        input: String,
    },
    /// A stage asks for more retries than allowed.
    #[error("stage {0:?} asks for more than {MAX_STAGE_RETRIES} retries")]
    TooManyRetries(String),
    /// A stage names an agent role that does not exist.
    #[error("stage {stage:?} names unknown agent role {role:?}")]
    BadRole {
        /// The stage.
        stage: String,
        /// The role text.
        role: String,
    },
    /// A stage has a zero-minute timeout.
    #[error("stage {0:?} has a zero timeout")]
    ZeroTimeout(String),
    /// A required stage is set to be skipped on failure.
    #[error("stage {0:?} skips on failure but is not optional")]
    SkipNotOptional(String),
    /// A Human Approval stage names an agent role or runs automatically.
    #[error("approval gate {0:?} must be manual and have no agent role")]
    BadApprovalGate(String),
    /// A result condition has no name.
    #[error("a transition from {0:?} has an empty result name")]
    EmptyResult(String),
    /// Two transitions leave a node on the same condition.
    #[error("{from:?} has two transitions on {on}")]
    DuplicateTransition {
        /// The node.
        from: String,
        /// The repeated condition.
        on: Condition,
    },
    /// Nothing leaves the end.
    #[error("no transition can start at end")]
    FromEnd,
    /// A transition goes straight back to the node it leaves without a limit, or any loop has
    /// no edge with `max_attempts`.
    #[error("loop through {0:?} has no max_attempts")]
    UnboundedLoop(String),
    /// A loop limit is zero or too high.
    #[error("transition {from:?} to {to:?} has max_attempts outside 1 to {MAX_LOOP_ATTEMPTS}")]
    BadLoopLimit {
        /// The edge's start.
        from: String,
        /// The edge's end.
        to: String,
    },
    /// A parallel group has fewer than two stages.
    #[error("parallel group {0:?} needs at least two stages")]
    SmallGroup(String),
    /// A stage is in two parallel groups.
    #[error("stage {0:?} is in two parallel groups")]
    StageInTwoGroups(String),
    /// A transition leaves or enters a single member of a parallel group.
    #[error("transition touches {0:?} inside a parallel group; use the group key")]
    TransitionInsideGroup(String),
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
    /// Two handoff templates are for the same route.
    #[error("two handoffs go from {from:?} to {to:?}")]
    DuplicateHandoff {
        /// The node before.
        from: String,
        /// The receiving stage.
        to: String,
    },
    /// A handoff template doesn't parse or uses something the stage can't receive.
    #[error("the handoff from {from} to {to}: {message}")]
    BadHandoff {
        /// The node before, by name.
        from: String,
        /// The receiving stage, by name.
        to: String,
        /// What is wrong.
        message: String,
    },
    /// A stage or group can never run.
    #[error("{0:?} can never be reached from the start")]
    Unreachable(String),
    /// A stage or group has no way to the end on pass.
    #[error("{0:?} has no way to the end")]
    NoWayToEnd(String),
}

/// Whether `key` can name a stage or group.
fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key != END
        && key.len() <= 40
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

impl WorkflowGraph {
    /// A sequential graph from a stage list (no transitions or groups).
    #[must_use]
    pub fn sequential(stages: Vec<Stage>) -> Self {
        Self {
            format: GRAPH_FORMAT,
            stages,
            transitions: Vec::new(),
            parallel: Vec::new(),
            handoffs: Vec::new(),
        }
    }

    /// The graph as stored JSON.
    ///
    /// # Errors
    ///
    /// Never in practice; serde only fails on maps with non-string keys.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Reads stored JSON without validating it.
    ///
    /// # Errors
    ///
    /// When the JSON is malformed or has unknown fields.
    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    /// The group a stage belongs to, if any.
    #[must_use]
    pub fn group_of(&self, stage: &str) -> Option<&ParallelGroup> {
        self.parallel
            .iter()
            .find(|g| g.stages.iter().any(|s| s == stage))
    }

    /// The run nodes in order: each stage outside a group, and each group at its first member's
    /// place.
    #[must_use]
    pub fn nodes(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for stage in &self.stages {
            let node = self
                .group_of(&stage.key)
                .map_or(stage.key.as_str(), |g| g.key.as_str());
            if !out.iter().any(|n| n == node) {
                out.push(node.to_owned());
            }
        }
        out
    }

    /// Where a node goes on `on`: the explicit transition, else for pass the next node in order
    /// (or [`END`] after the last one). `None` when a fail or result has no transition.
    #[must_use]
    pub fn next(&self, node: &str, on: &Condition) -> Option<String> {
        if let Some(t) = self
            .transitions
            .iter()
            .find(|t| t.from == node && &t.on == on)
        {
            return Some(t.to.clone());
        }
        if *on != Condition::Pass {
            return None;
        }
        let nodes = self.nodes();
        let i = nodes.iter().position(|n| n == node)?;
        Some(nodes.get(i + 1).cloned().unwrap_or_else(|| END.to_owned()))
    }

    /// Every problem in the graph, in a stable order; empty when it is valid.
    #[must_use]
    pub fn problems(&self) -> Vec<GraphError> {
        let mut errors = Vec::new();
        if self.format != GRAPH_FORMAT {
            errors.push(GraphError::UnsupportedFormat(self.format));
            return errors;
        }
        if self.stages.is_empty() {
            errors.push(GraphError::NoStages);
            return errors;
        }
        self.check_keys(&mut errors);
        self.check_stages(&mut errors);
        self.check_groups(&mut errors);
        self.check_transitions(&mut errors);
        self.check_handoffs(&mut errors);
        if errors.is_empty() {
            self.check_flow(&mut errors);
        }
        errors
    }

    /// Checks the graph.
    ///
    /// # Errors
    ///
    /// The first problem [`WorkflowGraph::problems`] finds.
    pub fn validate(&self) -> Result<(), GraphError> {
        self.problems().into_iter().next().map_or(Ok(()), Err)
    }

    fn check_keys(&self, errors: &mut Vec<GraphError>) {
        let mut seen = BTreeSet::new();
        let keys = self
            .stages
            .iter()
            .map(|s| &s.key)
            .chain(self.parallel.iter().map(|g| &g.key));
        for key in keys {
            if !is_key(key) {
                errors.push(GraphError::BadKey(key.clone()));
            } else if !seen.insert(key.as_str()) {
                errors.push(GraphError::DuplicateKey(key.clone()));
            }
        }
    }

    fn has_stage(&self, key: &str) -> bool {
        self.stages.iter().any(|s| s.key == key)
    }

    fn has_node(&self, key: &str) -> bool {
        self.has_stage(key) || self.parallel.iter().any(|g| g.key == key)
    }

    fn check_stages(&self, errors: &mut Vec<GraphError>) {
        for stage in &self.stages {
            if stage.name.trim().is_empty() {
                errors.push(GraphError::EmptyName(stage.key.clone()));
            }
            if stage.max_retries > MAX_STAGE_RETRIES {
                errors.push(GraphError::TooManyRetries(stage.key.clone()));
            }
            if let Some(role) = &stage.role
                && role.parse::<AgentRole>().is_err()
            {
                errors.push(GraphError::BadRole {
                    stage: stage.key.clone(),
                    role: role.clone(),
                });
            }
            if stage.timeout_minutes == Some(0) {
                errors.push(GraphError::ZeroTimeout(stage.key.clone()));
            }
            if stage.on_failure == FailureAction::Skip && !stage.optional {
                errors.push(GraphError::SkipNotOptional(stage.key.clone()));
            }
            if stage.stage_type == StageType::HumanApproval
                && (stage.role.is_some() || stage.mode != ExecutionMode::Manual)
            {
                errors.push(GraphError::BadApprovalGate(stage.key.clone()));
            }
            for input in &stage.inputs {
                if !self.has_stage(input) {
                    errors.push(GraphError::UnknownKey {
                        place: format!("stage {} inputs", stage.key),
                        key: input.clone(),
                    });
                }
            }
        }
    }

    fn check_groups(&self, errors: &mut Vec<GraphError>) {
        let mut member_of: BTreeMap<&str, &str> = BTreeMap::new();
        for group in &self.parallel {
            if group.stages.len() < 2 {
                errors.push(GraphError::SmallGroup(group.key.clone()));
            }
            for stage in &group.stages {
                if !self.has_stage(stage) {
                    errors.push(GraphError::UnknownKey {
                        place: format!("parallel group {}", group.key),
                        key: stage.clone(),
                    });
                } else if member_of.insert(stage, &group.key).is_some() {
                    errors.push(GraphError::StageInTwoGroups(stage.clone()));
                }
            }
        }
    }

    fn check_transitions(&self, errors: &mut Vec<GraphError>) {
        let mut seen: BTreeSet<(&str, &Condition)> = BTreeSet::new();
        for t in &self.transitions {
            if t.from == END {
                errors.push(GraphError::FromEnd);
                continue;
            }
            for (place, key) in [("from", &t.from), ("to", &t.to)] {
                if place == "to" && key == END {
                    continue;
                }
                if !self.has_node(key) {
                    errors.push(GraphError::UnknownKey {
                        place: format!("transition {place}"),
                        key: key.clone(),
                    });
                } else if self.group_of(key).is_some() {
                    errors.push(GraphError::TransitionInsideGroup(key.clone()));
                }
            }
            if matches!(&t.on, Condition::Result(name) if name.trim().is_empty()) {
                errors.push(GraphError::EmptyResult(t.from.clone()));
            }
            if !seen.insert((&t.from, &t.on)) {
                errors.push(GraphError::DuplicateTransition {
                    from: t.from.clone(),
                    on: t.on.clone(),
                });
            }
            if let Some(n) = t.max_attempts
                && !(1..=MAX_LOOP_ATTEMPTS).contains(&n)
            {
                errors.push(GraphError::BadLoopLimit {
                    from: t.from.clone(),
                    to: t.to.clone(),
                });
            }
        }
    }

    /// Every edge of the run graph (node, next, bounded), explicit and implicit.
    fn edges(&self) -> Vec<(String, String, bool)> {
        let mut out = Vec::new();
        for node in self.nodes() {
            if !self
                .transitions
                .iter()
                .any(|t| t.from == node && t.on == Condition::Pass)
                && let Some(to) = self.next(&node, &Condition::Pass)
            {
                out.push((node.clone(), to, false));
            }
        }
        for t in &self.transitions {
            out.push((t.from.clone(), t.to.clone(), t.max_attempts.is_some()));
        }
        out
    }

    fn check_flow(&self, errors: &mut Vec<GraphError>) {
        let nodes = self.nodes();
        let edges = self.edges();

        // Reachable from the first node.
        let mut reached: BTreeSet<String> = BTreeSet::new();
        let mut stack = vec![nodes[0].clone()];
        while let Some(node) = stack.pop() {
            if reached.insert(node.clone()) {
                stack.extend(edges.iter().filter(|e| e.0 == node).map(|e| e.1.clone()));
            }
        }
        for node in &nodes {
            if !reached.contains(node) {
                errors.push(GraphError::Unreachable(node.clone()));
            }
        }

        // Every node reaches the end (walking edges backwards from it).
        let mut ends: BTreeSet<String> = BTreeSet::from([END.to_owned()]);
        loop {
            let before = ends.len();
            for (from, to, _) in &edges {
                if ends.contains(to) {
                    ends.insert(from.clone());
                }
            }
            if ends.len() == before {
                break;
            }
        }
        for node in &nodes {
            if reached.contains(node) && !ends.contains(node) {
                errors.push(GraphError::NoWayToEnd(node.clone()));
            }
        }

        // Loops: with bounded edges removed, what is left must have no cycle.
        let unbounded: Vec<&(String, String, bool)> = edges.iter().filter(|e| !e.2).collect();
        let mut remaining: BTreeSet<&str> = nodes.iter().map(String::as_str).collect();
        loop {
            let sinks: Vec<&str> = remaining
                .iter()
                .copied()
                .filter(|n| {
                    !unbounded
                        .iter()
                        .any(|e| e.0 == *n && remaining.contains(e.1.as_str()))
                })
                .collect();
            if sinks.is_empty() {
                break;
            }
            for sink in sinks {
                remaining.remove(sink);
            }
        }
        if let Some(node) = nodes.iter().find(|n| remaining.contains(n.as_str())) {
            errors.push(GraphError::UnboundedLoop(node.clone()));
        }

        // Inputs must come from a stage that runs earlier in node order.
        let position = |stage: &str| {
            let node = self.group_of(stage).map_or(stage, |g| g.key.as_str());
            nodes.iter().position(|n| n == node)
        };
        for stage in &self.stages {
            for input in &stage.inputs {
                if let (Some(at), Some(from)) = (position(&stage.key), position(input))
                    && from >= at
                {
                    errors.push(GraphError::InputNotBefore {
                        stage: stage.key.clone(),
                        input: input.clone(),
                    });
                }
            }
        }
    }
}

pub mod doc;
pub mod edge;
pub mod handoff;
pub mod talk;
pub mod templates;

pub use doc::{DOC_FORMAT, Edge, EdgeKind, Graph, Group, Problem, Profile, WorkflowDoc};

#[cfg(test)]
mod doc_tests;
#[cfg(test)]
mod tests;
