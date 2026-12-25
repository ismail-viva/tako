//! Setup commands over RPC. Each runs in [`command::run`], so its rows and its activity entry
//! commit together. Writes name columns from an allowlist; every written row is read back
//! through its typed `Row`, so a value its type refuses (a bad code name, enum or id) rolls the
//! command back.

mod activity;
mod activity_detail;
mod adapter;
mod agent;
mod archive;
mod board;
pub(crate) mod dashboard;
mod data;
pub(crate) mod detail;
mod flow;
pub(crate) mod inbox;
mod keybinding;
mod live;
mod open;
mod project;
mod roles;
pub(crate) mod runs;
mod setting;
mod template;
pub(crate) mod work;
pub(crate) mod workflows;
pub(crate) mod workspace;

pub(crate) use adapter::there as cli_there;

use std::collections::HashMap;

use anyhow::{Context as _, Result, anyhow, bail};
use rusqlite::Connection;
use rusqlite::types::Value as Sql;
use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use tako_core::ids::ActivityLogId;
use tako_core::status::{ActivityActor, EntityType};
use tako_db::repo::{self, Record, Row};
use tako_proto::methods::{Caller, Method};
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::setup::{self as m, Fields};

use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::control;
use crate::rpc::Shared;

/// Stores one setting for another part of the daemon; answers its activity entry.
///
/// # Errors
///
/// A value the setting doesn't take, or a write that fails.
pub(crate) fn set_setting(
    c: &Connection,
    scope: tako_core::status::SettingScope,
    scope_id: &str,
    key: &str,
    value: Value,
) -> Result<Change> {
    setting::write(c, scope, scope_id, key, value)
}

/// A setup command: params in, its answer and activity entries out.
type Handler = fn(&Connection, Value) -> Result<(Value, Vec<Change>)>;

/// A setup method's answer.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Answer {
    /// Any answer.
    Json(Value),
    /// One that grows with the number of tasks, written straight from its type and off the
    /// database's lock: as a [`Value`] first, 5,000 tasks take longer to pack than to read.
    Text(Box<RawValue>),
}

/// Runs a setup method, or `None` when `method` isn't one.
pub(crate) fn dispatch(
    shared: &Shared,
    caller: &Caller,
    method: &str,
    params: Option<Value>,
) -> Option<Result<Answer, ErrorObject>> {
    if matches!(caller, Caller::User) {
        match method {
            m::TaskBoard::NAME => return Some(text(command::read(&shared.db, board::board))),
            m::DashboardSummary::NAME => {
                return Some(text(command::read(&shared.db, dashboard::summary)));
            }
            _ => {}
        }
    }
    Some(run_method(shared, caller, method, params)?.map(Answer::Json))
}

/// A typed answer as JSON text, its error as the setup methods' error.
fn text<T: Serialize>(r: Result<T>) -> Result<Answer, ErrorObject> {
    r.and_then(|v| Ok(Answer::Text(serde_json::value::to_raw_value(&v)?)))
        .map_err(|e| ErrorObject::new(ErrorCode::InvalidParams, message(&e)))
}

