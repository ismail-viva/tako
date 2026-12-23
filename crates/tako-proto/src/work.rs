//! Agent mode: reporting on the caller's task (note, status, done), finishing workflow stages
//! and submitting intake.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// Every method here.
pub const ALL: &[&str] = &[
    Note::NAME,
    Status::NAME,
    Done::NAME,
    StageDone::NAME,
    StageFail::NAME,
    IntakeSubmit::NAME,
];

method!(
    /// Adds a note, decision or feedback to the caller's task.
    Note = "agent.note", NoteParams => Changed
);
method!(
    /// A one-line progress note shown in the app.
    Status = "agent.status", TextParams => Changed
);
method!(
    /// The caller's part is finished: its session is completed.
    Done = "agent.done", TextParams => Changed
);

method!(
    /// Finishes the caller session's running workflow stage (step 10.3).
    StageDone = "agent.stage_done", StageFinishParams => StageOutcome
);
method!(
    /// Fails the caller session's running workflow stage.
    StageFail = "agent.stage_fail", StageFinishParams => StageOutcome
);

method!(
    /// The intake agent's structured proposal for its task (step 10.8): recorded as intake
    /// decisions and routed to Inbox, Backlog or Ready.
    IntakeSubmit = "agent.intake_submit", IntakeProposal => IntakeOutcome
);

/// One workspace intake picked, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeWorkspace {
    /// The workspace's short code, e.g. `be`.
    pub workspace: String,
    /// Why it is needed.
    #[serde(default)]
    pub reason: String,
    /// A workflow definition's name for it, when not the inherited one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// Agent code names per role (developer, tester, reviewer, lead), e.g. `{"developer": "nova"}`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub agents: std::collections::BTreeMap<String, String>,
    /// Another picked workspace's short code that this one waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depends_on: Option<String>,
}

/// [`IntakeSubmit`]'s parameters: the intake JSON (see `docs` in the intake prompt).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeProposal {
    /// A task type code, e.g. `feature`.
    #[serde(rename = "type")]
    pub task_type: String,
    /// Why that type.
    #[serde(default)]
    pub type_reason: String,
    /// The workspaces the work touches.
    pub workspaces: Vec<IntakeWorkspace>,
    /// Acceptance criteria, one per entry.
    #[serde(default)]
    pub acceptance_criteria: Vec<String>,
    /// 0 (urgent) to 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u8>,
    /// Keys of tasks this one waits for.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// What only a person can answer; any routes the task to Backlog.
    #[serde(default)]
    pub open_questions: Vec<String>,
    /// A better title than the task has.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// What it is about and why, for someone who wasn't there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// What it should achieve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub goals: Vec<String>,
    /// What must be true before it counts as done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub definition_of_done: Vec<String>,
    /// What could go wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub risks: Vec<String>,
    /// How sure intake is, 0 to 100.
    pub confidence: u8,
}

/// Where intake routed the task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntakeOutcome {
    /// The task's key.
    pub task: String,
    /// `inbox`, `backlog` or `ready`.
    pub route: String,
    /// The workspaces it now has, by short code.
    pub workspaces: Vec<String>,
}

/// [`StageDone`] and [`StageFail`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageFinishParams {
    /// What was done, or why it failed.
    pub text: String,
    /// A named result the workflow can branch on, e.g. `needs_fix`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// Files or links produced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<String>,
    /// The fields the stage passes on besides its summary, by key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
}

/// Where the stage and its track stand after `tako stage done|fail`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageOutcome {
    /// The stage's key.
    pub stage: String,
    /// Its attempt number.
    pub attempt: u32,
    /// `passed` or `failed`.
    pub status: String,
    /// The next stage, `end`, or empty when nothing handles the failure.
    pub next: String,
    /// The track's status.
    pub track: String,
}

/// What a report changed, as one line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// e.g. `SHOP-42: goal, scope`.
    pub summary: String,
}

/// [`Note`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoteParams {
    /// The text.
    pub text: String,
    /// `note`, `decision` or `feedback`; `note` when left out.
    #[serde(default)]
    pub kind: Option<String>,
}

/// [`Status`] and [`Done`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextParams {
    /// The note or summary.
    pub text: String,
}
