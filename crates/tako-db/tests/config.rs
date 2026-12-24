//! Step 1.3: the database opens the Tako way, migrates from zero, and enforces every constraint
//! the data model gives the 10 configuration tables.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use tako_core::ids::{
    AgentId, CliAdapterId, KeybindingId, ProjectId, ProjectRoleDefaultId, PromptTemplateId,
    SettingId, ThemeId, WorkspaceId,
};
use tako_core::status::{
    AgentStatus, KeyContext, PromptTemplateKind, ResumeStrategy, SettingScope, ThemeBase,
    TranscriptFormat, WorkspaceStatus, WorktreeMode,
};
use tako_core::{UnixMs, status};
use tako_db::repo::agent::Agent;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::keybinding::Keybinding;
use tako_db::repo::project::Project;
use tako_db::repo::project_role_default::ProjectRoleDefault;
use tako_db::repo::prompt_template::PromptTemplate;
use tako_db::repo::setting::Setting;
use tako_db::repo::theme::Theme;
use tako_db::repo::workspace::Workspace;
use tako_db::repo::{self, Row};
use tako_db::{Constraint, DbError, migrate};

// ---------- helpers ----------

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A fresh id; ids made later sort later.
macro_rules! new_id {
    ($ty:ty) => {
        <$ty>::from_parts(
            UnixMs::from_millis(1_800_000_000_000),
            u128::from(NEXT.fetch_add(1, Ordering::Relaxed)),
        )
    };
}

struct Db {
    _dir: tempfile::TempDir,
    conn: Connection,
}

fn db() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
    Db { _dir: dir, conn }
}

fn constraint<T: std::fmt::Debug>(result: Result<T, DbError>) -> Constraint {
    match result {
        Ok(v) => panic!("expected a constraint error, got {v:?}"),
        Err(e) => e
            .constraint()
            .unwrap_or_else(|| panic!("not a constraint error: {e}")),
    }
}

fn adapter_data(code: &str) -> CliAdapter {
    CliAdapter {
        code: code.to_owned(),
        name: "Claude Code".to_owned(),
        launch_cmd: "claude".to_owned(),
        resume_cmd: Some("claude --resume {id}".to_owned()),
        resume_strategy: ResumeStrategy::Flag,
        resume_pattern: None,
        idle_pattern: "^> $".to_owned(),
        permission_pattern: None,
        clear_pattern: None,
        interrupt_keys: Some("esc".to_owned()),
        transcript_locator: None,
        transcript_format: TranscriptFormat::ClaudeJsonl,
    }
}

fn adapter(conn: &Connection, code: &str) -> CliAdapterId {
    repo::insert(conn, new_id!(CliAdapterId), &adapter_data(code))
        .unwrap()
        .id
}

fn agent_data(code_name: &str, cli: CliAdapterId) -> Agent {
    Agent {
        name: "Nova".to_owned(),
        code_name: code_name.parse().unwrap(),
        role: tako_core::role::DEVELOPER.parse().unwrap(),
        title: None,
        icon: None,
        color: None,
        status: AgentStatus::Active,
        rank: 1,
        instructions: None,
        permissions_json: "{}".to_owned(),
        cli_adapter_id: cli,
        model: None,
        model_economy: None,
        model_performance: None,
        extra_args: None,
        default_worktree_mode: WorktreeMode::Own,
        max_concurrent_sessions: 3,
    }
}

/// An agent on a schema from before migration 30, which has no per-profile models.
fn old_agent(conn: &Connection, code_name: &str, cli: CliAdapterId) -> AgentId {
    let id = new_id!(AgentId);
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) VALUES (?1, 'Nova', ?2, 'developer', 1, ?3, 'own')",
        [id.to_string(), code_name.to_owned(), cli.to_string()],
    )
    .unwrap();
    id
}

fn agent(conn: &Connection, code_name: &str, cli: CliAdapterId) -> AgentId {
    let current: bool = conn
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('agent') WHERE name = 'model_economy')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    if !current {
        return old_agent(conn, code_name, cli);
    }
    repo::insert(conn, new_id!(AgentId), &agent_data(code_name, cli))
        .unwrap()
        .id
}

fn project_data(prefix: &str) -> Project {
    Project {
        name: "Shop".to_owned(),
        key_prefix: prefix.parse().unwrap(),
        description: None,
        lead_agent_id: None,
        next_task_no: 1,
        archived_at: None,
    }
}

fn project(conn: &Connection, prefix: &str) -> ProjectId {
    repo::insert(conn, new_id!(ProjectId), &project_data(prefix))
        .unwrap()
        .id
}

fn workspace_data(project_id: ProjectId, short_code: &str, path: &str) -> Workspace {
    Workspace {
        project_id,
        name: "Backend".to_owned(),
        short_code: short_code.parse().unwrap(),
        color: "#1a2B3c".to_owned(),
        description: "The API".to_owned(),
        path: path.to_owned(),
        default_branch: "main".to_owned(),
        status: WorkspaceStatus::Active,
    }
}

fn workspace(
    conn: &Connection,
    project_id: ProjectId,
    short_code: &str,
    path: &str,
) -> WorkspaceId {
    repo::insert(
        conn,
        new_id!(WorkspaceId),
        &workspace_data(project_id, short_code, path),
    )
    .unwrap()
    .id
}

