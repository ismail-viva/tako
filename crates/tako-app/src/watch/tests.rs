#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, TestAppContext, VisualTestContext};
use tako_proto::transcript::{Item, QueryParams, QueryResult, SessionInfo};

use super::model::{self, LIMIT};
use super::*;
use crate::connection::{Request, WatchQuery};

fn info(id: &str, seq: u32, status: &str) -> SessionInfo {
    SessionInfo {
        id: id.into(),
        handle: "nova@SHOP-1.be".into(),
        seq,
        status: status.into(),
    }
}

/// The next Watch query the app sent.
fn sent(asked: &mut UnboundedReceiver<Request>) -> WatchQuery {
    loop {
        match asked.try_recv().expect("a request") {
            Request::Watch(Some(q)) => return q,
            Request::Watch(None) => panic!("stopped watching"),
            _ => {}
        }
    }
}

fn answer(
    view: &Entity<TakoApp>,
    cx: &mut VisualTestContext,
    q: &WatchQuery,
    result: Result<QueryResult, String>,
) {
    view.update(cx, |app, cx| app.watch_result(&q.params, result, cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn entries(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |app, _| {
        app.watch
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|r| r.id.clone())
            .collect()
    })
}

/// w on a task opens Watch mode: it asks takod for the task's sessions, shows the newest as a
/// tab and reads its entries; the filters, search and tabs ask again; Escape goes back.
#[gpui::test]
fn a_finished_sessions_transcript_is_browsable(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(60, cx);
    let key = view.read_with(cx, |app, _| {
        let m = app.tasks_model().unwrap();
        app.tasks_selected(&m).unwrap().key.clone()
    });
    cx.simulate_keystrokes("w");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert_eq!(q.params.task.as_deref(), Some(key.as_str()));
    assert!(view.read_with(cx, |app, _| app.on_watch() && !app.on_terminal()));
    answer(
        &view,
        cx,
        &q,
        Ok(QueryResult {
            entries: Vec::new(),
            sessions: vec![info("s1", 1, "crashed"), info("s2", 2, "completed")],
        }),
    );
    // The newest session's entries, with the bodies.
    let q = sent(&mut asked);
    assert_eq!(q.params.session.as_deref(), Some("s2"));
    assert_eq!(q.params.limit, Some(LIMIT));
    assert!(q.params.bodies && q.follow);
    let mut sample = model::tests::sample();
    for e in &mut sample {
        e.session = "s2".into();
    }
    answer(
        &view,
        cx,
        &q,
        Ok(QueryResult {
            entries: sample.clone(),
            sessions: vec![info("s2", 2, "completed")],
        }),
    );
    assert_eq!(entries(&view, cx).len(), 8);
    // Following keeps the newest selected; k reads back and pauses.
    view.read_with(cx, |app, _| {
        let w = app.watch.as_ref().unwrap();
        assert_eq!(w.sel, 7);
        assert_eq!(w.session().unwrap().status, "completed");
    });
    cx.simulate_keystrokes("k k k k");
    view.read_with(cx, |app, _| {
        let w = app.watch.as_ref().unwrap();
        assert_eq!(w.sel, 3);
        assert!(!w.follow);
    });
    // enter shows the edit's body, and again folds it.
    cx.simulate_keystrokes("enter");
    assert!(view.read_with(cx, |app, _| app.watch.as_ref().unwrap().open.contains("e3")));
    cx.update(|window, cx| window.draw(cx).clear(cx));
    cx.simulate_keystrokes("enter");
    assert!(view.read_with(cx, |app, _| app.watch.as_ref().unwrap().open.is_empty()));

    // m: minimal still asks for every kind, and folds the work into strips here.
    cx.simulate_keystrokes("m");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert!(q.params.kinds.is_empty());
    assert!(!q.follow, "paused stays paused");
    answer(&view, cx, &q, Ok(result(&sample, &q.params)));
    assert_eq!(entries(&view, cx), ["e0", "strip:e1", "e6", "e7"]);
    cx.simulate_keystrokes("m");
    cx.run_until_parked();
    let q = sent(&mut asked);
    answer(&view, cx, &q, Ok(result(&sample, &q.params)));

    // f cycles kinds: messages, tool calls, then edits only.
    cx.simulate_keystrokes("f f f");
    cx.run_until_parked();
    let mut q = sent(&mut asked);
    while let Ok(Request::Watch(Some(next))) = asked.try_recv() {
        q = next;
    }
    assert_eq!(q.params.kinds, ["tool_call"]);
    answer(&view, cx, &q, Ok(result(&sample, &q.params)));
    assert_eq!(entries(&view, cx), ["e3"]);
    cx.simulate_keystrokes("f f f");
    cx.run_until_parked();
    let mut q = sent(&mut asked);
    while let Ok(Request::Watch(Some(next))) = asked.try_recv() {
        q = next;
    }
    assert!(q.params.kinds.is_empty(), "back to every kind");

    // t and p cycle the tools and files the tab has.
    cx.simulate_keystrokes("t");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert_eq!(q.params.tool.as_deref(), Some("Bash"));
    cx.simulate_keystrokes("p");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert_eq!(q.params.path.as_deref(), Some("src/export.rs"));
    // An older answer is dropped.
    view.update(cx, |app, cx| {
        app.watch_result(&QueryParams::default(), Err("stale".into()), cx);
    });
    assert!(view.read_with(cx, |app, _| app.watch.as_ref().unwrap().error.is_none()));

    // / searches in takod, one query per key; Escape clears it.
    cx.simulate_keystrokes("/ c o");
    cx.run_until_parked();
    let mut last = None;
    while let Ok(Request::Watch(Some(next))) = asked.try_recv() {
        last = Some(next);
    }
    assert_eq!(
        last.unwrap().params.search.as_deref(),
        Some("\"co\"*"),
        "typed words are prefix searches"
    );
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert_eq!(q.params.search, None);
    view.read_with(cx, |app, _| assert!(!app.watch.as_ref().unwrap().typing));

    // l and h go round the session tabs, as g t does.
    for (key, id) in [("l", "s1"), ("l", "s2"), ("h", "s1"), ("h", "s2")] {
        cx.simulate_keystrokes(key);
        cx.run_until_parked();
        let q = sent(&mut asked);
        assert_eq!(q.params.session.as_deref(), Some(id), "{key}");
    }
    // g t: the other session's tab.
    cx.simulate_keystrokes("g t");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert_eq!(q.params.session.as_deref(), Some("s1"));
    assert_eq!(q.params.tool, None, "a new tab starts with every tool");

    // o on an entry whose worktree is gone says so; the transcript still shows it.
    answer(&view, cx, &q, Ok(result(&gone_file(), &q.params)));
    view.update(cx, |app, _| {
        let w = app.watch.as_mut().unwrap();
        w.sel = w.rows.iter().position(|r| r.file.is_some()).unwrap();
    });
    cx.simulate_keystrokes("o");
    let toast = view.read_with(cx, |app, _| app.toast.clone().unwrap());
    assert!(toast.contains("is gone"), "{toast}");

    // Escape goes back to Tasks and stops the query.
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    let mut stopped = false;
    while let Ok(r) = asked.try_recv() {
        stopped |= r == Request::Watch(None);
    }
    assert!(stopped);
    view.read_with(cx, |app, _| {
        assert!(app.watch.is_none());
        assert_eq!(app.shell.destination, crate::shell::nav::Destination::Tasks);
    });
}

/// A long transcript scrolls under j and k, with the selection on what shows; new entries leave
/// a paused page where it is and move a followed one to its end; the wheel pauses following.
#[gpui::test]
fn j_and_k_scroll_the_page(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(60, cx);
    // Scrolls land at once: tests have no frames to spread them over.
    view.update(cx, |app, cx| {
        app.prefs.reduce_motion = true;
        let (id, handle) = ("s1".into(), "nova@SHOP-1.be".into());
        app.open_watch(Target::Session { id, handle }, Vec::new(), cx);
    });
    let q = sent(&mut asked);
    let mut all: Vec<Item> = (0..60)
        .map(|i| {
            let kind = ["user_input", "assistant_text", "thinking", "error"][i as usize % 4];
            Item {
                body: Some("One line of it.\n\n".repeat(5)),
                ..model::tests::item(i, kind, "x")
            }
        })
        .collect();
    let reply = |entries: &[Item]| {
        Ok(QueryResult {
            entries: entries.to_vec(),
            sessions: Vec::new(),
        })
    };
    let at = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            let w = app.watch.as_ref().unwrap();
            let top = w.list.logical_scroll_top();
            // The selected row is one that shows.
            let b = w.list.bounds_for_item(w.sel).expect("in view");
            assert!(b.intersects(&w.list.viewport_bounds()), "row {}", w.sel);
            (w.sel, (top.item_ix, f32::from(top.offset_in_item)))
        })
    };
    answer(&view, cx, &q, reply(&all));
    let end = at(&view, cx);
    assert_eq!(end.0, 59);
    assert!(end.1.0 > 50, "it opens at the end: {end:?}");

    // k scrolls up a little each time, whatever the entries' heights.
    let mut before = end.1;
    for _ in 0..30 {
        cx.simulate_keystrokes("k");
        let (_, top) = at(&view, cx);
        assert!(top < before, "{top:?} is above {before:?}");
        before = top;
    }
    // Paused: new entries leave the page and the selection alone.
    let paused = at(&view, cx);
    all.push(model::tests::item(60, "assistant_text", "new"));
    answer(&view, cx, &q, reply(&all));
    assert_eq!(at(&view, cx), paused);
    // The oldest leaving the 1,000 moves every row up by one, not what shows.
    all.remove(0);
    answer(&view, cx, &q, reply(&all));
    let (sel, top) = at(&view, cx);
    assert_eq!(
        (sel + 1, top.0 + 1, top.1),
        (paused.0, paused.1.0, paused.1.1)
    );
    // j comes back down to the last entry, then goes to the first, at the top.
    let mut last = at(&view, cx);
    for _ in 0..80 {
        cx.simulate_keystrokes("j");
        let now = at(&view, cx);
        if now.0 < last.0 {
            assert_eq!(now, (0, (0, 0.0)));
            break;
        }
        last = now;
    }
    assert_eq!(last.0, 59);
    // From the first entry k goes to the last.
    cx.simulate_keystrokes("k");
    assert_eq!(at(&view, cx), last);
    // 0 and $ go straight to either end.
    cx.simulate_keystrokes("0");
    assert_eq!(at(&view, cx), (0, (0, 0.0)));
    cx.simulate_keystrokes("$");
    assert_eq!(at(&view, cx), last);

    // F follows again: the next entry shows. The wheel then pauses it, as k does.
    cx.simulate_keystrokes("shift-f");
    cx.run_until_parked();
    all.push(model::tests::item(61, "assistant_text", "newer"));
    let q = sent(&mut asked);
    answer(&view, cx, &q, reply(&all));
    assert_eq!(at(&view, cx).0, 60);
    let middle = view.read_with(cx, |app, _| {
        app.watch.as_ref().unwrap().list.viewport_bounds().center()
    });
    cx.simulate_event(gpui::ScrollEvent {
        position: middle,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(300.0))),
        ..Default::default()
    });
    view.read_with(cx, |app, _| assert!(!app.watch.as_ref().unwrap().follow));
}

