//! Settings II round trips: CLI adapters, keybindings, daemon status, backup and restore.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tako_proto::methods::Caller;

use super::dispatch;
use crate::rpc::Shared;

fn shared(dir: &std::path::Path) -> Shared {
    let conn = tako_db::open(&dir.join("tako.db")).unwrap();
    tako_db::seed::seed_builtins(&conn).unwrap();
    let db = Arc::new(Mutex::new(conn));
    let events = crate::bus::new(64);
    Shared {
        sessions: Arc::new(crate::session::actor::Registry::new(
            Arc::clone(&db),
            events.clone(),
            crate::session::actor::SNAPSHOT_EVERY,
        )),
        db,
        events,
        stop: Arc::default(),
        user_token_hash: "".into(),
    }
}

fn call(s: &Shared, method: &str, params: Value) -> Result<Value, String> {
    dispatch(s, &Caller::User, method, Some(params))
        .unwrap()
        .map(|a| json!(a))
        .map_err(|e| e.message)
}

fn rows(s: &Shared, table: &str) -> Vec<Value> {
    serde_json::from_value(call(s, "setup.list", json!({"table": table})).unwrap()).unwrap()
}

fn adapter(s: &Shared, code: &str) -> Value {
    rows(s, "cli_adapter")
        .into_iter()
        .find(|r| r["code"] == code)
        .unwrap()
}

#[test]
fn cli_adapters_round_trip_and_test_launch() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let claude = adapter(&s, "claude");
    let id = claude["id"].as_str().unwrap();
    call(
        &s,
        "cli_adapter.update",
        json!({"id": id, "fields": {"name": "Claude", "idle_pattern": "^>> "}}),
    )
    .unwrap();
    let now = adapter(&s, "claude");
    assert_eq!(now["name"], "Claude");
    assert_eq!(now["idle_pattern"], "^>> ");
    // Checked the way sessions load it: a pattern that doesn't compile is refused.
    let bad = call(
        &s,
        "cli_adapter.update",
        json!({"id": id, "fields": {"idle_pattern": "(unclosed"}}),
    );
    assert!(bad.is_err());
    assert_eq!(adapter(&s, "claude")["idle_pattern"], "^>> ");
    call(&s, "cli_adapter.reset", json!({"code": "claude"})).unwrap();
    assert_eq!(
        adapter(&s, "claude")["idle_pattern"],
        claude["idle_pattern"]
    );

    call(
        &s,
        "cli_adapter.create",
        json!({"fields": {"code": "mine", "name": "Mine", "launch_cmd": "cargo",
            "resume_strategy": "none", "idle_pattern": "^> ", "transcript_format": "pty_only"}}),
    )
    .unwrap();
    let t = call(&s, "cli_adapter.test", json!({"code": "mine"})).unwrap();
    assert_eq!(t["ok"], true, "{t}");
    assert_eq!(t["program"], "cargo");

    // The row says where its program is, and a built-in carries what Tako ships for it.
    let mine = adapter(&s, "mine");
    assert!(
        mine["installed_at"]
            .as_str()
            .is_some_and(|p| p.contains("cargo"))
    );
    assert!(mine.get("shipped").is_none());
    let claude = adapter(&s, "claude");
    assert_eq!(claude["shipped"]["idle_pattern"], claude["idle_pattern"]);
    assert_eq!(claude["logo"], Value::Null);

    // A logo is a file name the app keeps; a path is refused, null and a reset clear it.
    let set = |logo: Value| {
        call(
            &s,
            "cli_adapter.update",
            json!({"id": id, "fields": {"logo": logo}}),
        )
    };
    set(json!("claude-1a2b.png")).unwrap();
    assert_eq!(adapter(&s, "claude")["logo"], "claude-1a2b.png");
    assert!(set(json!("../../etc/passwd.png")).is_err());
    assert_eq!(adapter(&s, "claude")["logo"], "claude-1a2b.png");
    set(Value::Null).unwrap();
    assert_eq!(adapter(&s, "claude")["logo"], Value::Null);
    set(json!("claude-1a2b.png")).unwrap();
    call(&s, "cli_adapter.reset", json!({"code": "claude"})).unwrap();
    assert_eq!(adapter(&s, "claude")["logo"], Value::Null);
}

