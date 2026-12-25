//! The task detail screen's data (step 7.4): one task with everything the task tables hold
//! about it, read by [`crate::setup::TaskDetail`], and the launch of its agents' sessions by
//! [`crate::session::SessionLaunch`].
//!
//! Rows come from the database with SQLite's 0 and 1 for flags, which [`flag`] reads as bools.

use serde::{Deserialize, Deserializer, Serialize};

use crate::setup::SummaryActivity;

/// Reads a flag stored as 0 or 1 (or a JSON bool).
///
/// # Errors
///
/// When the value is neither.
pub fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Bool(bool),
        Int(i64),
    }
    Ok(match Flag::deserialize(d)? {
        Flag::Bool(b) => b,
        Flag::Int(i) => i != 0,
    })
}

/// Reads an optional flag stored as 0, 1 or null.
///
/// # Errors
///
/// When the value is none of them.
pub fn maybe_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Flag {
        Bool(bool),
        Int(i64),
    }
    Ok(Option::<Flag>::deserialize(d)?.map(|f| match f {
        Flag::Bool(b) => b,
        Flag::Int(i) => i != 0,
    }))
}

/// Names a task by its id or its key (`SHOP-42`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRef {
    /// Id or key.
    pub task: String,
}

/// The task row, with names looked up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailTask {
    /// Id.
    pub id: String,
    /// Its project.
    pub project_id: String,
    /// The project's name.
    pub project: String,
    /// `SHOP-42`.
    pub key: String,
    /// Title.
    pub title: String,
    /// What was asked, as written.
    pub description: Option<String>,
    /// Goal.
    pub goal: Option<String>,
    /// Scope.
    pub scope: Option<String>,
    /// Acceptance criteria.
    pub acceptance_criteria: Option<String>,
    /// Definition of done.
    pub definition_of_done: Option<String>,
    /// Risks.
    pub risks: Option<String>,
    /// Where it stands: its lifecycle state (`in_progress`).
    pub status: String,
    /// Why it is blocked.
    pub blocked_reason: Option<String>,
    /// 0 (urgent) to 4.
    pub priority: u32,
    /// The profile set on the task itself; none means the project's.
    #[serde(default)]
    pub profile: Option<String>,
    /// The profile its next run starts on: its own, else the project's, else the global one.
    #[serde(default)]
    pub profile_effective: String,
    /// The lead agent's name.
    pub lead: Option<String>,
    /// The task branch.
    pub branch_name: String,
    /// QA iteration, from 1.
    pub iteration: u32,
    /// Its type's name (`Feature`).
    #[serde(default)]
    pub task_type: Option<String>,
    /// The type's icon name.
    #[serde(default)]
    pub type_icon: Option<String>,
    /// The type's `#RRGGBB`.
    #[serde(default)]
    pub type_color: Option<String>,
    /// The parent task's key.
    pub parent: Option<String>,
    /// The agent that made it, when one did.
    pub created_by: Option<String>,
    /// Unix ms it was queued.
    pub queued_at: Option<i64>,
    /// Unix ms it is due.
    pub due_at: Option<i64>,
    /// Unix ms it started.
    pub started_at: Option<i64>,
    /// Unix ms it finished.
    pub completed_at: Option<i64>,
    /// Unix ms it was made.
    pub created_at: i64,
    /// Unix ms of the last change.
    pub updated_at: i64,
}

/// Another task this one depends on or blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailLink {
    /// Its key.
    pub key: String,
    /// Its title.
    pub title: String,
    /// Its status.
    pub status: String,
}

