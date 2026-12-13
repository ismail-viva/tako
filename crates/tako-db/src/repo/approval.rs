//! `approval`: anything that needs you.

use tako_core::UnixMs;
use tako_core::ids::{AgentId, ApprovalId, ProjectId, SessionId, TaskId};
use tako_core::status::{ApprovalStatus, ApprovalType};

use super::table_row;

table_row! {
    /// One request for your decision; these are your only notifications.
    Approval = "approval", id ApprovalId {
        /// The project (restrict).
        project_id: ProjectId,
        /// The task, if any (cascade).
        task_id: Option<TaskId>,
        /// The agent asking; `None` means the orchestrator (set null).
        requested_by_agent_id: Option<AgentId>,
        /// What it asks for (the `type` column).
        approval_type ("type"): ApprovalType,
        /// Title.
        title: String,
        /// For work: the review summary.
        body: Option<String>,
        /// JSON array of choices for a clarification.
        options_json: Option<String>,
        /// Where it stands.
        status: ApprovalStatus,
        /// Your answer.
        answer: Option<String>,
        /// Your feedback; also saved as a task note.
        decision_note: Option<String>,
        /// When you were notified.
        notified_at: Option<UnixMs>,
        /// When you decided.
        decided_at: Option<UnixMs>,
        /// The session that asked (set null when the session goes).
        session_id: Option<SessionId>,
    }
}
