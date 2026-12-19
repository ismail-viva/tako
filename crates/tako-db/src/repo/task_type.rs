//! `task_type`: the task type registry (global or per project), step 9.3.

use tako_core::UnixMs;
use tako_core::ids::{ProjectId, TaskTypeId, WorkflowDefinitionId};

use super::table_row;

table_row! {
    /// One task type. No project means global; a project row overrides the global one with the
    /// same code.
    TaskType = "task_type", id TaskTypeId {
        /// Project, or none for global (cascade).
        project_id: Option<ProjectId>,
        /// Code, unique per project or globally.
        code: String,
        /// Display name.
        name: String,
        /// One line on what it is for (intake reads it).
        description: String,
        /// Icon name the app maps to a glyph.
        icon: String,
        /// `#RRGGBB`.
        color: String,
        /// The global default workflow for this type (set null if the definition goes).
        default_workflow_id: Option<WorkflowDefinitionId>,
        /// JSON array of workspace ids every task of this type must include.
        required_workspace_ids_json: String,
        /// JSON array of custom field definitions (tako-core `FieldDef`).
        fields_schema_json: String,
        /// The work mode code it replaced, if any.
        work_mode_code: Option<String>,
        /// Shipped with Tako.
        is_builtin: bool,
        /// When it was archived.
        archived_at: Option<UnixMs>,
    }
}