/// A workspace the task works in, with its branch and worktree.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailWorkspace {
    /// The task workspace's id.
    pub id: String,
    /// The workspace's short code (`api`).
    pub code: String,
    /// Its name.
    pub name: String,
    /// The branch.
    pub branch: String,
    /// The commit it started from.
    pub base_commit: String,
    /// `own` or `shared`.
    pub worktree_mode: String,
    /// The shared worktree, when there is one.
    pub shared_worktree_path: Option<String>,
    /// `pending`, `active`, `merged` and so on.
    pub status: String,
    /// Unix ms it was merged.
    pub merged_at: Option<i64>,
    /// The merge commit.
    pub merge_commit: Option<String>,
    /// The branch it started from; none until takod has read the repo.
    #[serde(default)]
    pub base_branch: Option<String>,
    /// The first line of the base commit's message.
    #[serde(default)]
    pub base_subject: Option<String>,
    /// Who wrote the base commit.
    #[serde(default)]
    pub base_author: Option<String>,
    /// Unix ms the base commit was made.
    #[serde(default)]
    pub base_committed_at: Option<i64>,
    /// Commits the base branch has now that the work doesn't.
    #[serde(default)]
    pub base_moved: u32,
    /// Every commit made for the task here, newest first, the ones gone from the branch too.
    #[serde(default)]
    pub commits: Vec<DetailCommit>,
    /// The files changed since the last commit.
    #[serde(default)]
    pub uncommitted: Vec<DetailFile>,
}

/// A commit on a task's branch.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailCommit {
    /// The row's id.
    pub id: String,
    /// Its hash.
    pub sha: String,
    /// Its parents' hashes, first one first, with a space between.
    pub parents: String,
    /// The first line of its message.
    pub subject: String,
    /// The rest of its message, Markdown.
    pub body: String,
    /// Who wrote it, as git has it.
    pub author: String,
    /// Unix ms.
    pub committed_at: i64,
    /// The attempt that made it ([`DetailAttempt::id`]).
    pub stage: Option<String>,
    /// Unix ms it was found gone from the branch.
    pub dropped_at: Option<i64>,
    /// For one that is gone: the hash of the commit that took its place, when there is one.
    #[serde(default)]
    pub replaced_by: Option<String>,
    /// What it changed against its first parent, by path.
    #[serde(default)]
    pub files: Vec<DetailFile>,
}

/// An agent on the task (an assignment).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailAgent {
    /// The assignment's id.
    pub id: String,
    /// The agent's name.
    pub agent: String,
    /// Its code name (`nova`).
    pub code_name: String,
    /// `developer`, `tester` or `reviewer`.
    pub role: String,
    /// The task's lead.
    #[serde(deserialize_with = "flag")]
    pub is_lead: bool,
    /// The workspace's short code.
    pub workspace: String,
    /// Its own worktree mode, when set.
    pub worktree_mode: Option<String>,
    /// Why it left the task, when it has.
    pub unassigned_reason: Option<String>,
}

/// A session of the task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailSession {
    /// Id.
    pub id: String,
    /// `nova@SHOP-42`.
    pub handle: String,
    /// The agent's name.
    pub agent: String,
    /// Status (`working`).
    pub status: String,
    /// Where it runs.
    pub worktree_path: String,
    /// Its branch.
    pub branch: String,
    /// Unix ms of its last output.
    pub last_output_at: Option<i64>,
    /// Unix ms it started.
    pub started_at: Option<i64>,
}

/// A work item, with what it waits on.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailItem {
    /// Id.
    pub id: String,
    /// `code`, `test`, `review`, `fix` and so on.
    pub kind: String,
    /// Title.
    pub title: String,
    /// More words.
    pub description: Option<String>,
    /// Status (`todo`, `in_progress`, `done`).
    pub status: String,
    /// Attempt, from 1.
    pub attempt: u32,
    /// The workspace's short code.
    pub workspace: Option<String>,
    /// The agent it is assigned to.
    pub agent: Option<String>,
    /// What came of it.
    pub result: Option<String>,
    /// Titles of the items it waits on.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Unix ms it started.
    pub started_at: Option<i64>,
    /// Unix ms it finished.
    pub finished_at: Option<i64>,
}

/// A task note.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailNote {
    /// Id.
    pub id: String,
    /// `note`, `decision`, `feedback` and so on.
    pub kind: String,
    /// The agent that wrote it (none: you or Tako).
    pub author: Option<String>,
    /// The text.
    pub body: String,
    /// Pinned to the top.
    #[serde(deserialize_with = "flag")]
    pub pinned: bool,
    /// Unix ms.
    pub created_at: i64,
}

