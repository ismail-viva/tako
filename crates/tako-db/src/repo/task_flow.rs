//! The multi-workspace flow's per-task rows (step 9.4): lifecycle transitions, intake decisions
//! and links to external items, plus the flow columns migration 0007 added to `task` and
//! `task_workspace`.
//!
//! The flow columns are read and written here, not through [`super::task::Task`], so the old
//! pipeline's code keeps working unchanged while both exist.

use rusqlite::{Connection, OptionalExtension, params};
use tako_core::UnixMs;
use tako_core::ids::{
    IntakeDecisionId, TaskExternalRefId, TaskId, TaskSourceId, TaskTransitionId, TaskTypeId,
    TaskWorkspaceId, WorkflowDefinitionId,
};
use tako_core::status::{DecisionMaker, LifecycleState, Recommender, TransitionActor};

use super::{Column, Record, table_row, write};
use crate::DbError;

table_row! {
    /// One lifecycle move of a task.
    TaskTransition = "task_transition", id TaskTransitionId {
        /// The task (cascade).
        task_id: TaskId,
        /// Where it was; none for the first row.
        from_state: Option<LifecycleState>,
        /// Where it went.
        to_state: LifecycleState,
        /// The lifecycle event (or `migrate`).
        event: String,
        /// Who moved it.
        actor_kind: TransitionActor,
        /// The agent, rule or source behind it.
        actor_id: Option<String>,
        /// Why.
        reason: Option<String>,
    }
}

table_row! {
    /// One intake decision about a task, or one human override of an earlier one.
    IntakeDecision = "intake_decision", id IntakeDecisionId {
        /// The task (cascade).
        task_id: TaskId,
        /// The workspace it is about, if any (cascade).
        task_workspace_id: Option<TaskWorkspaceId>,
        /// What was decided (type, workspaces, workflow, agent, priority...).
        field: String,
        /// The value, as JSON.
        value_json: String,
        /// Why.
        reason: Option<String>,
        /// 0 to 100 percent, for agent decisions.
        confidence: Option<u32>,
        /// Agent, rule or human.
        decided_by: DecisionMaker,
        /// The decision this one overrides (set null).
        overrides_id: Option<IntakeDecisionId>,
    }
}

table_row! {
    /// A task's link to the item it came from (an issue, a pull request, a message).
    TaskExternalRef = "task_external_ref", id TaskExternalRefId {
        /// The task (cascade).
        task_id: TaskId,
        /// The source (cascade).
        source_id: TaskSourceId,
        /// The item's id in the source, unique per source.
        external_id: String,
        /// The item's web address.
        url: Option<String>,
        /// When it last synced.
        synced_at: Option<UnixMs>,
    }
}

/// The flow columns of one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskFlow {
    /// The task type (set null).
    pub task_type_id: Option<TaskTypeId>,
    /// Where it came from (set null).
    pub source_id: Option<TaskSourceId>,
    /// Its board column.
    pub lifecycle_state: LifecycleState,
    /// The state it was blocked in.
    pub blocked_from_state: Option<LifecycleState>,
    /// The Backlog "Needs answer" badge.
    pub needs_answer: bool,
    /// Percent of required stages done.
    pub progress: u32,
    /// JSON array of labels.
    pub labels_json: String,
    /// JSON object of the type's custom field values.
    pub fields_json: String,
}

/// Reads a task's flow columns.
///
/// # Errors
///
/// A database error.
pub fn flow(conn: &Connection, task_id: TaskId) -> Result<Option<TaskFlow>, DbError> {
    Ok(conn
        .query_row(
            "SELECT task_type_id, source_id, lifecycle_state, blocked_from_state, needs_answer, \
             progress, labels_json, fields_json FROM task WHERE id = ?1",
            [task_id.to_string()],
            |r| {
                Ok(TaskFlow {
                    task_type_id: Column::read_at(r, 0)?,
                    source_id: Column::read_at(r, 1)?,
                    lifecycle_state: Column::read_at(r, 2)?,
                    blocked_from_state: Column::read_at(r, 3)?,
                    needs_answer: r.get(4)?,
                    progress: r.get(5)?,
                    labels_json: r.get(6)?,
                    fields_json: r.get(7)?,
                })
            },
        )
        .optional()?)
}

