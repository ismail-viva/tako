//! Step 1.6: a new database holds every built-in, seeding twice changes nothing, and reset puts
//! one built-in back.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use rusqlite::Connection;
use serde_json::Value;
use tako_core::status::{KeyContext, PromptTemplateKind, StringEnum, ThemeBase};
use tako_db::DbError;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::keybinding::Keybinding;
use tako_db::repo::prompt_template::PromptTemplate;
use tako_db::repo::setting::Setting;
use tako_db::repo::theme::Theme;
use tako_db::repo::{self, Record, Row};
use tako_db::seed::{self, Builtin};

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
    assert!(seed::seed_builtins(&db.conn).unwrap() > 0);
    db
}

fn all<T: Row>(conn: &Connection) -> Vec<Record<T>> {
    repo::list::<T>(conn).unwrap()
}

fn setting(conn: &Connection, key: &str) -> Value {
    let rows: Vec<Record<Setting>> = repo::list_by(conn, "key", &key.to_owned()).unwrap();
    assert_eq!(rows.len(), 1, "{key}");
    serde_json::from_str(&rows[0].data.value_json).unwrap()
}

fn theme(conn: &Connection, name: &str) -> Record<Theme> {
    all::<Theme>(conn)
        .into_iter()
        .find(|t| t.data.name == name)
        .unwrap()
}

/// Every row of every seeded table, with ids and timestamps, as text.
fn snapshot(conn: &Connection) -> String {
    format!(
        "{:?}{:?}{:?}{:?}{:?}",
        all::<CliAdapter>(conn),
        all::<PromptTemplate>(conn),
        all::<Theme>(conn),
        all::<Keybinding>(conn),
        all::<Setting>(conn)
    )
}

