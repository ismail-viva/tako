#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    Entity, Modifiers, MouseDownEvent, MouseUpEvent, Pixels, Point, TestAppContext,
    VisualTestContext,
};
use serde_json::{Value, json};

use super::*;
use crate::connection::Request;
use crate::store::{Finder, SessionRow, Setup, Update, WorkRows};

fn at(cx: &mut VisualTestContext, selector: &str) -> Point<Pixels> {
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let name: &'static str = Box::leak(selector.to_owned().into_boxed_str());
    cx.debug_bounds(name)
        .unwrap_or_else(|| panic!("{selector} isn't on screen"))
        .center()
}

fn press(cx: &mut VisualTestContext, position: Point<Pixels>, click_count: usize) {
    cx.simulate_event(MouseDownEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count,
        first_mouse: false,
    });
    cx.simulate_event(MouseUpEvent {
        button: MouseButton::Left,
        position,
        modifiers: Modifiers::default(),
        click_count,
    });
    cx.run_until_parked();
}

fn click(cx: &mut VisualTestContext, selector: &str) {
    let p = at(cx, selector);
    press(cx, p, 1);
}

fn double_click(cx: &mut VisualTestContext, selector: &str) {
    let p = at(cx, selector);
    press(cx, p, 1);
    press(cx, p, 2);
}

/// The detail the app asked for, if any.
fn opened(asked: &mut UnboundedReceiver<Request>) -> Option<String> {
    let mut last = None;
    while let Ok(r) = asked.try_recv() {
        if let Request::OpenDetail(Some(key)) = r {
            last = Some(key);
        }
    }
    last
}

fn session(id: &str, seq: u32, status: &str) -> Value {
    json!({"id": id, "agent_id": "A1", "task_id": "T1", "seq": seq, "status": status,
           "handle": "nova@SHOP-1.be", "created_at": seq})
}

/// takod's sessions: `rows`, of which those that aren't closed are open.
fn sessions(view: &Entity<TakoApp>, cx: &mut VisualTestContext, rows: Vec<Value>, key: &str) {
    let text = |v: &Value, k: &str| v[k].as_str().unwrap().to_owned();
    let open = rows
        .iter()
        .filter(|r| r["status"] != "closed")
        .map(|r| SessionRow {
            id: text(r, "id"),
            handle: text(r, "handle"),
            status: text(r, "status"),
            task_key: key.to_owned(),
            agent: "Nova".into(),
            ..SessionRow::default()
        })
        .collect();
    view.update(cx, |app, cx| {
        app.store.apply(Update::Setup(Box::new(Setup {
            agents: vec![json!({"id": "A1", "name": "Nova", "code_name": "nova", "role": "dev"})],
            ..Setup::default()
        })));
        app.store.apply(Update::Finder(Finder {
            rows: open,
            ..Finder::default()
        }));
        app.sessions_sync(cx);
        app.store.apply(Update::Work(Box::new(WorkRows {
            sessions: rows,
            tasks: vec![json!({"id": "T1", "key": key})],
        })));
        cx.notify();
    });
    cx.run_until_parked();
}

fn first_key(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |app, _| {
        let m = app.tasks_model().unwrap();
        app.tasks_selected(&m).unwrap().key.clone()
    })
}

/// A click on a card or a list row selects the task; the second opens its detail.
#[gpui::test]
fn a_task_opens_on_the_second_click(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
    let other = view.read_with(cx, |app, _| {
        app.tasks_model().unwrap().columns[2].cards[0].key.clone()
    });
    assert_ne!(first_key(&view, cx), other);
    click(cx, &format!("card-{other}"));
    assert_eq!(first_key(&view, cx), other, "selected");
    assert_eq!(opened(&mut asked), None, "not opened yet");
    double_click(cx, &format!("card-{other}"));
    assert_eq!(opened(&mut asked).as_deref(), Some(other.as_str()));
    assert!(view.read_with(cx, |app, _| app.on_detail()));

    view.update(cx, |app, cx| {
        app.close_detail(cx);
        app.tasks_toggle_view(cx);
    });
    cx.simulate_keystrokes("j");
    let key = first_key(&view, cx);
    double_click(cx, &format!("row-{key}"));
    assert_eq!(opened(&mut asked).as_deref(), Some(key.as_str()));
}

/// An agent on a card is its own reference: it opens the agent's session, not the task. Enter
/// opens the selected one, and any other key drops the selection.
#[gpui::test]
fn an_agent_opens_its_session(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
    let key = first_key(&view, cx);
    let id = view.update(cx, |app, _| {
        let board = app.store.board.as_mut().unwrap();
        board.seq += 1;
        let t = board.tasks.iter_mut().find(|t| t.key == key).unwrap();
        t.agents = vec!["Nova".into()];
        t.id.clone()
    });
    sessions(&view, cx, vec![session("s1", 1, "running")], &key);
    let avatar = format!("card-agent-{id}-Nova");
    click(cx, &avatar);
    assert!(view.read_with(cx, |app, _| app.picked.is_some() && app.on_tasks()));
    cx.simulate_keystrokes("j");
    assert!(view.read_with(cx, |app, _| app.picked.is_none()));

    double_click(cx, &avatar);
    view.read_with(cx, |app, _| {
        assert!(app.on_terminal() && app.detail.is_none());
        assert_eq!(app.sessions.cur().unwrap().session, "s1");
    });
    assert_eq!(opened(&mut asked), None);

    view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
    click(cx, &avatar);
    cx.simulate_keystrokes("enter");
    assert!(view.read_with(cx, |app, _| app.on_terminal()));
}

