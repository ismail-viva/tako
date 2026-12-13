//! `agent`: a configured agent on the team.

use tako_core::CodeName;
use tako_core::ids::{AgentId, CliAdapterId};
use tako_core::status::{AgentRole, AgentStatus, WorktreeMode};

use super::table_row;

table_row! {
    /// One agent: who it is, what it runs and how it works.
    Agent = "agent", id AgentId {
        /// Display name.
        name: String,
        /// Unique code name used in handles and mentions.
        code_name: CodeName,
        /// What the agent does.
        role: AgentRole,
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
        /// The agent this one reports to (set null when that agent is deleted).
        reports_to_agent_id: Option<AgentId>,
        /// JSON array of capabilities.
        capabilities_json: String,
        /// Standing instructions.
        instructions: Option<String>,
        /// JSON object of permissions.
        permissions_json: String,
        /// The CLI it runs (restrict: an adapter in use can't be deleted).
        cli_adapter_id: CliAdapterId,
        /// Model name passed to the CLI.
        model: Option<String>,
        /// Extra CLI arguments.
        extra_args: Option<String>,
        /// Worktree mode for new assignments.
        default_worktree_mode: WorktreeMode,
        /// Most sessions it may run at once (above 0).
        max_concurrent_sessions: u32,
    }
}