/// Everything the keys do in Watch mode a click does too: following, the view, each filter's
/// list, the search field, the entry's buttons and the ways out.
#[gpui::test]
fn every_control_takes_the_mouse(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(60, cx);
    view.update(cx, |app, cx| {
        let (id, handle) = ("s1".into(), "nova@SHOP-1.be".into());
        app.open_watch(Target::Session { id, handle }, Vec::new(), cx);
        app.watch.as_mut().unwrap().sessions = vec![info("s1", 1, "closed"), info("s2", 2, "idle")];
    });
    let sample = model::tests::sample();
    let q = sent(&mut asked);
    answer(&view, cx, &q, Ok(result(&sample, &q.params)));
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let at = cx.debug_bounds(id).expect(id).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        cx.run_until_parked();
    };
    // What the click asked takod for, answered.
    let asks = |cx: &mut VisualTestContext, asked: &mut UnboundedReceiver<Request>| {
        let q = sent(asked);
        answer(&view, cx, &q, Ok(result(&sample, &q.params)));
        q
    };
    macro_rules! watch {
        ($f:expr) => {
            view.read_with(cx, |app, _| {
                let f: fn(&WatchState) -> _ = $f;
                f(app.watch.as_ref().unwrap())
            })
        };
    }

    click(cx, "watch-follow");
    assert!(!asks(cx, &mut asked).follow);
    click(cx, "watch-follow");
    assert!(asks(cx, &mut asked).follow);

    click(cx, "watch-view-1");
    assert!(asks(cx, &mut asked).params.kinds.is_empty());
    click(cx, "watch-view-0");
    assert!(asks(cx, &mut asked).params.kinds.is_empty());

    // A filter's list: a pick narrows, the first row is every value again.
    click(cx, "watch-kinds");
    assert_eq!(watch!(|w| w.menu), Some(bar::Pick::Kind));
    click(cx, "watch-option-3");
    asks(cx, &mut asked);
    assert_eq!(watch!(|w| w.filters.group), Some(model::Group::Edit));
    assert_eq!(watch!(|w| w.menu), None);
    assert_eq!(entries(&view, cx), ["e3"]);
    click(cx, "watch-kinds");
    click(cx, "watch-option-0");
    asks(cx, &mut asked);
    assert_eq!(watch!(|w| w.filters.group), None);
    click(cx, "watch-tool");
    click(cx, "watch-option-1");
    let q = asks(cx, &mut asked);
    assert_eq!(q.params.tool.as_deref(), Some("Bash"));
    click(cx, "watch-file");
    click(cx, "watch-option-1");
    let q = asks(cx, &mut asked);
    assert_eq!(q.params.path.as_deref(), Some("src/export.rs"));
    click(cx, "watch-clear");
    let q = asks(cx, &mut asked);
    assert_eq!((q.params.tool, q.params.path), (None, None));

    // A press beside the list, or Escape, only closes it.
    click(cx, "watch-kinds");
    click(cx, "watch-follow");
    assert_eq!(watch!(|w| (w.menu, w.follow)), (None, true));
    click(cx, "watch-tool");
    cx.simulate_keystrokes("escape");
    assert_eq!(watch!(|w| w.menu), None);
    assert!(view.read_with(cx, |app, _| app.on_watch()));

    // The search field takes the keys on a click, and its cross clears it.
    click(cx, "watch-search");
    cx.simulate_keystrokes("c o");
    cx.run_until_parked();
    while asked.try_recv().is_ok() {}
    assert_eq!(watch!(|w| w.filters.search.clone()), "co");
    click(cx, "watch-search-clear");
    let q = asks(cx, &mut asked);
    assert_eq!(q.params.search, None);
    assert!(!watch!(|w| w.typing));

    // The selected entry's buttons.
    view.update(cx, |app, _| {
        let w = app.watch.as_mut().unwrap();
        w.sel = w.rows.iter().position(|r| r.id == "e3").unwrap();
    });
    click(cx, "watch-fold");
    assert!(watch!(|w| w.open.contains("e3")));
    click(cx, "watch-fold");
    assert!(watch!(|w| w.open.is_empty()));
    click(cx, "watch-copy");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert!(copied.is_some_and(|t| !t.is_empty()));
    click(cx, "watch-open-file");
    let q = asks(cx, &mut asked);
    assert_eq!(q.params.path.as_deref(), Some("src/export.rs"));

    click(cx, "watch-next-tab");
    let q = asks(cx, &mut asked);
    assert_eq!(q.params.session.as_deref(), Some("s2"));

    // Out: to the session's terminal, or back to where it opened from.
    click(cx, "watch-terminals");
    assert!(view.read_with(cx, |app, _| app.on_terminal()));
    view.update(cx, |app, cx| {
        app.go(Destination::Tasks, cx);
        let (id, handle) = ("s1".into(), "nova@SHOP-1.be".into());
        app.open_watch(Target::Session { id, handle }, Vec::new(), cx);
    });
    let q = loop {
        if let Ok(Request::Watch(Some(q))) = asked.try_recv() {
            break q;
        }
    };
    answer(&view, cx, &q, Ok(result(&sample, &q.params)));
    click(cx, "watch-back");
    view.read_with(cx, |app, _| {
        assert!(app.watch.is_none());
        assert_eq!(app.shell.destination, Destination::Tasks);
    });
}

