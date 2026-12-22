//! Step 1.7: settings schema and lookup, template rendering, and TOML export and import.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::collections::BTreeMap;

use rusqlite::Connection;
use serde_json::{Value, json};
use tako_config::lookup::{self, Context};
use tako_config::schema::{self, SETTINGS};
use tako_config::toml_io::{self, Action};
use tako_config::{ConfigError, template};
use tako_core::UnixMs;
use tako_core::ids::{AgentId, ProjectId, TaskId, TaskSourceId, WorkspaceId};
use tako_core::status::SettingScope;
use tako_db::repo::{
    self, agent::Agent, prompt_template::PromptTemplate, setting::Setting, theme::Theme,
};

struct Db {
    _dir: tempfile::TempDir,
    conn: Connection,
}

fn seeded() -> Db {
    let dir = tempfile::tempdir().unwrap();
    let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
    tako_db::seed::seed_builtins(&conn).unwrap();
    Db { _dir: dir, conn }
}

const NOW: UnixMs = UnixMs::from_millis(1_800_000_000_000);

#[test]
fn every_default_fits_its_own_schema_and_matches_the_seed() {
    for def in SETTINGS {
        let value: Value = serde_json::from_str(def.default).expect(def.key);
        let scope = if def.scopes.allows(SettingScope::Global) {
            SettingScope::Global
        } else {
            SettingScope::Project
        };
        def.validate(scope, &value).expect(def.key);
    }
    let db = seeded();
    let seeded = repo::list::<Setting>(&db.conn).unwrap();
    for r in &seeded {
        let def = schema::find(&r.data.key).unwrap_or_else(|| panic!("{} undeclared", r.data.key));
        let stored: Value = serde_json::from_str(&r.data.value_json).unwrap();
        assert_eq!(stored, def.default_value(), "{}", def.key);
    }
    for def in SETTINGS
        .iter()
        .filter(|d| d.scopes.allows(SettingScope::Global) && !d.key.starts_with("template."))
    {
        assert!(
            seeded.iter().any(|r| r.data.key == def.key),
            "{} not seeded",
            def.key
        );
    }
    let mut keys: Vec<_> = SETTINGS.iter().map(|d| d.key).collect();
    keys.dedup();
    assert_eq!(keys.len(), SETTINGS.len());
}

fn row(scope: SettingScope, scope_id: &str, value: Value) -> Setting {
    Setting {
        scope,
        scope_id: scope_id.into(),
        key: "verify.command".into(),
        value_json: value.to_string(),
    }
}

#[test]
fn lookup_goes_agent_workspace_project_global_default() {
    let project = ProjectId::from_parts(NOW, 1);
    let workspace = WorkspaceId::from_parts(NOW, 2);
    let agent = AgentId::from_parts(NOW, 3);
    let ctx = Context {
        project: Some(project),
        workspace: Some(workspace),
        agent: Some(agent),
        ..Context::default()
    };
    let global = row(SettingScope::Global, "", json!("g"));
    let proj = row(SettingScope::Project, &project.to_string(), json!("p"));
    let ws = row(SettingScope::Workspace, &workspace.to_string(), json!("w"));
    let other_ws = row(SettingScope::Workspace, "other", json!("x"));
    let cases: &[(&[&Setting], Option<SettingScope>, Value)] = &[
        (&[], None, json!("make test")),
        (&[&global], Some(SettingScope::Global), json!("g")),
        (&[&global, &proj], Some(SettingScope::Project), json!("p")),
        (
            &[&proj, &ws, &global],
            Some(SettingScope::Workspace),
            json!("w"),
        ),
        (
            &[&global, &other_ws],
            Some(SettingScope::Global),
            json!("g"),
        ),
    ];
    for (rows, from, value) in cases {
        let rows: Vec<Setting> = rows.iter().map(|r| (*r).clone()).collect();
        let got = lookup::resolve(&rows, "verify.command", ctx).unwrap();
        assert_eq!((&got.from, &got.value), (from, value), "{rows:?}");
    }

    // An agent row wins for a key that allows agents; for one that doesn't it is ignored.
    let t = |key: &str, scope, id: String| Setting {
        scope,
        scope_id: id,
        key: key.into(),
        value_json: json!("mine").to_string(),
    };
    let rows = vec![
        t(
            "template.launch",
            SettingScope::Project,
            project.to_string(),
        ),
        t("template.launch", SettingScope::Agent, agent.to_string()),
        t("verify.command", SettingScope::Agent, agent.to_string()),
    ];
    let got = lookup::resolve(&rows, "template.launch", ctx).unwrap();
    assert_eq!(got.from, Some(SettingScope::Agent));
    let got = lookup::resolve(&rows, "verify.command", ctx).unwrap();
    assert_eq!(got.from, None);
    // Without a project in context, a project row doesn't apply.
    let got = lookup::resolve(&rows[..1], "template.launch", Context::default()).unwrap();
    assert_eq!(got.from, None);
}

