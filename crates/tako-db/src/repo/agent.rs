//! `agent`: a configured agent on the team.

use tako_core::ids::{AgentId, CliAdapterId};
use tako_core::status::{AgentStatus, WorktreeMode};
use tako_core::{CodeName, RoleCode};

use super::table_row;

table_row! {
    /// One agent: who it is, what it runs and how it works.
    Agent = "agent", id AgentId {
        /// Display name.
        name: String,
        /// Unique code name used in handles and mentions.
        code_name: CodeName,
        /// What the agent does: a code in `role`.
        role: RoleCode,
        /// Job title.
        title: Option<String>,
        /// Icon name.
        icon: Option<String>,
        /// Color.
        color: Option<String>,
        /// Whether the agent takes work.
        status: AgentStatus,
        /// Rank for ordering and seniority.
        rank: i64,
        /// Standing instructions.
        instructions: Option<String>,
        /// JSON object of permissions.
        permissions_json: String,
        /// The CLI it runs (restrict: an adapter in use can't be deleted).
        cli_adapter_id: CliAdapterId,
        /// Model name passed to the CLI on the Balanced profile, and on the other two when
        /// theirs is empty.
        model: Option<String>,
        /// The model on the Economy profile.
        model_economy: Option<String>,
        /// The model on the Performance profile.
        model_performance: Option<String>,
        /// Extra CLI arguments.
        extra_args: Option<String>,
        /// Worktree mode for new assignments.
        default_worktree_mode: WorktreeMode,
        /// Most sessions it may run at once (above 0).
        max_concurrent_sessions: u32,
    }
}
