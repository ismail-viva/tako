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
            .rows()
            .into_iter()
            .map(|r| r.id)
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
        app.tasks_selected(&m).unwrap().key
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

    // m: minimal asks takod for prompts, replies and summaries only.
    cx.simulate_keystrokes("m");
    cx.run_until_parked();
    let q = sent(&mut asked);
    assert_eq!(q.params.kinds, model::MINIMAL);
    assert!(!q.follow, "paused stays paused");
    answer(&view, cx, &q, Ok(result(&sample, &q.params)));
    assert_eq!(entries(&view, cx), ["e0", "e6", "e7"]);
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
        w.sel = w.rows().iter().position(|r| r.file.is_some()).unwrap();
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