/// Writes a task's flow columns; false when there is no such task.
///
/// # Errors
///
/// A database error, or a constraint error for a bad value.
pub fn set_flow(conn: &Connection, task_id: TaskId, flow: &TaskFlow) -> Result<bool, DbError> {
    write(conn, |conn| {
        let changed = conn.execute(
            "UPDATE task SET task_type_id = ?2, source_id = ?3, lifecycle_state = ?4, \
             blocked_from_state = ?5, needs_answer = ?6, progress = ?7, labels_json = ?8, \
             fields_json = ?9 WHERE id = ?1",
            params![
                task_id.to_string(),
                flow.task_type_id.to_value(),
                flow.source_id.to_value(),
                flow.lifecycle_state.to_value(),
                flow.blocked_from_state.to_value(),
                flow.needs_answer,
                flow.progress,
                flow.labels_json,
                flow.fields_json,
            ],
        )?;
        Ok(changed == 1)
    })
}

/// The flow columns of one task workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskWorkspaceFlow {
    /// A task-level workflow copy for this workspace (set null).
    pub workflow_override_id: Option<WorkflowDefinitionId>,
    /// The task workspace this one waits for (set null).
    pub depends_on_task_workspace_id: Option<TaskWorkspaceId>,
    /// Where its work merges; none means the workspace's default branch.
    pub target_branch: Option<String>,
    /// Who picked this workspace.
    pub recommended_by: Option<Recommender>,
}

/// Reads a task workspace's flow columns.
///
/// # Errors
///
/// A database error.
pub fn workspace_flow(
    conn: &Connection,
    id: TaskWorkspaceId,
) -> Result<Option<TaskWorkspaceFlow>, DbError> {
    Ok(conn
        .query_row(
            "SELECT workflow_override_id, depends_on_task_workspace_id, target_branch, \
             recommended_by FROM task_workspace WHERE id = ?1",
            [id.to_string()],
            |r| {
                Ok(TaskWorkspaceFlow {
                    workflow_override_id: Column::read_at(r, 0)?,
                    depends_on_task_workspace_id: Column::read_at(r, 1)?,
                    target_branch: r.get(2)?,
                    recommended_by: Column::read_at(r, 3)?,
                })
            },
        )
        .optional()?)
}

/// Writes a task workspace's flow columns; false when there is no such row.
///
/// # Errors
///
/// A database error, or a constraint error for a bad value.
pub fn set_workspace_flow(
    conn: &Connection,
    id: TaskWorkspaceId,
    flow: &TaskWorkspaceFlow,
) -> Result<bool, DbError> {
    write(conn, |conn| {
        let changed = conn.execute(
            "UPDATE task_workspace SET workflow_override_id = ?2, \
             depends_on_task_workspace_id = ?3, target_branch = ?4, recommended_by = ?5 \
             WHERE id = ?1",
            params![
                id.to_string(),
                flow.workflow_override_id.to_value(),
                flow.depends_on_task_workspace_id.to_value(),
                flow.target_branch,
                flow.recommended_by.to_value(),
            ],
        )?;
        Ok(changed == 1)
    })
}

/// A task's lifecycle moves, oldest first.
///
/// # Errors
///
/// A database error.
pub fn transitions(
    conn: &Connection,
    task_id: TaskId,
) -> Result<Vec<Record<TaskTransition>>, DbError> {
    let mut all = super::list_by::<TaskTransition>(conn, "task_id", &task_id)?;
    all.sort_by_key(|r| r.created_at);
    Ok(all)
}