fn run_method(
    shared: &Shared,
    caller: &Caller,
    method: &str,
    params: Option<Value>,
) -> Option<Result<Value, ErrorObject>> {
    if !m::ALL.contains(&method) {
        return None;
    }
    // The Setup stage is yours (data model, Workflow 1). The connection's gate refuses agents
    // first; this stays as a second check.
    if !matches!(caller, Caller::User) {
        return Some(Err(ErrorObject::new(
            ErrorCode::NotPermitted,
            "not permitted: setup commands are the user's",
        )));
    }
    if method == m::DaemonStop::NAME {
        shared.stop.notify_one();
        return Some(Ok(json!(true)));
    }
    match method {
        m::DaemonStatus::NAME => return Some(answer(data::status(shared))),
        m::DataBackup::NAME => return Some(answer(data::backup(shared))),
        m::DataRestore::NAME => {
            let restored = parse::<m::DataRestore>(params.unwrap_or(Value::Null))
                .and_then(|p| data::restore(shared, &p));
            return Some(answer(restored));
        }
        m::DataDeleteBackup::NAME => {
            let gone = parse::<m::DataDeleteBackup>(params.unwrap_or(Value::Null))
                .and_then(|p| data::delete(shared, &p));
            return Some(answer(gone));
        }
        // Git runs off the lock.
        m::TaskCommitDiff::NAME => {
            let found = parse::<m::TaskCommitDiff>(params.unwrap_or(Value::Null))
                .and_then(|p| detail::commit_diff(&shared.db, &p));
            return Some(answer(found.map(|d| json!(d))));
        }
        // The source's service is asked before any lock is taken.
        m::SourcePreview::NAME => {
            let found = parse::<m::SourcePreview>(params.unwrap_or(Value::Null))
                .and_then(|p| flow::preview(&crate::orchestrator::sources::Live, &p));
            return Some(answer(found));
        }
        _ => {}
    }
    let run = |f: Handler| {
        let actor = Actor {
            kind: ActivityActor::User,
            id: None,
        };
        let params = params.clone().unwrap_or(Value::Null);
        command::run(&shared.db, &shared.events, &actor, |c| f(c, params))
    };
    let result = match method {
        m::SetupList::NAME => run(|c, p| Ok((list(c, &parse::<m::SetupList>(p)?.table)?, vec![]))),
        m::ProjectCreate::NAME => run(|c, p| project::create(c, parse::<m::ProjectCreate>(p)?)),
        m::ProjectUpdate::NAME => run(|c, p| project::update(c, parse::<m::ProjectUpdate>(p)?)),
        m::ProjectArchive::NAME => run(|c, p| project::archive(c, parse::<m::ProjectArchive>(p)?)),
        m::ArchiveSet::NAME => run(|c, p| archive::set(c, &parse::<m::ArchiveSet>(p)?)),
        m::RoleDefaultSet::NAME => run(|c, p| project::set_role(c, parse::<m::RoleDefaultSet>(p)?)),
        m::RoleDefaultRemove::NAME => {
            run(|c, p| project::remove_role(c, parse::<m::RoleDefaultRemove>(p)?))
        }
        m::WorkspaceAdd::NAME => workspace::add(shared, params),
        m::ProjectOpen::NAME => open::open(shared, params),
        m::TaskCreate::NAME => crate::orchestrator::intake::command(shared, params),
        m::AgentCreate::NAME => run(|c, p| agent::create(c, parse::<m::AgentCreate>(p)?)),
        m::AgentUpdate::NAME => run(|c, p| agent::update(c, parse::<m::AgentUpdate>(p)?)),
        m::AgentRetire::NAME => run(|c, p| agent::retire(c, parse::<m::AgentRetire>(p)?)),
        m::AgentReset::NAME => run(|c, p| agent::reset(c, &parse::<m::AgentReset>(p)?)),
        m::TaskRewrite::NAME => crate::orchestrator::intake::command_rewrite(shared, params),
        m::SettingGet::NAME => run(|c, p| setting::get(c, parse::<m::SettingGet>(p)?)),
        m::SettingSet::NAME => run(|c, p| setting::set(c, parse::<m::SettingSet>(p)?)),
        m::TemplateCreate::NAME => run(|c, p| template::create(c, parse::<m::TemplateCreate>(p)?)),
        m::TemplateDuplicate::NAME => {
            run(|c, p| template::duplicate(c, parse::<m::TemplateDuplicate>(p)?))
        }
        m::TemplateReset::NAME => run(|c, p| template::reset(c, parse::<m::TemplateReset>(p)?)),
        m::TemplateUpdate::NAME => run(|c, p| template::update(c, parse::<m::TemplateUpdate>(p)?)),
        m::TemplatePreview::NAME => run(|_, p| template::preview(&parse::<m::TemplatePreview>(p)?)),
        m::DashboardCounts::NAME => run(|c, _| Ok((json!(dashboard::counts(c)?), vec![]))),
        m::ActivityFeed::NAME => run(|c, p| {
            Ok((
                json!(activity::feed(c, &parse::<m::ActivityFeed>(p)?)?),
                vec![],
            ))
        }),
        m::TaskDetail::NAME => run(|c, p| {
            Ok((
                json!(detail::detail(c, &parse::<m::TaskDetail>(p)?)?),
                vec![],
            ))
        }),
        m::TaskSetPriority::NAME => {
            run(|c, p| board::set_priority(c, &parse::<m::TaskSetPriority>(p)?))
        }
        m::TaskQueueMove::NAME => run(|c, p| board::queue_move(c, &parse::<m::TaskQueueMove>(p)?)),
        m::TaskIntake::NAME => run(|c, p| {
            Ok((
                json!(inbox::intake(c, &parse::<m::TaskIntake>(p)?)?),
                vec![],
            ))
        }),
        m::TaskMove::NAME => run(|c, p| inbox::move_to(c, &parse::<m::TaskMove>(p)?)),
        m::TaskConfigure::NAME => run(|c, p| inbox::configure(c, &parse::<m::TaskConfigure>(p)?)),
        m::TaskRetry::NAME => run(|c, p| {
            let p = parse::<m::TaskRetry>(p)?;
            control::retry(c, &p.id, p.agent.as_deref(), now())
        }),
        m::TaskSendBack::NAME => run(|c, p| {
            let p = parse::<m::TaskSendBack>(p)?;
            control::send_back(c, &p.id, &p.note, now())
        }),
        m::TaskCancel::NAME => cancel(shared, params),
        m::StageAction::NAME => run(|c, p| runs::action(c, &parse::<m::StageAction>(p)?)),
        m::WorkflowGet::NAME => run(|c, p| {
            Ok((
                json!(workflows::get(c, &parse::<m::WorkflowGet>(p)?)?),
                vec![],
            ))
        }),
        m::WorkflowSave::NAME => run(|c, p| workflows::save(c, &parse::<m::WorkflowSave>(p)?)),
        m::WorkflowPublish::NAME => {
            run(|c, p| workflows::publish(c, &parse::<m::WorkflowPublish>(p)?))
        }
        m::WorkflowDiscard::NAME => {
            run(|c, p| workflows::discard(c, &parse::<m::WorkflowDiscard>(p)?))
        }
        m::WorkflowDuplicate::NAME => {
            run(|c, p| workflows::duplicate(c, &parse::<m::WorkflowDuplicate>(p)?))
        }
        m::WorkflowDryRun::NAME => run(|c, p| {
            Ok((
                json!(workflows::dry_run(c, &parse::<m::WorkflowDryRun>(p)?)?),
                vec![],
            ))
        }),
        m::CliAdapterCreate::NAME => {
            run(|c, p| adapter::create(c, parse::<m::CliAdapterCreate>(p)?))
        }
        m::CliAdapterUpdate::NAME => {
            run(|c, p| adapter::update(c, parse::<m::CliAdapterUpdate>(p)?))
        }
        m::CliAdapterReset::NAME => run(|c, p| adapter::reset(c, &parse::<m::CliAdapterReset>(p)?)),
        m::CliAdapterTest::NAME => run(|c, p| adapter::test(c, &parse::<m::CliAdapterTest>(p)?)),
        m::KeybindingRebind::NAME => {
            run(|c, p| keybinding::rebind(c, &parse::<m::KeybindingRebind>(p)?))
        }
        m::KeybindingDisable::NAME => {
            run(|c, p| keybinding::disable(c, &parse::<m::KeybindingDisable>(p)?))
        }
        m::KeybindingReset::NAME => {
            run(|c, p| keybinding::reset(c, &parse::<m::KeybindingReset>(p)?))
        }
        m::KeybindingPreset::NAME => {
            run(|c, p| keybinding::preset(c, &parse::<m::KeybindingPreset>(p)?))
        }
        m::RoleCreate::NAME => run(|c, p| roles::role_create(c, parse::<m::RoleCreate>(p)?)),
        m::RoleUpdate::NAME => run(|c, p| roles::role_update(c, parse::<m::RoleUpdate>(p)?)),
        m::RoleArchive::NAME => run(|c, p| roles::role_archive(c, &parse::<m::RoleArchive>(p)?)),
        m::StageTypeCreate::NAME => {
            run(|c, p| roles::type_create(c, parse::<m::StageTypeCreate>(p)?))
        }
        m::StageTypeUpdate::NAME => {
            run(|c, p| roles::type_update(c, parse::<m::StageTypeUpdate>(p)?))
        }
        m::StageTypeArchive::NAME => {
            run(|c, p| roles::type_archive(c, &parse::<m::StageTypeArchive>(p)?))
        }
        m::TaskTypeCreate::NAME => run(|c, p| flow::type_create(c, parse::<m::TaskTypeCreate>(p)?)),
        m::TaskTypeUpdate::NAME => run(|c, p| flow::type_update(c, parse::<m::TaskTypeUpdate>(p)?)),
        m::SourceCreate::NAME => run(|c, p| flow::source_create(c, parse::<m::SourceCreate>(p)?)),
        m::SourceUpdate::NAME => run(|c, p| flow::source_update(c, parse::<m::SourceUpdate>(p)?)),
        m::SourceArchive::NAME => {
            run(|c, p| flow::source_archive(c, &parse::<m::SourceArchive>(p)?))
        }
        m::WorkflowMappingSet::NAME => {
            run(|c, p| flow::mapping_set(c, &parse::<m::WorkflowMappingSet>(p)?))
        }
        m::WorkflowMappingRemove::NAME => {
            run(|c, p| flow::mapping_remove(c, &parse::<m::WorkflowMappingRemove>(p)?))
        }
        m::WorkspaceUpdate::NAME => {
            run(|c, p| flow::workspace_update(c, parse::<m::WorkspaceUpdate>(p)?))
        }
        m::ConfigExport::NAME => run(|c, _| Ok((json!(tako_config::toml_io::export(c)?), vec![]))),
        m::ConfigImport::NAME => run(|c, p| config_import(c, parse::<m::ConfigImport>(p)?)),
        _ => Err(anyhow!("no setup method {method}")),
    };
    Some(result.map_err(|e| ErrorObject::new(ErrorCode::InvalidParams, message(&e))))
}

