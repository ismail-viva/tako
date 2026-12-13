//! `work_item` and `work_item_dependency`: the pieces a task is split into.
//!
//! Insert dependencies with [`add_dependency`], which refuses cycles.

use rusqlite::Connection;
use tako_core::UnixMs;
use tako_core::ids::{
    AgentId, AssignmentId, CheckRunId, TaskId, TaskWorkspaceId, WorkItemDependencyId, WorkItemId,
};
use tako_core::status::{WorkItemKind, WorkItemStatus};

use super::{Record, Row, closes_cycle, table_row, write};
use crate::DbError;

table_row! {
    /// One piece of a task for one assignment: the plan, delegation and retry unit (deleted with
    /// its task).
    WorkItem = "work_item", id WorkItemId {
        /// The task.
        task_id: TaskId,
        /// The task workspace (restrict); `None` for cross-workspace items.
        task_workspace_id: Option<TaskWorkspaceId>,
        /// The assignment doing it (set null); `None` until assigned.
        assignment_id: Option<AssignmentId>,
        /// What it asks for.
        kind: WorkItemKind,
        /// Title.
        title: String,
        /// What to do and how it's checked.
        description: Option<String>,
        /// Where it stands.
        status: WorkItemStatus,
        /// Raised on each retry or reassignment, from 1.
        attempt: u32,
        /// The failed check a fix item came from (restrict).
        source_check_run_id: Option<CheckRunId>,
        /// The planner or lead that created it (restrict).
        created_by_agent_id: Option<AgentId>,
        /// Summary from `tako work done` or `fail`.
        result: Option<String>,
        /// When work started.
        started_at: Option<UnixMs>,
        /// When it finished.
        finished_at: Option<UnixMs>,
    }
}

table_row! {
    /// A work item that waits until another is done (both cascade).
    WorkItemDependency = "work_item_dependency", id WorkItemDependencyId {
        /// The item that waits.
        work_item_id: WorkItemId,
        /// The item it waits on.
        depends_on_work_item_id: WorkItemId,
    }
}

/// Makes `work_item_id` wait on `depends_on_work_item_id`.
///
/// # Errors
///
/// [`DbError::DependencyCycle`] when the edge points at the item itself or the other item already
/// waits on this one, directly or through others; a [`Unique`](crate::Constraint::Unique)
/// violation when the edge exists; a foreign key violation when either item is missing.
pub fn add_dependency(
    conn: &Connection,
    id: WorkItemDependencyId,
    work_item_id: WorkItemId,
    depends_on_work_item_id: WorkItemId,
) -> Result<Record<WorkItemDependency>, DbError> {
    write(conn, |conn| {
        if would_close_cycle(conn, work_item_id, depends_on_work_item_id)? {
            return Err(DbError::DependencyCycle {
                table: WorkItemDependency::TABLE,
                from: work_item_id.to_string(),
                to: depends_on_work_item_id.to_string(),
            });
        }
        super::insert(
            conn,
            id,
            &WorkItemDependency {
                work_item_id,
                depends_on_work_item_id,
            },
        )
    })
}

/// Whether `work_item_id` waiting on `depends_on_work_item_id` would close a cycle.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn would_close_cycle(
    conn: &Connection,
    work_item_id: WorkItemId,
    depends_on_work_item_id: WorkItemId,
) -> Result<bool, DbError> {
    closes_cycle(
        conn,
        WorkItemDependency::TABLE,
        "work_item_id",
        "depends_on_work_item_id",
        &work_item_id.to_string(),
        &depends_on_work_item_id.to_string(),
    )
}
