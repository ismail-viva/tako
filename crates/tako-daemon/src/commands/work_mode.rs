//! Work modes: create, edit, reset, checked by tako-config's work mode rules. Activity records
//! them under `setting` (the data model's entity types have no work mode).

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _};
use serde_json::{Value, json};
use tako_core::status::EntityType;
use tako_db::repo::{Record, work_mode::WorkMode};
use tako_db::seed::{self, Builtin};
use tako_proto::setup::{CreateParams, UpdateParams, WorkModeResetParams};

use super::{change, done, insert, read_back, update as update_row};
use crate::command::Change;

const EDIT: &[&str] = &[
    "name",
    "description",
    "instructions",
    "work_item_order_json",
    "plan_approval",
    "required_checks_json",
    "allow_code_changes",
    "definition_of_done",
];
const CREATE: &[&str] = &[
    "project_id",
    "code",
    "name",
    "description",
    "instructions",
    "work_item_order_json",
    "plan_approval",
    "required_checks_json",
    "allow_code_changes",
    "definition_of_done",
    "is_builtin",
];

pub(super) fn create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    p.fields.insert("is_builtin".into(), json!(false));
    let r = checked(insert::<WorkMode>(c, &p.fields, CREATE)?)?;
    done(&r, entry(&r, "work_mode.created"))
}

pub(super) fn update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    let r = checked(update_row::<WorkMode>(c, &p.id, &p.fields, EDIT)?)?;
    done(&r, entry(&r, "work_mode.updated"))
}

pub(super) fn reset(c: &Connection, p: &WorkModeResetParams) -> Result<(Value, Vec<Change>)> {
    seed::reset(c, Builtin::WorkMode(&p.code))?;
    let id: Option<String> = c
        .query_row(
            "SELECT id FROM work_mode WHERE project_id IS NULL AND code = ?1",
            [&p.code],
            |r| r.get(0),
        )
        .optional()?;
    let Some(id) = id else {
        bail!("no built-in work mode {:?}", p.code);
    };
    let r = read_back::<WorkMode>(c, id.parse().map_err(|e| anyhow!("{e}"))?)?;
    done(&r, entry(&r, "work_mode.reset"))
}

fn checked(r: Record<WorkMode>) -> Result<Record<WorkMode>> {
    tako_config::work_mode::check(&r.data)?;
    Ok(r)
}

fn entry(r: &Record<WorkMode>, action: &'static str) -> Change {
    change(r.data.project_id, EntityType::Setting, action, r)
}