fn key(s: &Shared, ctx: &str, keys: &str) -> Option<Value> {
    rows(s, "keybinding")
        .into_iter()
        .find(|r| r["context"] == ctx && r["keys"] == keys)
}

#[test]
fn keybindings_rebind_refuse_clashes_and_reset() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let builtin = key(&s, "global", "cmd-1").unwrap();
    let id = builtin["id"].as_str().unwrap();
    let clash = call(&s, "keybinding.rebind", json!({"id": id, "keys": "cmd-2"}));
    assert!(clash.unwrap_err().contains("already runs"));

    call(&s, "keybinding.rebind", json!({"id": id, "keys": "cmd-9"})).unwrap();
    assert_eq!(key(&s, "global", "cmd-1").unwrap()["disabled"], 1);
    let mine = key(&s, "global", "cmd-9").unwrap();
    assert_eq!(mine["command"], builtin["command"]);
    assert_eq!(mine["is_builtin"], 0);

    call(&s, "keybinding.reset", json!({"id": mine["id"]})).unwrap();
    assert!(key(&s, "global", "cmd-9").is_none());
    assert_eq!(key(&s, "global", "cmd-1").unwrap()["disabled"], 0);

    // Add keeps the built-in's keys and gives the command another set.
    call(
        &s,
        "keybinding.rebind",
        json!({"id": id, "keys": "cmd-9", "add": true}),
    )
    .unwrap();
    assert_eq!(key(&s, "global", "cmd-1").unwrap()["disabled"], 0);
    let added = key(&s, "global", "cmd-9").unwrap();
    assert_eq!(added["command"], builtin["command"]);

    // Take over turns the other command's keys off and puts these on them; Reset on the
    // other side is refused while they are taken.
    let other = key(&s, "global", "cmd-2").unwrap();
    call(
        &s,
        "keybinding.rebind",
        json!({"id": added["id"], "keys": "cmd-2", "take_over": true}),
    )
    .unwrap();
    let both: Vec<Value> = rows(&s, "keybinding")
        .into_iter()
        .filter(|r| r["context"] == "global" && r["keys"] == "cmd-2")
        .collect();
    assert_eq!(both.len(), 2, "Tako's row stays, turned off, under yours");
    assert!(
        both.iter()
            .any(|r| r["id"] == other["id"] && r["disabled"] == 1)
    );
    assert!(
        both.iter()
            .any(|r| r["is_builtin"] == 0 && r["disabled"] == 0)
    );
    let back = call(
        &s,
        "keybinding.disable",
        json!({"id": other["id"], "disabled": false}),
    );
    assert!(back.unwrap_err().contains("already runs"));
    let mine = both.iter().find(|r| r["is_builtin"] == 0).unwrap();
    call(&s, "keybinding.reset", json!({"id": mine["id"]})).unwrap();
    call(
        &s,
        "keybinding.disable",
        json!({"id": other["id"], "disabled": false}),
    )
    .unwrap();

    // Rebinding back onto the built-in's own keys turns the built-in on again.
    call(&s, "keybinding.rebind", json!({"id": id, "keys": "cmd-9"})).unwrap();
    let mine = key(&s, "global", "cmd-9").unwrap();
    call(
        &s,
        "keybinding.rebind",
        json!({"id": mine["id"], "keys": "cmd-1"}),
    )
    .unwrap();
    assert!(key(&s, "global", "cmd-9").is_none());
    assert_eq!(key(&s, "global", "cmd-1").unwrap()["disabled"], 0);

    call(
        &s,
        "keybinding.disable",
        json!({"id": id, "disabled": true}),
    )
    .unwrap();
    assert_eq!(key(&s, "global", "cmd-1").unwrap()["disabled"], 1);
    call(
        &s,
        "keybinding.disable",
        json!({"id": id, "disabled": false}),
    )
    .unwrap();

    call(&s, "keybinding.preset", json!({"preset": "mac"})).unwrap();
    let preset = call(&s, "setting.get", json!({"key": "keys.preset"})).unwrap();
    assert_eq!(preset["value"], "mac");
    assert!(call(&s, "keybinding.preset", json!({"preset": "emacs"})).is_err());
}

fn global(s: &Shared, key: &str) -> Value {
    call(s, "setting.get", json!({"key": key})).unwrap()["value"].clone()
}

