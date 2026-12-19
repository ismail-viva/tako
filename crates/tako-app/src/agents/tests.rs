//! The Agents screen against a fake connection.

use futures::channel::mpsc::unbounded;
use gpui::TestAppContext;
use serde_json::json;

use super::model::{Field, FormKind};
use crate::app::TakoApp;
use crate::connection::{Control, Request, SetupCall};
use crate::shell::nav::Destination;
use crate::store::{Setup, Update};

fn setup() -> Setup {
    Setup {
        agents: vec![json!({"id": "a1", "name": "Nova", "code_name": "nova",
                            "role": "developer", "status": "active", "rank": 2,
                            "cli_adapter_id": "c1", "capabilities_json": "[\"rust\"]",
                            "permissions_json": "{}", "default_worktree_mode": "shared",
                            "max_concurrent_sessions": 2})],
        cli_adapters: vec![
            json!({"id": "c1", "code": "claude", "launch_cmd": "claude"}),
            json!({"id": "c2", "code": "codex", "launch_cmd": "codex"}),
        ],
        ..Setup::default()
    }
}

/// The screen's keys send takod's agent calls; the new-agent form sends what the reactor reads.
#[gpui::test]
fn agents_are_made_and_changed_from_the_keys(cx: &mut TestAppContext) {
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
    view.update(cx, |app, cx| app.go(Destination::Agents, cx));
    cx.run_until_parked();

    // d disables Nova; ] allows one more live session; i steps to the next CLI.
    cx.simulate_keystrokes("d");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(
        (p.id.as_str(), &p.fields["status"]),
        ("a1", &json!("inactive"))
    );
    cx.simulate_keystrokes("]");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(p.fields["max_concurrent_sessions"], 3);
    cx.simulate_keystrokes("i");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(p.fields["cli_adapter_id"], "c2");

    // The permission editor: f moves to the second switch, space flips it on.
    cx.simulate_keystrokes("4 f space");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(p.fields["permissions_json"], json!({"may_approve": true}));

    // Edit opens the details view with its fields as inputs; Escape closes it, asking nothing.
    cx.simulate_keystrokes("1 e");
    view.read_with(cx, |app, _| {
        let form = app.agents_ui.form.as_ref().unwrap();
        assert_eq!(form.kind, FormKind::Edit { id: "a1".into() });
        assert!(app.agents_ui.selected.is_some());
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| assert!(app.agents_ui.form.is_none()));
    assert!(asked.try_recv().is_err());

    // n opens the form in the details view; a nameless agent is refused before takod is asked.
    cx.simulate_keystrokes("n enter");
    view.read_with(cx, |app, _| {
        let form = app.agents_ui.form.as_ref().unwrap();
        assert_eq!(form.kind, FormKind::New);
        assert_eq!(form.error.as_ref().map(|e| e.field), Some(Field::Name));
    });
    assert!(asked.try_recv().is_err());
    // Name, then the role (← → step it), the CLI and the skills.
    cx.simulate_keystrokes("l y r a tab tab right right tab right tab r e v i e w enter");
    let Request::Setup(SetupCall::CreateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent create");
    };
    assert_eq!(p.fields["code_name"], "lyra");
    assert_eq!(p.fields["role"], "reviewer");
    assert_eq!(p.fields["cli_adapter_id"], "c2");
    assert_eq!(p.fields["capabilities_json"], json!(["review"]));
    // takod's refusal stays in the form; its answer closes it.
    tx.unbounded_send(Update::SetupDone(Err("code name taken".into())))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |app, _| {
        let form = app.agents_ui.form.as_ref().unwrap();
        assert!(!form.submitting);
        assert_eq!(
            form.error.as_ref().map(|e| e.message.as_str()),
            Some("code name taken")
        );
    });
    cx.simulate_keystrokes("enter");
    assert!(asked.try_recv().is_ok());
    tx.unbounded_send(Update::SetupDone(Ok("Lyra joined the roster".into())))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |app, _| assert!(app.agents_ui.form.is_none()));

    // Escape closes the rules form without asking takod.
    cx.simulate_keystrokes("3 e escape");
    view.read_with(cx, |app, _| assert!(app.agents_ui.form.is_none()));
    assert!(asked.try_recv().is_err());
}
