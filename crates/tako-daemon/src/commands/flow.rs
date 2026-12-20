//! Step 11.7, the setup behind the flow's Settings panes: task types, task sources (and their
//! import preview), workflow mappings per level, and workspace edits. Activity records types,
//! sources and mappings under `setting` (the data model's entity types have none of them).

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::ProjectId;
use tako_core::status::{EntityType, TaskSourceKind, WorkflowMappingLevel};
use tako_db::repo::task_source::TaskSource;
use tako_db::repo::task_type::TaskType;
use tako_db::repo::workflow::WorkflowMapping;
use tako_db::repo::workspace::Workspace;
use tako_proto::setup::{
    CreateParams, IdParams, MappingSetParams, PreviewItem, SourcePreviewParams,
    SourcePreviewResult, UpdateParams,
};

use super::{change, done, insert, new_id, read_back, update as update_row};
use crate::command::Change;
use crate::lifecycle::now;
use crate::orchestrator::sources::{self, GitHub};

const TYPE_EDIT: &[&str] = &[
    "name",
    "description",
    "icon",
    "color",
    "default_workflow_id",
    "required_workspace_ids_json",
    "fields_schema_json",
];
const TYPE_CREATE: &[&str] = &[
    "project_id",
    "code",
    "name",
    "description",
    "icon",
    "color",
    "default_workflow_id",
    "required_workspace_ids_json",
    "fields_schema_json",
    "is_builtin",
];

pub(super) fn type_create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let code = p.fields.get("code").and_then(Value::as_str).unwrap_or("");
    if code.is_empty()
        || !code
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    {
        bail!("a task type's code is lower-case letters, digits and _, got {code:?}");
    }
    p.fields.insert("is_builtin".into(), json!(false));
    let r = insert::<TaskType>(c, &p.fields, TYPE_CREATE)?;
    done(&r, type_entry(&r, "task_type.created"))
}

pub(super) fn type_update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    let r = update_row::<TaskType>(c, &p.id, &p.fields, TYPE_EDIT)?;
    done(&r, type_entry(&r, "task_type.updated"))
}

pub(super) fn type_archive(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let r = update_row::<TaskType>(c, &p.id, &super::Fields::new(), &[])?;
    if r.data.is_builtin {
        bail!(
            "{} is built in: it can be edited but not archived",
            r.data.name
        );
    }
    if r.data.archived_at.is_some() {
        bail!("{} is already archived", r.data.name);
    }
    let fields = super::Fields::from_iter([("archived_at".to_owned(), json!(i64::from(now())))]);
    let r = update_row::<TaskType>(c, &p.id, &fields, &["archived_at"])?;
    done(&r, type_entry(&r, "task_type.archived"))
}

fn type_entry(r: &tako_db::repo::Record<TaskType>, action: &'static str) -> Change {
    change(r.data.project_id, EntityType::Setting, action, r)
}

const SOURCE_EDIT: &[&str] = &[
    "name",
    "config_json",
    "filters_json",
    "initial_state",
    "default_type_id",
    "default_workflow_id",
    "default_priority",
    "policies_json",
];
const SOURCE_CREATE: &[&str] = &[
    "project_id",
    "kind",
    "name",
    "config_json",
    "filters_json",
    "initial_state",
    "default_type_id",
    "default_workflow_id",
    "default_priority",
    "policies_json",
];

/// The initial states a source may give its new items.
const INITIAL: &[&str] = &["inbox", "backlog", "ready"];

pub(super) fn source_create(c: &Connection, p: CreateParams) -> Result<(Value, Vec<Change>)> {
    if p.fields.get("kind").and_then(Value::as_str) == Some("manual") {
        bail!("every project has its manual source already");
    }
    let r = checked_source(insert::<TaskSource>(c, &p.fields, SOURCE_CREATE)?)?;
    done(&r, source_entry(&r, "source.created"))
}

pub(super) fn source_update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    let r = checked_source(update_row::<TaskSource>(c, &p.id, &p.fields, SOURCE_EDIT)?)?;
    done(&r, source_entry(&r, "source.updated"))
}

pub(super) fn source_archive(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let r = update_row::<TaskSource>(c, &p.id, &super::Fields::new(), &[])?;
    if r.data.kind == TaskSourceKind::Manual {
        bail!("the manual source is where tasks you write go; it can't be archived");
    }
    if r.data.archived_at.is_some() {
        bail!("{} is already archived", r.data.name);
    }
    let fields = super::Fields::from_iter([("archived_at".to_owned(), json!(i64::from(now())))]);
    let r = update_row::<TaskSource>(c, &p.id, &fields, &["archived_at"])?;
    done(&r, source_entry(&r, "source.archived"))
}

