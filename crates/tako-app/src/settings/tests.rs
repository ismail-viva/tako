//! The Settings screen against a fake connection.

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::TestAppContext;
use serde_json::json;
use tako_config::schema::{self, SettingType};
use tako_proto::setup::Preview;

use super::model::{self, Kind};
use crate::app::TakoApp;
use crate::connection::{Control, Request, SetupCall};
use crate::shell::nav::Destination;
use crate::store::{ProjectInfo, Setup, Update};

fn setup() -> Setup {
    Setup {
        projects: vec![json!({"id": "p1", "name": "Shop"})],
        work_modes: vec![json!({"id": "m1", "code": "standard", "name": "Standard",
                                "instructions": "Claim {{task.key}} first.",
                                "work_item_order_json": "[\"implement\",\"test\",\"review\"]",
                                "required_checks_json": "[\"test\"]", "plan_approval": null,
                                "is_builtin": 1, "allow_code_changes": 1})],
        templates: vec![
            json!({"id": "t1", "kind": "launch", "name": "default",
                               "body": "You are {{agent.name}}", "is_builtin": 1}),
            json!({"id": "t2", "kind": "launch", "name": "strict",
                               "body": "STRICT {{agent.name}}", "is_builtin": 0}),
        ],
        ..Setup::default()
    }
}

/// The next request that isn't a preview.
fn next_call(asked: &mut UnboundedReceiver<Request>) -> SetupCall {
    loop {
        match asked.try_recv() {
            Ok(Request::Setup(call)) => return call,
            Ok(Request::Preview(_)) => {}
            other => panic!("not a setup call: {other:?}"),
        }
    }
}

/// The screen's keys send `setting.set` with the right scope and limits, edit work modes,
/// make a template active and show takod's preview of it.
#[gpui::test]
fn settings_round_trip_from_the_keys(cx: &mut TestAppContext) {
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    tx.unbounded_send(Update::Projects(vec![ProjectInfo {
        id: "p1".into(),
        name: "Shop".into(),
        ..ProjectInfo::default()
    }]))
    .unwrap();
    tx.unbounded_send(Update::Setup(Box::new(setup()))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Settings, cx));
    cx.run_until_parked();

    // General: the first row is Match the system; space turns it on globally.
    cx.simulate_keystrokes("space");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.scope.as_str(), p.value),
        ("ui.follow_system", "global", json!(true))
    );
    // Open at login comes after the accent and the three font rows.
    cx.simulate_keystrokes("j j j j j j j j space");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.value),
        ("ui.launch_at_login", json!(true))
    );

    // Automation: + on Tasks running at once sends 3 globally, then 3 for Shop after g.
    cx.simulate_keystrokes("2 j j j j j +");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (
            p.key.as_str(),
            p.scope.as_str(),
            p.scope_id.as_deref(),
            p.value
        ),
        ("automation.max_parallel_tasks", "global", None, json!(3))
    );
    cx.simulate_keystrokes("g +");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.scope.as_str(), p.scope_id.as_deref()),
        ("project", Some("p1"))
    );

    // Work modes: e opens the form; ⏎ sends work_mode.update with takod's columns.
    cx.simulate_keystrokes("8 e");
    // The form opens inside the pane: the section stays, and its form pane is drawn.
    let in_pane = |view: &gpui::Entity<TakoApp>, cx: &mut gpui::VisualTestContext| {
        view.update(cx, |app, _| {
            assert_eq!(app.settings_ui.section, model::MODES);
            assert!(app.pane_form().is_some());
        });
    };
    in_pane(&view, cx);
    cx.simulate_keystrokes("escape n");
    in_pane(&view, cx);
    cx.simulate_keystrokes("escape e");
    view.update(cx, |app, _| assert!(app.settings_ui.form.is_some()));
    cx.simulate_keystrokes("tab tab tab tab space enter");
    let SetupCall::UpdateWorkMode(p) = next_call(&mut asked) else {
        panic!("not work_mode.update");
    };
    assert_eq!(p.id, "m1");
    assert_eq!(p.fields["plan_approval"], json!(true), "policy → always");
    assert_eq!(p.fields["required_checks_json"], json!(["test"]));
    tx.unbounded_send(Update::SetupDone(Ok("Standard work mode saved".into())))
        .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, _| assert!(app.settings_ui.form.is_none()));

    // Templates: the chosen body is sent for a preview; takod's answer shows.
    cx.simulate_keystrokes("7");
    cx.run_until_parked();
    let mut previewed = None;
    while let Ok(r) = asked.try_recv() {
        if let Request::Preview(body) = r {
            previewed = Some(body);
        }
    }
    assert_eq!(previewed.as_deref(), Some("You are {{agent.name}}"));
    tx.unbounded_send(Update::Preview {
        body: "You are {{agent.name}}".into(),
        result: Ok(Preview {
            text: "You are Nova".into(),
            variables: vec!["agent.name".into()],
            known: vec!["agent.name".into(), "task.key".into()],
        }),
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, _| {
        let shown = app.settings_ui.preview.as_ref().map(|(_, r)| r.clone());
        assert_eq!(shown.unwrap().unwrap().text, "You are Nova");
    });
    // j picks strict; a makes it the active launch template.
    cx.simulate_keystrokes("j a");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.scope.as_str(), p.value),
        ("template.launch", "global", json!("strict"))
    );
    // A stale preview (an older body) is dropped.
    tx.unbounded_send(Update::Preview {
        body: "You are {{agent.name}}".into(),
        result: Err("old".into()),
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, _| {
        assert_eq!(
            app.settings_ui.asked.as_deref(),
            Some("STRICT {{agent.name}}")
        );
    });
}