fn role_default(
    project_id: ProjectId,
    workspace_id: Option<WorkspaceId>,
    agent_id: AgentId,
) -> ProjectRoleDefault {
    ProjectRoleDefault {
        project_id,
        workspace_id,
        role: tako_core::role::DEVELOPER.parse().unwrap(),
        agent_id,
        sort: 0,
    }
}

fn template_data(project_id: Option<ProjectId>, name: &str) -> PromptTemplate {
    PromptTemplate {
        project_id,
        kind: PromptTemplateKind::Launch,
        name: name.to_owned(),
        body: "You are {{agent}}.".to_owned(),
        is_builtin: false,
    }
}

fn setting_data(scope: SettingScope, scope_id: &str, key: &str) -> Setting {
    Setting {
        scope,
        scope_id: scope_id.to_owned(),
        key: key.to_owned(),
        value_json: "true".to_owned(),
    }
}

fn keybinding_data(keys: &str) -> Keybinding {
    Keybinding {
        context: KeyContext::Global,
        keys: keys.to_owned(),
        command: "palette.open".to_owned(),
        args_json: None,
        is_builtin: true,
        disabled: false,
    }
}

fn theme_data(name: &str) -> Theme {
    Theme {
        name: name.to_owned(),
        base: ThemeBase::Dark,
        tokens_json: r##"{"bg":"#000000"}"##.to_owned(),
        is_builtin: true,
    }
}

const TABLES: [&str; 9] = [
    "project",
    "workspace",
    "agent",
    "cli_adapter",
    "project_role_default",
    "prompt_template",
    "setting",
    "keybinding",
    "theme",
];

// ---------- opening and migrating ----------

#[test]
fn a_fresh_database_migrates_from_zero() {
    let db = db();
    let conn = &db.conn;
    assert_eq!(
        migrate::current_version(conn).unwrap(),
        migrate::latest_version()
    );
    assert!(migrate::latest_version() >= 1);

    let journal: String = conn
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(journal, "wal");
    let fks: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fks, 1);
    let busy: i64 = conn
        .query_row("PRAGMA busy_timeout", [], |r| r.get(0))
        .unwrap();
    assert_eq!(busy, 5000);

    for table in TABLES {
        let strict: i64 = conn
            .query_row(
                "SELECT strict FROM pragma_table_list WHERE name = ?1",
                [table],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| panic!("table {table} is missing"));
        assert_eq!(strict, 1, "{table} is STRICT");
        let trigger: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE type = 'trigger' AND name = ?1",
                [format!("{table}_updated_at")],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(trigger, 1, "{table} has its updated_at trigger");
    }

    // FTS5 is compiled in (later steps search transcripts with it).
    conn.execute_batch("CREATE VIRTUAL TABLE fts_probe USING fts5(body); DROP TABLE fts_probe;")
        .unwrap();
}

#[test]
fn opening_again_is_a_no_op() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let conn = tako_db::open(&path).unwrap();
    let theme = repo::insert(&conn, new_id!(ThemeId), &theme_data("Night")).unwrap();
    drop(conn);
    let conn = tako_db::open(&path).unwrap();
    assert_eq!(repo::get::<Theme>(&conn, theme.id).unwrap(), Some(theme));
}

#[test]
fn a_newer_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 99).unwrap();
    drop(conn);
    match tako_db::open(&path) {
        Err(DbError::NewerSchema { found: 99, known }) if known == migrate::latest_version() => {}
        other => panic!("expected NewerSchema, got {other:?}"),
    }
}

#[test]
fn every_placeholder_expands() {
    for migration in migrate::MIGRATIONS {
        let sql = migrate::expand(migration).unwrap();
        assert!(
            !["{{enum", "{{now", "{{updated"]
                .iter()
                .any(|p| sql.contains(p)),
            "migration {} left a placeholder",
            migration.name
        );
    }
}

#[test]
fn bad_placeholders_are_errors() {
    let unclosed = migrate::Migration {
        version: 7,
        name: "x",
        sql: "CHECK ({{enum agent.role)",
    };
    assert!(matches!(
        migrate::expand(&unclosed),
        Err(DbError::UnclosedPlaceholder { version: 7 })
    ));
    let unknown = migrate::Migration {
        version: 8,
        name: "x",
        sql: "CHECK ({{enum agent.mood}})",
    };
    assert!(matches!(
        migrate::expand(&unknown),
        Err(DbError::UnknownEnumColumn { version: 8, column }) if column == "agent.mood"
    ));
}

#[test]
fn triggers_follow_every_create_table_form() {
    let sql = "create table a (id TEXT);\nCREATE TABLE IF NOT EXISTS \"b\" (id TEXT);\n\
               CREATE TEMP TABLE c(id TEXT);\n{{updated_at_triggers}}";
    let migration = migrate::Migration {
        version: 9,
        name: "x",
        sql,
    };
    let expanded = migrate::expand(&migration).unwrap();
    for table in ["a", "b", "c"] {
        assert!(
            expanded.contains(&format!(
                "CREATE TRIGGER {table}_updated_at AFTER UPDATE ON {table} "
            )),
            "{expanded}"
        );
    }
    Connection::open_in_memory()
        .unwrap()
        .execute_batch(&expanded)
        .unwrap();
}

