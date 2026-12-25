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
        templates: vec![
            json!({"id": "t1", "kind": "launch", "name": "default",
                               "body": "You are {{agent.name}}", "is_builtin": 1}),
            json!({"id": "t2", "kind": "launch", "name": "strict",
                               "body": "STRICT {{agent.name}}", "is_builtin": 0}),
        ],
        ..Setup::default()
    }
}

/// What takod says about the two variables the tests know.
fn about() -> Vec<tako_proto::setup::Variable> {
    [("agent.name", "Nova"), ("task.key", "SHOP-42")]
        .into_iter()
        .map(|(name, sample)| tako_proto::setup::Variable {
            name: name.into(),
            sample: sample.into(),
            help: String::new(),
        })
        .collect()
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

/// The screen's keys send `setting.set` with the right scope and limits, make a template
/// active, show takod's preview of it and open its forms inside the pane.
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

    // General: the size is the second row; l makes the text a point larger, globally.
    cx.simulate_keystrokes("j l");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.scope.as_str(), p.value),
        ("ui.font_size", "global", json!(14))
    );
    // The glass effect comes after the three text rows; space moves it on.
    cx.simulate_keystrokes("j j space");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!((p.key.as_str(), p.value), ("ui.glass", json!("off")));
    // Open at login comes after the opacity.
    cx.simulate_keystrokes("j j space");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.value),
        ("ui.launch_at_login", json!(true))
    );
    // Nothing differs from its default here, so r has nothing to put back.
    view.read_with(cx, |app, _| assert!(app.general_changes().is_empty()));
    // Enter on a font opens its list; typing narrows it, Enter uses the font the keys are on.
    cx.simulate_keystrokes("k k k k k enter");
    view.update(cx, |app, _| {
        assert_eq!(app.settings_ui.font_picker, Some("ui.font"));
        assert_eq!(
            app.general_fonts().first().map(String::as_str),
            Some("System")
        );
    });
    cx.simulate_keystrokes("j e t b");
    view.read_with(cx, |app, _| {
        assert_eq!(app.general_fonts(), [crate::components::icon::NERD_FAMILY]);
    });
    cx.simulate_keystrokes("enter");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.value),
        ("ui.font", json!(crate::components::icon::NERD_FAMILY))
    );
    view.read_with(cx, |app, _| assert_eq!(app.settings_ui.font_picker, None));
    // Esc closes the list and changes nothing.
    cx.simulate_keystrokes("enter x escape");
    view.read_with(cx, |app, _| assert_eq!(app.settings_ui.font_picker, None));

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

    // Templates: the chosen body is sent for a preview; takod's answer shows.
    cx.simulate_keystrokes("9");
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
            about: about(),
        }),
    })
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, _| {
        let shown = app.settings_ui.preview.as_ref().map(|(_, r)| r.clone());
        assert_eq!(shown.unwrap().unwrap().text, "You are Nova");
    });
    // l picks strict, the moment's other template; u makes it the one Launch sends.
    cx.simulate_keystrokes("l u");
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

    // A form opens inside the pane: the section stays, and its form pane is drawn.
    let in_pane = |view: &gpui::Entity<TakoApp>, cx: &mut gpui::VisualTestContext| {
        view.update(cx, |app, _| {
            assert_eq!(app.settings_ui.section, model::TEMPLATES);
            assert!(app.pane_form().is_some());
        });
    };
    cx.simulate_keystrokes("e");
    in_pane(&view, cx);
    cx.simulate_keystrokes("escape n");
    in_pane(&view, cx);
    cx.simulate_keystrokes("escape");
    view.update(cx, |app, _| assert!(app.settings_ui.form.is_none()));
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
        json!({"id": "k3", "context": "watch", "keys": "z", "command": "watch.zzz",
               "is_builtin": 1, "disabled": 0}),
    ];
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Settings, cx));
    cx.run_until_parked();

    // Agent CLIs: e opens the form, ⏎ sends cli_adapter.update with empty fields cleared.
    cx.simulate_keystrokes("9 ] e");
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

    // Sessions: plain setting rows.
    cx.simulate_keystrokes("3 space");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!((p.key.as_str(), p.value), ("resume.on_start", json!(false)));

    // Keybindings: ⏎ records keys until a pause; Esc cancels; x turns an action off; p flips
    // presets.
    let pause = |cx: &mut gpui::VisualTestContext| {
        cx.executor()
            .advance_clock(super::keymap::SEQUENCE_WAIT * 2);
        cx.run_until_parked();
    };
    cx.simulate_keystrokes("4 enter escape");
    view.update(cx, |app, _| assert!(app.settings_ui.recording.is_none()));
    assert!(calls(&mut asked).0.is_empty());
    cx.simulate_keystrokes("enter alt-9");
    assert!(calls(&mut asked).0.is_empty(), "a sequence may follow");
    pause(cx);
    let SetupCall::Rebind(p) = one(&mut asked) else {
        panic!("not keybinding.rebind");
    };
    assert_eq!((p.id.as_str(), p.keys.as_str()), ("k1", "alt-9"));
    assert!(!p.add && !p.take_over);
    // Two keys in time are one sequence.
    cx.simulate_keystrokes("enter g t");
    pause(cx);
    let SetupCall::Rebind(p) = one(&mut asked) else {
        panic!("not keybinding.rebind");
    };
    assert_eq!(p.keys, "g t");
    cx.simulate_keystrokes("j space");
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
    // Keys another action has in the same place are asked about; ⏎ takes them over.
    cx.simulate_keystrokes("j enter f");
    pause(cx);
    assert!(calls(&mut asked).0.is_empty(), "taken keys aren't sent");
    view.update(cx, |app, _| {
        let clash = app
            .settings_ui
            .recording
            .as_ref()
            .and_then(|r| r.clash.clone());
        assert_eq!(clash.as_deref(), Some("watch.follow"));
    });
    cx.simulate_keystrokes("enter");
    let SetupCall::Rebind(p) = one(&mut asked) else {
        panic!("not keybinding.rebind");
    };
    assert_eq!(
        (p.id.as_str(), p.keys.as_str(), p.take_over),
        ("k3", "f", true)
    );
    // n adds a second set of keys.
    cx.simulate_keystrokes("n alt-7");
    pause(cx);
    let SetupCall::Rebind(p) = one(&mut asked) else {
        panic!("not keybinding.rebind");
    };
    assert_eq!(
        (p.id.as_str(), p.keys.as_str(), p.add),
        ("k3", "alt-7", true)
    );
    // l shows the next place: Everywhere. f then shows only what changed there.
    cx.simulate_keystrokes("l");
    view.update(cx, |app, _| assert_eq!(app.keymap_len(), 1));
    cx.simulate_keystrokes("f");
    view.update(cx, |app, _| assert_eq!(app.keymap_len(), 0));
    cx.simulate_keystrokes("f f f h");

    // Themes: ⏎ uses the focused theme, s follows the system.
    cx.simulate_keystrokes("5 enter");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(p.key, "ui.theme");
    assert!(p.value.is_string());
    let first = p.value;
    // l moves to the next theme, which only previews it until ⏎; Esc goes back.
    cx.simulate_keystrokes("l");
    assert!(
        calls(&mut asked).0.is_empty(),
        "moving onto a theme changes nothing"
    );
    cx.simulate_keystrokes("enter");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(p.key, "ui.theme");
    assert_ne!(p.value, first);
    cx.simulate_keystrokes("escape");
    view.update(cx, |app, _| assert!(app.settings_ui.theme_focus.is_none()));
    // c moves the accent on; f shows only dark themes, then only light ones.
    cx.simulate_keystrokes("c");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!((p.key.as_str(), p.value), ("ui.accent", json!("indigo")));
    cx.simulate_keystrokes("f");
    view.update(cx, |app, _| {
        let shown = app.themes_shown();
        assert!(shown.iter().flat_map(|(_, l)| l).all(|t| t.is_dark()));
    });
    cx.simulate_keystrokes("f");
    view.update(cx, |app, _| {
        let shown = app.themes_shown();
        assert!(shown.iter().flat_map(|(_, l)| l).all(|t| !t.is_dark()));
    });
    // / finds by name.
    cx.simulate_keystrokes("f / t a k o enter");
    view.update(cx, |app, _| {
        let shown = app.themes_shown();
        assert!(!shown.is_empty());
        assert!(
            shown
                .iter()
                .flat_map(|(_, l)| l)
                .all(|t| t.family == "Tako")
        );
        app.settings_ui.theme_find.clear();
    });
    cx.simulate_keystrokes("s");
    let SetupCall::SetSetting(p) = one(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!((p.key.as_str(), p.value), ("ui.follow_system", json!(true)));

    // Data and daemon: asks takod's status, backs up, restores on the second press.
    cx.simulate_keystrokes("6");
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
            tables: ["task", "transcript_entry", "setting"]
                .into_iter()
                .map(|name| tako_proto::setup::TableCount {
                    name: name.into(),
                    rows: 3,
                })
                .collect(),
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
    // x deletes the focused backup, also after a second press.
    cx.simulate_keystrokes("x");
    assert!(calls(&mut asked).0.is_empty(), "the first press only asks");
    cx.simulate_keystrokes("enter");
    assert_eq!(
        one(&mut asked),
        SetupCall::DeleteBackup(tako_proto::setup::DeleteBackupParams {
            path: "/data/tako/backups/tako-1.db".into()
        })
    );
    // / finds a table by its name in words; i asks takod again.
    cx.simulate_keystrokes("/ l i n e s enter");
    view.update(cx, |app, _| {
        let shown = app.data_tables();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].1[0].name, "transcript_entry");
        app.settings_ui.table_find.clear();
        assert_eq!(app.data_tables().len(), 3);
    });
    cx.simulate_keystrokes("i");
    cx.run_until_parked();
    assert_eq!(calls(&mut asked).1, 1, "daemon.status asked again");
    cx.simulate_keystrokes("e");
    let SetupCall::Export(path) = one(&mut asked) else {
        panic!("not config.export");
    };
    assert!(path.ends_with("tako.toml") && path.starts_with("/data/tako"));
    // Restarting stops every agent, so it asks.
    cx.simulate_keystrokes("shift-T");
    assert!(calls(&mut asked).0.is_empty());
    cx.simulate_keystrokes("enter");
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
    cx.simulate_keystrokes("9 e");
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

