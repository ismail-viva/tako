//! Step 9.3: migration 0006 (task types, versioned workflows, workflow mappings, two more setting
//! scopes), the built-in task types and workflow templates, and an upgrade from version 5.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, params};
use tako_core::ids::{
    ProjectId, SettingId, TaskTypeId, WorkflowDefinitionId, WorkflowMappingId, WorkflowVersionId,
};
use tako_core::status::{SettingScope, WorkflowMappingLevel, WorkflowScope, WorkflowVersionStatus};
use tako_core::workflow::{WorkflowDoc, templates};
use tako_core::{UnixMs, status, task_type};
use tako_db::repo::project::Project;
use tako_db::repo::setting::Setting;
use tako_db::repo::task_type::TaskType;
use tako_db::repo::workflow::{WorkflowDefinition, WorkflowMapping, WorkflowVersion};
use tako_db::repo::{self, Record};
use tako_db::seed::{self, flow};
use tako_db::{Constraint, DbError, migrate};

static NEXT: AtomicU64 = AtomicU64::new(1);

macro_rules! new_id {
    ($ty:ty) => {
        <$ty>::from_parts(
            UnixMs::from_millis(1_800_000_000_000),
            u128::from(NEXT.fetch_add(1, Ordering::Relaxed)),
        )
    };
}

const TABLES: [&str; 4] = [
    "task_type",
    "workflow_definition",
    "workflow_version",
    "workflow_mapping",
];

struct Db {
    _dir: tempfile::TempDir,
    conn: Connection,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
    Db { _dir: dir, conn }
}

fn seeded() -> Db {
    let db = db();
    seed::seed_builtins(&db.conn).unwrap();
    db
}

fn constraint<T: std::fmt::Debug>(result: Result<T, DbError>) -> Constraint {
    match result {
        Ok(v) => panic!("expected a constraint error, got {v:?}"),
        Err(e) => e
            .constraint()
            .unwrap_or_else(|| panic!("not a constraint error: {e}")),
    }
}

fn project(conn: &Connection, prefix: &str) -> ProjectId {
    let data = Project {
        name: "Shop".to_owned(),
        key_prefix: prefix.parse().unwrap(),
        description: None,
        lead_agent_id: None,
        next_task_no: 1,
        archived_at: None,
    };
    repo::insert(conn, new_id!(ProjectId), &data).unwrap().id
}

fn definition(conn: &Connection, scope: WorkflowScope, scope_id: &str) -> WorkflowDefinitionId {
    let data = WorkflowDefinition {
        scope,
        scope_id: scope_id.to_owned(),
        name: "Mine".to_owned(),
        description: String::new(),
        template_code: Some("tdd".to_owned()),
        current_version_id: None,
        is_builtin: false,
        archived_at: None,
    };
    repo::insert(conn, new_id!(WorkflowDefinitionId), &data)
        .unwrap()
        .id
}

fn version_data(definition_id: WorkflowDefinitionId, version: u32) -> WorkflowVersion {
    WorkflowVersion {
        definition_id,
        version,
        status: WorkflowVersionStatus::Draft,
        graph_json: templates::by_code("quick")
            .unwrap()
            .doc()
            .to_json()
            .unwrap(),
        published_at: None,
    }
}

fn task_type_data(project_id: Option<ProjectId>, code: &str) -> TaskType {
    TaskType {
        project_id,
        code: code.to_owned(),
        name: "Spike".to_owned(),
        description: String::new(),
        icon: "bolt".to_owned(),
        color: "#aabbcc".to_owned(),
        default_workflow_id: None,
        required_workspace_ids_json: "[]".to_owned(),
        fields_schema_json: "[]".to_owned(),
        is_builtin: false,
        archived_at: None,
    }
}

fn sql(conn: &Connection, statement: &str) -> Constraint {
    DbError::from(conn.execute_batch(statement).unwrap_err())
        .constraint()
        .unwrap()
}

