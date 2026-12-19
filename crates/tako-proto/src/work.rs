//! Agent mode, step 4.3: shaping a task (planner or lead) and reporting work on it. Work items
//! have short ids like `w12`. A command that names a task (`task`) takes its key; without one it
//! means the caller's own task.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// Every method here.
pub const ALL: &[&str] = &[
    TaskUpdate::NAME,
    TaskWorkspaceAdd::NAME,
    WorkAdd::NAME,
    WorkList::NAME,
    WorkStart::NAME,
    WorkDone::NAME,
    WorkFail::NAME,
    Assign::NAME,
    Unassign::NAME,
    Note::NAME,
    Status::NAME,
    Done::NAME,
    StageDone::NAME,
    StageFail::NAME,
    IntakeSubmit::NAME,
];

method!(
    /// Sets a task's goal, scope, acceptance criteria, definition of done and risks (planner
    /// or the task's lead).
    TaskUpdate = "agent.task_update", TaskUpdateParams => Changed
);
method!(
    /// Adds a workspace the task touches (planner or lead).
    TaskWorkspaceAdd = "agent.task_workspace_add", TaskWorkspaceAddParams => Changed
);
method!(
    /// Adds a work item (planner or lead); `assign` also needs `may_assign`.
    WorkAdd = "agent.work_add", WorkAddParams => WorkRef
);
method!(
    /// The task's work items.
    WorkList = "agent.work_list", WorkListParams => Vec<WorkItem>
);
method!(
    /// Starts a work item once its dependencies are done; an unassigned one becomes yours.
    WorkStart = "agent.work_start", WorkParams => WorkRef
);
method!(
    /// Finishes your work item.
    WorkDone = "agent.work_done", WorkTextParams => WorkRef
);
method!(
    /// Fails your work item; the orchestrator retries or reassigns it.
    WorkFail = "agent.work_fail", WorkTextParams => WorkRef
);
method!(
    /// Assigns an agent to the task in a workspace (needs `may_assign`).
    Assign = "agent.assign", AssignParams => Changed
);
method!(
    /// Ends an agent's assignment, with a reason (needs `may_assign`).
    Unassign = "agent.unassign", UnassignParams => Changed
);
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

/// What a shaping command changed, as one line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Changed {
    /// e.g. `SHOP-42: goal, scope`.
    pub summary: String,
}

/// [`TaskUpdate`]'s parameters; fields left out stay as they are.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskUpdateParams {
    /// The task's key; the caller's task when left out.
    #[serde(default)]
    pub task: Option<String>,
    /// The title.
    #[serde(default)]
    pub title: Option<String>,
    /// The goal.
    #[serde(default)]
    pub goal: Option<String>,
    /// 0 (highest) to 4.
    #[serde(default)]
    pub priority: Option<u8>,
    /// The scope.
    #[serde(default)]
    pub scope: Option<String>,
    /// The acceptance criteria.
    #[serde(default)]
    pub criteria: Option<String>,
    /// The definition of done.
    #[serde(default)]
    pub dod: Option<String>,
    /// The risks.
    #[serde(default)]
    pub risks: Option<String>,
}

/// [`TaskWorkspaceAdd`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskWorkspaceAddParams {
    /// The task's key; the caller's task when left out.
    #[serde(default)]
    pub task: Option<String>,
    /// The workspace's name or short code.
    pub workspace: String,
    /// `own`, `shared` or `shared_aware`; `own` when left out.
    #[serde(default)]
    pub mode: Option<String>,
}

/// [`WorkAdd`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkAddParams {
    /// The task's key; the caller's task when left out.
    #[serde(default)]
    pub task: Option<String>,
    /// The title.
    pub title: String,
    /// `implement`, `test`, `review`, `fix` or `verify`; `implement` when left out.
    #[serde(default)]
    pub kind: Option<String>,
    /// A workspace the task touches (name or short code).
    #[serde(default)]
    pub workspace: Option<String>,
    /// More detail.
    #[serde(default)]
    pub description: Option<String>,
    /// The code name of an agent assigned in that workspace.
    #[serde(default)]
    pub assign: Option<String>,
    /// Work items that must be done first, like `w12`.
    #[serde(default)]
    pub after: Vec<String>,
}

/// A work item's short id and status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkRef {
    /// Like `w12`.
    pub work: String,
    /// Its status.
    pub status: String,
}

/// [`WorkList`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkListParams {
    /// The task's key; the caller's task when left out.
    #[serde(default)]
    pub task: Option<String>,
    /// Only items assigned to the caller.
    #[serde(default)]
    pub mine: bool,
}

/// One work item as agent mode shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItem {
    /// Like `w12`.
    pub work: String,
    /// The title.
    pub title: String,
    /// Its kind.
    pub kind: String,
    /// Its status.
    pub status: String,
    /// The workspace's name, if it has one.
    pub workspace: Option<String>,
    /// The assigned agent's code name.
    pub assignee: Option<String>,
    /// Items it waits for.
    pub after: Vec<String>,
    /// The summary or failure reason.
    pub result: Option<String>,
}

/// [`WorkStart`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkParams {
    /// Like `w12`.
    pub work: String,
}

/// [`WorkDone`] and [`WorkFail`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkTextParams {
    /// Like `w12`.
    pub work: String,
    /// The summary, or why it failed.
    pub text: String,
}

/// [`Assign`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignParams {
    /// The task's key; the caller's task when left out.
    #[serde(default)]
    pub task: Option<String>,
    /// The agent's code name.
    pub agent: String,
    /// A workspace the task touches.
    pub workspace: String,
    /// `developer`, `tester`, `reviewer` or `lead`; `developer` when left out.
    #[serde(default)]
    pub role: Option<String>,
    /// Make it the workspace's lead (one per task workspace).
    #[serde(default)]
    pub lead: bool,
}

/// [`Unassign`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnassignParams {
    /// The task's key; the caller's task when left out.
    #[serde(default)]
    pub task: Option<String>,
    /// The agent's code name.
    pub agent: String,
    /// The workspace.
    pub workspace: String,
    /// `finished`, `removed`, `reassigned` or `failed`; `removed` when left out.
    #[serde(default)]
    pub reason: Option<String>,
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