/// Every request but previews and daemon status reads, in order.
fn calls(asked: &mut UnboundedReceiver<Request>) -> (Vec<SetupCall>, usize) {
    let (mut out, mut daemon) = (Vec::new(), 0);
    while let Ok(r) = asked.try_recv() {
        match r {
            Request::Setup(call) => out.push(call),
            Request::Daemon => daemon += 1,
            Request::Preview(_) => {}
            other => panic!("unexpected request: {other:?}"),
        }
    }
    (out, daemon)
}

fn one(asked: &mut UnboundedReceiver<Request>) -> SetupCall {
    let (mut calls, _) = calls(asked);
    assert_eq!(calls.len(), 1, "{calls:?}");
    calls.remove(0)
}

/// Settings part two: each new pane's keys send the takod call it stands for.
#[gpui::test]
fn settings_part_two_round_trips(cx: &mut TestAppContext) {
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    let mut rows = setup();
    rows.cli_adapters = vec![json!({"id": "a1", "code": "claude", "name": "Claude Code",
        "launch_cmd": "claude {args}", "resume_cmd": "claude --resume {resume_token}",
        "resume_strategy": "flag", "idle_pattern": "^> $",
        "transcript_format": "claude_jsonl"})];
    rows.keybindings = vec![
        json!({"id": "k1", "context": "global", "keys": "cmd-1", "command": "nav.go",
               "args_json": "{\"screen\":\"dashboard\"}", "is_builtin": 1, "disabled": 0}),
        json!({"id": "k2", "context": "watch", "keys": "f", "command": "watch.follow",
               "is_builtin": 1, "disabled": 0}),
    ];
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Settings, cx));
    cx.run_until_parked();

    // Agent CLIs: e opens the form, ⏎ sends cli_adapter.update with empty fields cleared.
    cx.simulate_keystrokes("9 e");
    view.update(cx, |app, _| assert!(app.settings_ui.form.is_some()));
    cx.simulate_keystrokes("enter");
    let SetupCall::UpdateAdapter(p) = one(&mut asked) else {
        panic!("not cli_adapter.update");
    };
    assert_eq!(p.id, "a1");
    assert_eq!(p.fields["launch_cmd"], json!("claude {args}"));
    assert_eq!(p.fields["resume_pattern"], serde_json::Value::Null);
    assert_eq!(p.fields["transcript_format"], json!("claude_jsonl"));
    tx.unbounded_send(Update::SetupDone(Ok("Claude Code CLI saved".into())))
        .unwrap();
    cx.run_until_parked();
    // t runs the test launch.
    cx.simulate_keystrokes("t");
    assert_eq!(
        one(&mut asked),
        SetupCall::TestAdapter(tako_proto::setup::AdapterCodeParams {
            code: "claude".into()
        })
    );

    // Sessions and terminal, then Watch and transcripts: plain setting rows.
    cx.simulate_keystrokes("0 space");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!((p.key.as_str(), p.value), ("resume.on_start", json!(false)));
    cx.simulate_keystrokes("0 ] space");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.value),
        ("watch.default_view", json!("everything"))
    );

    // Keybindings: ⏎ records the next keys; Esc cancels; x turns a row off; p flips presets.
    cx.simulate_keystrokes("0 ] ] enter escape");
    view.update(cx, |app, _| assert!(app.settings_ui.recording.is_none()));
    assert!(calls(&mut asked).0.is_empty());
    cx.simulate_keystrokes("enter alt-9");
    let SetupCall::Rebind(p) = one(&mut asked) else {
        panic!("not keybinding.rebind");
    };
    assert_eq!((p.id.as_str(), p.keys.as_str()), ("k1", "alt-9"));
    cx.simulate_keystrokes("j x");
    assert_eq!(
        one(&mut asked),
        SetupCall::DisableKey(tako_proto::setup::DisableParams {
            id: "k2".into(),
            disabled: true
        })
    );
    cx.simulate_keystrokes("p");
    assert_eq!(
        one(&mut asked),
        SetupCall::KeyPreset(tako_proto::setup::PresetParams {
            preset: "mac".into()
        })
    );
    // f shows only the global context.
    cx.simulate_keystrokes("f");
    view.update(cx, |app, _| assert_eq!(app.settings_key_rows().len(), 1));

    // Themes: ⏎ uses the focused theme.
    cx.simulate_keystrokes("0 ] ] ] enter");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(p.key, "ui.theme");
    assert!(p.value.is_string());

    // Data and daemon: asks takod's status, backs up, restores on the second press, exports.
    cx.simulate_keystrokes("0 ] ] ] ]");
    cx.run_until_parked();
    assert_eq!(calls(&mut asked).1, 1, "daemon.status asked once");
    tx.unbounded_send(Update::Daemon(Ok(Box::new(
        tako_proto::setup::DaemonInfo {
            version: "0.1.0".into(),
            backups_dir: "/data/tako/backups".into(),
            backups: vec![tako_proto::setup::Backup {
                path: "/data/tako/backups/tako-1.db".into(),
                name: "tako-1.db".into(),
                bytes: 4096,
                created_at: 0,
            }],
            ..Default::default()
        },
    ))))
    .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes("b");
    assert_eq!(one(&mut asked), SetupCall::Backup);
    cx.simulate_keystrokes("enter");
    assert!(calls(&mut asked).0.is_empty(), "the first press only asks");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        one(&mut asked),
        SetupCall::Restore(tako_proto::setup::RestoreParams {
            path: "/data/tako/backups/tako-1.db".into()
        })
    );
    cx.simulate_keystrokes("x");
    let SetupCall::Export(path) = one(&mut asked) else {
        panic!("not config.export");
    };
    assert!(path.ends_with("tako.toml") && path.starts_with("/data/tako"));
    cx.simulate_keystrokes("shift-R");
    assert_eq!(one(&mut asked), SetupCall::StopDaemon);
}