#[test]
fn flow_settings_go_task_source_workspace_project_global() {
    let task = TaskId::from_parts(NOW, 4);
    let source = TaskSourceId::from_parts(NOW, 5);
    let workspace = WorkspaceId::from_parts(NOW, 2);
    let ctx = Context {
        workspace: Some(workspace),
        source: Some(source),
        task: Some(task),
        ..Context::default()
    };
    let flow = |scope, id: &str, v: &str| Setting {
        scope,
        scope_id: id.into(),
        key: "delivery.health_command".into(),
        value_json: json!(v).to_string(),
    };
    let ws = flow(SettingScope::Workspace, &workspace.to_string(), "w");
    let src = flow(SettingScope::Source, &source.to_string(), "s");
    let own = flow(SettingScope::Task, &task.to_string(), "t");
    let at = |rows: Vec<Setting>| {
        lookup::resolve(&rows, "delivery.health_command", ctx)
            .unwrap()
            .value
    };
    assert_eq!(at(vec![ws.clone(), src.clone(), own]), json!("t"));
    assert_eq!(at(vec![ws.clone(), src]), json!("s"));
    assert_eq!(at(vec![ws]), json!("w"));
    // A key without the flow scopes ignores a task row.
    let def = schema::find("verify.command").unwrap();
    assert!(def.validate(SettingScope::Task, &json!("x")).is_err());
    assert!(
        schema::find("delivery.health_command")
            .unwrap()
            .validate(SettingScope::Source, &json!("make check"))
            .is_ok()
    );
    assert!(
        schema::find("automation.notify_on")
            .unwrap()
            .validate(SettingScope::Project, &json!(["blocker", "blocker"]))
            .is_err()
    );
}

#[test]
fn lookup_reads_the_database() {
    let db = seeded();
    let got = lookup::get(
        &db.conn,
        "automation.max_parallel_tasks",
        Context::default(),
    )
    .unwrap();
    assert_eq!(
        (got.value, got.from),
        (json!(2), Some(SettingScope::Global))
    );
    assert!(lookup::get(&db.conn, "no.such", Context::default()).is_err());
}

#[test]
fn bad_values_come_back_readable() {
    let cases = [
        (
            "automation.max_parallel_tasks",
            SettingScope::Global,
            json!("x"),
            "automation.max_parallel_tasks must be a whole number from 1 to 50, got \"x\"",
        ),
        (
            "automation.max_parallel_tasks",
            SettingScope::Global,
            json!(51),
            "automation.max_parallel_tasks must be a whole number from 1 to 50, got 51",
        ),
        (
            "automation.auto_merge",
            SettingScope::Global,
            json!(1),
            "automation.auto_merge must be true or false, got 1",
        ),
        (
            "keys.preset",
            SettingScope::Global,
            json!("emacs"),
            "keys.preset must be one of vim, mac, got \"emacs\"",
        ),
        (
            "automation.notify_on",
            SettingScope::Global,
            json!(["blocker", "blocker"]),
            "automation.notify_on must be a list of distinct values from approval, blocker, clarification, failure, got [\"blocker\",\"blocker\"]",
        ),
        (
            "ui.theme",
            SettingScope::Project,
            json!("x"),
            "ui.theme can't be set per project",
        ),
        (
            "verify.command",
            SettingScope::Agent,
            json!("x"),
            "verify.command can't be set per agent",
        ),
        (
            "ui.nope",
            SettingScope::Global,
            json!(1),
            "ui.nope is not a Tako setting",
        ),
    ];
    for (key, scope, value, message) in cases {
        let err = schema::validate(key, scope, &value).unwrap_err();
        assert_eq!(err.to_string(), message);
    }
    assert!(
        schema::validate(
            "verify.command",
            SettingScope::Workspace,
            &json!("cargo test")
        )
        .is_ok()
    );
}