/// `task.cancel`: ends the task in one transaction, then its processes.
fn cancel(shared: &Shared, params: Option<Value>) -> Result<Value> {
    let p = parse::<m::TaskCancel>(params.unwrap_or(Value::Null))?;
    let actor = Actor {
        kind: ActivityActor::User,
        id: None,
    };
    let (answer, kill) = command::run(&shared.db, &shared.events, &actor, |c| {
        control::cancel_named(c, &p.id, now())
    })?;
    for s in kill {
        shared.sessions.kill(s);
    }
    Ok(answer)
}

/// The error and its causes, skipping a cause whose text the message already holds (database
/// errors repeat their source's text).
/// A typed answer as JSON, its error as the setup methods' error.
fn answer<T: Serialize>(r: Result<T>) -> Result<Value, ErrorObject> {
    r.and_then(|v| serde_json::to_value(v).map_err(Into::into))
        .map_err(|e| ErrorObject::new(ErrorCode::InvalidParams, message(&e)))
}

fn message(e: &anyhow::Error) -> String {
    let mut out = String::new();
    for cause in e.chain().map(ToString::to_string) {
        if !out.contains(&cause) {
            if !out.is_empty() {
                out.push_str(": ");
            }
            out.push_str(&cause);
        }
    }
    out
}