#[test]
fn a_backup_restores() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let set = |v: i64| {
        call(
            &s,
            "setting.set",
            json!({"key": "ui.font_size", "scope": "global", "value": v}),
        )
        .unwrap();
    };
    set(14);
    let made = call(&s, "data.backup", json!(null)).unwrap();
    let path = made["path"].as_str().unwrap().to_owned();
    assert!(made["name"].as_str().unwrap().starts_with("tako-"));
    set(16);
    assert_eq!(global(&s, "ui.font_size"), 16);

    let status = call(&s, "daemon.status", json!(null)).unwrap();
    assert!(status["database"].as_str().unwrap().ends_with("tako.db"));
    assert!(
        status["backups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["path"] == path)
    );
    assert!(
        status["tables"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "setting" && t["rows"].as_i64().unwrap() > 0)
    );

    call(&s, "data.restore", json!({"path": path})).unwrap();
    assert_eq!(global(&s, "ui.font_size"), 14);
    // The database it replaced was kept as a backup too.
    let after = call(&s, "daemon.status", json!(null)).unwrap();
    assert!(
        after["backups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"].as_str().unwrap().contains("before-restore"))
    );
    // Nor a backup an earlier build made, or one that isn't Tako's: the database stays.
    let folder = std::path::Path::new(&path).parent().unwrap();
    for (name, version, why) in [
        ("older.db", 33, "earlier build of Tako"),
        ("other.db", 0, "isn't a Tako database"),
    ] {
        let file = folder.join(name);
        let old = rusqlite::Connection::open(&file).unwrap();
        old.execute_batch("CREATE TABLE task (id TEXT)").unwrap();
        old.pragma_update(None, "user_version", version).unwrap();
        drop(old);
        let e = call(&s, "data.restore", json!({"path": file})).unwrap_err();
        assert!(format!("{e:?}").contains(why), "{e:?}");
        assert!(call(&s, "daemon.status", json!(null)).is_ok());
    }
    // Only files in the backups folder can be restored.
    let outside = dir.path().join("other.db");
    std::fs::copy(&path, &outside).unwrap();
    let refused = call(&s, "data.restore", json!({"path": outside}));
    assert!(refused.unwrap_err().contains("only a .db file"));
}

#[test]
fn status_tells_this_run_from_one_that_crashed() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    {
        let conn = crate::command::lock(&s.db);
        let add = |id: &str, started: i64, stopped: Option<i64>, clean: bool, beat: i64| {
            conn.execute(
                "INSERT INTO daemon_instance
                     (id, hostname, pid, version, socket_path, started_at, last_heartbeat_at,
                      stopped_at, clean_shutdown)
                 VALUES (?1, 'box', 1, '0', 's', ?2, ?5, ?3, ?4)",
                rusqlite::params![id, started, stopped, clean, beat],
            )
            .unwrap();
        };
        conn.execute("DELETE FROM daemon_instance", []).unwrap();
        add("a", 100, Some(200), true, 200);
        add("b", 300, None, false, 450);
        add("c", 500, None, false, 500);
    }
    let status = call(&s, "daemon.status", json!(null)).unwrap();
    let starts: Vec<(String, Option<i64>)> = status["starts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["state"].as_str().unwrap().to_owned(),
                r["stopped_at"].as_i64(),
            )
        })
        .collect();
    assert_eq!(
        starts,
        [
            ("running".to_owned(), None),
            ("crash".to_owned(), Some(450)),
            ("clean".to_owned(), Some(200)),
        ]
    );
}

