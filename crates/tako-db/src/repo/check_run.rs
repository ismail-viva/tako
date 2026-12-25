//! `check_run`: one test, review or verification result.

use tako_core::ids::{CheckRunId, SessionId, StageExecutionId, TaskId};
use tako_core::status::{CheckKind, CheckStatus};

use super::table_row;

table_row! {
    /// One check result (deleted with its task).
    CheckRun = "check_run", id CheckRunId {
        /// The task.
        task_id: TaskId,
        /// The task's iteration when it ran, from 1.
        iteration: u32,
        /// What kind of check.
        kind: CheckKind,
        /// Its result.
        status: CheckStatus,
        /// One-line summary.
        summary: String,
        /// Markdown: failures, findings, logs.
        details: Option<String>,
        /// JSON array: each acceptance criterion with met and a note.
        criteria_json: Option<String>,
        /// The session that ran it (set null when the session goes). Null for the daemon's
        /// final verification.
        session_id: Option<SessionId>,
        /// The stage attempt it ran in (set null).
        stage_execution_id: Option<StageExecutionId>,
    }
}
