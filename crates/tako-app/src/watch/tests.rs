#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, TestAppContext, VisualTestContext};
use tako_proto::transcript::{Item, QueryParams, QueryResult, SessionInfo};

use super::model::{self, Kind, Kinds, LIMIT};
use super::*;
use crate::connection::Request;
use crate::store::SessionRow;

/// The queries the app asked for last, if it asked again.
fn asks(asked: &mut UnboundedReceiver<Request>) -> Option<Vec<QueryParams>> {
    let mut last = None;
    while let Ok(r) = asked.try_recv() {
        if let Request::PaneWatch(q) = r {
            last = Some(q);
        }
    }
    last
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn row(id: &str, handle: &str, status: &str) -> SessionRow {
    SessionRow {
        id: id.into(),
        handle: handle.into(),
        status: status.into(),
        ..SessionRow::default()
    }
}

/// The Sessions screen with a page for each of `sessions` (id, status), the first focused.
fn pages<'a>(
    sessions: &[(&str, &str)],
    cx: &'a mut TestAppContext,
) -> (
    Entity<TakoApp>,
    &'a mut VisualTestContext,
    UnboundedReceiver<Request>,
) {
    let (view, cx, asked) = crate::tasks::tests::open(3, cx);
    view.update(cx, |app, cx| {
        // Scrolls land at once: tests have no frames to spread them over.
        app.prefs.reduce_motion = true;
        app.store.finder.rows = sessions
            .iter()
            .map(|(id, status)| row(id, &format!("agent-{id}@SHOP-1.be"), status))
            .collect();
        let picked: Vec<_> = sessions
            .iter()
            .map(|(id, _)| ((*id).to_owned(), format!("agent-{id}@SHOP-1.be")))
            .collect();
        app.watch_sessions(&picked, cx);
    });
    draw(cx);
    (view, cx, asked)
}

/// Answers the query of the page of `session`, whichever of its agent's it reads.
fn answer(view: &Entity<TakoApp>, cx: &mut VisualTestContext, pane: &str, entries: &[Item]) {
    let q = view.read_with(cx, |app, _| {
        app.sessions.reads[pane].pending.clone().expect("a query")
    });
    let result = QueryResult {
        entries: entries.to_vec(),
        sessions: Vec::new(),
    };
    view.update(cx, |app, cx| app.watch_result(&q, Ok(result), cx));
    draw(cx);
}

fn ids(view: &Entity<TakoApp>, cx: &VisualTestContext) -> Vec<String> {
    view.read_with(cx, |app, _| {
        let w = app.wref().expect("a page");
        w.rows.iter().map(|r| r.id.clone()).collect()
    })
}

macro_rules! page {
    ($view:expr, $cx:expr, $f:expr) => {
        $view.read_with($cx, |app, _| {
            let f: fn(&WatchState) -> _ = $f;
            f(app.wref().expect("a page"))
        })
    };
}

fn long() -> Vec<Item> {
    (0..60)
        .map(|i| {
            let kind = ["user_input", "assistant_text", "summary"][i as usize % 3];
            Item {
                body: Some("One line of it.\n\n".repeat(5)),
                ..model::tests::item(i, kind, "x")
            }
        })
        .collect()
}

