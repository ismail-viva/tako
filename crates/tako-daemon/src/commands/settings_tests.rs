//! Settings II round trips: CLI adapters, keybindings, daemon status, backup and restore.

#![allow(clippy::unwrap_used, clippy::expect_used)]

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
            json!({"key": "terminal.font_size", "scope": "global", "value": v}),
        )
        .unwrap();
    };
    set(14);
    let made = call(&s, "data.backup", json!(null)).unwrap();
    let path = made["path"].as_str().unwrap().to_owned();
    assert!(made["name"].as_str().unwrap().starts_with("tako-"));
    set(17);
    assert_eq!(global(&s, "terminal.font_size"), 17);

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
    assert_eq!(global(&s, "terminal.font_size"), 14);
    // The database it replaced was kept as a backup too.
    let after = call(&s, "daemon.status", json!(null)).unwrap();
    assert!(
        after["backups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["name"].as_str().unwrap().contains("before-restore"))
    );
    // Only files in the backups folder can be restored.
    let outside = dir.path().join("other.db");
    std::fs::copy(&path, &outside).unwrap();
    let refused = call(&s, "data.restore", json!({"path": outside}));
    assert!(refused.unwrap_err().contains("only a .db file"));
}
