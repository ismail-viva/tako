//! Workflow resolution (plan step 10.1): which workflow version one task workspace runs.
//!
//! Each workspace of a task resolves on its own, first match wins:
//!
//! 1. the task's own override for that workspace (`task_workspace.workflow_override_id`);
//! 2. the task source's override: its mapping for the task type, then its default workflow;
//! 3. the project's mapping for this workspace and the task type (`project_workspace`);
//! 4. the workspace's own default for the task type (`workspace`);
//! 5. the project's default for the task type (`project`);
//! 6. the task type's global default (`task_type.default_workflow_id`);
//! 7. the generic fallback (the built-in `generic` template).
//!
//! A level counts only when its workflow is not archived and has a published current version;
//! otherwise resolution goes on to the next level. Levels that need a task type are skipped for
//! a task without one. [`override_for_task`] makes a task-level workflow as a private copy, so a
//! task override never changes a shared definition.

use rusqlite::{Connection, OptionalExtension, params};
use tako_core::UnixMs;
use tako_core::ids::{
    ProjectId, TaskSourceId, TaskTypeId, TaskWorkspaceId, WorkflowDefinitionId, WorkflowVersionId,
    WorkspaceId,
};
use tako_core::status::{
    ResolutionLevel, WorkflowMappingLevel, WorkflowScope, WorkflowVersionStatus,
};
use tako_core::workflow::templates;

use crate::DbError;
use crate::repo::workflow::{WorkflowDefinition, WorkflowVersion};
use crate::repo::{self, Column, write};

/// The workflow a task workspace runs and where that choice came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    /// The definition.
    pub definition_id: WorkflowDefinitionId,
    /// Its current published version, which a new track snapshots.
    pub version_id: WorkflowVersionId,
    /// The level that matched (feeds the Inherited / Override chip).
    pub level: ResolutionLevel,
}

/// What resolution reads about one task workspace.
struct Facts {
    project_id: ProjectId,
    workspace_id: WorkspaceId,
    task_type_id: Option<TaskTypeId>,
    source_id: Option<TaskSourceId>,
    override_id: Option<WorkflowDefinitionId>,
}

fn facts(conn: &Connection, id: TaskWorkspaceId) -> Result<Option<Facts>, DbError> {
    Ok(conn
        .query_row(
            "SELECT t.project_id, tw.workspace_id, t.task_type_id, t.source_id, \
             tw.workflow_override_id \
             FROM task_workspace tw JOIN task t ON t.id = tw.task_id WHERE tw.id = ?1",
            [id.to_string()],
            |r| {
                Ok(Facts {
                    project_id: Column::read_at(r, 0)?,
                    workspace_id: Column::read_at(r, 1)?,
                    task_type_id: Column::read_at(r, 2)?,
                    source_id: Column::read_at(r, 3)?,
                    override_id: Column::read_at(r, 4)?,
                })
            },
        )
        .optional()?)
}

/// The definition's current version, when it is usable: not archived and published.
fn usable(
    conn: &Connection,
    definition: WorkflowDefinitionId,
) -> Result<Option<WorkflowVersionId>, DbError> {
    Ok(conn
        .query_row(
            "SELECT v.id FROM workflow_definition d \
             JOIN workflow_version v ON v.id = d.current_version_id \
             WHERE d.id = ?1 AND d.archived_at IS NULL AND v.status = 'published'",
            [definition.to_string()],
            |r| Column::read_at(r, 0),
        )
        .optional()?)
}

fn mapping(
    conn: &Connection,
    level: WorkflowMappingLevel,
    scope_id: &str,
    task_type: TaskTypeId,
) -> Result<Option<WorkflowDefinitionId>, DbError> {
    Ok(conn
        .query_row(
            "SELECT workflow_definition_id FROM workflow_mapping \
             WHERE level = ?1 AND scope_id = ?2 AND task_type_id = ?3",
            params![level.as_str(), scope_id, task_type.to_string()],
            |r| Column::read_at(r, 0),
        )
        .optional()?)
}

/// One nullable column of one row; `None` when the row or the value is missing.
fn single<T>(conn: &Connection, sql: &str, id: &str) -> Result<Option<T>, DbError>
where
    Option<T>: Column,
{
    Ok(conn
        .query_row(sql, [id], |r| <Option<T> as Column>::read_at(r, 0))
        .optional()?
        .flatten())
}