/// The tasks a task depends on open from its detail.
#[gpui::test]
fn a_dependency_opens_from_the_detail(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(5, cx);
    let d = crate::detail::model::tests::full();
    let dep = d.depends_on[0].key.clone();
    view.update(cx, |app, cx| {
        app.open_detail(d.task.key.clone(), cx);
        app.store.apply(Update::Detail(Ok(Box::new(d))));
    });
    assert_ne!(opened(&mut asked).as_deref(), Some(dep.as_str()));
    let link = format!("dep-Depends on-{dep}");
    click(cx, &link);
    assert_eq!(opened(&mut asked), None);
    double_click(cx, &link);
    assert_eq!(opened(&mut asked).as_deref(), Some(dep.as_str()));
}

/// A session whose conversation was cleared: the pane goes on in the new session and shows both
/// as tabs; the earlier one opens what it did there, and the current one's tab goes back.
#[gpui::test]
fn earlier_sessions_are_tabs_of_the_current_one(cx: &mut TestAppContext) {
    let (view, cx, _asked) = crate::tasks::tests::open(5, cx);
    sessions(&view, cx, vec![session("s1", 1, "running")], "SHOP-1");
    view.update(cx, |app, cx| app.open_agent("Nova", Some("SHOP-1"), cx));
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert!(
        cx.debug_bounds("pane-0-tab-s1").is_none(),
        "one session needs no tabs"
    );

    let both = vec![session("s1", 1, "closed"), session("s2", 2, "running")];
    sessions(&view, cx, both, "SHOP-1");
    view.read_with(cx, |app, _| {
        assert_eq!(app.sessions.cur().unwrap().session, "s2", "the current one");
    });
    click(cx, "pane-0-tab-s1");
    view.read_with(cx, |app, _| {
        assert_eq!(app.sessions.panes.len(), 1, "in the same pane");
        assert_eq!(app.wref().unwrap().session().unwrap().id, "s1");
    });
    click(cx, "pane-0-tab-s2");
    view.read_with(cx, |app, _| {
        assert!(app.wref().is_none(), "back in the terminal");
        assert_eq!(app.sessions.panes.len(), 1);
        assert_eq!(app.sessions.cur().unwrap().session, "s2");
    });

    // Watched, its tabs only change what the page reads.
    cx.simulate_keystrokes("w");
    for id in ["s1", "s2"] {
        let tab = if id == "s1" {
            "pane-0-tab-s1"
        } else {
            "pane-0-tab-s2"
        };
        click(cx, tab);
        let on = view.read_with(cx, |app, _| {
            app.wref().unwrap().session().unwrap().id.clone()
        });
        assert_eq!(on, id);
    }

    // All closed: the agent opens at what its newest session did.
    view.update(cx, |app, _| app.sessions.panes.clear());
    let closed = vec![session("s1", 1, "closed"), session("s2", 2, "closed")];
    sessions(&view, cx, closed, "SHOP-1");
    view.update(cx, |app, cx| app.open_agent("Nova", None, cx));
    view.read_with(cx, |app, _| {
        let w = app.wref().unwrap();
        assert_eq!(
            (w.session().unwrap().id.as_str(), w.sessions.len()),
            ("s2", 2)
        );
    });
}

/// A page that follows its session goes on in the next one when its conversation is cleared; one
/// that is being read stays on what is read.
#[gpui::test]
fn watch_follows_a_cleared_session(cx: &mut TestAppContext) {
    let (view, cx, _asked) = crate::tasks::tests::open(5, cx);
    let both = vec![session("s1", 1, "closed"), session("s2", 2, "running")];
    for (follows, want) in [(true, "s2"), (false, "s1")] {
        view.update(cx, |app, _| {
            app.sessions.panes.clear();
            app.sessions.reads.clear();
        });
        sessions(&view, cx, vec![session("s1", 1, "running")], "SHOP-1");
        let picked = [("s1".to_owned(), "nova@SHOP-1.be".to_owned())];
        view.update(cx, |app, cx| app.watch_sessions(&picked, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.update(cx, |app, _| {
            let w = app.wmut().unwrap();
            w.loaded = true;
            if !follows {
                w.follow = false;
            }
        });
        if follows {
            view.update(cx, |app, cx| app.watch_latest(cx));
        }
        sessions(&view, cx, both.clone(), "SHOP-1");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.sessions.cur().unwrap().session,
                "s2",
                "the pane goes on"
            );
            assert_eq!(app.wref().unwrap().session().unwrap().id, want);
        });
    }
}
