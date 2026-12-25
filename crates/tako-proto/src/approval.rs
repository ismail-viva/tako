//! Step 4.5: check results and approvals. An agent records a test or review result
//! ([`Check`]) and asks you for a decision ([`Request`]): a clarification, a plan, a review
//! summary or a blocker. Permission prompts become approvals on their own. You list the
//! approvals ([`List`]) and decide them ([`Decide`]); an answer goes back to the session that
//! asked while it is still open.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// The agent-mode methods here.
pub const AGENT: &[&str] = &[Check::NAME, Request::NAME];

/// The user's methods here.
pub const USER: &[&str] = &[List::NAME, Decide::NAME];

method!(
    /// Records a check result for the caller's task, in the task's current iteration.
    Check = "agent.check", CheckParams => CheckRef
);
method!(
    /// Asks you for a decision. A plan or a review summary completes the caller's session.
    Request = "agent.approval", RequestParams => ApprovalRef
);
method!(
    /// The approvals, pending ones only unless `all`.
    List = "approval.list", ListParams => Vec<ApprovalRow>
);
method!(
    /// Decides a pending approval.
    Decide = "approval.decide", DecideParams => ApprovalRow
);

/// Params of [`Check`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckParams {
    /// Passed or failed.
    pub passed: bool,
    /// test, review, build or lint.
    pub kind: String,
    /// One line.
    pub summary: String,
    /// Markdown: failures, findings, logs.
    #[serde(default)]
    pub details: Option<String>,
    /// A JSON array: each acceptance criterion with whether it is met and a note.
    #[serde(default)]
    pub criteria: Option<serde_json::Value>,
}

/// A recorded check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRef {
    /// Its id.
    pub check: String,
    /// The task's key.
    pub task: String,
    /// The task's iteration.
    pub iteration: u32,
    /// passed or failed.
    pub status: String,
}

/// Params of [`Request`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestParams {
    /// clarify or blocker.
    pub kind: String,
    /// The question or reason.
    pub title: String,
    /// Markdown: more detail.
    #[serde(default)]
    pub body: Option<String>,
    /// Choices for a clarification.
    #[serde(default)]
    pub options: Vec<String>,
}

/// An approval just asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRef {
    /// Its id.
    pub approval: String,
    /// Its type.
    pub approval_type: String,
}

/// Params of [`List`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// Decided ones too, newest first.
    #[serde(default)]
    pub all: bool,
}

/// Params of [`Decide`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DecideParams {
    /// The approval's id.
    pub approval: String,
    /// approve, request_changes, reject, answer or acknowledge.
    pub decision: String,
    /// Your answer (needed to answer).
    #[serde(default)]
    pub answer: Option<String>,
    /// Your feedback, saved as a feedback note on the task (needed to request changes).
    #[serde(default)]
    pub note: Option<String>,
}

/// One approval as you see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRow {
    /// Its id.
    pub id: String,
    /// The project.
    pub project_id: String,
    /// The task's key, if any.
    pub task: Option<String>,
    /// clarification, work, merge, permission, blocker, task, plan or problem.
    pub approval_type: String,
    /// Where it stands.
    pub status: String,
    /// Title.
    pub title: String,
    /// Body.
    pub body: Option<String>,
    /// Choices for a clarification.
    pub options: Vec<String>,
    /// The handle of the session that asked, if any.
    pub session: Option<String>,
    /// Your answer.
    pub answer: Option<String>,
    /// Your feedback.
    pub decision_note: Option<String>,
    /// When it was asked, unix ms.
    pub created_at: i64,
    /// When you were notified, unix ms.
    pub notified_at: Option<i64>,
    /// When you decided, unix ms.
    pub decided_at: Option<i64>,
    /// The task's title, if it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_title: Option<String>,
    /// For a merge: what trying it found, per workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merges: Vec<MergeFound>,
    /// For a merge: the task's acceptance criteria.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub criteria: Option<String>,
}

/// What trying a workspace's merge found, before you were asked.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MergeFound {
    /// The workspace's name.
    pub workspace: String,
    /// The branch it merges into.
    pub into: String,
    /// The commit that is merged.
    pub commit: String,
    /// The command that checked the merge; none when nothing was run.
    pub check: Option<String>,
    /// How long that took.
    pub seconds: u64,
    /// New commits.
    pub commits: u32,
    /// Changed files.
    pub files: u32,
    /// Added lines.
    pub added: u32,
    /// Removed lines.
    pub removed: u32,
}
