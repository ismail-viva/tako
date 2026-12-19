//! `task_source`: where a project's tasks come from (manual, GitHub...), step 9.4.
//!
//! Every project has one manual source, made by a trigger when the project is inserted (and by
//! migration 0007 for older projects) with the project's own id.

use rusqlite::{Connection, OptionalExtension};
use tako_core::UnixMs;
use tako_core::ids::{ProjectId, TaskSourceId, TaskTypeId, WorkflowDefinitionId};
use tako_core::status::{LifecycleState, TaskSourceKind};

use super::{Record, parsed, table_row};
use crate::DbError;

table_row! {
    /// One task source of a project.
    TaskSource = "task_source", id TaskSourceId {
        /// The project (cascade).
        project_id: ProjectId,
        /// Manual, GitHub, GitLab, Slack or Planio.
        kind: TaskSourceKind,
        /// Display name, unique in the project.
        name: String,
        /// JSON object of connection details (never tokens).
        config_json: String,
        /// JSON object of import filters.
        filters_json: String,
        /// The lifecycle state new items start in.
        initial_state: LifecycleState,
        /// Task type for new items (set null).
        default_type_id: Option<TaskTypeId>,
        /// Workflow for new items (set null).
        default_workflow_id: Option<WorkflowDefinitionId>,
        /// Priority for new items, 0 to 4.
        default_priority: Option<u32>,
        /// JSON object of auto-import, auto-approve, auto-start and assignment policies.
        policies_json: String,
        /// Where the last sync stopped.
        sync_cursor: Option<String>,
        /// When it last synced.
        last_synced_at: Option<UnixMs>,
        /// When it was archived.
        archived_at: Option<UnixMs>,
    }
}

/// The project's manual source.
///
/// # Errors
///
/// A database error.
pub fn manual(
    conn: &Connection,
    project_id: ProjectId,
) -> Result<Option<Record<TaskSource>>, DbError> {
    let id = conn
        .query_row(
            "SELECT id FROM task_source WHERE project_id = ?1 AND kind = 'manual'",
            [project_id.to_string()],
            |r| parsed::<TaskSourceId>(r, 0),
        )
        .optional()?;
    match id {
        Some(id) => super::get(conn, id),
        None => Ok(None),
    }
}