#[test]
fn templates_render_and_reject_unknown_variables() {
    let mut values = BTreeMap::new();
    values.insert("task.key", "TAK-1".to_owned());
    values.insert("task.title", "Fix it".to_owned());
    assert_eq!(
        template::render("{{task.key}}: {{ task.title }}!", &values).unwrap(),
        "TAK-1: Fix it!"
    );
    let err = |body: &str| template::render(body, &values).unwrap_err().to_string();
    assert_eq!(
        err("a {{task.nope}}"),
        "unknown template variable {{task.nope}} at byte 2"
    );
    assert_eq!(err("a {{task.key"), "unclosed {{ at byte 2");
    assert_eq!(
        err("{{task.goal}}"),
        "no value for template variable {{task.goal}}"
    );
    assert!(matches!(
        template::check("{{x}}"),
        Err(ConfigError::UnknownVariable { .. })
    ));

    for name in template::VARIABLES {
        assert!(template::help(name).is_some(), "{name} has no help");
    }
    let db = seeded();
    let all: BTreeMap<&str, String> = template::VARIABLES
        .iter()
        .map(|v| (*v, String::new()))
        .collect();
    for r in repo::list::<PromptTemplate>(&db.conn).unwrap() {
        template::render(&r.data.body, &all).expect(&r.data.name);
    }
}

#[test]
fn template_preview_uses_sample_values_and_names_problems() {
    for name in template::VARIABLES {
        assert!(!template::sample(name).is_empty(), "{name} has no sample");
    }
    let (text, used) =
        template::preview("You are {{agent.name}} on {{ task.key }}; {{agent.name}} again.")
            .unwrap();
    assert_eq!(text, "You are Nova on SHOP-42; Nova again.");
    assert_eq!(used, ["agent.name", "task.key"]);
    let (text, used) = template::preview("No variables.").unwrap();
    assert_eq!((text.as_str(), used.len()), ("No variables.", 0));
    let e = template::preview("Hi {{agent.nickname}}")
        .unwrap_err()
        .to_string();
    assert!(e.contains("agent.nickname"), "{e}");
    assert!(template::preview("Hi {{agent.name").is_err());
    // Every shipped template previews.
    let db = seeded();
    for r in repo::list::<PromptTemplate>(&db.conn).unwrap() {
        template::preview(&r.data.body).expect(&r.data.name);
    }
}

#[test]
fn export_then_import_is_an_identity() {
    let db = seeded();
    let text = toml_io::export(&db.conn).unwrap();
    let plan = toml_io::plan_import(&db.conn, &text, NOW).unwrap();
    assert!(plan.is_noop(), "{}", plan.diff());
    assert_eq!(plan.diff(), "no changes\n");
    assert_eq!(toml_io::apply(&db.conn, &plan).unwrap(), 0);

    // Into an empty database, the same file recreates everything, and exports the same text.
    let dir = tempfile::tempdir().unwrap();
    let fresh = tako_db::open(&dir.path().join("t.db")).unwrap();
    let plan = toml_io::plan_import(&fresh, &text, NOW).unwrap();
    assert!(plan.changes.iter().all(|c| c.action == Action::Add));
    toml_io::apply(&fresh, &plan).unwrap();
    assert_eq!(toml_io::export(&fresh).unwrap(), text);
}

