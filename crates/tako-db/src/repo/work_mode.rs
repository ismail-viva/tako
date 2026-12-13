//! `work_mode`: how a task is worked (global or per project).

use tako_core::UnixMs;
use tako_core::ids::{ProjectId, WorkModeId};

use super::table_row;

table_row! {
    /// One work mode. No project means global; a project row overrides the global one with the
    /// same code.
    WorkMode = "work_mode", id WorkModeId {
        /// Project, or none for global (cascade).
        project_id: Option<ProjectId>,
        /// Code, unique per project or globally.
        code: String,
        /// Display name.
        name: String,
        /// Description.
        description: Option<String>,
        /// Instructions given to agents.
        instructions: String,
        /// JSON array of work item kinds, in order.
        work_item_order_json: Option<String>,
        /// Whether a plan needs approval; none means the project default.
        plan_approval: Option<bool>,
        /// JSON array of required checks.
        required_checks_json: Option<String>,
        /// Whether agents may change code.
        allow_code_changes: bool,
        /// Definition of done.
        definition_of_done: Option<String>,
        /// Shipped with Tako.
        is_builtin: bool,
        /// When it was archived.
        archived_at: Option<UnixMs>,
    }
}