/// `g g` and `0` do the same on every page, whether its agent runs or is over: the first entry,
/// in the same pane. `G` and `$` go to the newest.
#[gpui::test]
fn g_g_is_0_on_every_session(cx: &mut TestAppContext) {
    let (view, cx, _asked) = pages(&[("s1", "running"), ("s2", "completed")], cx);
    for (i, id) in ["s1", "s2"].into_iter().enumerate() {
        view.update(cx, |app, _| app.focus_pane(i));
        draw(cx);
        answer(&view, cx, id, &long());
        let at = |cx: &mut VisualTestContext| {
            draw(cx);
            view.read_with(cx, |app, _| {
                assert!(app.on_terminal() && app.sessions.panes.len() == 2, "{id}");
                assert!(app.sessions.panes.iter().all(|p| p.page), "{id}");
                let w = app.wref().expect("a page");
                let top = w.list.logical_scroll_top();
                (w.sel, top.item_ix, f32::from(top.offset_in_item), w.follow)
            })
        };
        let end = at(cx);
        assert_eq!((end.0, end.3), (59, true), "{id} opens at its end");
        for (first, last) in [("0", "$"), ("g g", "shift-g"), ("home", "end")] {
            // The arrows and Home are the Mac preset's.
            if first == "home" {
                view.update(cx, |app, cx| {
                    app.set_keymap(crate::keys::bindings::Keymap::builtin("mac"), cx);
                });
            }
            cx.simulate_keystrokes(first);
            assert_eq!(at(cx), (0, 0, 0.0, false), "{id}: {first}");
            cx.simulate_keystrokes(last);
            assert_eq!(at(cx), end, "{id}: {last}");
        }
        view.update(cx, |app, cx| {
            app.set_keymap(crate::keys::bindings::Keymap::builtin("vim"), cx);
        });
    }
    // The other page stayed where it was, and g then another key is that key.
    cx.simulate_keystrokes("0 g j");
    assert_eq!(page!(view, cx, |w| w.sel), 1);
    // With the keys on the buttons over the panes, g g scrolls what the pane shows too.
    cx.simulate_keystrokes("$");
    view.update(cx, |app, cx| app.sessions_jump(cx));
    cx.simulate_keystrokes("g g");
    draw(cx);
    assert_eq!(page!(view, cx, |w| w.sel), 0);
}

/// A page starts with the conversation, and `f` picks what shows: j/k move, Space picks, Enter
/// applies, Escape leaves it as it was. The mouse does the same.
#[gpui::test]
fn f_picks_which_kinds_show(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = pages(&[("s1", "running"), ("s2", "running")], cx);
    let first = asks(&mut asked).expect("the pages' queries");
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].limit, Some(LIMIT));
    assert!(first[0].bodies && first[0].kinds.is_empty());
    answer(&view, cx, "s1", &model::tests::sample());
    let start = ["e0", "strip:e1", "e6", "e7"];
    assert_eq!(ids(&view, cx), start);

    // Nothing changes until Enter; other keys don't reach the screen.
    cx.simulate_keystrokes("f");
    draw(cx);
    assert!(cx.debug_bounds("watch-menu").is_some());
    let on = |k: Kind| page!(view, cx, |w| w.menu.unwrap().picked).has(k);
    assert!(on(Kind::Prompt) && on(Kind::Output) && on(Kind::Summary));
    assert!(!on(Kind::Tool) && !on(Kind::Result));
    cx.simulate_keystrokes("j j j j space w space j space");
    assert_eq!(ids(&view, cx), start);
    // Tool calls went on and off again; edits are on.
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(
        ids(&view, cx),
        ["e0", "strip:e1", "e3", "strip:e4", "e6", "e7"]
    );
    assert!(page!(view, cx, |w| w.menu.is_none()));
    assert_eq!(
        asks(&mut asked),
        None,
        "what is here is only laid out again"
    );
    view.read_with(cx, |app, _| {
        assert_eq!(app.sessions.reads["s2"].filters.kinds, Kinds::default());
        assert!(app.sessions.panes.iter().all(|p| p.page));
    });

    // Escape: as it was. With nothing picked, Enter waits.
    let picked = page!(view, cx, |w| w.filters.kinds);
    cx.simulate_keystrokes("f * * enter");
    assert!(page!(view, cx, |w| w.menu.is_some()));
    cx.simulate_keystrokes("escape");
    assert_eq!(page!(view, cx, |w| w.filters.kinds), picked);
    assert!(page!(view, cx, |w| w.menu.is_none()));

    // The mouse: the bar's filter opens it, a row picks, Apply applies, a press beside closes.
    let click = |cx: &mut VisualTestContext, id: &'static str| {
        draw(cx);
        let at = cx.debug_bounds(id).expect(id).center();
        cx.simulate_click(at, gpui::Modifiers::none());
        draw(cx);
    };
    click(cx, "page-filter-s1");
    click(cx, "watch-menu-default");
    click(cx, "watch-kind-6");
    click(cx, "watch-menu-apply");
    let kinds = page!(view, cx, |w| w.filters.kinds);
    assert!(kinds.has(Kind::Command) && kinds.has(Kind::Prompt) && !kinds.has(Kind::Edit));
    click(cx, "page-filter-s1");
    cx.simulate_click(gpui::point(px(2.0), px(2.0)), gpui::Modifiers::none());
    draw(cx);
    assert!(page!(view, cx, |w| w.menu.is_none()));

    // m: everything, then the conversation again.
    cx.simulate_keystrokes("m");
    assert_eq!(ids(&view, cx).len(), 8);
    cx.simulate_keystrokes("m");
    assert_eq!(ids(&view, cx), start);
}

