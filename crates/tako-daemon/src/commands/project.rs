//! Projects and their role defaults.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::status::{AgentStatus, EntityType, SettingScope};
use tako_db::repo::{
    self, agent::Agent, project::Project, project_role_default::ProjectRoleDefault,
};
use tako_proto::setup::{CreateParams, Fields, IdParams, UpdateParams};

use super::{change, done, insert, read_back, setting, update as update_row};
use crate::command::Change;
use crate::lifecycle::now;

/// No `status`: a project starts in the schema's initial status.
const CREATE: &[&str] = &["name", "key_prefix", "description", "lead_agent_id"];
const UPDATE: &[&str] = &["name", "description", "status", "lead_agent_id"];
/// Tasks at once, kept as the project's `automation.max_parallel_tasks` setting.
const TASKS_AT_ONCE: &str = "max_parallel_tasks";

pub(super) fn create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let at_once = p.fields.remove(TASKS_AT_ONCE);
    let r = insert::<Project>(c, &p.fields, CREATE)?;
    let mut changes = vec![change(
        Some(r.id),
        EntityType::Project,
        "project.created",
        &r,
    )];
    changes.extend(tasks_at_once(c, r.id, at_once)?);
    Ok((super::row_json(&r), changes))
}

pub(super) fn update(c: &Connection, mut p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    let at_once = p.fields.remove(TASKS_AT_ONCE);
    let r = update_row::<Project>(c, &p.id, &p.fields, UPDATE)?;
    if r.data.archived_at.is_some() {
        bail!("project {} is archived", r.id);
    }
    let mut changes = vec![change(
        Some(r.id),
        EntityType::Project,
        "project.updated",
        &r,
    )];
    changes.extend(tasks_at_once(c, r.id, at_once)?);
    Ok((super::row_json(&r), changes))
}

fn tasks_at_once(
    c: &Connection,
    project: tako_core::ids::ProjectId,
    value: Option<Value>,
) -> Result<Option<Change>> {
    value
        .map(|v| {
            setting::write(
                c,
                SettingScope::Project,
                &project.to_string(),
                "automation.max_parallel_tasks",
                v,
            )
        })
        .transpose()
}

pub(super) fn archive(c: &Connection, p: IdParams) -> Result<(Value, Vec<Change>)> {
    let fields = Fields::from_iter([("archived_at".to_owned(), json!(i64::from(now())))]);
    let before = update_row::<Project>(c, &p.id, &Fields::new(), &[])?;
    if before.data.archived_at.is_some() {
        bail!("project {} is already archived", before.id);
    }
    let r = update_row::<Project>(c, &p.id, &fields, &["archived_at"])?;
    done(
        &r,
        change(Some(r.id), EntityType::Project, "project.archived", &r),
    )
}

const ROLE: &[&str] = &["project_id", "workspace_id", "role", "agent_id", "sort"];

pub(super) fn set_role(c: &Connection, p: CreateParams) -> Result<(Value, Vec<Change>)> {
    super::allowed(&p.fields, ROLE)?;
    let text = |k: &str| p.fields.get(k).and_then(Value::as_str);
    let existing: Option<String> = c
        .query_row(
            "SELECT id FROM project_role_default WHERE project_id = ?1 AND workspace_id IS ?2 \
             AND role = ?3 AND agent_id = ?4",
            params![
                text("project_id"),
                text("workspace_id"),
                text("role"),
                text("agent_id")
            ],
            |r| r.get(0),
        )
        .optional()?;
    let r = match existing {
        Some(id) => {
            let sort =
                Fields::from_iter(p.fields.get("sort").map(|s| ("sort".to_owned(), s.clone())));
            update_row::<ProjectRoleDefault>(c, &id, &sort, &["sort"])?
        }
        None => insert::<ProjectRoleDefault>(c, &p.fields, ROLE)?,
    };
    let agent = read_back::<Agent>(c, r.data.agent_id)?;
    if agent.data.status == AgentStatus::Retired {
        bail!("agent {} is retired", agent.data.code_name);
    }
    let project = read_back::<Project>(c, r.data.project_id)?;
    if project.data.archived_at.is_some() {
        bail!("project {} is archived", project.id);
    }
    done(
        &r,
        change(
            Some(r.data.project_id),
            EntityType::Project,
            "project.role_default_set",
            &r,
        ),
    )
}

pub(super) fn remove_role(c: &Connection, p: IdParams) -> Result<(Value, Vec<Change>)> {
    let id =
        p.id.parse()
            .map_err(|e| anyhow!("bad id {:?}: {e}", p.id))?;
    let Some(r) = repo::get::<ProjectRoleDefault>(c, id)? else {
        return Ok((json!(false), vec![]));
    };
    c.execute("DELETE FROM project_role_default WHERE id = ?1", [&p.id])?;
    let ch = change(
        Some(r.data.project_id),
        EntityType::Project,
        "project.role_default_removed",
        &r,
    );
    Ok((json!(true), vec![ch]))
}
