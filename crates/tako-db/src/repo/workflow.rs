//! `workflow_definition`, `workflow_version` and `workflow_mapping`: versioned workflow
//! blueprints and which one a task type uses at each level (step 9.3).

use tako_core::UnixMs;
use tako_core::ids::{TaskTypeId, WorkflowDefinitionId, WorkflowMappingId, WorkflowVersionId};
use tako_core::status::{WorkflowMappingLevel, WorkflowScope, WorkflowVersionStatus};

use super::table_row;

table_row! {
    /// A reusable workflow. Its graph lives in versions; `current_version_id` is the one new
    /// runs use.
    WorkflowDefinition = "workflow_definition", id WorkflowDefinitionId {
        /// Global, project, workspace, source or task.
        scope: WorkflowScope,
        /// Empty for global, else the scope's row id.
        scope_id: String,
        /// Display name.
        name: String,
        /// Description.
        description: String,
        /// The built-in template it came from.
        template_code: Option<String>,
        /// The published version new runs use (set null if it goes).
        current_version_id: Option<WorkflowVersionId>,
        /// One of the built-in templates.
        is_builtin: bool,
        /// When it was archived.
        archived_at: Option<UnixMs>,
    }
}

table_row! {
    /// One version of a definition. A published version never changes (a trigger refuses it);
    /// runs snapshot its id.
    WorkflowVersion = "workflow_version", id WorkflowVersionId {
        /// The definition (cascade).
        definition_id: WorkflowDefinitionId,
        /// 1, 2, 3... per definition.
        version: u32,
        /// Draft, published or retired.
        status: WorkflowVersionStatus,
        /// The tako-core `WorkflowDoc` as JSON (a format 1 graph in versions from before it).
        graph_json: String,
        /// When it was published; set exactly when it is not a draft.
        published_at: Option<UnixMs>,
    }
}

table_row! {
    /// Which workflow a task type uses at one level (source, project, workspace, or a project's
    /// choice for one workspace).
    WorkflowMapping = "workflow_mapping", id WorkflowMappingId {
        /// The level.
        level: WorkflowMappingLevel,
        /// The source, project or workspace id.
        scope_id: String,
        /// The task type (cascade).
        task_type_id: TaskTypeId,
        /// The workflow (cascade).
        workflow_definition_id: WorkflowDefinitionId,
    }
}