/// Prompt templates: j and k walk the moments, h and l a moment's templates; the find boxes
/// narrow the moments and take a variable; ⌥⏎ writes the variable a mistyped one stands for.
#[gpui::test]
fn template_moments_variants_and_variables(cx: &mut TestAppContext) {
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
    let mut s = setup();
    s.templates
        .push(json!({"id": "t3", "kind": "recap", "name": "default",
                            "body": "Resume {{task.key}}", "is_builtin": 1, "edited": true}));
    tx.unbounded_send(Update::Setup(Box::new(s))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Settings, cx));
    cx.simulate_keystrokes("9");
    cx.run_until_parked();
    tx.unbounded_send(Update::Preview {
        body: "You are {{agent.name}}".into(),
        result: Ok(Preview {
            text: "You are Nova".into(),
            variables: vec!["agent.name".into()],
            known: vec!["agent.name".into(), "task.key".into()],
            about: about(),
        }),
    })
    .unwrap();
    cx.run_until_parked();
    let chosen = |view: &gpui::Entity<TakoApp>, cx: &mut gpui::VisualTestContext| {
        view.update(cx, |app, _| {
            let t = app.chosen_template().unwrap();
            (t.kind, t.name, t.edited)
        })
    };
    let at = |kind: &str, name: &str, edited: bool| (kind.to_owned(), name.to_owned(), edited);
    assert_eq!(chosen(&view, cx), at("launch", "default", false));
    // l and h stay inside the moment; j moves on to the next one, and takod marked its
    // template as edited.
    cx.simulate_keystrokes("l");
    assert_eq!(chosen(&view, cx), at("launch", "strict", false));
    cx.simulate_keystrokes("l");
    assert_eq!(chosen(&view, cx), at("launch", "default", false), "wraps");
    cx.simulate_keystrokes("h");
    assert_eq!(chosen(&view, cx), at("launch", "strict", false));
    cx.simulate_keystrokes("j");
    assert_eq!(chosen(&view, cx), at("recap", "default", true));
    cx.simulate_keystrokes("k");
    assert_eq!(chosen(&view, cx), at("launch", "default", false));
    // f types in the moments' find box: the list narrows and the choice follows it; the
    // section's own keys wait until Enter gives them back. Esc clears the box.
    cx.simulate_keystrokes("f p i c k s");
    assert_eq!(chosen(&view, cx), at("recap", "default", true));
    view.update(cx, |app, _| {
        assert_eq!(app.settings_ui.moment_find.text, "picks", "k was typed");
    });
    cx.simulate_keystrokes("enter f escape k");
    assert_eq!(chosen(&view, cx), at("launch", "default", false));
    view.update(cx, |app, _| {
        assert!(app.settings_ui.moment_find.text.is_empty());
    });
    // / finds a variable; outside a form Enter copies the first one found.
    cx.simulate_keystrokes("/ k e y enter");
    assert_eq!(
        cx.read_from_clipboard().and_then(|c| c.text()).as_deref(),
        Some("{{task.key}}")
    );
    // In the form it is typed at the caret, and ⌥⏎ rewrites a mistyped variable.
    cx.simulate_keystrokes("escape e");
    view.update(cx, |app, cx| app.templates_use_variable("task.key", cx));
    cx.simulate_keystrokes("{ { a g e n t . n a m }");
    cx.simulate_keystrokes("}");
    let body = |view: &gpui::Entity<TakoApp>, cx: &mut gpui::VisualTestContext| {
        view.update(cx, |app, _| {
            let form = app.settings_ui.form.as_ref().unwrap();
            form.get(model::Field::Body).to_owned()
        })
    };
    assert_eq!(
        body(&view, cx),
        "You are {{agent.name}}{{task.key}}{{agent.nam}}"
    );
    cx.simulate_keystrokes("alt-enter");
    assert_eq!(
        body(&view, cx),
        "You are {{agent.name}}{{task.key}}{{agent.name}}"
    );
    view.update(cx, |app, _| {
        assert!(app.settings_ui.form.is_some(), "⌥⏎ fixed, it did not save");
    });
    // With nothing left to fix, Enter saves as before.
    cx.simulate_keystrokes("enter");
    let SetupCall::UpdateTemplate(p) = next_call(&mut asked) else {
        panic!("not template.update");
    };
    assert_eq!(
        p.fields["body"],
        json!("You are {{agent.name}}{{task.key}}{{agent.name}}")
    );
}

