//! Prompt templates: create, duplicate, reset. Activity records them under `setting` (the data
//! model's entity types have no template).

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_config::template;
use tako_core::ids::PromptTemplateId;
use tako_core::status::{EntityType, PromptTemplateKind};
use tako_db::repo::{Record, prompt_template::PromptTemplate};
use tako_db::seed::{self, Builtin};
use tako_proto::setup::{CreateParams, Fields, TemplateDuplicateParams, TemplateResetParams};

use super::{change, done, insert, read_back};
use crate::command::Change;

const CREATE: &[&str] = &["project_id", "kind", "name", "body", "is_builtin"];

pub(super) fn create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let body = p
        .fields
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default();
    template::check(body)?;
    p.fields.insert("is_builtin".into(), json!(false));
    let r = insert::<PromptTemplate>(c, &p.fields, CREATE)?;
    done(&r, entry(&r, "template.created"))
}

pub(super) fn duplicate(
    c: &Connection,
    p: TemplateDuplicateParams,
) -> Result<(Value, Vec<Change>)> {
    let id: PromptTemplateId =
        p.id.parse()
            .map_err(|e| anyhow!("bad id {:?}: {e}", p.id))?;
    let src = read_back::<PromptTemplate>(c, id)?.data;
    let fields = Fields::from_iter([
        (
            "project_id".to_owned(),
            json!(src.project_id.map(|i| i.to_string())),
        ),
        ("kind".to_owned(), json!(src.kind.to_string())),
        ("name".to_owned(), json!(p.name)),
        ("body".to_owned(), json!(src.body)),
        ("is_builtin".to_owned(), json!(false)),
    ]);
    let r = insert::<PromptTemplate>(c, &fields, CREATE)?;
    done(&r, entry(&r, "template.duplicated"))
}

pub(super) fn reset(c: &Connection, p: TemplateResetParams) -> Result<(Value, Vec<Change>)> {
    let kind: PromptTemplateKind = p.kind.parse()?;
    seed::reset(c, Builtin::PromptTemplate(kind, &p.name))?;
    let id: Option<String> = c
        .query_row(
            "SELECT id FROM prompt_template WHERE project_id IS NULL AND kind = ?1 AND name = ?2",
            params![kind.to_string(), p.name],
            |r| r.get(0),
        )
        .optional()?;
    let Some(id) = id else {
        bail!("no built-in {kind} template {:?}", p.name);
    };
    let r = read_back::<PromptTemplate>(c, id.parse()?)?;
    done(&r, entry(&r, "template.reset"))
}

fn entry(r: &Record<PromptTemplate>, action: &'static str) -> Change {
    change(r.data.project_id, EntityType::Setting, action, r)
}