fn parse<M: Method>(params: Value) -> Result<M::Params> {
    serde_json::from_value(params).context("bad params")
}

/// Plans the import and, unless it's a dry run, applies it with one activity entry.
fn config_import(c: &Connection, p: m::ConfigImportParams) -> Result<(Value, Vec<Change>)> {
    let plan = tako_config::toml_io::plan_import(c, &p.text, now())?;
    let diff = plan.diff();
    if p.dry_run || plan.is_noop() {
        return Ok((json!({"diff": diff, "written": 0}), vec![]));
    }
    let written = tako_config::toml_io::apply(c, &plan)?;
    let entry = Change {
        project_id: None,
        entity_type: EntityType::Setting,
        entity_id: "config".into(),
        action: "config.imported",
        data: Some(json!({"diff": diff})),
    };
    Ok((json!({"diff": diff, "written": written}), vec![entry]))
}

/// Every row of a setup table as JSON.
fn list(conn: &Connection, table: &str) -> Result<Value> {
    use tako_db::repo::{
        cli_adapter::CliAdapter,
        keybinding::Keybinding,
        project::Project,
        project_role_default::ProjectRoleDefault,
        prompt_template::PromptTemplate,
        session::AgentSession,
        setting::Setting,
        task_source::TaskSource,
        task_type::TaskType,
        theme::Theme,
        workflow::{WorkflowDefinition, WorkflowMapping},
        workspace::Workspace,
    };
    fn all<T: Row>(conn: &Connection) -> Result<Value> {
        Ok(Value::Array(
            repo::list::<T>(conn)?.iter().map(row_json).collect(),
        ))
    }
    match table {
        "project" => all::<Project>(conn),
        "workspace" => all::<Workspace>(conn),
        "agent" => agents(conn),
        "project_role_default" => all::<ProjectRoleDefault>(conn),
        "prompt_template" => template::list(with_archived::<PromptTemplate>(conn)?),
        "setting" => all::<Setting>(conn),
        "cli_adapter" => adapter::list(conn, with_archived::<CliAdapter>(conn)?),
        "theme" => all::<Theme>(conn),
        "keybinding" => all::<Keybinding>(conn),
        "task_type" => all::<TaskType>(conn),
        "role" => all::<repo::role::Role>(conn),
        "stage_type" => all::<repo::role::StageType>(conn),
        "workflow_definition" => all::<WorkflowDefinition>(conn),
        "task_source" => all::<TaskSource>(conn),
        "workflow_mapping" => all::<WorkflowMapping>(conn),
        // Read by the app's command palette until the task and session screens get their own
        // queries (phase 7).
        "task" => tasks(conn),
        "session" => all::<AgentSession>(conn),
        other => bail!("no setup table {other:?}"),
    }
}