/// Automation's first row is when Tako asks you: a card, or l, sets it at the scope on show.
/// The switch under it takes one kind out of the list and leaves the rest. On Data and daemon
/// − and + go through how long old data stays. Each section has a key, the tenth too.
#[gpui::test]
fn automation_and_data_are_set_from_the_keys(cx: &mut TestAppContext) {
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
    let mut set = |cx: &mut gpui::VisualTestContext, keys: &str| {
        cx.simulate_keystrokes(keys);
        loop {
            // The page of the daemon asks for its status too.
            if let Request::Setup(SetupCall::SetSetting(p)) = asked.try_recv().unwrap() {
                break (p.key, p.scope_id, p.value);
            }
        }
    };
    let key = |k: &str| format!("automation.{k}");
    assert_eq!(set(cx, "2 l"), (key("autonomy"), None, json!("every_step")));
    view.update(cx, |app, cx| {
        app.settings_ui.for_project = true;
        cx.notify();
    });
    cx.run_until_parked();
    let card = cx
        .debug_bounds("settings-level-when_stuck")
        .expect("a card")
        .center();
    cx.simulate_click(card, gpui::Modifiers::none());
    let shop = Some("p1".to_owned());
    assert_eq!(
        set(cx, ""),
        (key("autonomy"), shop.clone(), json!("when_stuck"))
    );
    assert_eq!(
        set(cx, "j j space"),
        (
            key("notify_on"),
            shop.clone(),
            json!(["approval", "blocker", "clarification"])
        )
    );
    assert_eq!(set(cx, "j l"), (key("send_backs"), shop, json!(3)));
    let keep = |days: i64| ("data.keep_days".to_owned(), None, json!(days));
    assert_eq!(set(cx, "6 +"), keep(180));
    assert_eq!(set(cx, "-"), keep(60));
    for (keys, section) in [
        ("C", model::CLIS),
        ("]", model::GENERAL),
        ("9", model::TEMPLATES),
    ] {
        cx.simulate_keystrokes(keys);
        view.read_with(cx, |app, _| {
            assert_eq!(app.settings_ui.section, section, "{keys}");
        });
    }
}