#[test]
fn enum_checks_come_from_tako_core() {
    let db = db();
    let schema: String = db
        .conn
        .query_row(
            "SELECT group_concat(sql, ' ') FROM sqlite_schema",
            [],
            |r| r.get(0),
        )
        .unwrap();
    for info in status::ENUMS {
        for column in info.columns {
            let (table, name) = column.split_once('.').unwrap();
            if !TABLES.contains(&table) {
                continue;
            }
            assert!(
                schema.contains(&info.sql_check(name)),
                "{column} has no CHECK from tako-core"
            );
        }
    }
}

// ---------- round trips ----------

fn round_trip<T: Row + std::fmt::Debug + PartialEq + Clone>(
    conn: &Connection,
    id: T::Id,
    data: T,
    changed: T,
) {
    let inserted = repo::insert(conn, id, &data).unwrap();
    assert_eq!(inserted.id, id);
    assert_eq!(inserted.data, data);
    assert!(inserted.created_at.as_millis() > 0);
    assert_eq!(inserted.created_at, inserted.updated_at);
    assert_eq!(repo::get::<T>(conn, id).unwrap().as_ref(), Some(&inserted));
    assert!(repo::list::<T>(conn).unwrap().contains(&inserted));

    let updated = repo::update(conn, id, &changed).unwrap().unwrap();
    assert_eq!(updated.data, changed);
    assert_eq!(updated.created_at, inserted.created_at);
    assert!(
        updated.updated_at > inserted.updated_at,
        "updated_at moves forward"
    );
}

#[test]
fn every_table_round_trips() {
    let db = db();
    let c = &db.conn;

    let mut a = adapter_data("claude");
    let mut b = a.clone();
    b.resume_strategy = ResumeStrategy::Capture;
    b.resume_pattern = Some("session (\\S+)".to_owned());
    a.code = "codex".to_owned();
    round_trip(c, new_id!(CliAdapterId), a, b);

    let cli = adapter(c, "gemini");
    let boss = agent(c, "boss", cli);
    let a = agent_data("nova", cli);
    let mut b = a.clone();
    b.default_worktree_mode = WorktreeMode::SharedAware;
    b.permissions_json = r#"{"may_message_user":true}"#.to_owned();
    round_trip(c, new_id!(AgentId), a, b);

    let a = project_data("SHOP");
    let mut b = a.clone();
    b.lead_agent_id = Some(boss);
    b.archived_at = Some(UnixMs::from_millis(1_234));
    round_trip(c, new_id!(ProjectId), a, b);

    let p = project(c, "WEB");
    let a = workspace_data(p, "be", "/src/be");
    let mut b = a.clone();
    b.status = WorkspaceStatus::Missing;
    round_trip(c, new_id!(WorkspaceId), a, b);

    let ws = workspace(c, p, "fe", "/src/fe");
    let a = role_default(p, None, boss);
    let mut b = a.clone();
    b.workspace_id = Some(ws);
    b.sort = 2;
    round_trip(c, new_id!(ProjectRoleDefaultId), a, b);

    let a = template_data(None, "default");
    let mut b = a.clone();
    b.kind = PromptTemplateKind::Recap;
    round_trip(c, new_id!(PromptTemplateId), a, b);

    let a = setting_data(SettingScope::Global, "", "ui.font_size");
    let mut b = a.clone();
    b.value_json = "14".to_owned();
    round_trip(c, new_id!(SettingId), a, b);

    let a = keybinding_data("cmd-k");
    let mut b = a.clone();
    b.disabled = true;
    b.args_json = Some(r#"{"x":1}"#.to_owned());
    round_trip(c, new_id!(KeybindingId), a, b);

    let a = theme_data("Tako Dark");
    let mut b = a.clone();
    b.base = ThemeBase::Light;
    round_trip(c, new_id!(ThemeId), a, b);
}

#[test]
fn get_and_update_a_missing_row() {
    let db = db();
    let id = new_id!(ThemeId);
    assert_eq!(repo::get::<Theme>(&db.conn, id).unwrap(), None);
    assert_eq!(repo::update(&db.conn, id, &theme_data("x")).unwrap(), None);
}

#[test]
fn list_is_in_insert_order_and_list_by_filters() {
    let db = db();
    let c = &db.conn;
    let p1 = project(c, "A");
    let p2 = project(c, "B");
    let w1 = workspace(c, p1, "one", "/1");
    let w2 = workspace(c, p2, "two", "/2");
    let w3 = workspace(c, p1, "three", "/3");
    let ids: Vec<_> = repo::list::<Workspace>(c)
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, [w1, w2, w3]);
    let ids: Vec<_> = repo::list_by::<Workspace>(c, "project_id", &p1)
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(ids, [w1, w3]);
    let err = repo::list_by::<Workspace>(c, "1 = 1 OR project_id", &p1).unwrap_err();
    assert!(
        matches!(
            err,
            DbError::UnknownColumn {
                table: "workspace",
                ..
            }
        ),
        "{err}"
    );
}

// ---------- defaults the data model gives ----------

