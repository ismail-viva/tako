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
    // Open at login is the last General row.
    cx.simulate_keystrokes("j j j j space");
    let SetupCall::SetSetting(p) = next_call(&mut asked) else {
        panic!("not setting.set");
    };
    assert_eq!(
        (p.key.as_str(), p.value),
        ("ui.launch_at_login", json!(true))
    );

    // Automation: + on Tasks running at once sends 3 globally, then 3 for Shop after g.
    cx.simulate_keystrokes("2 j j j j +");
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
    cx.simulate_keystrokes("3 e");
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
    cx.simulate_keystrokes("4");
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
    cx.simulate_keystrokes("4 e");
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
    for k in model::keys(0).iter().chain(model::keys(1).iter()) {
        let def = schema::find(k.key).unwrap_or_else(|| panic!("{} isn't a setting", k.key));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(k.default).unwrap(),
            def.default_value(),
            "{}",
            k.key
        );
        match (k.kind, &def.ty) {
            (Kind::Int { min, max }, SettingType::Int { min: a, max: b }) => {
                assert_eq!((min, max), (*a, *b), "{}", k.key);
            }
            (Kind::Bool, SettingType::Bool) | (Kind::Theme, SettingType::Choice(_)) => {}
            (kind, ty) => panic!("{}: {kind:?} vs {ty:?}", k.key),
        }
    }
}
