//! A setting's value where it is used: the agent's row wins, then the workspace's, the
//! project's, the global one, and last the schema default.

use rusqlite::Connection;
use serde_json::Value;
use tako_core::ids::{AgentId, ProjectId, TaskId, TaskSourceId, WorkspaceId};
use tako_core::status::SettingScope;
use tako_db::repo::{self, setting::Setting};

use crate::{ConfigError, schema};

/// Where a setting is read: any of these may be unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Context {
    /// The project.
    pub project: Option<ProjectId>,
    /// The workspace.
    pub workspace: Option<WorkspaceId>,
    /// The agent.
    pub agent: Option<AgentId>,
    /// The task's source.
    pub source: Option<TaskSourceId>,
    /// The task.
    pub task: Option<TaskId>,
}

/// A resolved value and where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    /// The value.
    pub value: Value,
    /// The scope of the row it came from; `None` for the schema default.
    pub from: Option<SettingScope>,
}

/// Lookup order, most specific first: the task's own row, its source's, then the agent's.
pub const ORDER: [SettingScope; 6] = [
    SettingScope::Task,
    SettingScope::Source,
    SettingScope::Agent,
    SettingScope::Workspace,
    SettingScope::Project,
    SettingScope::Global,
];

/// Resolves `key` for `ctx` from `rows` (any mix of scopes and keys). Rows at a scope the key
/// doesn't allow are ignored.
///
/// # Errors
///
/// [`ConfigError::Invalid`] for an unknown key or a stored value that isn't JSON.
pub fn resolve(rows: &[Setting], key: &str, ctx: Context) -> Result<Resolved, ConfigError> {
    let def = schema::find(key).ok_or_else(|| ConfigError::Invalid {
        at: key.to_owned(),
        problem: "is not a Tako setting".into(),
    })?;
    for scope in ORDER {
        if !def.scopes.allows(scope) {
            continue;
        }
        let Some(scope_id) = scope_id(scope, ctx) else {
            continue;
        };
        if let Some(row) = rows
            .iter()
            .find(|r| r.key == key && r.scope == scope && r.scope_id == scope_id)
        {
            let value =
                serde_json::from_str(&row.value_json).map_err(|e| ConfigError::Invalid {
                    at: format!("{key} ({scope})"),
                    problem: format!("holds a value that is not JSON: {e}"),
                })?;
            return Ok(Resolved {
                value,
                from: Some(scope),
            });
        }
    }
    Ok(Resolved {
        value: def.default_value(),
        from: None,
    })
}

/// Resolves `key` for `ctx` from the database.
///
/// # Errors
///
/// As [`resolve`], or [`ConfigError::Db`] when the read fails.
pub fn get(conn: &Connection, key: &str, ctx: Context) -> Result<Resolved, ConfigError> {
    let rows: Vec<Setting> = repo::list_by::<Setting>(conn, "key", &key.to_owned())?
        .into_iter()
        .map(|r| r.data)
        .collect();
    resolve(&rows, key, ctx)
}

/// The `scope_id` a row at `scope` has for `ctx`, if `ctx` names that level.
#[must_use]
pub fn scope_id(scope: SettingScope, ctx: Context) -> Option<String> {
    match scope {
        SettingScope::Global => Some(String::new()),
        SettingScope::Project => ctx.project.map(|id| id.to_string()),
        SettingScope::Workspace => ctx.workspace.map(|id| id.to_string()),
        SettingScope::Agent => ctx.agent.map(|id| id.to_string()),
        SettingScope::Source => ctx.source.map(|id| id.to_string()),
        SettingScope::Task => ctx.task.map(|id| id.to_string()),
    }
}