/// Typing in a template form asks for a fresh preview of each new body.
#[gpui::test]
fn template_form_previews_as_you_type(cx: &mut TestAppContext) {
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    tx.unbounded_send(Update::Setup(Box::new(setup()))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Settings, cx));
    cx.simulate_keystrokes("7 e");
    cx.run_until_parked();
    cx.simulate_keystrokes("!");
    let mut bodies = Vec::new();
    while let Ok(r) = asked.try_recv() {
        if let Request::Preview(body) = r {
            bodies.push(body);
        }
    }
    assert_eq!(
        bodies.last().map(String::as_str),
        Some("You are {{agent.name}}!")
    );
    cx.simulate_keystrokes("enter");
    let SetupCall::UpdateTemplate(p) = next_call(&mut asked) else {
        panic!("not template.update");
    };
    assert_eq!(p.fields["body"], json!("You are {{agent.name}}!"));
}

/// The defaults and limits the screen shows are takod's.
#[test]
fn keys_match_takods_schema() {
    let all: Vec<_> = (0..model::SECTIONS.len()).flat_map(model::keys).collect();
    assert!(all.len() > 30);
    for k in &all {
        let def = schema::find(k.key).unwrap_or_else(|| panic!("{} isn't a setting", k.key));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(k.default).unwrap(),
            def.default_value(),
            "{}",
            k.key
        );
        match (k.kind, &def.ty) {
            (Kind::Int { min, max, .. }, SettingType::Int { min: a, max: b }) => {
                assert_eq!((min, max), (*a, *b), "{}", k.key);
            }
            (Kind::Choice(mine), SettingType::Choice(theirs)) => {
                assert_eq!(mine, *theirs, "{}", k.key);
            }
            (Kind::Bool, SettingType::Bool)
            | (Kind::Theme | Kind::Font, SettingType::Choice(_))
            | (Kind::Text, SettingType::Text { .. })
            | (Kind::Names, SettingType::List([])) => {}
            (kind, ty) => panic!("{}: {kind:?} vs {ty:?}", k.key),
        }
    }
}