#[test]
fn import_adds_updates_and_shows_a_dry_run() {
    let db = seeded();
    let mut file = toml_io::export_file(&db.conn).unwrap();
    file.settings.insert(
        "automation.max_parallel_tasks".into(),
        toml::Value::Integer(4),
    );
    let mut theme = file.themes[0].clone();
    theme.name = "mine".into();
    file.themes.push(theme);
    let agent_toml = r#"
        version = 1
        [[agent]]
        code_name = "nova"
        name = "Nova"
        role = "developer"
        status = "active"
        rank = 1
        cli_adapter = "claude"
        default_worktree_mode = "shared"
        max_concurrent_sessions = 2
        permissions = {}
        [[agent]]
        code_name = "chief"
        name = "Chief"
        role = "planner"
        status = "active"
        rank = 0
        cli_adapter = "claude"
        default_worktree_mode = "shared"
        max_concurrent_sessions = 1
        permissions = {}
    "#;
    let agents: toml_io::ConfigFile = toml::from_str(agent_toml).unwrap();
    file.agents = agents.agents;

    let plan = toml_io::plan_file(&db.conn, &file, NOW).unwrap();
    assert_eq!(
        plan.diff(),
        "~ setting automation.max_parallel_tasks\n+ theme mine\n+ agent nova\n+ agent chief\n"
    );
    // The dry run wrote nothing.
    assert!(
        repo::list::<Theme>(&db.conn)
            .unwrap()
            .iter()
            .all(|t| t.data.name != "mine")
    );
    assert_eq!(toml_io::apply(&db.conn, &plan).unwrap(), 4);
    let got = lookup::get(
        &db.conn,
        "automation.max_parallel_tasks",
        Context::default(),
    )
    .unwrap();
    assert_eq!(got.value, json!(4));
    // And exporting again then importing is a no-op.
    let text = toml_io::export(&db.conn).unwrap();
    assert!(
        toml_io::plan_import(&db.conn, &text, NOW)
            .unwrap()
            .is_noop()
    );
}

#[test]
fn bad_imports_name_the_problem_and_change_nothing() {
    let db = seeded();
    let before = toml_io::export(&db.conn).unwrap();
    let cases = [
        ("version = 2", "version must be 1, got 2"),
        (
            "version = 1\n[settings]\n\"automation.max_parallel_tasks\" = \"x\"",
            "automation.max_parallel_tasks must be a whole number from 1 to 50, got \"x\"",
        ),
        (
            "version = 1\n[[theme]]\nname = \"t\"\nbase = \"grey\"\ntokens = {}",
            "theme t: base must be one of dark, light, got \"grey\"",
        ),
        (
            "version = 1\n[[template]]\nkind = \"launch\"\nname = \"x\"\nbody = \"{{nope}}\"",
            "template launch x: body unknown template variable {{nope}} at byte 0",
        ),
        (
            "version = 1\n[[keybinding]]\ncontext = \"task\"\nkeys = \"j\"\ncommand = \"a\"\n[[keybinding]]\ncontext = \"task\"\nkeys = \"j\"\ncommand = \"b\"",
            "keybinding task j appears twice in the file",
        ),
        (
            "version = 1\n[[agent]]\ncode_name = \"nova\"\nname = \"N\"\nrole = \"developer\"\nstatus = \"active\"\nrank = 0\ncli_adapter = \"nope\"\ndefault_worktree_mode = \"shared\"\nmax_concurrent_sessions = 1\npermissions = {}",
            "agent nova: cli_adapter names \"nope\", which is not in this file or the database",
        ),
    ];
    for (text, message) in cases {
        let err = toml_io::plan_import(&db.conn, text, NOW).unwrap_err();
        assert_eq!(err.to_string(), message);
    }
    let err = toml_io::plan_import(&db.conn, "version = 1\nsurprise = 1", NOW).unwrap_err();
    assert!(matches!(err, ConfigError::Toml(_)), "{err}");
    assert_eq!(toml_io::export(&db.conn).unwrap(), before);
}

/// An agent entry; `extra` lines go after `rank`.
fn agent(code: &str, adapter: &str, extra: &str) -> String {
    format!(
        "[[agent]]\ncode_name = \"{code}\"\nname = \"{code}\"\nrole = \"developer\"\nrank = 0\n{extra}\n\
         cli_adapter = \"{adapter}\"\ndefault_worktree_mode = \"shared\"\nmax_concurrent_sessions = 1\n\
         permissions = {{}}\n"
    )
}