#[test]
fn new_tables_are_strict_with_triggers_and_enum_checks() {
    let db = db();
    let c = &db.conn;
    assert_eq!(
        migrate::current_version(c).unwrap(),
        migrate::latest_version()
    );
    for table in TABLES {
        let strict: i64 = c
            .query_row(
                "SELECT strict FROM pragma_table_list WHERE name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(strict, 1, "{table} is STRICT");
        let trigger: i64 = c
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger' AND name = ?1",
                [format!("{table}_updated_at")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(trigger, 1, "{table} has its updated_at trigger");
    }
    let schema: String = c
        .query_row(
            "SELECT group_concat(sql, ' ') FROM sqlite_schema",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let mut checked = 0;
    for info in status::ENUMS {
        for column in info.columns {
            let (table, name) = column.split_once('.').unwrap();
            if TABLES.contains(&table) || table == "setting" {
                assert!(schema.contains(&info.sql_check(name)), "{column}");
                checked += 1;
            }
        }
    }
    // workflow_definition.scope, workflow_version.status, workflow_mapping.level, setting.scope.
    assert_eq!(checked, 4);
    // The rebuilt setting table has exactly one trigger, and no leftover setting_new.
    let setting_triggers: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger' AND tbl_name = 'setting'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(setting_triggers, 1);
    let leftovers: i64 = c
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name LIKE 'setting_new%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(leftovers, 0);
}

#[test]
fn published_versions_never_change() {
    let db = db();
    let c = &db.conn;
    let def = definition(c, WorkflowScope::Global, "");
    let draft = repo::insert(c, new_id!(WorkflowVersionId), &version_data(def, 1)).unwrap();

    // A draft may change freely, then be published.
    let mut data = draft.data.clone();
    data.graph_json = templates::by_code("tdd").unwrap().doc().to_json().unwrap();
    repo::update(c, draft.id, &data).unwrap();
    data.status = WorkflowVersionStatus::Published;
    data.published_at = Some(UnixMs::from_millis(1_800_000_000_000));
    repo::update(c, draft.id, &data).unwrap();

    // Published: graph, number, definition, publish time and a return to draft are refused.
    for change in [
        "UPDATE workflow_version SET graph_json = '{}'",
        "UPDATE workflow_version SET version = 2",
        "UPDATE workflow_version SET published_at = 1",
        "UPDATE workflow_version SET status = 'draft', published_at = NULL",
    ] {
        let err = c.execute_batch(change).unwrap_err();
        assert!(err.to_string().contains("immutable"), "{change}: {err}");
    }
    // Retiring is allowed, and so is a touch of updated_at by the trigger.
    c.execute_batch("UPDATE workflow_version SET status = 'retired'")
        .unwrap();
    let stored: Record<WorkflowVersion> = repo::get(c, draft.id).unwrap().unwrap();
    assert_eq!(stored.data.status, WorkflowVersionStatus::Retired);
    assert_eq!(
        stored.data.graph_json,
        templates::by_code("tdd").unwrap().doc().to_json().unwrap()
    );
}

#[test]
fn constraints_hold() {
    let db = db();
    let c = &db.conn;
    let p = project(c, "SHOP");
    let def = definition(c, WorkflowScope::Project, &p.to_string());
    repo::insert(c, new_id!(WorkflowVersionId), &version_data(def, 1)).unwrap();
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(WorkflowVersionId),
            &version_data(def, 1)
        )),
        Constraint::Unique
    );
    let mut zero = version_data(def, 0);
    zero.version = 0;
    assert_eq!(
        constraint(repo::insert(c, new_id!(WorkflowVersionId), &zero)),
        Constraint::Check
    );
    let mut unpublished = version_data(def, 2);
    unpublished.status = WorkflowVersionStatus::Published;
    assert_eq!(
        constraint(repo::insert(c, new_id!(WorkflowVersionId), &unpublished)),
        Constraint::Check
    );
    let mut array = version_data(def, 3);
    array.graph_json = "[]".to_owned();
    assert_eq!(
        constraint(repo::insert(c, new_id!(WorkflowVersionId), &array)),
        Constraint::Check
    );

    // Global definitions have no scope id; others need one.
    assert_eq!(
        sql(
            c,
            "INSERT INTO workflow_definition (id, scope, scope_id, name) \
             VALUES ('x', 'project', '', 'P')"
        ),
        Constraint::Check
    );
    assert_eq!(
        sql(
            c,
            "INSERT INTO workflow_definition (id, scope, scope_id, name) \
             VALUES ('x', 'galaxy', 'g', 'P')"
        ),
        Constraint::Check
    );

    // Task type codes are unique per project and globally; colours are #RRGGBB.
    let global = repo::insert(c, new_id!(TaskTypeId), &task_type_data(None, "spike")).unwrap();
    assert_eq!(
        constraint(repo::insert(
            c,
            new_id!(TaskTypeId),
            &task_type_data(None, "spike")
        )),
        Constraint::Unique
    );
    repo::insert(c, new_id!(TaskTypeId), &task_type_data(Some(p), "spike")).unwrap();
    let mut bad = task_type_data(None, "odd");
    bad.color = "blue".to_owned();
    assert_eq!(
        constraint(repo::insert(c, new_id!(TaskTypeId), &bad)),
        Constraint::Check
    );
    let mut bad = task_type_data(None, "odd");
    bad.fields_schema_json = "{}".to_owned();
    assert_eq!(
        constraint(repo::insert(c, new_id!(TaskTypeId), &bad)),
        Constraint::Check
    );

    // One mapping per level, scope and type; deleting the workflow drops its mappings and
    // clears the type's default.
    let mapping = WorkflowMapping {
        level: WorkflowMappingLevel::Project,
        scope_id: p.to_string(),
        task_type_id: global.id,
        workflow_definition_id: def,
    };
    repo::insert(c, new_id!(WorkflowMappingId), &mapping).unwrap();
    assert_eq!(
        constraint(repo::insert(c, new_id!(WorkflowMappingId), &mapping)),
        Constraint::Unique
    );
    let mut typed = global.data.clone();
    typed.default_workflow_id = Some(def);
    repo::update(c, global.id, &typed).unwrap();
    c.execute(
        "DELETE FROM workflow_definition WHERE id = ?1",
        [def.to_string()],
    )
    .unwrap();
    let mappings: i64 = c
        .query_row("SELECT count(*) FROM workflow_mapping", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mappings, 0);
    let after: Record<TaskType> = repo::get(c, global.id).unwrap().unwrap();
    assert_eq!(after.data.default_workflow_id, None);
}