/// Every row of `T` as JSON, each with its `archived_at` (which the row type leaves out).
fn with_archived<T: Row>(conn: &Connection) -> Result<Value> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id, archived_at FROM {} WHERE archived_at IS NOT NULL",
        T::TABLE
    ))?;
    let archived: HashMap<String, i64> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let rows = repo::list::<T>(conn)?.into_iter().map(|r| {
        let mut row = row_json(&r);
        row["archived_at"] = json!(archived.get(&r.id.to_string()));
        row
    });
    Ok(Value::Array(rows.collect()))
}

/// Every agent as JSON, each with its `builtin` code (null for your own).
fn agents(conn: &Connection) -> Result<Value> {
    let mut stmt = conn.prepare("SELECT id, builtin FROM agent WHERE builtin IS NOT NULL")?;
    let builtins: HashMap<String, String> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let rows = repo::list::<repo::agent::Agent>(conn)?
        .into_iter()
        .map(|a| {
            let mut row = row_json(&a);
            row["builtin"] = json!(builtins.get(&a.id.to_string()));
            row
        });
    Ok(Value::Array(rows.collect()))
}

/// Every task as JSON, each with its `lifecycle_state` (which the task row leaves to `task_flow`).
fn tasks(conn: &Connection) -> Result<Value> {
    let mut stmt = conn.prepare("SELECT id, lifecycle_state FROM task")?;
    let states: HashMap<String, String> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let rows = repo::list::<repo::task::Task>(conn)?.into_iter().map(|t| {
        let mut row = row_json(&t);
        row["lifecycle_state"] = json!(states.get(&t.id.to_string()));
        row
    });
    Ok(Value::Array(rows.collect()))
}

