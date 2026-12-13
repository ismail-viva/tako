//! `agent_session`, `session_status_change`, `terminal_snapshot` and `file_claim`.

use tako_core::UnixMs;
use tako_core::ids::{
    AgentId, AssignmentId, FileClaimId, ProjectId, SessionId, SessionStatusChangeId, TaskId,
    TaskWorkspaceId, TerminalSnapshotId,
};
use tako_core::status::{CloseReason, SessionStatus, StatusChangeActor, StopReason, WorktreeMode};

use super::table_row;

table_row! {
    /// One CLI conversation running for an assignment (or a project-level session such as the
    /// planner). At most one live (not closed) session per assignment and per handle.
    AgentSession = "agent_session", id SessionId {
        /// The assignment; null only for project-level sessions.
        assignment_id: Option<AssignmentId>,
        /// The project (copied for fast lookups).
        project_id: ProjectId,
        /// The agent (copied).
        agent_id: AgentId,
        /// The task (copied).
        task_id: Option<TaskId>,
        /// The task workspace (copied).
        task_workspace_id: Option<TaskWorkspaceId>,
        /// Tab number within the assignment (or project), from 1.
        seq: u32,
        /// e.g. `nova@SHOP-42.be`.
        handle: String,
        /// Runtime state.
        status: SessionStatus,
        /// Why it stopped.
        stop_reason: Option<StopReason>,
        /// Worktree mode in effect.
        worktree_mode: WorktreeMode,
        /// Where it runs.
        worktree_path: String,
        /// Own branch in own mode, else the task branch.
        branch: String,
        /// Null when not running.
        pid: Option<u32>,
        /// Last PTY width.
        cols: Option<u32>,
        /// Last PTY height.
        rows: Option<u32>,
        /// The CLI's session id.
        resume_token: Option<String>,
        /// The CLI's transcript file.
        transcript_path: Option<String>,
        /// Bytes copied into `transcript_entry`.
        transcript_offset: i64,
        /// sha-256 of `TAKO_TOKEN`, as hex.
        token_hash: String,
        /// Last PTY output.
        last_output_at: Option<UnixMs>,
        /// Last heartbeat (every 5 s while alive).
        last_heartbeat_at: Option<UnixMs>,
        /// Last time you attached.
        last_attached_at: Option<UnixMs>,
        /// When the process started.
        started_at: Option<UnixMs>,
        /// When it stopped.
        stopped_at: Option<UnixMs>,
        /// When it completed.
        completed_at: Option<UnixMs>,
        /// When it closed; a closed session frees its assignment and handle.
        closed_at: Option<UnixMs>,
        /// Why it closed.
        closed_reason: Option<CloseReason>,
    }
}

table_row! {
    /// One entry of a session's status history (deleted with the session).
    SessionStatusChange = "session_status_change", id SessionStatusChangeId {
        /// The session.
        session_id: SessionId,
        /// The status before; null for the first entry.
        from_status: Option<SessionStatus>,
        /// The status after.
        to_status: SessionStatus,
        /// e.g. shutdown, `idle_pattern`, tako done.
        reason: Option<String>,
        /// Who moved it.
        actor_type: StatusChangeActor,
    }
}

table_row! {
    /// The last screen of a session, so a restart can show it (one per session).
    TerminalSnapshot = "terminal_snapshot", id TerminalSnapshotId {
        /// The session.
        session_id: SessionId,
        /// Grid width.
        cols: u32,
        /// Grid height.
        rows: u32,
        /// Grid and scrollback, zstd ([`crate::blob`]).
        grid_zstd: Vec<u8>,
    }
}

table_row! {
    /// A path a session claims in a shared worktree (deleted with its session or task
    /// workspace). Open while `released_at` is null.
    FileClaim = "file_claim", id FileClaimId {
        /// The task workspace.
        task_workspace_id: TaskWorkspaceId,
        /// The claiming session.
        session_id: SessionId,
        /// e.g. `src/auth/**`.
        path_glob: String,
        /// Why.
        note: Option<String>,
        /// When the claim lapses.
        expires_at: Option<UnixMs>,
        /// When it was released.
        released_at: Option<UnixMs>,
    }
}
