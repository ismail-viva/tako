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

    // d disables Nova once confirmed; ] allows one more live session; i steps to the next CLI.
    cx.simulate_keystrokes("d enter");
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
    // A click on the avatar opens the popup, a click there picks, and Escape closes it.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let at = cx.debug_bounds("agent-avatar").expect("avatar").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let at = cx.debug_bounds("character-tako-fox").expect("fox").center();
    cx.simulate_click(at, gpui::Modifiers::none());
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(p.fields["icon"], "tako-fox");
    cx.simulate_keystrokes("d escape");
    view.read_with(cx, |app, _| assert!(!app.avatar_open()));
    assert!(asked.try_recv().is_err(), "the popup takes every key");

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
        assert_eq!(form.kind, FormKind::Edit { id: "a1".into() });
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

/// A window on Agents with Nova in it, and what takod is asked.
fn open(
    cx: &mut TestAppContext,
) -> (
    gpui::Entity<TakoApp>,
    &mut gpui::VisualTestContext,
    futures::channel::mpsc::UnboundedReceiver<Request>,
) {
    let (tx, rx) = unbounded();
    let (control, asked) = Control::for_test();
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
    (view, cx, asked)
}

fn bounds(cx: &mut gpui::VisualTestContext, name: &'static str) -> gpui::Bounds<gpui::Pixels> {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.debug_bounds(name).expect(name)
}

/// Rules, Permissions and Work are reached while a form is open, by click and by key, and what
/// was typed stays.
#[gpui::test]
fn every_section_is_reached_while_editing(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    cx.simulate_keystrokes("e x");
    cx.simulate_resize(gpui::size(gpui::px(1400.0), gpui::px(1400.0)));
    for (i, name) in [
        (4, "agent-section-5"),
        (3, "agent-section-4"),
        (2, "agent-section-3"),
    ] {
        let at = bounds(cx, name).origin + gpui::point(gpui::px(20.0), gpui::px(5.0));
        cx.simulate_click(at, gpui::Modifiers::none());
        view.read_with(cx, |app, _| assert_eq!(app.agents_ui.section, i, "{name}"));
    }
    // Rules has the keys, digits too; Alt with a digit leaves it.
    cx.simulate_keystrokes("4 alt-4");
    view.read_with(cx, |app, _| {
        assert_eq!(app.agents_ui.section, 3);
        assert_eq!(app.agents_ui.form.as_ref().unwrap().get(Field::Rules), "4");
    });
    // Nothing types in Permissions: a letter goes nowhere, space flips the switch for Save.
    cx.simulate_keystrokes("z space 5 1 3");
    assert!(asked.try_recv().is_err(), "nothing is sent before Save");
    cx.simulate_keystrokes("enter");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(
        p.fields["permissions_json"],
        json!({"may_message_user": true})
    );
    assert_eq!(p.fields["instructions"], "4");
    assert_eq!(p.fields["name"], "Novax3", "Name has the keys again");
}

/// While editing, every change waits for Save: Cancel drops them all, and Save sends them.
#[gpui::test]
fn cancel_undoes_every_change(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    cx.simulate_resize(gpui::size(gpui::px(1400.0), gpui::px(1400.0)));
    let saved = view.update(cx, |app, _| app.agents_detail().unwrap());
    let change = |cx: &mut gpui::VisualTestContext| {
        cx.simulate_keystrokes("e x alt-4 space");
        for name in [
            "rank-more",
            "max_concurrent_sessions-more",
            "chip-Tester",
            "chip-codex",
            "swatch-teal",
        ] {
            let at = bounds(cx, name).center();
            cx.simulate_click(at, gpui::Modifiers::none());
        }
        cx.simulate_keystrokes("alt-p");
        let at = bounds(cx, "character-tako-fox").center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.simulate_keystrokes("escape");
    };
    change(cx);
    view.update(cx, |app, _| {
        let d = app.agents_shown().unwrap();
        assert_eq!(
            (d.role.as_str(), d.cli.as_str(), d.character.as_str()),
            ("tester", "codex", "tako-fox")
        );
        assert_eq!((d.rank, d.max_sessions), (3, 3));
        assert!(d.color.eq_ignore_ascii_case("#22B3A6") && d.flag("may_message_user"));
    });
    // Escape asks, since there is something to lose.
    cx.simulate_keystrokes("escape");
    view.update(cx, |app, _| assert!(app.agents_ui.form.is_some()));
    cx.simulate_keystrokes("enter");
    assert!(asked.try_recv().is_err(), "Cancel sends nothing");
    view.update(cx, |app, _| {
        assert!(app.agents_ui.form.is_none());
        assert_eq!(app.agents_shown().unwrap(), saved);
    });

    change(cx);
    cx.simulate_keystrokes("enter");
    let Request::Setup(SetupCall::UpdateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent update");
    };
    assert_eq!(
        serde_json::Value::Object(p.fields),
        json!({"name": "Novax", "title": null, "model": null, "model_economy": null,
               "model_performance": null, "extra_args": null,
               "instructions": null, "role": "tester", "rank": 3, "color": "#22B3A6",
               "icon": "tako-fox", "cli_adapter_id": "c2", "max_concurrent_sessions": 3,
               "permissions_json": {"may_message_user": true}})
    );
    assert!(asked.try_recv().is_err(), "one update");
}

