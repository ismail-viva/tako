//! `project`: a body of work with its own task keys.

use tako_core::KeyPrefix;
use tako_core::UnixMs;
use tako_core::ids::{AgentId, ProjectId};
use tako_core::status::ProjectStatus;

use super::table_row;

table_row! {
    /// One project.
    Project = "project", id ProjectId {
        /// Display name.
        name: String,
        /// Unique task key prefix, e.g. `SHOP`.
        key_prefix: KeyPrefix,
        /// Description.
        description: Option<String>,
        /// Lifecycle status.
        status: ProjectStatus,
        /// Lead agent (set null when the agent is deleted).
        lead_agent_id: Option<AgentId>,
        /// Number for the next task key (above 0).
        next_task_no: u32,
        /// When it was archived.
        archived_at: Option<UnixMs>,
    }
}