#[test]
fn imported_agents_follow_the_agent_rules() {
    let db = seeded();
    // A new adapter and an agent using it apply together (agents go in after adapters).
    let mut file = toml_io::export_file(&db.conn).unwrap();
    let mut adapter = file.cli_adapters[0].clone();
    adapter.code = "mine".into();
    let one = toml_io::ConfigFile {
        version: 1,
        cli_adapters: vec![adapter],
        ..toml_io::ConfigFile::default()
    };
    let mut text = toml::to_string(&one).unwrap();
    text.push_str(&agent("a", "mine", "status = \"active\""));
    text.push_str(&agent("b", "mine", "status = \"retired\""));
    let plan = toml_io::plan_import(&db.conn, &text, NOW).unwrap();
    assert_eq!(toml_io::apply(&db.conn, &plan).unwrap(), 3);
    file.agents.clear();

    let v = "version = 1\n";
    let cases = [
        (
            format!("{v}{}", agent("b", "mine", "status = \"active\"")),
            "agent b: status is retired: un-archive it first",
        ),
        (
            format!("{v}{}", agent("a", "mine", "status = \"active\""))
                .replace("permissions = {}", "permissions = { may_fly = true }"),
            "agent a: permissions has unknown \"may_fly\"; known: may_message_user",
        ),
        (
            format!("{v}{}", agent("a", "mine", "status = \"active\"")).replace(
                "default_worktree_mode = \"shared\"",
                "default_worktree_mode = \"own\"",
            ),
            "agent a: default_worktree_mode own is gone: agents work in the task's worktree; use shared or shared_aware",
        ),
    ];
    for (text, message) in cases {
        let err = toml_io::plan_import(&db.conn, &text, NOW).unwrap_err();
        assert_eq!(err.to_string(), message);
    }
}

#[test]
fn an_older_file_with_retired_entries_still_imports() {
    let db = seeded();
    let text = r#"version = 1

[settings]
"task.default_work_mode" = "tdd"
"delivery.merge_strategy" = "squash"
"terminal.font_size" = 14
"template.intake" = "mine"

[[keybinding]]
context = "approval"
keys = "u"
command = "approval.undo"

[[template]]
kind = "clarification"
name = "mine"
body = "{{approval.question}}"

[[template]]
kind = "message_header"
name = "default"
body = "[tako] {{message.priority}} message from {{message.from}} on {{task.key}}:"

[[work_mode]]
code = "tdd"
name = "Test first"
instructions = "Tests first."
allow_code_changes = true
"#;
    let plan = toml_io::plan_import(&db.conn, text, NOW).unwrap();
    assert!(plan.is_noop(), "{}", plan.diff());
    assert!(!toml_io::export(&db.conn).unwrap().contains("work_mode"));

    // An agent's dropped fields and flags are left out; the live flag stays.
    let old = format!(
        "version = 1\n{}",
        agent(
            "nova",
            "claude",
            "status = \"active\"\nreports_to = \"chief\"\ncapabilities = [\"rust\"]"
        )
    )
    .replace(
        "permissions = {}",
        "permissions = { may_merge = true, may_message_user = true, allowed_tools = [\"Read\"] }",
    );
    let plan = toml_io::plan_import(&db.conn, &old, NOW).unwrap();
    assert_eq!(toml_io::apply(&db.conn, &plan).unwrap(), 1);
    let agents = repo::list::<Agent>(&db.conn).unwrap();
    let nova = agents
        .iter()
        .find(|a| a.data.code_name.as_str() == "nova")
        .unwrap();
    assert_eq!(nova.data.permissions_json, r#"{"may_message_user":true}"#);
}

#[test]
fn an_older_files_template_gets_the_work_mode_text() {
    let db = seeded();
    let text = r#"version = 1

[[template]]
kind = "launch"
name = "mine"
body = "{{task.key}} ({{ work_mode.name }}): {{work_mode.instructions}} {{agent.name}}"
"#;
    let plan = toml_io::plan_import(&db.conn, text, NOW).unwrap();
    toml_io::apply(&db.conn, &plan).unwrap();
    let body: String = db
        .conn
        .query_row(
            "SELECT body FROM prompt_template WHERE name = 'mine'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        body,
        "{{task.key}} (Standard): Work in small, tested steps. Commit when a work item is done \
         and message the lead when you finish or get stuck. {{agent.name}}"
    );
    // An unclosed variable is still an error, not swallowed.
    assert!(template::check(&template::without_retired("a {{work_mode.name")).is_err());
}