#[test]
fn defaults_apply_when_a_column_is_left_out() {
    let db = db();
    let c = &db.conn;
    let cli = adapter(c, "claude");
    c.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
         VALUES (?1, 'A', 'a', 'developer', 1, ?2, 'own')",
        [new_id!(AgentId).to_string(), cli.to_string()],
    )
    .unwrap();
    let a = &repo::list::<Agent>(c).unwrap()[0].data;
    assert_eq!(a.status, AgentStatus::Active);
    assert_eq!(a.permissions_json, "{}");
    assert_eq!(a.max_concurrent_sessions, 3);

    c.execute(
        "INSERT INTO project (id, name, key_prefix) VALUES (?1, 'P', 'P')",
        [new_id!(ProjectId).to_string()],
    )
    .unwrap();
    let p = &repo::list::<Project>(c).unwrap()[0].data;
    assert_eq!(p.next_task_no, 1);
}

// ---------- unique keys ----------

#[test]
fn unique_keys_are_enforced() {
    let db = db();
    let c = &db.conn;

    adapter(c, "claude");
    let dup = repo::insert(c, new_id!(CliAdapterId), &adapter_data("claude"));
    assert_eq!(constraint(dup), Constraint::Unique, "cli_adapter.code");

    let cli = adapter(c, "codex");
    let nova = agent(c, "nova", cli);
    let dup = repo::insert(c, new_id!(AgentId), &agent_data("nova", cli));
    assert_eq!(constraint(dup), Constraint::Unique, "agent.code_name");

    let p = project(c, "SHOP");
    let dup = repo::insert(c, new_id!(ProjectId), &project_data("SHOP"));
    assert_eq!(constraint(dup), Constraint::Unique, "project.key_prefix");

    let ws = workspace(c, p, "be", "/be");
    let dup = repo::insert(c, new_id!(WorkspaceId), &workspace_data(p, "be", "/other"));
    assert_eq!(
        constraint(dup),
        Constraint::Unique,
        "workspace (project_id, short_code)"
    );
    let dup = repo::insert(c, new_id!(WorkspaceId), &workspace_data(p, "fe", "/be"));
    assert_eq!(
        constraint(dup),
        Constraint::Unique,
        "workspace (project_id, path)"
    );
    let p2 = project(c, "WEB");
    workspace(c, p2, "be", "/web/be"); // the same short code in another project is fine
    workspace(c, p2, "shop", "/be"); // and so is the same repo

    // A null workspace still clashes with another null workspace.
    for ws_id in [None, Some(ws)] {
        let row = role_default(p, ws_id, nova);
        repo::insert(c, new_id!(ProjectRoleDefaultId), &row).unwrap();
        let dup = repo::insert(c, new_id!(ProjectRoleDefaultId), &row);
        assert_eq!(
            constraint(dup),
            Constraint::Unique,
            "project_role_default with {ws_id:?}"
        );
    }

    // A null project (global) still clashes with another global row; a project row may share
    // the name.
    repo::insert(
        c,
        new_id!(PromptTemplateId),
        &template_data(None, "default"),
    )
    .unwrap();
    let dup = repo::insert(
        c,
        new_id!(PromptTemplateId),
        &template_data(None, "default"),
    );
    assert_eq!(
        constraint(dup),
        Constraint::Unique,
        "global prompt_template"
    );
    repo::insert(
        c,
        new_id!(PromptTemplateId),
        &template_data(Some(p), "default"),
    )
    .unwrap();
    let mut other_kind = template_data(None, "default");
    other_kind.kind = PromptTemplateKind::Recap;
    repo::insert(c, new_id!(PromptTemplateId), &other_kind).unwrap();

    let s = setting_data(SettingScope::Project, &p.to_string(), "theme");
    repo::insert(c, new_id!(SettingId), &s).unwrap();
    let dup = repo::insert(c, new_id!(SettingId), &s);
    assert_eq!(
        constraint(dup),
        Constraint::Unique,
        "setting (scope, scope_id, key)"
    );
    let g = setting_data(SettingScope::Global, "", "theme");
    repo::insert(c, new_id!(SettingId), &g).unwrap();
    let dup = repo::insert(c, new_id!(SettingId), &g);
    assert_eq!(constraint(dup), Constraint::Unique, "global setting");

    repo::insert(c, new_id!(KeybindingId), &keybinding_data("cmd-k")).unwrap();
    let dup = repo::insert(c, new_id!(KeybindingId), &keybinding_data("cmd-k"));
    assert_eq!(
        constraint(dup),
        Constraint::Unique,
        "keybinding (context, keys)"
    );
    let mut other = keybinding_data("cmd-k");
    other.context = KeyContext::Terminal;
    repo::insert(c, new_id!(KeybindingId), &other).unwrap();

    repo::insert(c, new_id!(ThemeId), &theme_data("Night")).unwrap();
    let dup = repo::insert(c, new_id!(ThemeId), &theme_data("Night"));
    assert_eq!(constraint(dup), Constraint::Unique, "theme.name");

    let id = new_id!(ThemeId);
    repo::insert(c, id, &theme_data("Day")).unwrap();
    let dup = repo::insert(c, id, &theme_data("Dusk"));
    assert_eq!(constraint(dup), Constraint::PrimaryKey, "id");
}

// ---------- CHECK constraints ----------

/// Runs `sql` with `?1` set to a fresh id and expects a CHECK failure.
fn check_fails(conn: &Connection, what: &str, sql: &str, params: &[String]) {
    let err = conn
        .execute(sql, rusqlite::params_from_iter(params))
        .map_err(DbError::from)
        .expect_err(what);
    assert_eq!(err.constraint(), Some(Constraint::Check), "{what}: {err}");
}

