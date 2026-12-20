//! Settings: get where read, set at a scope, both checked against tako-config's schema.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, params};
use serde_json::Value;
use tako_config::lookup::{self, Context};
use tako_config::schema;
use tako_core::ids::{ProjectId, SettingId};
use tako_core::status::{EntityType, SettingScope};
use tako_db::repo::setting::Setting;
use tako_proto::setup::{SettingGetParams, SettingSetParams, SettingValue};

use super::{change, new_id, read_back, to_value};
use crate::command::Change;

pub(super) fn get(c: &Connection, p: SettingGetParams) -> Result<(Value, Vec<Change>)> {
    fn id<T: std::str::FromStr>(v: Option<String>) -> Result<Option<T>>
    where
        T::Err: std::fmt::Display,
    {
        v.map(|s| s.parse().map_err(|e| anyhow!("bad id {s:?}: {e}")))
            .transpose()
    }
    let ctx = Context {
        project: id(p.project_id)?,
        workspace: id(p.workspace_id)?,
        agent: id(p.agent_id)?,
        source: id(p.source_id)?,
        task: id(p.task_id)?,
    };
    let r = lookup::get(c, &p.key, ctx)?;
    let out = SettingValue {
        value: r.value,
        from: r.from.map(|s| s.to_string()),
    };
    Ok((to_value(out)?, vec![]))
}

pub(super) fn set(c: &Connection, p: SettingSetParams) -> Result<(Value, Vec<Change>)> {
    let scope: SettingScope = p.scope.parse()?;
    let scope_id = match (scope, p.scope_id) {
        (SettingScope::Global, None) => String::new(),
        (SettingScope::Global, Some(_)) => bail!("a global setting takes no scope_id"),
        (_, None) => bail!("a {scope} setting needs scope_id"),
        (_, Some(id)) => id,
    };
    let ch = write(c, scope, &scope_id, &p.key, p.value)?;
    Ok((ch.data.clone().unwrap_or(Value::Null), vec![ch]))
}

/// Validates and stores one setting; answers its activity entry.
pub(super) fn write(
    c: &Connection,
    scope: SettingScope,
    scope_id: &str,
    key: &str,
    value: Value,
) -> Result<Change> {
    schema::validate(key, scope, &value)?;
    let owner = match scope {
        SettingScope::Global => None,
        SettingScope::Project => Some("project"),
        SettingScope::Workspace => Some("workspace"),
        SettingScope::Agent => Some("agent"),
        SettingScope::Source => Some("task_source"),
        SettingScope::Task => Some("task"),
    };
    if let Some(table) = owner {
        let found: bool = c.query_row(
            &format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE id = ?1)"),
            [scope_id],
            |r| r.get(0),
        )?;
        if !found {
            bail!("no {table} {scope_id}");
        }
    }
    let id = new_id::<Setting>()?.to_string();
    let stored: String = c.query_row(
        "INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT (scope, scope_id, key) DO UPDATE SET value_json = excluded.value_json \
         RETURNING id",
        params![id, scope.to_string(), scope_id, key, value.to_string()],
        |r| r.get(0),
    )?;
    let id: SettingId = stored.parse()?;
    let r = read_back::<Setting>(c, id)?;
    let project = match scope {
        SettingScope::Project => Some(scope_id.parse::<ProjectId>()?),
        _ => None,
    };
    Ok(change(project, EntityType::Setting, "setting.changed", &r))
}
