//! Workflows: the data-driven blueprint a workspace track runs.
//!
//! A workflow version stores one [`WorkflowDoc`] as JSON (`workflow_version.graph_json`): up to
//! three graphs, one per [`Profile`], each with stages, groups, explicit edges and one template
//! per edge ([`doc`], [`edge`]). [`talk`] is the rule for who may message whom, and
//! [`templates`] holds the built-in workflows.
//!
//! [`WorkflowDoc::problems`] is the one checker the editor and the daemon share; it is pure and
//! returns every problem as a named [`Problem`].

use std::fmt;

use serde::{Deserialize, Serialize};

pub use handoff::Output;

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

    /// What a stage of this type is for: what its agent is told when the stage carries no
    /// instructions of its own.
    #[must_use]
    pub const fn guidance(self) -> &'static str {
        match self {
            Self::Analyze => {
                "Read the task and the code it touches. Work out what must change and what could \
                 break, and settle open points from the code. Don't change code."
            }
            Self::Plan => {
                "Write a short, ordered plan the developer can follow without asking: the steps, the \
                 files and the test that proves each acceptance criterion. Don't change code."
            }
            Self::GenerateTests => {
                "Write tests that prove the acceptance criteria and fail now for the right reason. \
                 Commit them."
            }
            Self::Build => {
                "Make the change in small steps, by the plan and the repository's conventions. Add \
                 or update tests, run them and commit."
            }
            Self::Test => {
                "Check every acceptance criterion: run the tests and try the change as a user would. \
                 Don't fix what you find: fail the stage with what is wrong and how to see it."
            }
            Self::Fix => {
                "Fix what the failed check found, and only that. Add a test that would have caught \
                 it, run the tests and commit."
            }
            Self::Review => {
                "Review the task branch's diff: correctness, edge cases, security and tests. Don't \
                 change code. Fail the stage with each point and where it is when something must \
                 change; pass it when it can merge."
            }
            Self::Validate => {
                "The last check before delivery: every acceptance criterion and every point of the \
                 definition of done holds on the committed work, in every workspace of the task. \
                 Fail the stage and name what doesn't."
            }
            Self::HumanApproval | Self::Custom => {
                "Do what the stage's name and instructions say, for this task only."
            }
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
    /// Your own stage type's code, on a [`StageType::Custom`] stage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// An Open stage may ask anyone on the task ([`talk`]).
    #[serde(default, skip_serializing_if = "is_default")]
    pub open: bool,
    /// What wraps a question an Open stage sends; required when `open`.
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

/// When an edge is taken.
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

/// Where the last edge goes: the end of the track.
pub const END: &str = "end";

/// Whether `key` can name a stage or group.
fn is_key(key: &str) -> bool {
    !key.is_empty()
        && key != END
        && key.len() <= 40
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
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