/// Resolves the workflow for one task workspace; `None` when the task workspace doesn't exist
/// or not even the generic fallback is there (an unseeded database).
///
/// # Errors
///
/// A database error.
pub fn resolve(conn: &Connection, id: TaskWorkspaceId) -> Result<Option<Resolved>, DbError> {
    let Some(f) = facts(conn, id)? else {
        return Ok(None);
    };
    let mut candidates: Vec<(ResolutionLevel, Option<WorkflowDefinitionId>)> =
        vec![(ResolutionLevel::Task, f.override_id)];
    if let Some(source) = f.source_id {
        if let Some(ty) = f.task_type_id {
            candidates.push((
                ResolutionLevel::Source,
                mapping(conn, WorkflowMappingLevel::Source, &source.to_string(), ty)?,
            ));
        }
        candidates.push((
            ResolutionLevel::Source,
            single(
                conn,
                "SELECT default_workflow_id FROM task_source WHERE id = ?1",
                &source.to_string(),
            )?,
        ));
    }
    if let Some(ty) = f.task_type_id {
        let workspace = f.workspace_id.to_string();
        candidates.push((
            ResolutionLevel::ProjectWorkspace,
            mapping(conn, WorkflowMappingLevel::ProjectWorkspace, &workspace, ty)?,
        ));
        candidates.push((
            ResolutionLevel::Workspace,
            mapping(conn, WorkflowMappingLevel::Workspace, &workspace, ty)?,
        ));
        candidates.push((
            ResolutionLevel::Project,
            mapping(
                conn,
                WorkflowMappingLevel::Project,
                &f.project_id.to_string(),
                ty,
            )?,
        ));
        candidates.push((
            ResolutionLevel::Global,
            single(
                conn,
                "SELECT default_workflow_id FROM task_type WHERE id = ?1",
                &ty.to_string(),
            )?,
        ));
    }
    candidates.push((
        ResolutionLevel::Fallback,
        single(
            conn,
            "SELECT id FROM workflow_definition WHERE is_builtin = 1 AND template_code = ?1",
            templates::GENERIC,
        )?,
    ));
    for (level, definition) in candidates {
        if let Some(definition_id) = definition
            && let Some(version_id) = usable(conn, definition_id)?
        {
            return Ok(Some(Resolved {
                definition_id,
                version_id,
                level,
            }));
        }
    }
    Ok(None)
}

/// Gives one task workspace its own workflow: a task-scope definition holding `graph_json` as a
/// new published version, set as the workspace's override. The first call copies into a new
/// definition (with the ids given); later calls add versions to that same private definition.
/// Shared definitions and versions are never written. The caller validates the graph first.
///
/// # Errors
///
/// [`DbError::NotFound`] when the task workspace doesn't exist; a database or constraint error.
pub fn override_for_task(
    conn: &Connection,
    id: TaskWorkspaceId,
    graph_json: &str,
    name: &str,
    new_ids: (WorkflowDefinitionId, WorkflowVersionId),
    now: UnixMs,
) -> Result<WorkflowDefinitionId, DbError> {
    write(conn, |conn| {
        let Some(f) = facts(conn, id)? else {
            return Err(DbError::NotFound {
                table: "task_workspace",
                id: id.to_string(),
            });
        };
        // Reuse the workspace's own private definition; anything shared gets copied.
        let private = match f.override_id {
            Some(current) => {
                let def = repo::get::<WorkflowDefinition>(conn, current)?;
                def.filter(|d| {
                    d.data.scope == WorkflowScope::Task && d.data.scope_id == id.to_string()
                })
                .map(|d| d.id)
            }
            None => None,
        };
        let (definition_id, version_id) = new_ids;
        let definition_id = match private {
            Some(existing) => existing,
            None => {
                let data = WorkflowDefinition {
                    scope: WorkflowScope::Task,
                    scope_id: id.to_string(),
                    name: name.to_owned(),
                    description: String::new(),
                    template_code: None,
                    current_version_id: None,
                    is_builtin: false,
                    archived_at: None,
                };
                repo::insert(conn, definition_id, &data)?.id
            }
        };
        let next: u32 = conn.query_row(
            "SELECT ifnull(max(version), 0) + 1 FROM workflow_version WHERE definition_id = ?1",
            [definition_id.to_string()],
            |r| r.get(0),
        )?;
        let version = WorkflowVersion {
            definition_id,
            version: next,
            status: WorkflowVersionStatus::Published,
            graph_json: graph_json.to_owned(),
            published_at: Some(now),
        };
        repo::insert(conn, version_id, &version)?;
        conn.execute(
            "UPDATE workflow_definition SET current_version_id = ?1 WHERE id = ?2",
            [version_id.to_string(), definition_id.to_string()],
        )?;
        conn.execute(
            "UPDATE task_workspace SET workflow_override_id = ?1 WHERE id = ?2",
            [definition_id.to_string(), id.to_string()],
        )?;
        Ok(definition_id)
    })
}

/// Takes the task-level override off one task workspace, so it resolves from the levels above
/// again (the Override chip's reset). The private definition stays for runs that used it.
///
/// # Errors
///
/// A database error.
pub fn clear_override(conn: &Connection, id: TaskWorkspaceId) -> Result<bool, DbError> {
    write(conn, |conn| {
        Ok(conn.execute(
            "UPDATE task_workspace SET workflow_override_id = NULL WHERE id = ?1",
            [id.to_string()],
        )? == 1)
    })
}