/// The defaults and limits the screen shows are takod's.
#[test]
fn keys_match_takods_schema() {
    let mut all: Vec<_> = (0..model::SECTIONS.len()).flat_map(model::keys).collect();
    all.push(model::KEEP);
    assert!(all.len() >= 15);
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
            (Kind::Steps(steps, _), SettingType::Int { min, max }) => {
                assert!(steps.iter().all(|n| (*min..=*max).contains(n)), "{}", k.key);
            }
            (Kind::Has(item), SettingType::List(items)) => {
                assert!(items.contains(&item), "{}", k.key);
            }
            (Kind::Bool, SettingType::Bool)
            | (Kind::Font, SettingType::Choice(_))
            | (Kind::Text, SettingType::Text { .. }) => {}
            (kind, ty) => panic!("{}: {kind:?} vs {ty:?}", k.key),
        }
    }
}

/// A type is edited in Settings; on Projects a source goes only after the popup, and a Delivery
/// text row is edited inline.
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
    rows.projects = vec![json!({"id": "p1", "name": "Shop", "key_prefix": "SHOP",
                                "status": "backlog", "description": ""})];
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
    cx.simulate_keystrokes("7 x");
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
        SetupCall::SetArchived(tako_proto::setup::ArchiveSetParams {
            table: "task_type".into(),
            id: "ty2".into(),
            archived: true,
        })
    );

    // The project's Sources tab: the manual source stays; the GitHub one is archived after the
    // popup.
    view.update(cx, |app, cx| app.go(Destination::Projects, cx));
    cx.simulate_keystrokes("t x");
    view.update(cx, |app, _| assert!(app.confirm.is_none()));
    cx.simulate_keystrokes("j x enter");
    assert_eq!(
        next_call(&mut asked),
        SetupCall::ArchiveSource(tako_proto::setup::IdParams { id: "s1".into() })
    );
    cx.simulate_keystrokes("p");
    let req = asked.try_recv().unwrap();
    assert!(matches!(req, Request::SourcePreview(p) if p.config["repo"] == "acme/shop"));

    // The Delivery tab: the health check row opens inline and saves for the project.
    cx.simulate_keystrokes("t enter");
    cx.simulate_keystrokes("m a k e enter");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.scope.as_str(), p.value),
        ("delivery.health_command", "project", json!("make"))
    );
}