/// The create screen sends its rules, permissions, avatar and numbers with the new agent.
#[gpui::test]
fn a_new_agent_is_made_whole(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    cx.simulate_resize(gpui::size(gpui::px(1400.0), gpui::px(1400.0)));
    cx.simulate_keystrokes("n l y r a alt-3 b e shift-enter o k alt-4 space alt-p l enter");
    let more = |cx: &mut gpui::VisualTestContext, name| {
        let at = bounds(cx, name).center();
        cx.simulate_click(at, gpui::Modifiers::none());
    };
    more(cx, "max_concurrent_sessions-more");
    assert!(asked.try_recv().is_err(), "nothing is sent before Create");
    let icon = view.update(cx, |app, _| {
        super::model::Detail::blank(app.agents_ui.form.as_ref().unwrap()).character
    });
    cx.simulate_keystrokes("enter");
    let Request::Setup(SetupCall::CreateAgent(p)) = asked.try_recv().unwrap() else {
        panic!("not an agent create");
    };
    assert_eq!(p.fields["name"], "lyra");
    assert_eq!(p.fields["instructions"], "be\nok");
    assert_eq!(
        p.fields["permissions_json"],
        json!({"may_message_user": true})
    );
    assert_eq!(p.fields["max_concurrent_sessions"], 3);
    assert_eq!(p.fields["icon"], json!(icon));
}

/// The cards of a row start and end at the same height, whichever has more in it.
#[gpui::test]
fn the_left_and_right_cards_line_up(cx: &mut TestAppContext) {
    let (_view, cx, _asked) = open(cx);
    for width in [1240.0, 1400.0, 1800.0] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(900.0)));
        for keys in ["escape", "e", "escape n"] {
            cx.simulate_keystrokes(keys);
            let [profile, model, rules, perms, work] = [
                "agent-section-1",
                "agent-section-2",
                "agent-section-3",
                "agent-section-4",
                "agent-section-5",
            ]
            .map(|name| bounds(cx, name));
            assert_eq!(profile.top(), model.top(), "{keys} at {width}");
            assert_eq!(profile.bottom(), model.bottom(), "{keys} at {width}");
            assert_eq!(rules.top(), perms.top(), "{keys} at {width}");
            assert_eq!(rules.bottom(), work.bottom(), "{keys} at {width}");
            assert_eq!(model.right(), work.right(), "{keys} at {width}");
            assert_eq!(profile.right(), rules.right(), "{keys} at {width}");
        }
        cx.simulate_keystrokes("escape");
    }
}

/// Clicking an agent in the sidebar opens that agent, not the one shown before.
#[gpui::test]
fn the_sidebar_opens_the_clicked_agent(cx: &mut TestAppContext) {
    let (tx, rx) = unbounded();
    let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts {
            projects: 1,
            ..Default::default()
        },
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

/// In a window 940 px wide the cards stand one under the other, each as wide as the page: beside
/// each other the right-hand ones were a letter wide.
#[gpui::test]
fn the_cards_stack_in_a_narrow_window(cx: &mut TestAppContext) {
    let (_view, cx, _asked) = open(cx);
    cx.simulate_resize(gpui::size(gpui::px(1_440.0), gpui::px(900.0)));
    let (profile, model) = (bounds(cx, "agent-section-1"), bounds(cx, "agent-section-2"));
    assert_eq!(profile.top(), model.top(), "side by side with room for it");
    for width in [940.0, 800.0] {
        cx.simulate_resize(gpui::size(gpui::px(width), gpui::px(700.0)));
        let first = bounds(cx, "agent-section-1");
        let mut last = first;
        for card in [
            "agent-section-2",
            "agent-section-3",
            "agent-section-4",
            "agent-section-5",
        ] {
            let b = bounds(cx, card);
            assert!(b.top() >= last.bottom(), "{card} is under the one before");
            assert_eq!(b.size.width, first.size.width, "{card}");
            assert!(b.right() <= gpui::px(width), "{card} ends in the window");
            last = b;
        }
        assert!(first.size.width > gpui::px(240.0), "{:?}", first.size.width);
    }
}