#[test]
fn a_backup_is_deleted_only_from_the_backups_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let made = call(&s, "data.backup", json!(null)).unwrap();
    let path = made["path"].as_str().unwrap().to_owned();
    let backups = |s: &Shared| {
        call(s, "daemon.status", json!(null)).unwrap()["backups"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(backups(&s), 1);

    // A file outside the folder, the live database, and a path that climbs out are refused.
    let outside = dir.path().join("other.db");
    std::fs::copy(&path, &outside).unwrap();
    let live = call(&s, "daemon.status", json!(null)).unwrap()["database"]
        .as_str()
        .unwrap()
        .to_owned();
    let climbing = format!(
        "{}/../other.db",
        Path::new(&path).parent().unwrap().display()
    );
    for bad in [outside.display().to_string(), live.clone(), climbing] {
        let refused = call(&s, "data.delete_backup", json!({"path": bad}));
        assert!(refused.unwrap_err().contains("only a .db file"), "{bad}");
    }
    // A link in the folder that points outside it is refused too, and its target stays.
    #[cfg(unix)]
    {
        let link = Path::new(&path).with_file_name("link.db");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let refused = call(&s, "data.delete_backup", json!({"path": link}));
        assert!(refused.unwrap_err().contains("only a .db file"));
        std::fs::remove_file(&link).unwrap();
    }
    // Not a .db file, and a file that isn't there.
    let note = Path::new(&path).with_file_name("note.txt");
    std::fs::write(&note, "x").unwrap();
    assert!(call(&s, "data.delete_backup", json!({"path": note})).is_err());
    let missing = Path::new(&path).with_file_name("missing.db");
    assert!(call(&s, "data.delete_backup", json!({"path": missing})).is_err());
    assert!(outside.exists() && Path::new(&live).exists() && note.exists());

    let gone = call(&s, "data.delete_backup", json!({"path": path})).unwrap();
    assert_eq!(gone["name"], made["name"]);
    assert!(!Path::new(&path).exists());
    assert_eq!(backups(&s), 0);
}

/// One issue for [`Fixed`].
fn issue(n: &str, labels: &[&str], is_pr: bool, open: bool) -> crate::orchestrator::sources::Item {
    crate::orchestrator::sources::Item {
        external_id: n.into(),
        title: format!("Issue {n}"),
        body: String::new(),
        url: String::new(),
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        updated_at: format!("2026-12-0{n}T00:00:00Z"),
        is_pr,
        open,
    }
}

struct Fixed(Vec<crate::orchestrator::sources::Item>);

impl crate::orchestrator::sources::Adapter for Fixed {
    fn check(&self, config: &serde_json::Value) -> anyhow::Result<()> {
        crate::orchestrator::sources::valid_repo(config["repo"].as_str().unwrap_or_default())
    }
    fn fetch(
        &self,
        _config: &serde_json::Value,
        _since: Option<&str>,
    ) -> anyhow::Result<Vec<crate::orchestrator::sources::Item>> {
        Ok(self.0.clone())
    }
    fn write_back(&self, _: &serde_json::Value, _: &str, _: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

impl crate::orchestrator::sources::Adapters for Fixed {
    fn adapter(
        &self,
        kind: tako_core::status::TaskSourceKind,
    ) -> Option<&dyn crate::orchestrator::sources::Adapter> {
        (kind != tako_core::status::TaskSourceKind::Manual).then_some(self as _)
    }
}

#[test]
fn flow_setup_types_sources_mappings_and_workspaces() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let project = call(
        &s,
        "project.create",
        json!({"fields": {"name": "Shop", "key_prefix": "SHOP"}}),
    )
    .unwrap();
    let pid = project["id"].as_str().unwrap();

    // Task types: a custom one is made, edited and archived; built-ins only edited.
    assert!(
        call(
            &s,
            "task_type.create",
            json!({"fields": {"code": "Bad Code", "name": "X", "icon": "x", "color": "#112233"}})
        )
        .is_err()
    );
    let ty = call(
        &s,
        "task_type.create",
        json!({"fields": {"project_id": pid, "code": "spike", "name": "Spike",
                          "icon": "flask", "color": "#3fcad8"}}),
    )
    .unwrap();
    let tid = ty["id"].as_str().unwrap();
    let ty = call(
        &s,
        "task_type.update",
        json!({"id": tid, "fields": {"description": "A short look", "color": "#c892ff"}}),
    )
    .unwrap();
    assert_eq!(ty["color"], "#c892ff");
    assert!(
        call(
            &s,
            "task_type.update",
            json!({"id": tid, "fields": {"code": "other"}})
        )
        .is_err()
    );
    let builtin = rows(&s, "task_type")
        .into_iter()
        .find(|r| r["is_builtin"] == 1)
        .unwrap();
    let archive = |id: &serde_json::Value| {
        let p = json!({"table": "task_type", "id": id, "archived": true});
        call(&s, "archive.set", p)
    };
    let err = archive(&builtin["id"]).unwrap_err();
    assert!(err.contains("built in"), "{err}");
    archive(&json!(tid)).unwrap();
    let archived = rows(&s, "task_type").into_iter().find(|r| r["id"] == tid);
    assert!(archived.unwrap()["archived_at"].is_i64());

    // Sources: GitHub needs an owner/name repo; the manual one can't go.
    let manual = rows(&s, "task_source")
        .into_iter()
        .find(|r| r["project_id"] == pid && r["kind"] == "manual")
        .unwrap();
    assert!(call(&s, "source.archive", json!({"id": manual["id"]})).is_err());
    assert!(
        call(
            &s,
            "source.create",
            json!({"fields": {"project_id": pid, "kind": "github", "name": "Issues",
                              "config_json": {"repo": "not a repo"}}})
        )
        .is_err()
    );
    let src = call(
        &s,
        "source.create",
        json!({"fields": {"project_id": pid, "kind": "github", "name": "Issues",
                          "config_json": {"repo": "acme/shop"},
                          "filters_json": {"labels": ["tako"]},
                          "policies_json": {"sync_minutes": 10, "auto_approve": true}}}),
    )
    .unwrap();
    let sid = src["id"].as_str().unwrap();
    assert!(
        call(
            &s,
            "source.update",
            json!({"id": sid, "fields": {"initial_state": "in_progress"}})
        )
        .is_err()
    );
    assert!(
        call(
            &s,
            "source.update",
            json!({"id": sid, "fields": {"policies_json": {"sync_minutes": 0}}})
        )
        .is_err()
    );
    let src = call(
        &s,
        "source.update",
        json!({"id": sid, "fields": {"initial_state": "backlog", "default_priority": 1}}),
    )
    .unwrap();
    assert_eq!(src["initial_state"], "backlog");

    // A source setting: a flow key may be set per source, others not.
    call(
        &s,
        "setting.set",
        json!({"scope": "source", "scope_id": sid, "key": "delivery.health_command",
               "value": "make smoke"}),
    )
    .unwrap();
    assert!(
        call(
            &s,
            "setting.set",
            json!({"scope": "source", "scope_id": sid, "key": "verify.command", "value": "x"})
        )
        .is_err()
    );
    let got = call(
        &s,
        "setting.get",
        json!({"key": "delivery.health_command", "project_id": pid, "source_id": sid}),
    )
    .unwrap();
    assert_eq!(got["value"], "make smoke");
    assert_eq!(got["from"], "source");

    // Mappings: one row per level, scope and type; setting again replaces it.
    let feature = rows(&s, "task_type")
        .into_iter()
        .find(|r| r["code"] == "feature" && r["project_id"].is_null())
        .unwrap();
    let flows = rows(&s, "workflow_definition");
    let set = |level: &str, scope: &str, wf: &Value| {
        call(
            &s,
            "workflow_mapping.set",
            json!({"level": level, "scope_id": scope,
                   "task_type_id": feature["id"], "workflow_definition_id": wf["id"]}),
        )
    };
    let m1 = set("project", pid, &flows[0]).unwrap();
    let m2 = set("project", pid, &flows[1]).unwrap();
    assert_eq!(m1["id"], m2["id"]);
    assert_eq!(m2["workflow_definition_id"], flows[1]["id"]);
    assert!(set("source", sid, &flows[0]).is_ok());
    assert!(set("workspace", "nope", &flows[0]).is_err());
    assert_eq!(rows(&s, "workflow_mapping").len(), 2);
    assert_eq!(
        call(&s, "workflow_mapping.remove", json!({"id": m1["id"]})).unwrap(),
        json!(true)
    );
    assert_eq!(
        call(&s, "workflow_mapping.remove", json!({"id": m1["id"]})).unwrap(),
        json!(false)
    );

    // Archiving the source keeps its row.
    let gone = call(&s, "source.archive", json!({"id": sid})).unwrap();
    assert!(gone["archived_at"].is_i64());
}

#[test]
fn workspace_update_changes_only_its_editable_fields() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let project = call(
        &s,
        "project.create",
        json!({"fields": {"name": "Shop", "key_prefix": "SHOP"}}),
    )
    .unwrap();
    let repo = dir.path().join("be");
    std::fs::create_dir(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "x",
        ],
    ] {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .status()
                .unwrap()
                .success()
        );
    }
    let ws = call(
        &s,
        "workspace.add",
        json!({"project_id": project["id"], "path": repo, "name": "Backend", "description": "API"}),
    )
    .unwrap();
    let id = ws["id"].as_str().unwrap();
    let ws = call(
        &s,
        "workspace.update",
        json!({"id": id, "fields": {"description": "The Rails API: orders and payments"}}),
    )
    .unwrap();
    assert_eq!(ws["description"], "The Rails API: orders and payments");
    assert!(
        call(
            &s,
            "workspace.update",
            json!({"id": id, "fields": {"path": "/x"}})
        )
        .is_err()
    );
    assert!(
        call(
            &s,
            "workspace.update",
            json!({"id": id, "fields": {"name": " "}})
        )
        .is_err()
    );
    call(
        &s,
        "setting.set",
        json!({"scope": "workspace", "scope_id": id, "key": "delivery.target_branch",
               "value": "release"}),
    )
    .unwrap();
}