#[test]
fn settings_take_the_new_scopes() {
    let db = db();
    let c = &db.conn;
    for scope in [SettingScope::Source, SettingScope::Task] {
        let row = Setting {
            scope,
            scope_id: "abc".to_owned(),
            key: "automation.auto_merge".to_owned(),
            value_json: "true".to_owned(),
        };
        repo::insert(c, new_id!(SettingId), &row).unwrap();
    }
}

#[test]
fn builtins_seed_every_template_and_task_type() {
    let db = seeded();
    let c = &db.conn;
    let defs: Vec<Record<WorkflowDefinition>> = repo::list(c).unwrap();
    assert_eq!(defs.len(), templates::ALL.len() + 1);
    for template in templates::ALL.iter().chain([&templates::LEGACY]) {
        let def = defs
            .iter()
            .find(|d| d.data.template_code.as_deref() == Some(template.code))
            .unwrap();
        assert_eq!(def.id, flow::definition_id(template.code));
        assert!(def.data.is_builtin);
        assert_eq!(def.data.scope, WorkflowScope::Global);
        let version: Record<WorkflowVersion> = repo::get(c, def.data.current_version_id.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(version.data.status, WorkflowVersionStatus::Published);
        assert_eq!(version.data.version, 1);
        let doc = WorkflowDoc::from_json(&version.data.graph_json).unwrap();
        assert_eq!(doc.validate(), Ok(()));
        // Migration 0008 inserted the legacy pipeline, in the format of its time.
        if template.code != templates::LEGACY.code {
            assert_eq!(doc, template.doc());
        }
    }
    let types: Vec<Record<TaskType>> = repo::list(c).unwrap();
    assert_eq!(types.len(), 10);
    for builtin in task_type::BUILTIN {
        let row = types.iter().find(|t| t.data.code == builtin.code).unwrap();
        assert_eq!(
            row.data.default_workflow_id,
            Some(flow::definition_id(builtin.workflow))
        );
        assert!(row.data.is_builtin);
    }
    // Seeding again adds nothing; a deleted built-in type comes back with its fixed id.
    assert_eq!(seed::seed_builtins(c).unwrap(), 0);
    c.execute("DELETE FROM task_type WHERE code = 'chore'", [])
        .unwrap();
    assert_eq!(seed::seed_builtins(c).unwrap(), 1);
}

/// A database seeded before graphs per profile gets each built-in workflow drawn anew as its
/// next version; the version tasks run on, the legacy pipeline and your own copies stay.
#[test]
fn a_built_in_workflow_drawn_anew_becomes_its_next_version() {
    let db = seeded();
    let c = &db.conn;
    let old: std::collections::BTreeMap<String, serde_json::Value> = serde_json::from_str(
        include_str!("../../tako-core/src/workflow/testdata/format1.json"),
    )
    .unwrap();
    // As the release before stored them: version 1 of each, in format 1.
    c.execute_batch("DROP TRIGGER workflow_version_immutable")
        .unwrap();
    for (code, graph) in &old {
        c.execute(
            "UPDATE workflow_version SET graph_json = ?1 WHERE id = ?2",
            params![graph.to_string(), flow::version_id(code).to_string()],
        )
        .unwrap();
    }
    let (copy, draft) = (new_id!(WorkflowDefinitionId), new_id!(WorkflowVersionId));
    c.execute(
        "INSERT INTO workflow_definition (id, scope, scope_id, name, template_code)
         VALUES (?1, 'global', '', 'Mine', 'tdd')",
        [copy.to_string()],
    )
    .unwrap();
    c.execute(
        "INSERT INTO workflow_version (id, definition_id, version, status, graph_json)
         VALUES (?1, ?2, 1, 'draft', ?3)",
        params![draft.to_string(), copy.to_string(), old["tdd"].to_string()],
    )
    .unwrap();

    assert_eq!(seed::seed_builtins(c).unwrap(), templates::ALL.len());
    for t in templates::ALL {
        let def: Record<WorkflowDefinition> =
            repo::get(c, flow::definition_id(t.code)).unwrap().unwrap();
        let now: Record<WorkflowVersion> = repo::get(c, def.data.current_version_id.unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(
            (now.data.version, now.data.status),
            (2, WorkflowVersionStatus::Published)
        );
        assert_eq!(
            WorkflowDoc::from_json(&now.data.graph_json).unwrap(),
            t.doc()
        );
        let before: Record<WorkflowVersion> =
            repo::get(c, flow::version_id(t.code)).unwrap().unwrap();
        assert_eq!(before.data.status, WorkflowVersionStatus::Retired);
        assert_eq!(before.data.graph_json, old[t.code].to_string());
    }
    let kept =
        |id: WorkflowVersionId| -> Record<WorkflowVersion> { repo::get(c, id).unwrap().unwrap() };
    let legacy = kept(flow::version_id("legacy"));
    assert_eq!(legacy.data.status, WorkflowVersionStatus::Published);
    assert_eq!(kept(draft).data.graph_json, old["tdd"].to_string());
    // And running again changes nothing.
    assert_eq!(seed::seed_builtins(c).unwrap(), 0);
}

#[test]
fn a_version_5_database_with_data_upgrades() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (p, setting_id) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..5] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        assert_eq!(migrate::current_version(&conn).unwrap(), 5);
        let p = project(&conn, "SHOP");
        let setting_id = new_id!(SettingId);
        conn.execute(
            "INSERT INTO setting (id, scope, scope_id, key, value_json, created_at, updated_at) \
             VALUES (?1, 'project', ?2, 'automation.max_parallel_tasks', '4', 5, 6)",
            params![setting_id.to_string(), p.to_string()],
        )
        .unwrap();
        (p, setting_id)
    };
    let conn = tako_db::open(&path).unwrap();
    assert_eq!(
        migrate::current_version(&conn).unwrap(),
        migrate::latest_version()
    );
    let kept: Record<Setting> = repo::get(&conn, setting_id).unwrap().unwrap();
    assert_eq!(kept.data.scope, SettingScope::Project);
    assert_eq!(kept.data.scope_id, p.to_string());
    assert_eq!(kept.data.value_json, "4");
    assert_eq!(
        (kept.created_at.as_millis(), kept.updated_at.as_millis()),
        (5, 6)
    );
    // The rebuilt table still keeps updated_at current.
    conn.execute(
        "UPDATE setting SET value_json = '5' WHERE id = ?1",
        [setting_id.to_string()],
    )
    .unwrap();
    let moved: Record<Setting> = repo::get(&conn, setting_id).unwrap().unwrap();
    assert!(moved.updated_at.as_millis() > 6);
    // Seeding after the upgrade brings the task types and workflows in.
    assert!(seed::seed_builtins(&conn).unwrap() >= 10 + 2 * templates::ALL.len());
    // Migration 0008 inserted the legacy pipeline with the seed's own ids, so it is not added
    // twice.
    let legacy: i64 = conn
        .query_row(
            "SELECT count(*) FROM workflow_definition WHERE template_code = 'legacy'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(legacy, 1);
    let fk_on: bool = conn
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert!(fk_on);
}
