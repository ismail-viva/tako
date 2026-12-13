//! Agents: create, edit, retire, with capabilities and permissions checked.

use std::collections::HashSet;

use anyhow::{Context as _, Result, bail};
use rusqlite::Connection;
use serde_json::{Value, json};
use tako_core::status::{AgentStatus, EntityType};
use tako_db::repo::{Record, agent::Agent};
use tako_proto::setup::{CreateParams, Fields, IdParams, UpdateParams};

use super::{change, done, insert, read_back, update as update_row};
use crate::command::Change;

const EDIT: &[&str] = &[
    "name",
    "role",
    "title",
    "icon",
    "color",
    "status",
    "rank",
    "reports_to_agent_id",
    "capabilities_json",
    "instructions",
    "permissions_json",
    "cli_adapter_id",
    "model",
    "extra_args",
    "default_worktree_mode",
    "max_concurrent_sessions",
];
const CREATE: &[&str] = &[
    "code_name",
    "name",
    "role",
    "title",
    "icon",
    "color",
    "status",
    "rank",
    "reports_to_agent_id",
    "capabilities_json",
    "instructions",
    "permissions_json",
    "cli_adapter_id",
    "model",
    "extra_args",
    "default_worktree_mode",
    "max_concurrent_sessions",
];
/// The data model's permission flags; `allowed_tools` is a list of strings.
const FLAGS: &[&str] = &[
    "may_merge",
    "may_approve",
    "may_assign",
    "may_spawn_agents",
    "may_message_user",
    "may_create_task",
];

pub(super) fn create(c: &Connection, p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let r = checked(c, insert::<Agent>(c, &p.fields, CREATE)?, &p.fields)?;
    done(&r, change(None, EntityType::Agent, "agent.created", &r))
}

pub(super) fn update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    if p.fields.get("status").and_then(Value::as_str) == Some("retired") {
        bail!("use agent.retire to retire an agent");
    }
    let before = update_row::<Agent>(c, &p.id, &Fields::new(), &[])?;
    if before.data.status == AgentStatus::Retired && p.fields.contains_key("status") {
        bail!("agent {} is retired for good", before.data.code_name);
    }
    let r = checked(
        c,
        update_row::<Agent>(c, &p.id, &p.fields, EDIT)?,
        &p.fields,
    )?;
    done(&r, change(None, EntityType::Agent, "agent.updated", &r))
}

pub(super) fn retire(c: &Connection, p: IdParams) -> Result<(Value, Vec<Change>)> {
    let fields = Fields::from_iter([("status".to_owned(), json!("retired"))]);
    let r = update_row::<Agent>(c, &p.id, &fields, &["status"])?;
    done(&r, change(None, EntityType::Agent, "agent.retired", &r))
}

/// Checks the JSON columns, and that `reports_to` names a live agent and closes no loop.
fn checked(c: &Connection, r: Record<Agent>, fields: &Fields) -> Result<Record<Agent>> {
    let mut seen = HashSet::from([r.id]);
    let mut next = r.data.reports_to_agent_id;
    while let Some(id) = next {
        if !seen.insert(id) {
            bail!("reports_to_agent_id would make a reporting loop");
        }
        let boss = read_back::<Agent>(c, id)?;
        if seen.len() == 2
            && fields.contains_key("reports_to_agent_id")
            && boss.data.status == AgentStatus::Retired
        {
            bail!("agent {} is retired", boss.data.code_name);
        }
        next = boss.data.reports_to_agent_id;
    }
    let caps: Value =
        serde_json::from_str(&r.data.capabilities_json).context("capabilities_json")?;
    if !caps
        .as_array()
        .is_some_and(|a| a.iter().all(Value::is_string))
    {
        bail!("capabilities_json must be a list of strings");
    }
    let perms: Value =
        serde_json::from_str(&r.data.permissions_json).context("permissions_json")?;
    let Some(perms) = perms.as_object() else {
        bail!("permissions_json must be an object");
    };
    for (k, v) in perms {
        let ok = match k.as_str() {
            "allowed_tools" => v.as_array().is_some_and(|a| a.iter().all(Value::is_string)),
            k if FLAGS.contains(&k) => v.is_boolean(),
            _ => bail!(
                "unknown permission {k:?}; known: {}, allowed_tools",
                FLAGS.join(", ")
            ),
        };
        if !ok {
            bail!("permission {k:?} has the wrong type");
        }
    }
    Ok(r)
}