#[test]
fn preview_lists_open_items_the_filters_let_through() {
    let gh = Fixed(vec![
        issue("1", &["tako", "bug"], false, true),
        issue("2", &["bug"], false, true),
        issue("3", &["tako"], true, true),
        issue("4", &["tako"], false, false),
    ]);
    let p = tako_proto::setup::SourcePreviewParams {
        kind: "github".into(),
        config: json!({"repo": "acme/shop"}),
        filters: json!({"labels": ["tako"]}),
    };
    let found = super::flow::preview(&gh, &p).unwrap();
    let ids: Vec<&str> = found.items.iter().map(|i| i.external_id.as_str()).collect();
    assert_eq!(ids, ["1"]);
    assert_eq!(found.skipped, 2);
    let with_prs = tako_proto::setup::SourcePreviewParams {
        filters: json!({"labels": ["tako"], "include_prs": true}),
        ..p.clone()
    };
    assert_eq!(super::flow::preview(&gh, &with_prs).unwrap().items.len(), 2);
    let bad = tako_proto::setup::SourcePreviewParams {
        config: json!({"repo": "../x"}),
        ..p
    };
    assert!(super::flow::preview(&gh, &bad).is_err());
}

#[test]
fn gitlab_slack_and_planio_sources_are_checked_before_saving() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let project = call(
        &s,
        "project.create",
        json!({"fields": {"name": "Shop", "key_prefix": "SHOP"}}),
    )
    .unwrap();
    let pid = project["id"].as_str().unwrap();
    let create = |kind: &str, config: Value| {
        call(
            &s,
            "source.create",
            json!({"fields": {"project_id": pid, "kind": kind, "name": config.to_string(),
                              "config_json": config}}),
        )
    };
    assert!(create("gitlab", json!({"project": "acme/web/shop"})).is_ok());
    assert!(create("gitlab", json!({"project": "shop"})).is_err());
    assert!(create("slack", json!({"channel": "C0123ABCD"})).is_ok());
    let err = create(
        "slack",
        json!({"channel": "C0123ABCD", "token_env": "HOME"}),
    )
    .unwrap_err();
    assert!(err.contains("TAKO_"), "{err}");
    assert!(create("planio", json!({"host": "acme.plan.io", "project": "shop"})).is_ok());
    let err = create("planio", json!({"host": "example.com", "project": "shop"})).unwrap_err();
    assert!(err.contains("plan.io"), "{err}");
}

