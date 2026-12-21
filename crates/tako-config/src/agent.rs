//! The rules every agent row follows, whether written by `agent.create`/`agent.update` or by a
//! config import.

use serde_json::Value;
use tako_core::ids::AgentId;
use tako_core::status::{AgentStatus, WorktreeMode};
use tako_db::repo::agent::Agent;

use crate::ConfigError;

/// The data model's permission flags; `allowed_tools` is a list of strings.
pub const FLAGS: &[&str] = &[
    "may_merge",
    "may_approve",
    "may_assign",
    "may_spawn_agents",
    "may_message_user",
    "may_create_task",
];

/// Checks the row's own fields, and that a retired agent stays retired (`old` is the row before).
///
/// # Errors
///
/// [`ConfigError::Invalid`] naming the field.
pub fn check(at: &str, row: &Agent, old: Option<&Agent>) -> Result<(), ConfigError> {
    if old.is_some_and(|o| o.status == AgentStatus::Retired) && row.status != AgentStatus::Retired {
        return Err(invalid(at, "status", "is retired for good".into()));
    }
    if row.default_worktree_mode == WorktreeMode::Own {
        return Err(invalid(
            at,
            "default_worktree_mode",
            "own is gone: agents work in the task's worktree; use shared or shared_aware".into(),
        ));
    }
    let caps: Value = serde_json::from_str(&row.capabilities_json)
        .map_err(|e| invalid(at, "capabilities", e.to_string()))?;
    if !caps
        .as_array()
        .is_some_and(|a| a.iter().all(Value::is_string))
    {
        return Err(invalid(
            at,
            "capabilities",
            "must be a list of strings".into(),
        ));
    }
    let perms: Value = serde_json::from_str(&row.permissions_json)
        .map_err(|e| invalid(at, "permissions", e.to_string()))?;
    let Some(perms) = perms.as_object() else {
        return Err(invalid(at, "permissions", "must be a table".into()));
    };
    for (k, v) in perms {
        let ok = match k.as_str() {
            "allowed_tools" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            k if FLAGS.contains(&k) => v.is_boolean(),
            _ => {
                return Err(invalid(
                    at,
                    "permissions",
                    format!(
                        "has unknown {k:?}; known: {}, allowed_tools",
                        FLAGS.join(", ")
                    ),
                ));
            }
        };
        if !ok {
            return Err(invalid(
                at,
                "permissions",
                format!("{k:?} has the wrong type"),
            ));
        }
    }
    Ok(())
}

/// Walks `reports_to` up from agent `me`, refusing a loop, and a retired manager when
/// `new_boss` (the field is being set). `get` looks an agent up.
///
/// # Errors
///
/// [`ConfigError::Invalid`], or what `get` returns.
pub fn check_reports(
    at: &str,
    me: AgentId,
    boss: Option<AgentId>,
    new_boss: bool,
    mut get: impl FnMut(AgentId) -> Result<Agent, ConfigError>,
) -> Result<(), ConfigError> {
    let mut seen = vec![me];
    let mut next = boss;
    while let Some(id) = next {
        if seen.contains(&id) {
            return Err(invalid(
                at,
                "reports_to",
                "would make a reporting loop".into(),
            ));
        }
        let up = get(id)?;
        if seen.len() == 1 && new_boss && up.status == AgentStatus::Retired {
            return Err(invalid(
                at,
                "reports_to",
                format!("names {}, who is retired", up.code_name),
            ));
        }
        seen.push(id);
        next = up.reports_to_agent_id;
    }
    Ok(())
}

fn invalid(at: &str, field: &str, problem: String) -> ConfigError {
    ConfigError::Invalid {
        at: format!("{at}: {field}"),
        problem,
    }
}