/// Changing what shows keeps the entry being read in place.
#[gpui::test]
fn a_filter_keeps_your_place(cx: &mut TestAppContext) {
    let (view, cx, _asked) = pages(&[("s1", "completed")], cx);
    let mut all = long();
    for (i, e) in all.iter_mut().enumerate().filter(|(i, _)| i % 2 == 1) {
        e.kind = if i % 4 == 1 { "thinking" } else { "tool_call" }.into();
    }
    answer(&view, cx, "s1", &all);
    cx.simulate_keystrokes("m 0");
    view.update(cx, |app, _| app.wmut().unwrap().sel = 31);
    cx.simulate_keystrokes("m");
    draw(cx);
    // e31 is folded now: the page is at the last entry before it that shows.
    let at = |w: &WatchState| w.rows[w.sel].id.clone();
    assert_eq!(page!(view, cx, at), "strip:e31");
    cx.simulate_keystrokes("m");
    assert_eq!(page!(view, cx, at), "e31");
}

/// / searches in takod as you type; Escape clears it. An answer to an older query is dropped,
/// and takod's refusal shows.
#[gpui::test]
fn the_search_asks_takod(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = pages(&[("s1", "running")], cx);
    answer(&view, cx, "s1", &model::tests::sample());
    let old = asks(&mut asked).unwrap().remove(0);
    cx.simulate_keystrokes("/ c o");
    draw(cx);
    let q = asks(&mut asked).unwrap();
    assert_eq!(q[0].search.as_deref(), Some("\"co\"*"), "a prefix search");
    view.update(cx, |app, cx| {
        app.watch_result(&old, Err("stale".into()), cx);
        assert!(app.wref().unwrap().error.is_none());
        app.watch_result(&q[0], Err("no session s1".into()), cx);
        assert_eq!(app.wref().unwrap().error.as_deref(), Some("no session s1"));
    });
    draw(cx);
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert_eq!(asks(&mut asked).unwrap()[0].search, None);
    assert!(!page!(view, cx, |w| w.typing));
}

/// A long page scrolls under j and k, with the selection on what shows; new entries leave a
/// paused page where it is and move a followed one to its end; the wheel pauses following.
#[gpui::test]
fn j_and_k_scroll_the_page(cx: &mut TestAppContext) {
    let (view, cx, _asked) = pages(&[("s1", "running")], cx);
    let at = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
        draw(cx);
        view.read_with(cx, |app, _| {
            let w = app.wref().unwrap();
            let top = w.list.logical_scroll_top();
            // The selected row is one that shows.
            let b = w.list.bounds_for_item(w.sel).expect("in view");
            assert!(b.intersects(&w.list.viewport_bounds()), "row {}", w.sel);
            (w.sel, (top.item_ix, f32::from(top.offset_in_item)))
        })
    };
    let mut all = long();
    answer(&view, cx, "s1", &all);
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
    answer(&view, cx, "s1", &all);
    assert_eq!(at(&view, cx), paused);
    // The oldest leaving the 1,000 moves every row up by one, not what shows.
    all.remove(0);
    answer(&view, cx, "s1", &all);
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
    // Half a page is more than j's three lines.
    cx.simulate_keystrokes("0 j");
    let line = at(&view, cx).1;
    cx.simulate_keystrokes("0 ctrl-d");
    assert!(at(&view, cx).1 > line);

    // F follows again: the next entry shows. The wheel then pauses it, as k does.
    cx.simulate_keystrokes("shift-f");
    all.push(model::tests::item(61, "assistant_text", "newer"));
    answer(&view, cx, "s1", &all);
    assert_eq!(at(&view, cx).0, 60);
    assert!(page!(view, cx, WatchState::live));
    let middle = page!(view, cx, |w| w.list.viewport_bounds().center());
    cx.simulate_event(gpui::ScrollEvent {
        position: middle,
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(300.0))),
        ..Default::default()
    });
    draw(cx);
    assert!(!page!(view, cx, WatchState::live));
}