#[test]
fn roles_stage_types_and_three_graph_workflows() {
    let dir = tempfile::tempdir().unwrap();
    let s = shared(dir.path());
    let find = |table: &str, code: &str| {
        rows(&s, table)
            .into_iter()
            .find(|r| r["code"] == code)
            .unwrap()
    };

    // Roles: the built-in ones are listed and read only; yours are made, edited and archived.
    let built_in: Vec<String> = rows(&s, "role")
        .iter()
        .filter(|r| r["is_builtin"] == 1)
        .map(|r| r["code"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(built_in.len(), tako_core::role::BUILT_IN.len());
    let lead = find("role", "lead");
    let err = call(
        &s,
        "role.update",
        json!({"id": lead["id"], "fields": {"name": "Boss"}}),
    );
    assert!(err.unwrap_err().contains("built-in role"));
    assert!(call(&s, "role.archive", json!({"id": lead["id"]})).is_err());
    for bad in ["Sec Ops", "", "9lives"] {
        let made = call(
            &s,
            "role.create",
            json!({"fields": {"code": bad, "name": "X"}}),
        );
        assert!(made.unwrap_err().contains("code"), "{bad}");
    }
    let dup = call(
        &s,
        "role.create",
        json!({"fields": {"code": "lead", "name": "X"}}),
    );
    assert!(dup.unwrap_err().contains("already a role"));
    assert!(
        call(
            &s,
            "role.create",
            json!({"fields": {"code": "sec", "name": " "}})
        )
        .is_err()
    );
    let sec = call(
        &s,
        "role.create",
        json!({"fields": {"code": "security", "name": "Security", "is_builtin": true}}),
    )
    .unwrap();
    assert_eq!(sec["is_builtin"], 0, "nobody makes a built-in role");
    let sid = sec["id"].as_str().unwrap();
    let sec = call(
        &s,
        "role.update",
        json!({"id": sid, "fields": {"description": "Looks for holes", "sort": 20}}),
    )
    .unwrap();
    assert_eq!(sec["description"], "Looks for holes");
    let recode = call(
        &s,
        "role.update",
        json!({"id": sid, "fields": {"code": "other"}}),
    );
    assert!(recode.is_err(), "a code never changes");

    // An agent takes any role in the list, three models, and nothing else.
    let cli = adapter(&s, "claude");
    let agent = |role: &str, code: &str| {
        call(
            &s,
            "agent.create",
            json!({"fields": {"code_name": code, "name": "Vega", "role": role, "rank": 1,
                              "cli_adapter_id": cli["id"], "model": "sonnet",
                              "model_economy": "haiku", "model_performance": "opus"}}),
        )
    };
    assert!(agent("wizard", "merlin").is_err());
    let bad_model = call(
        &s,
        "agent.create",
        json!({"fields": {"code_name": "rigel", "name": "Rigel", "role": "developer", "rank": 1,
                          "cli_adapter_id": cli["id"], "model_performance": "opus; rm -rf"}}),
    );
    assert!(bad_model.unwrap_err().contains("Performance model"));
    let vega = agent("security", "vega").unwrap();
    assert_eq!(
        (
            &vega["model"],
            &vega["model_economy"],
            &vega["model_performance"]
        ),
        (&json!("sonnet"), &json!("haiku"), &json!("opus"))
    );
    let err = call(&s, "role.archive", json!({"id": sid})).unwrap_err();
    assert!(err.contains("in use by 1 agent"), "{err}");
    call(
        &s,
        "agent.update",
        json!({"id": vega["id"], "fields": {"role": "developer", "model_economy": null}}),
    )
    .unwrap();

    // Stage types: the code can't be a built-in type's; the passed fields are checked.
    let ty = |code: &str, passes: Value| {
        call(
            &s,
            "stage_type.create",
            json!({"fields": {"code": code, "name": "Spike", "guidance": "Try it quickly.",
                              "passes_json": passes}}),
        )
    };
    assert!(
        ty("build", json!([]))
            .unwrap_err()
            .contains("built-in stage type")
    );
    assert!(ty("spike", json!([{"key": "Bad Key", "about": "x"}])).is_err());
    assert!(ty("spike", json!([{"key": "summary", "about": "x"}])).is_err());
    let twice = json!([{"key": "found", "about": "x"}, {"key": "found", "about": "y"}]);
    assert!(ty("spike", twice).unwrap_err().contains("twice"));
    assert!(ty("spike", json!({"key": "found"})).is_err());
    let spike = ty(
        "spike",
        json!([{"key": "found", "about": "What you found", "required": true}]),
    )
    .unwrap();
    let passes: Value = serde_json::from_str(spike["passes_json"].as_str().unwrap()).unwrap();
    assert_eq!(passes[0]["key"], "found");
    assert!(
        ty("spike", json!([]))
            .unwrap_err()
            .contains("already a stage type")
    );
    let tid = spike["id"].as_str().unwrap();
    let spike = call(
        &s,
        "stage_type.update",
        json!({"id": tid, "fields": {"name": "Short spike", "passes_json": "[]"}}),
    )
    .unwrap();
    assert_eq!(
        (&spike["name"], &spike["passes_json"]),
        (&json!("Short spike"), &json!("[]"))
    );

    // Workflows: any stored workflow reads as a three-graph document.
    let quick = rows(&s, "workflow_definition")
        .into_iter()
        .find(|r| r["is_builtin"] == 1 && r["template_code"] == "quick")
        .unwrap();
    let copy = call(
        &s,
        "workflow.duplicate",
        json!({"id": quick["id"], "name": "Our quick", "scope": "global"}),
    )
    .unwrap();
    let wid = copy["id"].as_str().unwrap();
    let view = call(&s, "workflow.get", json!({"id": wid})).unwrap();
    let shipped = view["doc"].clone();
    let mut doc = shipped.clone();
    assert_eq!(doc["format"], 1);
    assert!(doc["economy"].is_object() && doc["performance"].is_object());

    // A document names a role and a stage type of yours, and has its own Economy graph.
    // Validate: nothing after it names what it passes on.
    let last = doc["balanced"]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .position(|x| x["key"] == "validate")
        .unwrap();
    doc.as_object_mut().unwrap().remove("performance");
    doc["balanced"]["stages"][last]["role"] = json!("security");
    doc["balanced"]["stages"][last]["type"] = json!("custom");
    doc["balanced"]["stages"][last]["kind"] = json!("spike");
    let mut economy = doc["balanced"].clone();
    economy["stages"][last]["role"] = json!("ghost");
    economy["stages"][last]["kind"] = json!("nothing");
    doc["economy"] = economy;
    let saved = call(&s, "workflow.save", json!({"id": wid, "graph": doc})).unwrap();
    assert_eq!(saved["status"], "draft");
    let view = call(&s, "workflow.get", json!({"id": wid})).unwrap();
    assert!(view["is_draft"].as_bool().unwrap() && view.get("graph").is_none());
    assert_eq!(view["doc"]["economy"]["stages"][last]["role"], "ghost");

    // The dry run walks the profile asked for and says what stops a publish.
    let dry = call(
        &s,
        "workflow.dry_run",
        json!({"id": wid, "profile": "economy"}),
    )
    .unwrap();
    assert_eq!(dry["happy"], json!(["Analyze + Build", "Validate", "Done"]));
    let problems: Vec<String> = serde_json::from_value(dry["problems"].clone()).unwrap();
    assert_eq!(
        problems,
        [
            "Economy graph: there is no role \"ghost\"; add it in Roles or pick another",
            "Economy graph: there is no stage type \"nothing\"; add it in Stage types or pick another",
        ]
    );
    assert!(
        call(
            &s,
            "workflow.dry_run",
            json!({"id": wid, "profile": "fast"})
        )
        .is_err()
    );
    let err = call(&s, "workflow.publish", json!({"id": wid})).unwrap_err();
    assert!(
        err.contains("no role \"ghost\"") && err.contains("and 1 more"),
        "{err}"
    );

    // While the draft names them, neither the role nor the stage type can be archived.
    let err = call(&s, "role.archive", json!({"id": sid})).unwrap_err();
    assert!(err.contains("used by the workflow Our quick"), "{err}");
    let err = call(&s, "stage_type.archive", json!({"id": tid})).unwrap_err();
    assert!(err.contains("used by the workflow Our quick"), "{err}");

    // With the Economy graph dropped the document has no problems and can be published.
    let mut doc = view["doc"].clone();
    doc.as_object_mut().unwrap().remove("economy");
    call(&s, "workflow.save", json!({"id": wid, "graph": doc})).unwrap();
    let dry = call(&s, "workflow.dry_run", json!({"id": wid})).unwrap();
    assert_eq!(dry["problems"], json!([]));
    let published = call(&s, "workflow.publish", json!({"id": wid})).unwrap();
    assert_eq!(published["status"], "published");

    // Only a workflow document is taken.
    let err = call(
        &s,
        "workflow.save",
        json!({"id": wid, "graph": {"stages": []}}),
    )
    .unwrap_err();
    assert!(err.contains("isn't a workflow"), "{err}");

    // With a graph that names neither, both can be archived.
    call(&s, "workflow.save", json!({"id": wid, "graph": shipped})).unwrap();
    let published = call(&s, "workflow.publish", json!({"id": wid})).unwrap();
    assert_eq!(published["status"], "published");
    assert!(call(&s, "role.archive", json!({"id": sid})).unwrap()["archived_at"].is_i64());
    assert!(call(&s, "role.archive", json!({"id": sid})).is_err());
    assert!(call(&s, "stage_type.archive", json!({"id": tid})).unwrap()["archived_at"].is_i64());
    // An archived role is offered to nobody new.
    assert!(agent("security", "nova").is_err());
}