#[test]
fn checks_reject_bad_values() {
    let db = db();
    let c = &db.conn;
    let cli = adapter(c, "claude");
    let p = project(c, "SHOP");
    let id = || new_id!(ThemeId).to_string();

    // Enum columns take only tako-core's values.
    let bad_enums = [
        ("workspace.status", "UPDATE workspace SET status = 'gone'"),
        ("agent.status", "UPDATE agent SET status = 'asleep'"),
        (
            "agent.default_worktree_mode",
            "UPDATE agent SET default_worktree_mode = 'mine'",
        ),
        (
            "cli_adapter.resume_strategy",
            "UPDATE cli_adapter SET resume_strategy = 'guess'",
        ),
        (
            "cli_adapter.transcript_format",
            "UPDATE cli_adapter SET transcript_format = 'xml'",
        ),
        (
            "prompt_template.kind",
            "UPDATE prompt_template SET kind = 'poem'",
        ),
        ("setting.scope", "UPDATE setting SET scope = 'room'"),
        (
            "keybinding.context",
            "UPDATE keybinding SET context = 'menu'",
        ),
        ("theme.base", "UPDATE theme SET base = 'grey'"),
    ];
    let nova = agent(c, "nova", cli);
    let ws = workspace(c, p, "be", "/be");
    repo::insert(
        c,
        new_id!(ProjectRoleDefaultId),
        &role_default(p, Some(ws), nova),
    )
    .unwrap();
    repo::insert(c, new_id!(PromptTemplateId), &template_data(None, "t")).unwrap();
    repo::insert(
        c,
        new_id!(SettingId),
        &setting_data(SettingScope::Agent, &nova.to_string(), "k"),
    )
    .unwrap();
    repo::insert(c, new_id!(KeybindingId), &keybinding_data("cmd-k")).unwrap();
    repo::insert(c, new_id!(ThemeId), &theme_data("Night")).unwrap();
    for (what, sql) in bad_enums {
        check_fails(c, what, sql, &[]);
    }

    // Other CHECKs from the data model.
    let others: &[(&str, &str)] = &[
        (
            "capture needs resume_pattern",
            "UPDATE cli_adapter SET resume_strategy = 'capture'",
        ),
        (
            "permissions_json is JSON",
            "UPDATE agent SET permissions_json = 'nope'",
        ),
        (
            "permissions_json is an object",
            "UPDATE agent SET permissions_json = '[]'",
        ),
        (
            "max_concurrent_sessions > 0",
            "UPDATE agent SET max_concurrent_sessions = 0",
        ),
        ("next_task_no > 0", "UPDATE project SET next_task_no = 0"),
        ("color is #RRGGBB", "UPDATE workspace SET color = 'red'"),
        (
            "color has 6 digits",
            "UPDATE workspace SET color = '#12345'",
        ),
        (
            "color digits are hex",
            "UPDATE workspace SET color = '#12345G'",
        ),
        (
            "global setting has empty scope_id",
            "UPDATE setting SET scope = 'global'",
        ),
        ("value_json is JSON", "UPDATE setting SET value_json = '{'"),
        ("args_json is JSON", "UPDATE keybinding SET args_json = '{'"),
        (
            "is_builtin is 0 or 1",
            "UPDATE keybinding SET is_builtin = 2",
        ),
        ("disabled is 0 or 1", "UPDATE keybinding SET disabled = -1"),
        (
            "tokens_json is an object",
            "UPDATE theme SET tokens_json = '[]'",
        ),
        (
            "theme is_builtin is 0 or 1",
            "UPDATE theme SET is_builtin = 5",
        ),
        (
            "template is_builtin is 0 or 1",
            "UPDATE prompt_template SET is_builtin = 3",
        ),
    ];
    for (what, sql) in others {
        check_fails(c, what, sql, &[]);
    }

    check_fails(
        c,
        "non-global setting needs scope_id",
        "INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES (?1, 'project', '', 'k', '1')",
        &[id()],
    );

    // STRICT tables refuse a value of the wrong type.
    let err = c
        .execute("UPDATE project SET next_task_no = 'many'", [])
        .map_err(DbError::from)
        .unwrap_err();
    assert_eq!(
        err.constraint(),
        Some(Constraint::Datatype),
        "STRICT: {err}"
    );

    // NOT NULL.
    let err = c
        .execute("UPDATE workspace SET description = NULL", [])
        .map_err(DbError::from)
        .unwrap_err();
    assert_eq!(err.constraint(), Some(Constraint::NotNull));
}

// ---------- foreign keys ----------

#[test]
fn foreign_keys_restrict() {
    let db = db();
    let c = &db.conn;
    let cli = adapter(c, "claude");
    let nova = agent(c, "nova", cli);
    let p = project(c, "SHOP");
    repo::insert(
        c,
        new_id!(ProjectRoleDefaultId),
        &role_default(p, None, nova),
    )
    .unwrap();

    // An adapter in use by an agent can't be deleted.
    let err = c.execute("DELETE FROM cli_adapter WHERE id = ?1", [cli.to_string()]);
    assert_eq!(
        err.map_err(DbError::from).unwrap_err().constraint(),
        Some(Constraint::ForeignKey)
    );
    // An agent that is a role default can't be deleted.
    let err = c.execute("DELETE FROM agent WHERE id = ?1", [nova.to_string()]);
    assert_eq!(
        err.map_err(DbError::from).unwrap_err().constraint(),
        Some(Constraint::ForeignKey)
    );

    // A reference to a row that doesn't exist is refused.
    let dangling = agent_data("ghost", new_id!(CliAdapterId));
    let err = repo::insert(c, new_id!(AgentId), &dangling);
    assert_eq!(constraint(err), Constraint::ForeignKey);
}

