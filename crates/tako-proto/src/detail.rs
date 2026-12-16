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
    /// Status (`in_progress`).
    pub status: String,
    /// Why it is blocked.
    pub blocked_reason: Option<String>,
    /// 0 (urgent) to 4.
    pub priority: u32,
    /// The work mode's name.
    pub mode: String,
    /// The lead agent's name.
    pub lead: Option<String>,
    /// The task branch.
    pub branch_name: String,
    /// QA iteration, from 1.
    pub iteration: u32,
    /// The parent task's key.
    pub parent: Option<String>,
    /// The agent that made it, when one did.
    pub created_by: Option<String>,
    /// The task's own plan approval setting (none: its mode's or the policy's).
    #[serde(default, deserialize_with = "maybe_flag")]
    pub plan_approval: Option<bool>,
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
    /// `pending`, `approved`, `denied` and so on.
    pub status: String,
    /// The answer given.
    pub answer: Option<String>,
    /// The note with the decision.
    pub decision_note: Option<String>,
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