/// takod's refusal shows, and a task with no sessions says so.
#[gpui::test]
fn errors_and_empty_tasks_show(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(60, cx);
    cx.simulate_keystrokes("w");
    cx.run_until_parked();
    let q = sent(&mut asked);
    answer(
        &view,
        cx,
        &q,
        Ok(QueryResult {
            entries: Vec::new(),
            sessions: Vec::new(),
        }),
    );
    view.read_with(cx, |app, _| {
        let w = app.watch.as_ref().unwrap();
        assert!(w.loaded && w.session().is_none());
    });
    view.update(cx, |app, cx| {
        app.open_watch(
            Target::Session {
                id: "s9".into(),
                handle: "vega@SHOP-2.be".into(),
            },
            Vec::new(),
            cx,
        );
    });
    let q = sent(&mut asked);
    answer(&view, cx, &q, Err("no session s9".into()));
    view.read_with(cx, |app, _| {
        let w = app.watch.as_ref().unwrap();
        assert_eq!(w.error.as_deref(), Some("no session s9"));
        assert_eq!(w.from, crate::shell::nav::Destination::Tasks);
    });
    // w goes to the session's terminal pane.
    cx.simulate_keystrokes("w");
    view.read_with(cx, |app, _| {
        assert!(app.watch.is_none());
        assert!(app.on_terminal());
        assert_eq!(app.sessions.cur().unwrap().session, "s9");
    });
}