/// A check run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailCheck {
    /// Id.
    pub id: String,
    /// QA iteration.
    pub iteration: u32,
    /// `test`, `review`, `lint` and so on.
    pub kind: String,
    /// `pending`, `passed`, `failed`.
    pub status: String,
    /// One line.
    pub summary: String,
    /// The rest.
    pub details: Option<String>,
    /// JSON array: each acceptance criterion with whether it is met and a note.
    #[serde(default)]
    pub criteria_json: Option<String>,
    /// The stage attempt it ran in.
    #[serde(default)]
    pub stage: Option<String>,
    /// Unix ms.
    pub created_at: i64,
}

/// An approval about the task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailApproval {
    /// Id.
    pub id: String,
    /// `plan`, `clarification`, `permission`, `review`, `blocker`, `failure`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Title.
    pub title: String,
    /// More words.
    pub body: Option<String>,
    /// JSON array of the answers offered.
    #[serde(default)]
    pub options_json: Option<String>,
    /// `pending`, `approved`, `denied` and so on.
    pub status: String,
    /// The answer given.
    pub answer: Option<String>,
    /// The note with the decision.
    pub decision_note: Option<String>,
    /// The stage attempt that waits for it.
    #[serde(default)]
    pub stage: Option<String>,
    /// Unix ms asked.
    pub created_at: i64,
    /// Unix ms decided.
    pub decided_at: Option<i64>,
}

/// Everything about one task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detail {
    /// The activity seq it was read at.
    pub seq: i64,
    /// Unix ms when read.
    pub now: i64,
    /// The task.
    pub task: DetailTask,
    /// Tasks it waits on.
    pub depends_on: Vec<DetailLink>,
    /// Tasks that wait on it.
    pub blocks: Vec<DetailLink>,
    /// Its workspaces, branches and worktrees.
    pub workspaces: Vec<DetailWorkspace>,
    /// Its agents, open assignments first.
    pub agents: Vec<DetailAgent>,
    /// Its sessions, open ones first.
    pub sessions: Vec<DetailSession>,
    /// Its work items, in order.
    pub items: Vec<DetailItem>,
    /// Its notes, pinned first, then newest first.
    pub notes: Vec<DetailNote>,
    /// Its check runs, newest iteration first.
    pub checks: Vec<DetailCheck>,
    /// Its approvals, newest first.
    pub approvals: Vec<DetailApproval>,
    /// What happened to it, newest first.
    pub timeline: Vec<SummaryActivity>,
    /// Its workflow runs, newest first (step 11.4).
    #[serde(default)]
    pub runs: Vec<DetailRun>,
    /// Its newest delivery run's steps, in pipeline order.
    #[serde(default)]
    pub delivery: Option<DetailDelivery>,
    /// Its lifecycle moves, newest first.
    #[serde(default)]
    pub transitions: Vec<DetailTransition>,
    /// Intake's and your decisions about it, newest first.
    #[serde(default)]
    pub decisions: Vec<DetailDecision>,
}

/// One execution run of a workflow task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailRun {
    /// Id.
    pub id: String,
    /// 1, 2, 3...
    pub run_no: u32,
    /// `running`, `succeeded`, `failed`, `cancelled`, `superseded`.
    pub status: String,
    /// Why it started (re-run, changes requested).
    pub reason: Option<String>,
    /// The profile it runs on (`economy`, `balanced`, `performance`): which of the workflow's
    /// graphs it follows and which of each agent's models it uses.
    #[serde(default)]
    pub profile: String,
    /// Unix ms.
    pub started_at: Option<i64>,
    /// Unix ms.
    pub finished_at: Option<i64>,
    /// One track per workspace.
    #[serde(default)]
    pub tracks: Vec<DetailTrack>,
}