/// Checks what the sync reads: the initial state, a GitHub repo, the filters and policies.
fn checked_source(
    r: tako_db::repo::Record<TaskSource>,
) -> Result<tako_db::repo::Record<TaskSource>> {
    let d = &r.data;
    if !INITIAL.contains(&d.initial_state.to_string().as_str()) {
        bail!(
            "new items start in Inbox, Backlog or Ready, not {}",
            d.initial_state
        );
    }
    if d.kind == TaskSourceKind::Github {
        let config: Value = serde_json::from_str(&d.config_json)?;
        sources::valid_repo(config["repo"].as_str().unwrap_or_default())?;
    } else if !matches!(d.kind, TaskSourceKind::Manual) {
        bail!("{} sources come in a later step", d.kind);
    }
    let filters: Value = serde_json::from_str(&d.filters_json)?;
    if !filters["labels"].is_null() && !filters["labels"].is_array() {
        bail!("filters.labels is a list of label names");
    }
    let policies: Value = serde_json::from_str(&d.policies_json)?;
    if let Some(m) = policies.get("sync_minutes")
        && !m.as_i64().is_some_and(|m| (1..=1440).contains(&m))
    {
        bail!("the sync interval is 1 to 1440 minutes, got {m}");
    }
    Ok(r)
}

fn source_entry(r: &tako_db::repo::Record<TaskSource>, action: &'static str) -> Change {
    change(Some(r.data.project_id), EntityType::Setting, action, r)
}

/// The most items a preview lists.
const PREVIEW_MAX: usize = 50;

/// Fetches a GitHub source's issues through `gh` (no database lock held) and keeps the open
/// ones its filters let through, as the sync would.
pub(super) fn preview(gh: &dyn GitHub, p: &SourcePreviewParams) -> Result<SourcePreviewResult> {
    match p.kind.as_str() {
        "manual" => return Ok(SourcePreviewResult::default()),
        "github" => {}
        other => bail!("{other} sources come in a later step"),
    }
    let repo = p.config["repo"].as_str().unwrap_or_default();
    sources::valid_repo(repo)?;
    let mut items = gh.issues(repo, None)?;
    items.retain(|i| i.open);
    items.reverse();
    let before = items.len();
    items.retain(|i| sources::passes(&p.filters, i));
    let skipped = before - items.len();
    items.truncate(PREVIEW_MAX);
    Ok(SourcePreviewResult {
        items: items
            .into_iter()
            .map(|i| PreviewItem {
                external_id: i.external_id,
                title: i.title,
                labels: i.labels,
                known: false,
            })
            .collect(),
        skipped,
    })
}

pub(super) fn mapping_set(c: &Connection, p: &MappingSetParams) -> Result<(Value, Vec<Change>)> {
    let level: WorkflowMappingLevel = p.level.parse()?;
    let table = match level {
        WorkflowMappingLevel::Source => "task_source",
        WorkflowMappingLevel::Project => "project",
        WorkflowMappingLevel::ProjectWorkspace | WorkflowMappingLevel::Workspace => "workspace",
    };
    let project: Option<String> = c
        .query_row(
            &format!(
                "SELECT {} FROM {table} WHERE id = ?1",
                if table == "project" {
                    "id"
                } else {
                    "project_id"
                }
            ),
            [&p.scope_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(project) = project else {
        bail!("no {table} {}", p.scope_id);
    };
    let id = new_id::<WorkflowMapping>()?.to_string();
    let stored: String = c.query_row(
        "INSERT INTO workflow_mapping (id, level, scope_id, task_type_id, workflow_definition_id)
             VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (level, scope_id, task_type_id)
             DO UPDATE SET workflow_definition_id = excluded.workflow_definition_id
         RETURNING id",
        params![
            id,
            level.as_str(),
            p.scope_id,
            p.task_type_id,
            p.workflow_definition_id
        ],
        |r| r.get(0),
    )?;
    let r = read_back::<WorkflowMapping>(c, stored.parse()?)?;
    let project: ProjectId = project.parse()?;
    done(
        &r,
        change(
            Some(project),
            EntityType::Setting,
            "workflow_mapping.set",
            &r,
        ),
    )
}

pub(super) fn mapping_remove(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let id =
        p.id.parse()
            .map_err(|e| anyhow!("bad id {:?}: {e}", p.id))?;
    let Some(r) = tako_db::repo::get::<WorkflowMapping>(c, id)? else {
        return Ok((json!(false), vec![]));
    };
    c.execute("DELETE FROM workflow_mapping WHERE id = ?1", [&p.id])?;
    Ok((
        json!(true),
        vec![change(
            None,
            EntityType::Setting,
            "workflow_mapping.removed",
            &r,
        )],
    ))
}

const WORKSPACE_EDIT: &[&str] = &[
    "name",
    "description",
    "color",
    "default_branch",
    "remote_url",
];

pub(super) fn workspace_update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    if let Some(name) = p.fields.get("name").and_then(Value::as_str)
        && name.trim().is_empty()
    {
        bail!("a workspace needs a name");
    }
    let r = update_row::<Workspace>(c, &p.id, &p.fields, WORKSPACE_EDIT)?;
    done(
        &r,
        change(
            Some(r.data.project_id),
            EntityType::Workspace,
            "workspace.updated",
            &r,
        ),
    )
}