/// Step 11.7's panes: a type is edited, a source and a mapping go only after the popup,
/// and a Delivery text row is edited inline.
#[gpui::test]
fn the_flow_panes_edit_types_sources_and_delivery(cx: &mut TestAppContext) {
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    tx.unbounded_send(Update::Projects(vec![ProjectInfo {
        id: "p1".into(),
        name: "Shop".into(),
        ..ProjectInfo::default()
    }]))
    .unwrap();
    let mut rows = setup();
    rows.task_types = vec![
        json!({"id": "ty1", "project_id": null, "code": "feature", "name": "Feature",
               "icon": "sparkles", "color": "#3fcad8", "is_builtin": 1}),
        json!({"id": "ty2", "project_id": null, "code": "spike", "name": "Spike",
               "icon": "flask", "color": "#c892ff", "is_builtin": 0}),
    ];
    rows.workflows = vec![json!({"id": "w1", "name": "Standard", "current_version_id": "v1"})];
    rows.sources = vec![
        json!({"id": "s0", "project_id": "p1", "kind": "manual", "name": "Manual",
               "config_json": "{}", "filters_json": "{}", "policies_json": "{}",
               "initial_state": "inbox"}),
        json!({"id": "s1", "project_id": "p1", "kind": "github", "name": "Issues",
               "config_json": "{\"repo\":\"acme/shop\"}", "filters_json": "{}",
               "policies_json": "{}", "initial_state": "inbox"}),
    ];
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| {
        app.shell.project = Some("p1".into());
        app.go(Destination::Settings, cx);
    });
    cx.run_until_parked();

    // Task types: a built-in can't be archived; e then ⏎ saves; x on a custom one asks first.
    cx.simulate_keystrokes("3 x");
    view.update(cx, |app, _| assert!(app.confirm.is_none()));
    cx.simulate_keystrokes("e enter");
    let SetupCall::UpdateType(p) = next_call(&mut asked) else {
        panic!("not task_type.update");
    };
    assert_eq!(p.id, "ty1");
    tx.unbounded_send(Update::SetupDone(Ok("saved".into())))
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes("j x");
    view.update(cx, |app, _| assert!(app.confirm.is_some()));
    assert!(asked.try_recv().is_err(), "nothing sent before the popup");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        next_call(&mut asked),
        SetupCall::ArchiveType(tako_proto::setup::IdParams { id: "ty2".into() })
    );

    // Sources: the manual source stays; the GitHub one is archived after the popup.
    cx.simulate_keystrokes("5 x");
    view.update(cx, |app, _| assert!(app.confirm.is_none()));
    cx.simulate_keystrokes("j x enter");
    assert_eq!(
        next_call(&mut asked),
        SetupCall::ArchiveSource(tako_proto::setup::IdParams { id: "s1".into() })
    );
    cx.simulate_keystrokes("p");
    let req = asked.try_recv().unwrap();
    assert!(matches!(req, Request::SourcePreview(p) if p.config["repo"] == "acme/shop"));

    // Delivery: the health check row opens inline and saves for the project after g.
    cx.simulate_keystrokes("6 g j enter");
    cx.simulate_keystrokes("m a k e enter");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.scope.as_str(), p.value),
        ("delivery.health_command", "project", json!("make"))
    );
}
