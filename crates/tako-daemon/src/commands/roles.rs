//! Roles and your own stage types: the lists workflow stages, groups and agents pick from.
//!
//! Built-in roles are read only. A role or stage type that an agent, an assignment, a project
//! default or a workflow names can't be archived: change what names it first. Codes never
//! change, because workflow graphs store them.

use anyhow::{Result, bail};
use rusqlite::Connection;
use serde_json::{Value, json};
use tako_core::RoleCode;
use tako_core::status::EntityType;
use tako_core::workflow::handoff::Output;
use tako_core::workflow::{Graph, Problem, Stage, StageType as BuiltInType};
use tako_db::repo::role::{Role, StageType};
use tako_db::repo::{self, Record};
use tako_proto::setup::{CreateParams, Fields, IdParams, UpdateParams};

use super::{change, done, insert, update as update_row, workflows};
use crate::command::Change;
use crate::lifecycle::now;

const ROLE_CREATE: &[&str] = &["code", "name", "description", "sort", "is_builtin"];
const ROLE_EDIT: &[&str] = &["name", "description", "sort"];
const TYPE_CREATE: &[&str] = &["code", "name", "guidance", "passes_json"];
const TYPE_EDIT: &[&str] = &["name", "guidance", "passes_json"];

/// The code in `fields`, checked: what `what` is called in the error.
fn code(fields: &Fields, what: &str) -> Result<String> {
    let code = fields.get("code").and_then(Value::as_str).unwrap_or("");
    if code.parse::<RoleCode>().is_err() {
        bail!(
            "a {what}'s code is a lower-case letter then up to 31 lower-case letters, digits, - or _, got {code:?}"
        );
    }
    Ok(code.to_owned())
}

fn named(fields: &Fields) -> Result<()> {
    if fields
        .get("name")
        .is_some_and(|n| n.as_str().is_none_or(|n| n.trim().is_empty()))
    {
        bail!("it needs a name");
    }
    Ok(())
}

fn entry<T: repo::Row>(r: &Record<T>, action: &'static str) -> Change {
    change(None, EntityType::Setting, action, r)
}

/// `role.create`.
pub(super) fn role_create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let code = code(&p.fields, "role")?;
    named(&p.fields)?;
    if c.query_row(
        "SELECT EXISTS (SELECT 1 FROM role WHERE code = ?1)",
        [&code],
        |r| r.get(0),
    )? {
        bail!("there is already a role {code:?}");
    }
    p.fields.insert("is_builtin".into(), json!(false));
    let r = insert::<Role>(c, &p.fields, ROLE_CREATE)?;
    done(&r, entry(&r, "role.created"))
}

/// The role `id` when it is yours to change.
fn own_role(c: &Connection, id: &str) -> Result<Record<Role>> {
    let r = update_row::<Role>(c, id, &Fields::new(), &[])?;
    if r.data.is_builtin {
        bail!(
            "{} is a built-in role: add your own instead of changing it",
            r.data.name
        );
    }
    Ok(r)
}

/// `role.update`: the name, description and order. The code never changes.
pub(super) fn role_update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    own_role(c, &p.id)?;
    named(&p.fields)?;
    let r = update_row::<Role>(c, &p.id, &p.fields, ROLE_EDIT)?;
    done(&r, entry(&r, "role.updated"))
}

/// `role.archive`: refused while anything names the role.
pub(super) fn role_archive(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let r = own_role(c, &p.id)?;
    if r.data.archived_at.is_some() {
        bail!("{} is already archived", r.data.name);
    }
    let code = r.data.code.as_str();
    let rows = repo::role::uses(c, code)?;
    if rows > 0 {
        bail!(
            "{} is in use by {rows} agent{}, assignment{} or project default{}: change those first",
            r.data.name,
            plural(rows),
            plural(rows),
            plural(rows)
        );
    }
    let flows = workflows::naming(c, |g| g.roles().contains(code))?;
    if !flows.is_empty() {
        bail!(
            "{} is used by the workflow{} {}: change {} first",
            r.data.name,
            plural(flows.len()),
            flows.join(", "),
            if flows.len() == 1 { "it" } else { "them" }
        );
    }
    let fields = Fields::from_iter([("archived_at".to_owned(), json!(i64::from(now())))]);
    let r = update_row::<Role>(c, &p.id, &fields, &["archived_at"])?;
    done(&r, entry(&r, "role.archived"))
}

