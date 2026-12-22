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
                            "cli_adapter_id": "c1",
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

    // l steps to the next avatar.
    cx.simulate_keystrokes("l");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert!(super::model::characters().contains(&p.fields["icon"].as_str().unwrap()));
    // Clicking one picks it.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let at = cx.debug_bounds("character-tako-fox").expect("fox").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(p.fields["icon"], "tako-fox");

    // The permission editor: space flips the switch on.
    cx.simulate_keystrokes("4 space");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(
        p.fields["permissions_json"],
        json!({"may_message_user": true})
    );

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
    // Name, then the role (← → step it) and the CLI.
    cx.simulate_keystrokes("l y r a tab tab right right tab right enter");
    let Request::Setup(SetupCall::CreateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent create");
    };
    assert_eq!(p.fields["code_name"], "lyra");
    assert_eq!(p.fields["role"], "reviewer");
    assert_eq!(p.fields["cli_adapter_id"], "c2");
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

    // C opens the colour form; what's typed there is what takod gets.
    cx.simulate_keystrokes("1 shift-c");
    view.update(cx, |app, _| {
        let form = app.agents_ui.form.as_mut().unwrap();
        assert_eq!(form.kind, FormKind::Color { id: "a1".into() });
        form.pick(Field::Color, "#12abe");
    });
    cx.simulate_keystrokes("f enter");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(p.fields["color"], "#12ABEF");
    tx.unbounded_send(Update::SetupDone(Ok("Saved Nova".into())))
        .unwrap();
    cx.run_until_parked();

    // Escape closes the rules form without asking takod.
    cx.simulate_keystrokes("3 e escape");
    view.read_with(cx, |app, _| assert!(app.agents_ui.form.is_none()));
    assert!(asked.try_recv().is_err());
}

/// Clicking an agent in the sidebar opens that agent, not the one shown before.
#[gpui::test]
fn the_sidebar_opens_the_clicked_agent(cx: &mut TestAppContext) {
    let (tx, rx) = unbounded();
    let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    let mut two = setup();
    let mut atlas = two.agents[0].clone();
    atlas["id"] = json!("a2");
    atlas["name"] = json!("Atlas");
    atlas["code_name"] = json!("atlas");
    two.agents.push(atlas);
    tx.unbounded_send(Update::Setup(Box::new(two))).unwrap();
    cx.run_until_parked();
    for id in ["a2", "a1", "a2"] {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let row = match id {
            "a1" => "side-agent-a1",
            _ => "side-agent-a2",
        };
        let at = cx.debug_bounds(row).expect("agent row").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        view.update(cx, |app, _| {
            assert!(app.on_agents());
            assert_eq!(app.agents_detail().unwrap().id, id);
        });
    }
}
