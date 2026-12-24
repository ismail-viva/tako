//! `role` and `stage_type`: the roles agents and workflow stages name, and your own stage types.
//!
//! The built-in roles are rows here (`is_builtin`), added by the migration from tako-core's
//! [`tako_core::role::BUILT_IN`]; the built-in stage types stay in tako-core.

use rusqlite::Connection;
use tako_core::ids::{RoleId, StageTypeId};
use tako_core::{RoleCode, UnixMs};

use super::table_row;
use crate::DbError;

table_row! {
    /// One role.
    Role = "role", id RoleId {
        /// Its code, unique; what agents, assignments and workflow graphs store.
        code: RoleCode,
        /// Display name.
        name: String,
        /// What the role does, in a line.
        description: String,
        /// Shipped with Tako; never changed or archived.
        is_builtin: bool,
        /// Order in lists.
        sort: i64,
        /// When it was archived: kept for the rows that name it, offered to no new ones.
        archived_at: Option<UnixMs>,
    }
}

table_row! {
    /// One of your own stage types.
    StageType = "stage_type", id StageTypeId {
        /// Its code, unique; a workflow stage's `kind`.
        code: RoleCode,
        /// Display name.
        name: String,
        /// What an agent on a stage of this type is told to do.
        guidance: String,
        /// JSON array of the fields a stage of this type passes on (tako-core `Output`).
        passes_json: String,
        /// When it was archived.
        archived_at: Option<UnixMs>,
    }
}

/// Whether a role with `code` exists and isn't archived.
///
/// # Errors
///
/// A database error.
pub fn is_live(conn: &Connection, code: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM role WHERE code = ?1 AND archived_at IS NULL)",
        [code],
        |r| r.get(0),
    )?)
}

/// Whether one of your stage types with `code` exists and isn't archived.
///
/// # Errors
///
/// A database error.
pub fn stage_type_is_live(conn: &Connection, code: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM stage_type WHERE code = ?1 AND archived_at IS NULL)",
        [code],
        |r| r.get(0),
    )?)
}

/// Where the role `code` is used: agents that aren't retired, open assignments and project
/// defaults. Workflow graphs are the caller's to check.
///
/// # Errors
///
/// A database error.
pub fn uses(conn: &Connection, code: &str) -> Result<u32, DbError> {
    Ok(conn.query_row(
        "SELECT (SELECT count(*) FROM agent WHERE role = ?1 AND status <> 'retired')
              + (SELECT count(*) FROM task_workspace_agent
                 WHERE role = ?1 AND unassigned_at IS NULL)
              + (SELECT count(*) FROM project_role_default WHERE role = ?1)",
        [code],
        |r| r.get(0),
    )?)
}