#[test]
fn foreign_keys_cascade() {
    let db = db();
    let c = &db.conn;
    let cli = adapter(c, "claude");
    let nova = agent(c, "nova", cli);
    let p = project(c, "SHOP");
    let other = project(c, "WEB");
    let ws = workspace(c, p, "be", "/be");
    let kept_ws = workspace(c, other, "be", "/web/be");
    repo::insert(
        c,
        new_id!(ProjectRoleDefaultId),
        &role_default(p, Some(ws), nova),
    )
    .unwrap();
    repo::insert(
        c,
        new_id!(ProjectRoleDefaultId),
        &role_default(p, None, nova),
    )
    .unwrap();
    repo::insert(c, new_id!(PromptTemplateId), &template_data(Some(p), "t")).unwrap();

    // Deleting a workspace removes its role defaults but not the project-wide one.
    c.execute("DELETE FROM workspace WHERE id = ?1", [ws.to_string()])
        .unwrap();
    let defaults = repo::list::<ProjectRoleDefault>(c).unwrap();
    assert_eq!(defaults.len(), 1);
    assert_eq!(defaults[0].data.workspace_id, None);

    // Deleting a project removes its workspaces, role defaults and templates.
    workspace(c, p, "fe", "/fe");
    c.execute("DELETE FROM project WHERE id = ?1", [p.to_string()])
        .unwrap();
    assert!(
        repo::list_by::<Workspace>(c, "project_id", &p)
            .unwrap()
            .is_empty()
    );
    assert!(repo::list::<ProjectRoleDefault>(c).unwrap().is_empty());
    assert!(repo::list::<PromptTemplate>(c).unwrap().is_empty());
    assert!(repo::get::<Workspace>(c, kept_ws).unwrap().is_some());
}

#[test]
fn foreign_keys_set_null() {
    let db = db();
    let c = &db.conn;
    let cli = adapter(c, "claude");
    let boss = agent(c, "boss", cli);
    let mut p = project_data("SHOP");
    p.lead_agent_id = Some(boss);
    let p = repo::insert(c, new_id!(ProjectId), &p).unwrap();

    c.execute("DELETE FROM agent WHERE id = ?1", [boss.to_string()])
        .unwrap();
    assert_eq!(
        repo::get::<Project>(c, p.id)
            .unwrap()
            .unwrap()
            .data
            .lead_agent_id,
        None
    );
}

// ---------- updated_at trigger ----------