/// A row as JSON: `id`, its columns, `created_at` and `updated_at`.
pub(crate) fn row_json<T: Row>(r: &Record<T>) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(r.id.to_string()));
    for (column, value) in T::COLUMNS.iter().zip(r.data.values()) {
        let v = match value {
            Sql::Null | Sql::Blob(_) => Value::Null,
            Sql::Integer(i) => json!(i),
            Sql::Real(f) => json!(f),
            Sql::Text(s) => json!(s),
        };
        out.insert((*column).into(), v);
    }
    out.insert("created_at".into(), json!(i64::from(r.created_at)));
    out.insert("updated_at".into(), json!(i64::from(r.updated_at)));
    Value::Object(out)
}

/// A JSON value as a column value; lists and objects become JSON text (the `*_json` columns).
fn sql(v: &Value) -> Sql {
    match v {
        Value::Null => Sql::Null,
        Value::Bool(b) => Sql::Integer(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .map_or_else(|| Sql::Real(n.as_f64().unwrap_or(0.0)), Sql::Integer),
        Value::String(s) => Sql::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => Sql::Text(v.to_string()),
    }
}

fn allowed(fields: &Fields, allow: &[&str]) -> Result<()> {
    match fields.keys().find(|k| !allow.contains(&k.as_str())) {
        Some(k) => bail!(
            "unknown or read-only field {k:?}; allowed: {}",
            allow.join(", ")
        ),
        None => Ok(()),
    }
}

/// A new id of `T`'s type.
fn new_id<T: Row>() -> Result<T::Id> {
    let id = ActivityLogId::from_parts(now(), random_u128()).to_string();
    id.parse().map_err(|e| anyhow!("new id: {e}"))
}

/// Inserts a row from `fields` (columns not named take their schema default) and reads it back.
fn insert<T: Row>(conn: &Connection, fields: &Fields, allow: &[&str]) -> Result<Record<T>> {
    allowed(fields, allow)?;
    let id = new_id::<T>()?;
    let columns: Vec<&str> = fields.keys().map(String::as_str).collect();
    let marks: Vec<String> = (2..=columns.len() + 1).map(|i| format!("?{i}")).collect();
    let sql_text = format!(
        "INSERT INTO {} (id{}{}) VALUES (?1{}{})",
        T::TABLE,
        if columns.is_empty() { "" } else { ", " },
        columns.join(", "),
        if columns.is_empty() { "" } else { ", " },
        marks.join(", ")
    );
    let mut values = vec![Sql::Text(id.to_string())];
    values.extend(fields.values().map(sql));
    conn.execute(&sql_text, rusqlite::params_from_iter(values))?;
    read_back::<T>(conn, id)
}

/// Changes the named columns of row `id` and reads it back.
fn update<T: Row>(
    conn: &Connection,
    id: &str,
    fields: &Fields,
    allow: &[&str],
) -> Result<Record<T>> {
    allowed(fields, allow)?;
    let id: T::Id = id.parse().map_err(|e| anyhow!("bad id {id:?}: {e}"))?;
    if !fields.is_empty() {
        let sets: Vec<String> = fields
            .keys()
            .enumerate()
            .map(|(i, c)| format!("{c} = ?{}", i + 2))
            .collect();
        let sql_text = format!("UPDATE {} SET {} WHERE id = ?1", T::TABLE, sets.join(", "));
        let mut values = vec![Sql::Text(id.to_string())];
        values.extend(fields.values().map(sql));
        conn.execute(&sql_text, rusqlite::params_from_iter(values))?;
    }
    read_back::<T>(conn, id)
}

fn read_back<T: Row>(conn: &Connection, id: T::Id) -> Result<Record<T>> {
    repo::get::<T>(conn, id)?.ok_or_else(|| anyhow!("no {} {id}", T::TABLE))
}

/// The activity entry for a changed row.
fn change<T: Row>(
    project_id: Option<tako_core::ids::ProjectId>,
    entity_type: EntityType,
    action: &'static str,
    r: &Record<T>,
) -> Change {
    Change {
        project_id,
        entity_type,
        entity_id: r.id.to_string(),
        action,
        data: Some(row_json(r)),
    }
}

/// A row and its one activity entry, as commands return them.
fn done<T: Row>(r: &Record<T>, c: Change) -> Result<(Value, Vec<Change>)> {
    Ok((row_json(r), vec![c]))
}

fn to_value(v: impl Serialize) -> Result<Value> {
    Ok(serde_json::to_value(v)?)
}

#[cfg(test)]
mod settings_tests;

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::sync::{Arc, Mutex};

    use super::*;

    fn call(s: &Shared, method: &str, params: Value) -> Result<Value, String> {
        dispatch(s, &Caller::User, method, Some(params))
            .unwrap()
            .map(|a| json!(a))
            .map_err(|e| e.message)
    }

    #[test]
    fn every_setup_command_runs_and_records_its_event() {
        let dir = tempfile::tempdir().unwrap();
        let conn = tako_db::open(&dir.path().join("t.db")).unwrap();
        tako_db::seed::seed_builtins(&conn).unwrap();
        let db = Arc::new(Mutex::new(conn));
        let events = crate::bus::new(64);
        let s = Shared {
            sessions: Arc::new(crate::session::actor::Registry::new(
                Arc::clone(&db),
                events.clone(),
                crate::session::actor::SNAPSHOT_EVERY,
            )),
            db,
            events,
            stop: Arc::default(),
            user_token_hash: "".into(),
        };
        let repo = dir.path().join("be");
        std::fs::create_dir(&repo).unwrap();
        assert!(
            Command::new("git")
                .arg("init")
                .arg("-q")
                .arg(&repo)
                .status()
                .unwrap()
                .success()
        );

        let p = call(
            &s,
            "project.create",
            json!({"fields": {"name": "Shop", "key_prefix": "SHOP", "max_parallel_tasks": 3}}),
        )
        .unwrap();
        let pid = p["id"].as_str().unwrap();
        assert!(
            call(
                &s,
                "project.create",
                json!({"fields": {"name": "X", "key_prefix": "DONE", "status": "done"}})
            )
            .is_err()
        );
        assert!(
            call(
                &s,
                "project.create",
                json!({"fields": {"name": "X", "key_prefix": "SHOP"}})
            )
            .is_err()
        );
        assert!(
            call(
                &s,
                "project.create",
                json!({"fields": {"name": "X", "key_prefix": "lower"}})
            )
            .is_err()
        );
        assert!(
            call(
                &s,
                "project.update",
                json!({"id": pid, "fields": {"key_prefix": "NEW"}})
            )
            .is_err()
        );
        let got = call(
            &s,
            "setting.get",
            json!({"key": "automation.max_parallel_tasks", "project_id": pid}),
        )
        .unwrap();
        assert_eq!(
            (got["value"].clone(), got["from"].clone()),
            (json!(3), json!("project"))
        );
        assert!(
            call(
                &s,
                "setting.set",
                json!({"key": "automation.max_parallel_tasks", "scope": "global", "value": "x"})
            )
            .is_err()
        );

        let w = call(
            &s,
            "workspace.add",
            json!({"project_id": pid, "path": repo, "name": "Backend", "description": "API"}),
        )
        .unwrap();
        assert_eq!(
            (w["short_code"].as_str(), w["color"].as_str()),
            (Some("bac"), Some(PALETTE0))
        );
        assert!(
            call(
                &s,
                "workspace.add",
                json!({"project_id": pid, "path": dir.path(), "name": "No", "description": ""})
            )
            .is_err()
        );

        let cli: String =
            s.db.lock()
                .unwrap()
                .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
                .unwrap();
        let a = call(&s, "agent.create", json!({"fields": {"name": "Nova", "code_name": "nova", "role": "developer", "rank": 1, "cli_adapter_id": cli, "default_worktree_mode": "shared", "permissions_json": {"may_message_user": false}}})).unwrap();
        let aid = a["id"].as_str().unwrap();
        assert!(call(&s, "agent.create", json!({"fields": {"name": "B", "code_name": "bad", "role": "developer", "rank": 1, "cli_adapter_id": cli, "default_worktree_mode": "shared", "permissions_json": {"may_fly": true}}})).is_err());
        let r1 = call(
            &s,
            "role_default.set",
            json!({"fields": {"project_id": pid, "role": "developer", "agent_id": aid, "sort": 2}}),
        )
        .unwrap();
        let r2 = call(
            &s,
            "role_default.set",
            json!({"fields": {"project_id": pid, "role": "developer", "agent_id": aid, "sort": 1}}),
        )
        .unwrap();
        assert_eq!(
            (r1["id"].clone(), r2["sort"].clone()),
            (r2["id"].clone(), json!(1))
        );
        assert_eq!(
            call(&s, "agent.retire", json!({"id": aid})).unwrap()["status"],
            "retired"
        );
        for status in ["active", "inactive"] {
            let back = json!({"id": aid, "fields": {"status": status}});
            assert!(call(&s, "agent.update", back).is_err());
        }

        let t = call(
            &s,
            "template.create",
            json!({"fields": {"kind": "launch", "name": "mine", "body": "Hi {{agent.name}}"}}),
        )
        .unwrap();
        assert!(
            call(
                &s,
                "template.create",
                json!({"fields": {"kind": "launch", "name": "bad", "body": "{{nope}}"}})
            )
            .is_err()
        );
        let d = call(
            &s,
            "template.duplicate",
            json!({"id": t["id"], "name": "copy"}),
        )
        .unwrap();
        assert_eq!(d["body"], t["body"]);
        let builtin: String =
            s.db.lock()
                .unwrap()
                .query_row(
                    "SELECT name FROM prompt_template WHERE is_builtin = 1 AND kind = 'launch'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
        call(
            &s,
            "template.reset",
            json!({"kind": "launch", "name": builtin}),
        )
        .unwrap();

        // Template edits round-trip; bad bodies and empty names are refused.
        let u = call(
            &s,
            "template.update",
            json!({"id": t["id"], "fields": {"body": "Hello {{task.key}}", "name": "mine2"}}),
        )
        .unwrap();
        assert_eq!(
            (u["body"].as_str(), u["name"].as_str()),
            (Some("Hello {{task.key}}"), Some("mine2"))
        );
        for bad in [
            json!({"body": "{{nope}}"}),
            json!({"name": " "}),
            json!({"kind": "recap"}),
        ] {
            assert!(call(&s, "template.update", json!({"id": t["id"], "fields": bad})).is_err());
        }
        let pv = call(
            &s,
            "template.preview",
            json!({"body": "Hi {{agent.name}} on {{task.key}}"}),
        )
        .unwrap();
        assert_eq!(
            (&pv["text"], &pv["variables"]),
            (
                &json!("Hi Nova on SHOP-42"),
                &json!(["agent.name", "task.key"])
            )
        );
        assert!(
            pv["known"]
                .as_array()
                .is_some_and(|k| k.len() > 10 && k.contains(&json!("task.title")))
        );
        assert!(
            call(&s, "template.preview", json!({"body": "{{nope}}"}))
                .unwrap_err()
                .contains("nope")
        );

        assert_eq!(
            call(&s, "project.archive", json!({"id": pid})).unwrap()["id"],
            pid
        );
        assert!(call(&s, "project.archive", json!({"id": pid})).is_err());
        assert_eq!(
            call(&s, "setup.list", json!({"table": "workspace"}))
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );

        let entries: i64 =
            s.db.lock()
                .unwrap()
                .query_row("SELECT count(*) FROM activity_log", [], |r| r.get(0))
                .unwrap();
        assert_eq!(entries, 12);
        assert!(
            dispatch(
                &s,
                &Caller::Agent {
                    session_id: "x".into()
                },
                "project.create",
                None
            )
            .unwrap()
            .is_err()
        );
        assert!(dispatch(&s, &Caller::User, "ping", None).is_none());
    }

    #[test]
    fn error_messages_skip_repeated_causes() {
        let e = anyhow!("bad key prefix \"lower\"")
            .context("conversion error: bad key prefix \"lower\"")
            .context("database error: conversion error: bad key prefix \"lower\"");
        assert_eq!(
            message(&e),
            "database error: conversion error: bad key prefix \"lower\""
        );
        assert_eq!(message(&anyhow!("inner").context("outer")), "outer: inner");
    }

    const PALETTE0: &str = "#3fcad8";
    use std::process::Command;
}
