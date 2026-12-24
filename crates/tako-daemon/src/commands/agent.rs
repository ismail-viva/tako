//! Agents: create, edit, retire, with permissions checked.

use anyhow::{Result, bail};
use rusqlite::Connection;
use serde_json::{Value, json};
use tako_core::status::EntityType;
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
    "instructions",
    "permissions_json",
    "cli_adapter_id",
    "model",
    "model_economy",
    "model_performance",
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
    "instructions",
    "permissions_json",
    "cli_adapter_id",
    "model",
    "model_economy",
    "model_performance",
    "extra_args",
    "default_worktree_mode",
    "max_concurrent_sessions",
];
pub(super) fn create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    // Agents work in the task's worktree; the column still needs a value.
    p.fields
        .entry("default_worktree_mode".to_owned())
        .or_insert_with(|| json!("shared"));
    let r = checked(c, insert::<Agent>(c, &p.fields, CREATE)?, None)?;
    done(&r, change(None, EntityType::Agent, "agent.created", &r))
}

pub(super) fn update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    if p.fields.get("status").and_then(Value::as_str) == Some("retired") {
        bail!("use agent.retire to retire an agent");
    }
    let before = update_row::<Agent>(c, &p.id, &Fields::new(), &[])?;
    let r = update_row::<Agent>(c, &p.id, &p.fields, EDIT)?;
    let r = checked(c, r, Some(&before.data))?;
    done(&r, change(None, EntityType::Agent, "agent.updated", &r))
}

pub(super) fn retire(c: &Connection, p: IdParams) -> Result<(Value, Vec<Change>)> {
    let fields = Fields::from_iter([("status".to_owned(), json!("retired"))]);
    let r = update_row::<Agent>(c, &p.id, &fields, &["status"])?;
    done(&r, change(None, EntityType::Agent, "agent.retired", &r))
}

pub(super) fn reset(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    if !tako_db::seed::agents::reset(c, p.id.parse()?)? {
        bail!("only a built-in agent can be reset");
    }
    let r = read_back::<Agent>(c, p.id.parse()?)?;
    done(&r, change(None, EntityType::Agent, "agent.updated", &r))
}

/// The shared agent rules (tako-config), then what a new or changed value must meet: the role
/// is one in the list, not archived, and each model is one argument the CLI can take.
fn checked(c: &Connection, r: Record<Agent>, old: Option<&Agent>) -> Result<Record<Agent>> {
    let at = format!("agent {}", r.data.code_name);
    tako_config::agent::check(&at, &r.data, old)?;
    let role = r.data.role.as_str();
    if old.is_none_or(|o| o.role != r.data.role) && !tako_db::repo::role::is_live(c, role)? {
        bail!("there is no role {role:?}: pick one from Roles, or add it there");
    }
    let models = |a: &Agent| {
        [
            a.model.clone(),
            a.model_economy.clone(),
            a.model_performance.clone(),
        ]
    };
    let before = old.map(models);
    for (i, (model, profile)) in models(&r.data)
        .into_iter()
        .zip(["Balanced", "Economy", "Performance"])
        .enumerate()
    {
        let Some(model) = model else { continue };
        if before
            .as_ref()
            .is_some_and(|b| b[i].as_deref() == Some(model.as_str()))
        {
            continue;
        }
        if tako_adapters::render::check_model(&model).is_err() {
            bail!(
                "the {profile} model {model:?} can't be passed to a CLI: use letters, digits and . _ : - / @, at most 128, not starting with -"
            );
        }
    }
    Ok(r)
}