/// What takod would answer: `entries` under the query's kinds, tool and path.
fn result(entries: &[Item], p: &QueryParams) -> QueryResult {
    QueryResult {
        entries: entries
            .iter()
            .filter(|e| p.kinds.is_empty() || p.kinds.contains(&e.kind))
            .filter(|e| p.tool.is_none() || e.tool_name == p.tool)
            .filter(|e| {
                p.path
                    .as_ref()
                    .is_none_or(|x| e.file_path.as_ref().is_some_and(|f| f.starts_with(x)))
            })
            .cloned()
            .collect(),
        sessions: Vec::new(),
    }
}

fn gone_file() -> Vec<Item> {
    let mut e = model::tests::sample();
    e.truncate(4);
    for i in &mut e {
        i.session = "s1".into();
        if i.file_path.is_some() {
            // Absolute on every OS, and never created.
            let gone = std::env::temp_dir().join("tako-gone-worktree/src/export.rs");
            i.file_path = Some(gone.to_string_lossy().into_owned());
        }
    }
    e
}

/// Watch mode shows over the Sessions screen, but the status bar lists its own keys, not that
/// screen's.
#[gpui::test]
fn the_status_bar_lists_watch_modes_own_keys(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
    view.update(cx, |app, cx| {
        app.open_watch(
            Target::Session {
                id: "s1".into(),
                handle: "nova@SHOP-1.be".into(),
            },
            Vec::new(),
            cx,
        );
    });
    let q = sent(&mut asked);
    let result = QueryResult {
        entries: Vec::new(),
        sessions: vec![info("s1", 1, "running")],
    };
    answer(&view, cx, &q, Ok(result));
    view.read_with(cx, |app, _| {
        assert!(app.on_watch());
        let hints = crate::shell::status_bar::hints(app);
        assert!(hints.contains(&("w", "terminals")), "{hints:?}");
        assert!(
            !hints.iter().any(|(_, what)| *what == "attach or detach"),
            "the Sessions screen's keys don't work here"
        );
    });
}
