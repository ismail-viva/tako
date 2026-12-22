//! Built-in task types and workflow templates (step 9.3). They come from tako-core
//! (`task_type::BUILTIN`, `workflow::templates`), not from a seed file, since the app, the CLI
//! and the daemon validate against the same definitions.
//!
//! A new built-in workflow gets version 1, published at the seed time, as its current version.
//! Later template changes need a new version (published versions never change), so they are not
//! brought up to date here. Seeding also makes typeless tasks Features.

use rusqlite::Connection;
use tako_core::ids::{WorkflowDefinitionId, WorkflowVersionId};
use tako_core::status::{WorkflowScope, WorkflowVersionStatus};
use tako_core::task_type::{self, Builtin};
use tako_core::workflow::templates::{self, Template};

use super::{SEED_TIME, Shipped, ensure, fixed_random};
use crate::DbError;
use crate::repo::task_type::TaskType;
use crate::repo::workflow::{WorkflowDefinition, WorkflowVersion};
use crate::repo::{self};

/// The fixed id of the built-in definition for template `code`.
#[must_use]
pub fn definition_id(code: &str) -> WorkflowDefinitionId {
    WorkflowDefinitionId::from_parts(SEED_TIME, fixed_random("workflow_definition", code))
}

/// The fixed id of version 1 of the built-in definition for template `code`.
#[must_use]
pub fn version_id(code: &str) -> WorkflowVersionId {
    WorkflowVersionId::from_parts(SEED_TIME, fixed_random("workflow_version", code))
}

fn definition_row(template: &Template) -> WorkflowDefinition {
    WorkflowDefinition {
        scope: WorkflowScope::Global,
        scope_id: String::new(),
        name: template.name.to_owned(),
        description: template.description.to_owned(),
        template_code: Some(template.code.to_owned()),
        current_version_id: None,
        is_builtin: true,
        archived_at: None,
    }
}

fn task_type_row(builtin: &Builtin) -> TaskType {
    TaskType {
        project_id: None,
        code: builtin.code.to_owned(),
        name: builtin.name.to_owned(),
        description: builtin.description.to_owned(),
        icon: builtin.icon.to_owned(),
        color: builtin.color.to_owned(),
        default_workflow_id: Some(definition_id(builtin.workflow)),
        required_workspace_ids_json: "[]".to_owned(),
        fields_schema_json: "[]".to_owned(),
        is_builtin: true,
        archived_at: None,
    }
}

/// Adds the missing built-in workflows (with their first version) and task types; returns how
/// many rows it added.
pub(super) fn seed(conn: &Connection, superseded: &[Shipped]) -> Result<usize, DbError> {
    let mut added = 0;
    // The legacy pipeline is inserted by migration 0008 with these same ids; this keeps a
    // database that lost it whole.
    for template in templates::ALL.iter().chain([&templates::LEGACY]) {
        if !ensure(conn, &definition_row(template), false, superseded)? {
            continue;
        }
        let graph_json = (template.graph)().to_json().map_err(|e| DbError::Seed {
            file: "tako-core workflow templates",
            message: format!("{}: {e}", template.code),
        })?;
        let version = WorkflowVersion {
            definition_id: definition_id(template.code),
            version: 1,
            status: WorkflowVersionStatus::Published,
            graph_json,
            published_at: Some(SEED_TIME),
        };
        repo::insert(conn, version_id(template.code), &version)?;
        conn.execute(
            "UPDATE workflow_definition SET current_version_id = ?1 WHERE id = ?2",
            [
                version_id(template.code).to_string(),
                definition_id(template.code).to_string(),
            ],
        )?;
        added += 2;
    }
    for builtin in task_type::BUILTIN {
        added += usize::from(ensure(conn, &task_type_row(builtin), false, superseded)?);
    }
    backfill_task_types(conn)?;
    Ok(added)
}

/// Makes every task without a type a Feature. Not counted as seeded rows.
fn backfill_task_types(conn: &Connection) -> Result<(), DbError> {
    conn.execute(
        "UPDATE task SET task_type_id = \
             (SELECT id FROM task_type WHERE project_id IS NULL AND code = 'feature') \
         WHERE task_type_id IS NULL",
        [],
    )?;
    Ok(())
}