fn plural<N: PartialEq + From<u8>>(n: N) -> &'static str {
    if n == N::from(1) { "" } else { "s" }
}

/// Checks a stage type's passed fields: a JSON list of tako-core outputs with keys a template
/// can name.
fn passes(fields: &mut Fields) -> Result<()> {
    let Some(value) = fields.get("passes_json") else {
        return Ok(());
    };
    // The app sends the list itself or its JSON text.
    let list: Vec<Output> = match value {
        Value::String(text) => serde_json::from_str(text),
        other => serde_json::from_value(other.clone()),
    }
    .map_err(|e| anyhow::anyhow!("the passed fields aren't a list of fields: {e}"))?;
    let mut stage = Stage::new("stage", "Stage", BuiltInType::Custom);
    stage.role = Some(tako_core::role::DEVELOPER.to_owned());
    stage.passes = Some(list.clone());
    let graph = Graph::sequential(vec![stage]);
    if let Some(problem) = graph.problems().into_iter().find(|p| {
        matches!(
            p,
            Problem::BadOutput { .. } | Problem::DuplicateOutput { .. }
        )
    }) {
        let key = match problem {
            Problem::BadOutput { key, .. } => {
                format!(
                    "{key:?} can't be a passed field: use lowercase letters, digits, _ and -, and not a name every stage has"
                )
            }
            Problem::DuplicateOutput { key, .. } => format!("{key:?} is passed on twice"),
            other => other.to_string(),
        };
        bail!("{key}");
    }
    fields.insert("passes_json".into(), json!(serde_json::to_string(&list)?));
    Ok(())
}

/// `stage_type.create`.
pub(super) fn type_create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let code = code(&p.fields, "stage type")?;
    named(&p.fields)?;
    if serde_json::from_value::<BuiltInType>(json!(code)).is_ok() {
        bail!("{code:?} is a built-in stage type");
    }
    if c.query_row(
        "SELECT EXISTS (SELECT 1 FROM stage_type WHERE code = ?1)",
        [&code],
        |r| r.get(0),
    )? {
        bail!("there is already a stage type {code:?}");
    }
    passes(&mut p.fields)?;
    let r = insert::<StageType>(c, &p.fields, TYPE_CREATE)?;
    done(&r, entry(&r, "stage_type.created"))
}

/// `stage_type.update`: the name, guidance and passed fields. The code never changes.
pub(super) fn type_update(c: &Connection, mut p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    named(&p.fields)?;
    passes(&mut p.fields)?;
    let r = update_row::<StageType>(c, &p.id, &p.fields, TYPE_EDIT)?;
    done(&r, entry(&r, "stage_type.updated"))
}

/// `stage_type.archive`: refused while a workflow has a stage of the type.
pub(super) fn type_archive(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let r = update_row::<StageType>(c, &p.id, &Fields::new(), &[])?;
    if r.data.archived_at.is_some() {
        bail!("{} is already archived", r.data.name);
    }
    let code = r.data.code.as_str();
    let flows = workflows::naming(c, |g| g.kinds().contains(code))?;
    if !flows.is_empty() {
        bail!(
            "{} is used by the workflow{} {}: change {} first",
            r.data.name,
            plural(flows.len()),
            flows.join(", "),
            if flows.len() == 1 { "it" } else { "them" }
        );
    }
    let fields = Fields::from_iter([("archived_at".to_owned(), json!(i64::from(now())))]);
    let r = update_row::<StageType>(c, &p.id, &fields, &["archived_at"])?;
    done(&r, entry(&r, "stage_type.archived"))
}