#[test]
fn a_new_database_shows_every_builtin() {
    let db = seeded();
    let c = &db.conn;

    let codes: Vec<String> = all::<CliAdapter>(c)
        .into_iter()
        .map(|a| a.data.code)
        .collect();
    assert_eq!(
        codes,
        ["claude", "codex", "gemini", "opencode", "omp", "pi"]
    );

    let templates = all::<PromptTemplate>(c);
    for kind in PromptTemplateKind::VALUES {
        assert!(
            templates
                .iter()
                .any(|t| t.data.kind.as_str() == *kind && t.data.is_builtin),
            "no template for {kind}"
        );
    }

    let themes = all::<Theme>(c);
    assert_eq!(themes.len(), 19);
    for name in [
        "tako-dark",
        "tako-light",
        "tokyo-night",
        "tokyo-storm",
        "tokyo-day",
        "catppuccin-mocha",
        "catppuccin-latte",
        "dracula",
        "nord",
        "gruvbox-dark",
        "gruvbox-light",
        "github-dark",
        "github-light",
    ] {
        assert!(theme(c, name).data.is_builtin, "{name}");
    }
    assert_eq!(theme(c, "tako-light").data.base, ThemeBase::Light);

    let keys = all::<Keybinding>(c);
    assert!(keys.iter().all(|k| k.data.is_builtin && !k.data.disabled));
    for context in KeyContext::VALUES {
        assert!(
            keys.iter().any(|k| k.data.context.as_str() == *context),
            "no binding in {context}"
        );
    }
    let approve = keys
        .iter()
        .find(|k| k.data.context == KeyContext::Approval && k.data.keys == "a")
        .unwrap();
    assert_eq!(approve.data.command, "approval.approve");
    let go = keys.iter().find(|k| k.data.keys == "<leader> g t").unwrap();
    assert_eq!(go.data.args_json.as_deref(), Some(r#"{"screen":"tasks"}"#));

    assert_eq!(setting(c, "automation.autonomy"), "before_merge");
    assert_eq!(setting(c, "automation.review_outside"), Value::Bool(true));
    assert_eq!(setting(c, "automation.max_parallel_tasks"), 2);
    assert_eq!(setting(c, "automation.max_active_stages"), 8);
    assert_eq!(setting(c, "ui.theme"), "tako-dark");
    assert_eq!(setting(c, seed::KEY_PRESET_SETTING), "vim");
    assert!(all::<Setting>(c).iter().all(|s| s.data.scope_id.is_empty()));
}

#[test]
fn seeding_twice_changes_nothing() {
    let db = seeded();
    let before = snapshot(&db.conn);
    assert_eq!(seed::seed_builtins(&db.conn).unwrap(), 0);
    assert_eq!(snapshot(&db.conn), before);
}

#[test]
fn builtins_get_the_same_ids_on_every_install() {
    let (a, b) = (seeded(), seeded());
    assert_eq!(snapshot_ids(&a.conn), snapshot_ids(&b.conn));
}

fn snapshot_ids(conn: &Connection) -> Vec<String> {
    let mut ids: Vec<String> = all::<Theme>(conn)
        .iter()
        .map(|r| r.id.to_string())
        .collect();
    ids.extend(all::<Keybinding>(conn).iter().map(|r| r.id.to_string()));
    ids.extend(all::<Setting>(conn).iter().map(|r| r.id.to_string()));
    ids
}

#[test]
fn seeding_keeps_edits_and_restores_deleted_builtins() {
    let db = seeded();
    let c = &db.conn;
    let mut nord = theme(c, "nord");
    nord.data.tokens_json = r#"{"edited":true}"#.into();
    repo::update(c, nord.id, &nord.data).unwrap();
    c.execute("DELETE FROM theme WHERE name = 'dracula'", [])
        .unwrap();

    assert_eq!(seed::seed_builtins(c).unwrap(), 1);
    assert_eq!(theme(c, "nord").data.tokens_json, r#"{"edited":true}"#);
    assert!(theme(c, "dracula").data.is_builtin);
}

#[test]
fn reset_restores_one_edited_row() {
    let db = seeded();
    let c = &db.conn;

    let original = theme(c, "dracula");
    let mut edited = original.data.clone();
    edited.tokens_json = "{}".into();
    repo::update(c, original.id, &edited).unwrap();
    let other = theme(c, "nord");
    seed::reset(c, Builtin::Theme("dracula")).unwrap();
    let back = theme(c, "dracula");
    assert_eq!((back.id, &back.data), (original.id, &original.data));
    assert_eq!(theme(c, "nord"), other);

    c.execute(
        "UPDATE setting SET value_json = '9' WHERE key = 'automation.max_parallel_tasks'",
        [],
    )
    .unwrap();
    seed::reset(c, Builtin::Setting("automation.max_parallel_tasks")).unwrap();
    assert_eq!(setting(c, "automation.max_parallel_tasks"), 2);

    c.execute(
        "UPDATE keybinding SET disabled = 1, command = 'x' WHERE context = 'watch' AND keys = 'g t'",
        [],
    )
    .unwrap();
    seed::reset(c, Builtin::Keybinding(KeyContext::Watch, "g t")).unwrap();
    let gt = all::<Keybinding>(c)
        .into_iter()
        .find(|k| k.data.context == KeyContext::Watch && k.data.keys == "g t")
        .unwrap();
    assert!(!gt.data.disabled);
    assert_eq!(gt.data.command, "watch.next_tab");

    c.execute("DELETE FROM cli_adapter WHERE code = 'pi'", [])
        .unwrap();
    seed::reset(c, Builtin::CliAdapter("pi")).unwrap();
    assert_eq!(all::<CliAdapter>(c).len(), 6);

    c.execute(
        "UPDATE prompt_template SET body = 'x' WHERE kind = 'launch'",
        [],
    )
    .unwrap();
    seed::reset(
        c,
        Builtin::PromptTemplate(PromptTemplateKind::Launch, "default"),
    )
    .unwrap();
    let launch = all::<PromptTemplate>(c)
        .into_iter()
        .find(|t| t.data.kind == PromptTemplateKind::Launch)
        .unwrap();
    assert!(launch.data.body.contains("{{agent.instructions}}"));
    assert!(
        !launch.data.body.contains("{{task.brief}}"),
        "the handoff brings the task: {}",
        launch.data.body
    );
}

#[test]
fn reset_refuses_what_tako_does_not_ship() {
    let db = seeded();
    for builtin in [
        Builtin::Theme("midnight"),
        Builtin::Setting("ui.nope"),
        Builtin::Keybinding(KeyContext::Global, "q q q"),
    ] {
        assert!(matches!(
            seed::reset(&db.conn, builtin),
            Err(DbError::NotBuiltin { .. })
        ));
    }
}

#[test]
fn a_user_row_with_a_builtin_key_wins() {
    let db = db();
    let c = &db.conn;
    let mine = Theme {
        name: "nord".into(),
        base: ThemeBase::Light,
        tokens_json: "{}".into(),
        is_builtin: false,
    };
    let id = tako_core::ids::ThemeId::from_parts(tako_core::UnixMs::from_millis(1), 1);
    repo::insert(c, id, &mine).unwrap();
    seed::seed_builtins(c).unwrap();
    seed::reset(c, Builtin::Theme("nord")).unwrap();
    assert_eq!(theme(c, "nord").data, mine);
}

#[test]
fn theme_tokens_are_complete() {
    let db = seeded();
    let hex = |v: &Value| {
        let s = v.as_str().unwrap();
        s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
    };
    for t in all::<Theme>(&db.conn) {
        let name = &t.data.name;
        let tokens: Value = serde_json::from_str(&t.data.tokens_json).unwrap();
        let colors = &tokens["colors"];
        for key in [
            // surfaces
            "desk",
            "win",
            "side",
            "content",
            "raised",
            "raised2",
            "term",
            // text
            "fg",
            "fg2",
            "fg3",
            // accent
            "accent",
            "accent_fg",
            // statuses
            "green",
            "red",
            "orange",
            "yellow",
            "blue",
            "violet",
            "gray",
        ] {
            assert!(hex(&colors[key]), "{name}: colors.{key}");
        }
        for key in [
            "hover",
            "sel",
            "line",
            "line2",
            "accent_soft",
            "accent_ring",
        ] {
            assert!(colors[key].is_string(), "{name}: colors.{key}");
        }
        let ansi = tokens["terminal"]["ansi"].as_array().unwrap();
        assert_eq!(ansi.len(), 16, "{name}");
        assert!(ansi.iter().all(hex), "{name}: ansi");
        for key in ["background", "foreground", "cursor"] {
            assert!(hex(&tokens["terminal"][key]), "{name}: terminal.{key}");
        }
        assert!(tokens["display_name"].is_string(), "{name}");
        assert!(tokens["fonts"]["mono"].is_string(), "{name}");
        assert!(tokens["sizes"]["ui"].is_number(), "{name}");
        assert!(tokens["radii"]["window"].is_number(), "{name}");
    }
}

#[test]
fn templates_use_only_declared_variables() {
    let db = seeded();
    for t in all::<PromptTemplate>(&db.conn) {
        let mut rest = t.data.body.as_str();
        while let Some(start) = rest.find("{{") {
            let end = rest[start..].find("}}").expect("closed variable") + start;
            let var = &rest[start + 2..end];
            assert!(
                seed::TEMPLATE_VARIABLES.contains(&var),
                "{} uses {var}",
                t.data.kind
            );
            rest = &rest[end + 2..];
        }
    }
}

#[test]
fn switching_the_keybinding_preset() {
    let db = seeded();
    let c = &db.conn;
    assert_eq!(seed::keybinding_presets().unwrap(), ["mac", "vim"]);
    let mine = Keybinding {
        context: KeyContext::Global,
        keys: "ctrl-q".into(),
        command: "app.quit".into(),
        args_json: None,
        is_builtin: false,
        disabled: false,
    };
    let id = tako_core::ids::KeybindingId::from_parts(tako_core::UnixMs::from_millis(1), 1);
    repo::insert(c, id, &mine).unwrap();

    seed::apply_keybinding_preset(c, "mac").unwrap();
    assert_eq!(setting(c, seed::KEY_PRESET_SETTING), "mac");
    let keys = all::<Keybinding>(c);
    assert!(keys.iter().any(|k| k.data == mine));
    assert!(keys.iter().any(|k| k.data.keys == "cmd-/"));
    assert!(!keys.iter().any(|k| k.data.keys == "<leader> n"));
    assert!(
        keys.iter().any(|k| k.data.keys == "cmd-n"),
        "new task is shared"
    );
    assert!(
        keys.iter().any(|k| k.data.keys == "cmd-k"),
        "shared bindings stay"
    );
    assert_eq!(seed::seed_builtins(c).unwrap(), 0);

    seed::apply_keybinding_preset(c, "vim").unwrap();
    assert!(!all::<Keybinding>(c).iter().any(|k| k.data.keys == "cmd-/"));
    assert!(matches!(
        seed::apply_keybinding_preset(c, "emacs"),
        Err(DbError::NotBuiltin { .. })
    ));
}

/// Resetting a built-in agent also gives it back its own avatar and colour.
#[test]
fn reset_gives_a_built_in_agent_its_avatar_back() {
    let db = seeded();
    let c = &db.conn;
    c.execute(
        "UPDATE agent SET icon = 'tako-fox', color = 'pink' WHERE builtin = 'lead'",
        [],
    )
    .unwrap();
    let id: String = c
        .query_row("SELECT id FROM agent WHERE builtin = 'lead'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(seed::agents::reset(c, id.parse().unwrap()).unwrap());
    let (icon, color): (Option<String>, String) = c
        .query_row("SELECT icon, color FROM agent WHERE id = ?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((icon, color.as_str()), (None, "#FFB01F"));
}

/// A database from before saving had a key: Ctrl+Enter, which published, saves after the update,
/// and a key you put on publishing yourself stays.
#[test]
fn the_workflow_editors_save_key_replaces_the_old_publish_key() {
    let db = seeded();
    let c = &db.conn;
    let on = |keys: &str| -> Vec<String> {
        let mut found = c
            .prepare("SELECT command FROM keybinding WHERE context = 'workflow' AND keys = ?1")
            .unwrap();
        let rows = found.query_map([keys], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    c.execute_batch(
        "DELETE FROM keybinding WHERE context = 'workflow'
           AND command IN ('workflow.save', 'workflow.undo', 'workflow.redo');
         UPDATE keybinding SET keys = 'cmd-enter'
           WHERE context = 'workflow' AND command = 'workflow.publish';",
    )
    .unwrap();
    assert_eq!(on("cmd-enter"), ["workflow.publish"]);
    c.execute_batch(
        "INSERT INTO keybinding (id, context, keys, command, is_builtin, created_at, updated_at)
           SELECT 'mine', context, 'P', command, 0, created_at, updated_at FROM keybinding
           WHERE context = 'workflow' AND keys = 'cmd-enter';",
    )
    .unwrap();
    let update = tako_db::migrate::MIGRATIONS
        .iter()
        .find(|m| m.name == "workflow_save_key")
        .unwrap();
    c.execute_batch(update.sql).unwrap();
    seed::seed_builtins(c).unwrap();
    assert_eq!(on("cmd-enter"), ["workflow.save"]);
    assert_eq!(on("shift-cmd-enter"), ["workflow.publish"]);
    assert_eq!(on("P"), ["workflow.publish"]);
    assert_eq!(on("u"), ["workflow.undo"]);
}