/// Enter and `z a` open an entry and fold it again, `g f` opens its file, and Escape goes back
/// to the screen the page was opened from.
#[gpui::test]
fn an_entry_opens_and_escape_goes_back(cx: &mut TestAppContext) {
    let (view, cx, _asked) = pages(&[("s1", "completed")], cx);
    let mut sample = model::tests::sample();
    for e in &mut sample {
        if e.file_path.is_some() {
            // Absolute on every OS, and never created.
            let gone = std::env::temp_dir().join("tako-gone-worktree/src/export.rs");
            e.file_path = Some(gone.to_string_lossy().into_owned());
        }
    }
    answer(&view, cx, "s1", &sample);
    cx.simulate_keystrokes("m");
    view.update(cx, |app, _| app.wmut().unwrap().sel = 3);
    for key in ["enter", "z a"] {
        cx.simulate_keystrokes(key);
        draw(cx);
        assert!(page!(view, cx, |w| w.open.contains("e3")), "{key}");
        cx.simulate_keystrokes(key);
        assert!(page!(view, cx, |w| w.open.is_empty()), "{key}");
    }
    cx.simulate_keystrokes("g f");
    let toast = view.read_with(cx, |app, _| app.toast.clone().unwrap());
    assert!(toast.contains("is gone"), "{toast}");
    cx.simulate_keystrokes("y");
    let copied = cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert!(copied.is_some_and(|t| t.starts_with("fn export()")));

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| {
        assert_eq!(app.shell.destination, Destination::Tasks);
    });
    // Opened on Sessions itself, there is nowhere to go back to.
    view.update(cx, |app, cx| app.go(Destination::Sessions, cx));
    cx.simulate_keystrokes("escape");
    assert!(view.read_with(cx, |app, _| app.on_terminal()));
}

/// `g t` and `g T` go through the agent's sessions in the same pane.
#[gpui::test]
fn g_t_reads_the_agents_other_sessions(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = pages(&[("s2", "running")], cx);
    let earlier = SessionInfo {
        id: "s1".into(),
        handle: "agent-s2@SHOP-1.be".into(),
        seq: 1,
        status: "closed".into(),
    };
    view.update(cx, |app, _| {
        let w = app.wmut().unwrap();
        w.sessions.insert(0, earlier);
        w.tab = 1;
    });
    asks(&mut asked);
    for key in ["g shift-t", "g t"] {
        cx.simulate_keystrokes(key);
        draw(cx);
        let q = asks(&mut asked).expect(key);
        let want = if key == "g t" { "s2" } else { "s1" };
        assert_eq!(q[0].session.as_deref(), Some(want), "{key}");
        assert!(view.read_with(cx, |app, _| app.sessions.panes.len() == 1));
    }
}

/// The status bar and the leader's panel list the page's keys, not the terminal's.
#[gpui::test]
fn the_hints_are_the_pages(cx: &mut TestAppContext) {
    let (view, cx, _asked) = pages(&[("s1", "running")], cx);
    view.read_with(cx, |app, _| {
        let hints = crate::shell::status_bar::hints(app);
        assert!(
            hints
                .iter()
                .any(|h| (h.keys.as_str(), h.what) == ("f", "filter")),
            "{hints:?}"
        );
        assert!(!hints.iter().any(|h| h.what == "open or close"));
        let panel = app.which_key_sections(&[]);
        assert!(panel[0].title.starts_with("Watch"), "{}", panel[0].title);
        let f: Vec<_> = panel[0].hints.iter().filter(|h| h.key == "f").collect();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].label, "Pick what shows");
    });
}