#[test]
fn updated_at_moves_on_every_update() {
    let db = db();
    let c = &db.conn;
    let theme = repo::insert(c, new_id!(ThemeId), &theme_data("Night")).unwrap();
    let id = theme.id.to_string();

    // Even with an old updated_at written by hand, a plain update moves it past the old value.
    let mut last = theme.updated_at.as_millis();
    for name in ["A", "B", "C"] {
        c.execute("UPDATE theme SET name = ?2 WHERE id = ?1", [&id, name])
            .unwrap();
        let now: i64 = c
            .query_row("SELECT updated_at FROM theme WHERE id = ?1", [&id], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(now > last, "updated_at {now} after {last}");
        last = now;
    }

    // An explicit updated_at is kept (the trigger only fills it in when the update leaves it).
    c.execute("UPDATE theme SET updated_at = 42 WHERE id = ?1", [&id])
        .unwrap();
    let kept: i64 = c
        .query_row("SELECT updated_at FROM theme WHERE id = ?1", [&id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(kept, 42);

    // created_at never moves.
    let created: i64 = c
        .query_row("SELECT created_at FROM theme WHERE id = ?1", [&id], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(created, theme.created_at.as_millis());
}

#[test]
fn every_table_has_the_trigger() {
    let db = db();
    let c = &db.conn;
    let cli = adapter(c, "claude");
    let nova = agent(c, "nova", cli);
    let p = project(c, "SHOP");
    workspace(c, p, "be", "/be");
    repo::insert(
        c,
        new_id!(ProjectRoleDefaultId),
        &role_default(p, None, nova),
    )
    .unwrap();
    repo::insert(c, new_id!(PromptTemplateId), &template_data(None, "t")).unwrap();
    repo::insert(
        c,
        new_id!(SettingId),
        &setting_data(SettingScope::Global, "", "k"),
    )
    .unwrap();
    repo::insert(c, new_id!(KeybindingId), &keybinding_data("cmd-k")).unwrap();
    repo::insert(c, new_id!(ThemeId), &theme_data("Night")).unwrap();
    for table in TABLES {
        c.execute(&format!("UPDATE {table} SET updated_at = 1"), [])
            .unwrap();
        c.execute(&format!("UPDATE {table} SET created_at = created_at"), [])
            .unwrap();
        let at: i64 = c
            .query_row(&format!("SELECT min(updated_at) FROM {table}"), [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(at > 1, "{table}'s trigger moved updated_at");
    }
}

#[test]
fn migration_10_drops_the_default_work_mode_setting() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..9] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        conn.execute(
            "INSERT INTO setting (id, scope, scope_id, key, value_json)
             VALUES ('01HZZZZZZZZZZZZZZZZZZZZZ01', 'global', '', 'task.default_work_mode',
                     '\"standard\"')",
            [],
        )
        .unwrap();
    }
    let c = tako_db::open(&path).unwrap();
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM setting WHERE key = 'task.default_work_mode'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn migration_11_drops_unread_settings_and_message_header_templates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..10] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        conn.execute_batch(
            "INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ01', 'global', '', 'delivery.merge_strategy', '\"squash\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ02', 'global', '', 'template.message_header', '\"default\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ03', 'global', '', 'verify.command', '\"just check\"');
             -- Today's schema no longer lists message_header; older databases' CHECK did.
             PRAGMA ignore_check_constraints = ON;
             INSERT INTO prompt_template (id, kind, name, body, is_builtin) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ04', 'message_header', 'default', 'x', 1),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ05', 'message_header', 'mine', 'y', 0);
             PRAGMA ignore_check_constraints = OFF;",
        )
        .unwrap();
    }
    let c = tako_db::open(&path).unwrap();
    let count = |sql: &str| -> i64 { c.query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(
        count(
            "SELECT count(*) FROM setting WHERE key IN ('delivery.merge_strategy', 'template.message_header')"
        ),
        0
    );
    assert_eq!(
        count(
            "SELECT count(*) FROM setting WHERE key = 'verify.command' AND scope = 'global' AND value_json = '\"just check\"'"
        ),
        1,
        "other settings stay"
    );
    assert_eq!(
        count("SELECT count(*) FROM prompt_template WHERE kind = 'message_header'"),
        0
    );
}

/// 0017: a delivery setting made for all projects becomes each project's own, a project's own
/// value wins, and nothing global is left.
#[test]
fn migration_17_gives_every_project_its_own_delivery_settings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..16] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        conn.execute_batch(
            "INSERT INTO project (id, name, key_prefix) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZP1', 'Shop', 'SHOP'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZP2', 'Blog', 'BLOG');
             INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ01', 'global', '', 'delivery.release_tag', '\"v{key}\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ02', 'global', '', 'delivery.deploy_env', '\"\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ03', 'global', '', 'keys.preset', '\"mac\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ04', 'project', '01HZZZZZZZZZZZZZZZZZZZZZP2',
                  'delivery.release_tag', '\"blog-{key}\"');",
        )
        .unwrap();
    }
    let c = tako_db::open(&path).unwrap();
    let left: Vec<String> = c
        .prepare(
            "SELECT s.scope || ' ' || ifnull(p.key_prefix, '-') || ' ' || s.key || ' ' || s.value_json
             FROM setting s LEFT JOIN project p ON p.id = s.scope_id ORDER BY 1",
        )
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        left,
        [
            "global - keys.preset \"mac\"",
            "project BLOG delivery.release_tag \"blog-{key}\"",
            "project SHOP delivery.release_tag \"v{key}\"",
        ]
    );
    // The new rows' ids are real ids.
    repo::list::<Setting>(&c).unwrap();
}

/// 0018: the unused fields go, a project led by its planner default gets it as lead, a set lead
/// stays, and only the workspace's own deploy environment goes.
#[test]
fn migration_18_drops_the_unused_fields_and_keeps_who_leads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    let (p1, p2) = ("01HZZZZZZZZZZZZZZZZZZZZZP1", "01HZZZZZZZZZZZZZZZZZZZZZP2");
    let (atlas, nova) = {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..17] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let cli = adapter(&conn, "claude");
        let (atlas, nova) = (agent(&conn, "atlas", cli), agent(&conn, "nova", cli));
        conn.execute_batch(&format!(
            "INSERT INTO project (id, name, key_prefix, status, lead_agent_id) VALUES
                 ('{p1}', 'Shop', 'SHOP', 'planned', NULL),
                 ('{p2}', 'Blog', 'BLOG', 'backlog', '{nova}');
             INSERT INTO workspace (id, project_id, name, short_code, color, description, path,
                 default_branch, remote_url)
                 VALUES ('01HZZZZZZZZZZZZZZZZZZZZZW1', '{p1}', 'Backend', 'be', '#3fcad8', '',
                         '/r/be', 'main', 'git@example.com:be.git');
             INSERT INTO project_role_default (id, project_id, role, agent_id, sort) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZR1', '{p1}', 'planner', '{nova}', 1),
                 ('01HZZZZZZZZZZZZZZZZZZZZZR2', '{p1}', 'planner', '{atlas}', 0),
                 ('01HZZZZZZZZZZZZZZZZZZZZZR3', '{p1}', 'developer', '{nova}', 0),
                 ('01HZZZZZZZZZZZZZZZZZZZZZR4', '{p2}', 'planner', '{atlas}', 0);
             INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ01', 'project', '{p1}', 'delivery.deploy_env', '\"a\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ02', 'workspace', '01HZZZZZZZZZZZZZZZZZZZZZW1',
                  'delivery.deploy_env', '\"b\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ03', 'workspace', '01HZZZZZZZZZZZZZZZZZZZZZW1',
                  'delivery.deploy_command', '\"./ship\"');"
        ))
        .unwrap();
        (atlas, nova)
    };
    let c = tako_db::open(&path).unwrap();
    let leads: Vec<_> = repo::list::<Project>(&c)
        .unwrap()
        .into_iter()
        .map(|p| p.data.lead_agent_id)
        .collect();
    assert_eq!(leads, [Some(atlas), Some(nova)]);
    let roles = repo::list::<ProjectRoleDefault>(&c).unwrap();
    assert_eq!(roles.len(), 1);
    assert_eq!(
        roles[0].data.role,
        tako_core::role::DEVELOPER.parse().unwrap()
    );
    assert_eq!(repo::list::<Workspace>(&c).unwrap().len(), 1);
    let settings: Vec<_> = repo::list::<Setting>(&c)
        .unwrap()
        .into_iter()
        .map(|s| s.data.value_json)
        .collect();
    assert_eq!(settings, ["\"a\"", "\"./ship\""]);
}