/// One workspace's track in a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailTrack {
    /// Id (the workspace execution).
    pub id: String,
    /// The workspace's short code.
    pub workspace: String,
    /// The workflow's name.
    pub workflow: String,
    /// Its version number.
    pub version: u32,
    /// Which resolution level picked it.
    pub resolved_from: String,
    /// `pending`, `running`, `waiting`, `blocked`, `done`, `failed`, `cancelled`.
    pub status: String,
    /// Percent of required stages done.
    pub progress: u32,
    /// The stage or group it is on.
    pub current_stage_key: Option<String>,
    /// The snapshotted graph's stages, in order.
    #[serde(default)]
    pub stages: Vec<DetailStage>,
    /// Every edge of the graph but the one from the start, the steps inside a group included.
    /// A loop is one that goes back to its own node or an earlier one.
    #[serde(default)]
    pub edges: Vec<DetailEdge>,
    /// Every attempt of every stage, oldest first.
    #[serde(default)]
    pub attempts: Vec<DetailAttempt>,
    /// Handoffs between its attempts, oldest first.
    #[serde(default)]
    pub handoffs: Vec<DetailHandoff>,
}

/// A stage of a track's workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailStage {
    /// Its key.
    pub key: String,
    /// Its name.
    pub name: String,
    /// Its type (`build`, `test`, `review`...).
    pub kind: String,
    /// The role that runs it.
    pub role: Option<String>,
    /// The track may finish without it.
    pub optional: bool,
    /// Waits for you to start it.
    pub manual: bool,
    /// The group it is in: one role, one agent and one session for all its stages, in turn.
    pub group: Option<String>,
    /// Retries allowed on failure.
    pub retries: u32,
}

/// An edge of a track's workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailEdge {
    /// Stage or group key.
    pub from: String,
    /// Stage or group key it goes to, or `end`.
    pub to: String,
    /// When it is taken (`pass`, `fail`, `result <name>`).
    pub on: String,
    /// How many times it may be taken.
    pub max_attempts: Option<u32>,
    /// What it allows: `hand_off`, `collaborate`, or `continue` (the next stage of a group, by
    /// the same agent in the same session).
    #[serde(default)]
    pub kind: String,
}

/// One attempt of a stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailAttempt {
    /// Id (the stage execution).
    pub id: String,
    /// The stage's key.
    pub stage_key: String,
    /// 1, 2, 3...
    pub attempt: u32,
    /// The agent's name.
    pub agent: Option<String>,
    /// The session that ran it.
    pub session_id: Option<String>,
    /// That session's handle (`nova@SHOP-42.be`).
    pub session: Option<String>,
    /// The model that session's CLI was started with; none is the CLI's own default.
    #[serde(default)]
    pub model: Option<String>,
    /// `pending`, `running`, `waiting`, `passed`, `failed`, `skipped`, `cancelled`,
    /// `timed_out`.
    pub status: String,
    /// The named result it reported.
    pub result: Option<String>,
    /// JSON object text.
    pub inputs_json: String,
    /// JSON object text.
    pub outputs_json: String,
    /// JSON array text.
    pub artifacts_json: String,
    /// Why it failed or stopped.
    pub error: Option<String>,
    /// Unix ms.
    pub started_at: Option<i64>,
    /// Unix ms.
    pub finished_at: Option<i64>,
    /// The handoff it was given, as it read it.
    #[serde(default)]
    pub received: String,
    /// The commit its worktree was on when it started.
    #[serde(default)]
    pub start_commit: Option<String>,
    /// The commit its worktree was on when it ended.
    #[serde(default)]
    pub end_commit: Option<String>,
    /// The files it changed, by path.
    #[serde(default)]
    pub files: Vec<DetailFile>,
}

/// A file a stage attempt changed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailFile {
    /// From the top of the workspace's repo.
    pub path: String,
    /// `added`, `modified`, `deleted`.
    pub kind: String,
    /// Lines added; none for a binary file.
    pub added: Option<u32>,
    /// Lines removed; none for a binary file.
    pub removed: Option<u32>,
}

/// Asks what one file's lines were before and after a commit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDiffParams {
    /// The task workspace's id ([`DetailWorkspace::id`]).
    pub workspace: String,
    /// The commit's hash; none for what isn't committed yet.
    #[serde(default)]
    pub sha: Option<String>,
    /// One of its files.
    pub path: String,
}

