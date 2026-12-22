//! The rules every agent row follows, whether written by `agent.create`/`agent.update` or by a
//! config import.

use serde_json::Value;
use tako_core::status::{AgentStatus, WorktreeMode};
use tako_db::repo::agent::Agent;

use crate::ConfigError;

/// The permission flags takod checks.
pub const FLAGS: &[&str] = &["may_message_user"];

/// Checks the row's own fields, and that a retired agent stays retired (`old` is the row before).
///
/// # Errors
///
/// [`ConfigError::Invalid`] naming the field.
pub fn check(at: &str, row: &Agent, old: Option<&Agent>) -> Result<(), ConfigError> {
    if old.is_some_and(|o| o.status == AgentStatus::Retired) && row.status != AgentStatus::Retired {
        return Err(invalid(
            at,
            "status",
            "is retired: un-archive it first".into(),
        ));
    }
    if row.default_worktree_mode == WorktreeMode::Own {
        return Err(invalid(
            at,
            "default_worktree_mode",
            "own is gone: agents work in the task's worktree; use shared or shared_aware".into(),
        ));
    }
    let perms: Value = serde_json::from_str(&row.permissions_json)
        .map_err(|e| invalid(at, "permissions", e.to_string()))?;
    let Some(perms) = perms.as_object() else {
        return Err(invalid(at, "permissions", "must be a table".into()));
    };
    for (k, v) in perms {
        if !FLAGS.contains(&k.as_str()) {
            return Err(invalid(
                at,
                "permissions",
                format!("has unknown {k:?}; known: {}", FLAGS.join(", ")),
            ));
        }
        if !v.is_boolean() {
            return Err(invalid(
                at,
                "permissions",
                format!("{k:?} has the wrong type"),
            ));
        }
    }
    Ok(())
}

fn invalid(at: &str, field: &str, problem: String) -> ConfigError {
    ConfigError::Invalid {
        at: format!("{at}: {field}"),
        problem,
    }
}