/// 0025: the rebuilt template table keeps your rows, takes the collaboration kind, and still
/// has its unique key and its `updated_at` trigger.
#[test]
fn migration_25_keeps_templates_and_takes_the_collaboration_kind() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..24] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        conn.execute_batch(
            "INSERT INTO prompt_template (id, kind, name, body, is_builtin, archived_at) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZT1', 'launch', 'mine', 'Hi {{agent.name}}', 0, 7),
                 ('01HZZZZZZZZZZZZZZZZZZZZZT2', 'recap', 'default', 'Back', 1, NULL);",
        )
        .unwrap();
    }
    let c = tako_db::open(&path).unwrap();
    let kept: Vec<(String, String, Option<i64>)> = c
        .prepare("SELECT kind, body, archived_at FROM prompt_template ORDER BY rowid")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        kept,
        [
            ("launch".to_owned(), "Hi {{agent.name}}".to_owned(), Some(7)),
            ("recap".to_owned(), "Back".to_owned(), None),
        ]
    );
    let mut own = template_data(None, "mine");
    own.kind = PromptTemplateKind::Collaboration;
    let row = repo::insert(&c, new_id!(PromptTemplateId), &own).unwrap();
    assert_eq!(
        constraint(repo::insert(&c, new_id!(PromptTemplateId), &own)),
        Constraint::Unique
    );
    c.execute(
        "UPDATE prompt_template SET body = 'x' WHERE kind = 'collaboration'",
        [],
    )
    .unwrap();
    let after = repo::get::<PromptTemplate>(&c, row.id).unwrap().unwrap();
    assert!(after.updated_at > row.updated_at, "the trigger is back");
}

/// 0019: what nothing read goes from an existing database, and everything else stays.
#[test]
fn migration_19_drops_what_nothing_read_and_keeps_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tako.db");
    {
        let mut conn = Connection::open(&path).unwrap();
        tako_db::conn::configure(&conn).unwrap();
        for m in &migrate::MIGRATIONS[..18] {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(&migrate::expand(m).unwrap()).unwrap();
            tx.pragma_update(None, "user_version", m.version).unwrap();
            tx.commit().unwrap();
        }
        let cli = adapter(&conn, "claude");
        let (atlas, nova) = (agent(&conn, "atlas", cli), agent(&conn, "nova", cli));
        conn.execute_batch(&format!(
            "UPDATE agent SET reports_to_agent_id = '{atlas}', capabilities_json = '[\"rust\"]',
                 permissions_json = '{{\"may_merge\":true,\"may_message_user\":true,\"allowed_tools\":[\"Read\"]}}'
                 WHERE id = '{nova}';
             INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ01', 'global', '', 'terminal.font_size', '14'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ02', 'agent', '{nova}', 'template.intake', '\"mine\"'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ03', 'global', '', 'ui.font_size', '15'),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ04', 'global', '', 'template.launch', '\"mine\"');
             INSERT INTO keybinding (id, context, keys, command, is_builtin) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ05', 'approval', 'u', 'approval.undo', 1),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ06', 'approval', 'a', 'approval.approve', 1);
             -- Today's schema no longer lists intake; older databases' CHECK did.
             PRAGMA ignore_check_constraints = ON;
             INSERT INTO prompt_template (id, kind, name, body, is_builtin) VALUES
                 ('01HZZZZZZZZZZZZZZZZZZZZZ07', 'intake', 'mine', 'x', 0),
                 ('01HZZZZZZZZZZZZZZZZZZZZZ08', 'launch', 'mine', 'y', 0);
             PRAGMA ignore_check_constraints = OFF;"
        ))
        .unwrap();
    }
    let c = tako_db::open(&path).unwrap();
    let agents = repo::list::<Agent>(&c).unwrap();
    let perms: Vec<_> = agents
        .iter()
        .map(|a| a.data.permissions_json.as_str())
        .collect();
    assert_eq!(perms, ["{}", r#"{"may_message_user":true}"#]);
    let texts = |sql: &str| -> Vec<String> {
        c.prepare(sql)
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(
        texts("SELECT key FROM setting ORDER BY key"),
        ["template.launch", "ui.font_size"]
    );
    assert_eq!(
        texts("SELECT command FROM keybinding"),
        ["approval.approve"]
    );
    assert_eq!(texts("SELECT kind FROM prompt_template"), ["launch"]);
    assert!(texts("SELECT name FROM sqlite_schema WHERE name LIKE 'file_claim%'").is_empty());
    assert!(
        texts("SELECT name FROM pragma_table_info('agent')")
            .iter()
            .all(|n| n != "reports_to_agent_id" && n != "capabilities_json")
    );
}