/// What a file's lines were before and after.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitDiff {
    /// A unified diff, as git prints it; empty when only the file's mode changed.
    pub diff: String,
    /// It is longer than takod sends.
    pub cut: bool,
}

/// A handoff from one attempt to the next.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailHandoff {
    /// The attempt that handed off.
    pub from_id: String,
    /// The attempt that took it.
    pub to_id: Option<String>,
    /// Who handed off.
    pub from_agent: Option<String>,
    /// Who took it.
    pub to_agent: Option<String>,
    /// The note.
    pub summary: String,
    /// Unix ms.
    pub created_at: i64,
}

/// A task's newest delivery run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailDelivery {
    /// Id.
    pub id: String,
    /// `pending`, `running`, `awaiting_approval`, `done`, `failed`, `cancelled`.
    pub status: String,
    /// Unix ms.
    pub started_at: Option<i64>,
    /// Unix ms.
    pub finished_at: Option<i64>,
    /// Its steps, in pipeline order.
    #[serde(default)]
    pub steps: Vec<DetailDeliveryStep>,
}

/// One delivery step, for one workspace or the whole task.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailDeliveryStep {
    /// The workspace's short code; none for a coordinated step of the whole task.
    pub workspace: Option<String>,
    /// `changes_ready`, `merge_approval`, `merge`, `deploy`, `release`, `cleanup`,
    /// `complete`.
    pub step: String,
    /// Order in the run.
    pub position: u32,
    /// `pending`, `running`, `passed`, `failed`, `skipped`.
    pub status: String,
    /// JSON object text (health command, commit, error...).
    pub detail_json: String,
    /// The branch it merges into (the workspace's default branch).
    #[serde(default)]
    pub target_branch: Option<String>,
    /// Unix ms.
    pub started_at: Option<i64>,
    /// Unix ms.
    pub finished_at: Option<i64>,
}

/// A lifecycle move.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailTransition {
    /// The state it left (none for the first row).
    pub from_state: Option<String>,
    /// The state it entered.
    pub to_state: String,
    /// The lifecycle event.
    pub event: String,
    /// `human`, `agent`, `rule`, `scheduler`.
    pub actor_kind: String,
    /// The agent's name when an agent moved it.
    pub actor: Option<String>,
    /// Why.
    pub reason: Option<String>,
    /// Unix ms.
    pub created_at: i64,
}

/// A decision about the task's setup, by intake or by you.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetailDecision {
    /// What was decided (`type`, `workflow`, `agent`...).
    pub field: String,
    /// The workspace's short code, for per-workspace decisions.
    pub workspace: Option<String>,
    /// JSON text.
    pub value_json: String,
    /// Why.
    pub reason: Option<String>,
    /// Percent, for agent decisions.
    pub confidence: Option<u32>,
    /// `agent`, `human`, `rule`.
    pub decided_by: String,
    /// It replaced an earlier decision.
    #[serde(deserialize_with = "flag")]
    pub overrides: bool,
    /// Unix ms.
    pub created_at: i64,
}

/// [`crate::setup::StageAction`]'s parameters: a change to one stage of a running workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageActionParams {
    /// `retry`, `skip`, `reassign`, `resume`, or for a stage waiting for you (Human Approval or
    /// any manual stage) `approve` or `reject`.
    pub action: String,
    /// The track (workspace execution) id.
    pub track: String,
    /// The stage's key (for resume: the track's current stage when empty).
    #[serde(default)]
    pub stage: String,
    /// The agent's code name, for reassign.
    #[serde(default)]
    pub agent: Option<String>,
    /// Your note, for approve or reject: the stage's summary or the reason it failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One session [`crate::session::SessionLaunch`] dealt with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Launched {
    /// The session.
    pub session: String,
    /// `nova@SHOP-42`.
    pub handle: String,
    /// `running` (it was live), `resumed`, or `watch_only` (its worktree is gone).
    pub outcome: String,
}

/// [`crate::session::SessionLaunch`]'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchResult {
    /// The task's key.
    pub key: String,
    /// Its open sessions.
    pub sessions: Vec<Launched>,
    /// Agents on the task with no session yet (one starts once the task starts).
    pub waiting: Vec<String>,
}
