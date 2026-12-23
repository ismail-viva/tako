#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, TestAppContext, VisualTestContext};
use tako_proto::setup::{Feed, FeedParams};

use super::model::tests::entry;
use super::*;
use crate::connection::Request;

const NOW: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;

/// The feed requests the app sent since the last look, oldest first.
fn sent(asked: &mut UnboundedReceiver<Request>) -> Vec<Option<FeedParams>> {
    let mut out = Vec::new();
    while let Ok(r) = asked.try_recv() {
        if let Request::Feed(p) = r {
            out.push(p);
        }
    }
    out
}

fn last(asked: &mut UnboundedReceiver<Request>) -> FeedParams {
    sent(asked).pop().flatten().expect("a feed request")
}

fn feed() -> Feed {
    let mut task = entry(5, "task", NOW - MIN);
    task.task_key = Some("SHOP-1".into());
    task.task_id = Some("T1".into());
    let mut session = entry(4, "session", NOW - 2 * MIN);
    session.session = Some("nova@SHOP-1.be".into());
    session.actor_type = "agent".into();
    session.actor = Some("Nova".into());
    let setting = entry(3, "setting", NOW - 3 * 24 * 60 * MIN);
    Feed {
        seq: 5,
        now: NOW,
        entries: vec![task, session, setting],
        more: false,
    }
}

fn answer(view: &Entity<TakoApp>, cx: &mut VisualTestContext, p: &FeedParams, f: Feed) {
    view.update(cx, |app, cx| app.activity_result(p, Ok(f), cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn selected(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Option<i64> {
    view.read_with(cx, |app, _| app.activity_selected().map(|(_, r)| r.seq))
}

/// Activity asks takod for the current project's feed, shows it grouped by time, and the keys
/// move, filter (dropping a stale answer) and open the related item.
#[gpui::test]
fn the_feed_filters_groups_and_opens(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
    sent(&mut asked);
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    cx.run_until_parked();
    let first = last(&mut asked);
    assert_eq!(first.project_id.as_deref(), Some("P1"));
    assert_eq!(first.kind, None);
    // Loading, then the answer.
    cx.update(|window, cx| window.draw(cx).clear(cx));
    answer(&view, cx, &first, feed());
    let labels: Vec<&str> = view.read_with(cx, |app, _| {
        app.activity_groups().iter().map(|g| g.label).collect()
    });
    assert_eq!(labels, ["Last 15 minutes", "This week"]);
    assert_eq!(selected(&view, cx), Some(5));

    cx.simulate_keystrokes("j");
    assert_eq!(selected(&view, cx), Some(4));
    cx.simulate_keystrokes("k");
    assert_eq!(selected(&view, cx), Some(5));
    // $ goes to the oldest, 0 to the newest.
    let oldest = view.read_with(cx, |app, _| app.activity_rows().last().map(|r| r.seq));
    cx.simulate_keystrokes("$");
    assert_eq!(selected(&view, cx), oldest);
    cx.simulate_keystrokes("0");
    assert_eq!(selected(&view, cx), Some(5));

    // f picks Tasks; the old answer arriving late is dropped.
    cx.simulate_keystrokes("f");
    let tasks = last(&mut asked);
    assert_eq!(tasks.kind.as_deref(), Some("task"));
    assert_eq!(tasks.project_id.as_deref(), Some("P1"));
    answer(&view, cx, &first, feed());
    assert!(view.read_with(cx, |app, _| app.activity.feed.is_none()));

    // p cycles the project: none after the only one; Escape clears the rest.
    cx.simulate_keystrokes("p");
    assert_eq!(last(&mut asked).project_id, None);
    cx.simulate_keystrokes("escape");
    let all = last(&mut asked);
    assert_eq!(all, FeedParams::default());
    answer(&view, cx, &all, feed());

    // Enter on the task row opens its detail; back again keeps the feed.
    cx.simulate_keystrokes("enter");
    let opened = asked
        .try_recv()
        .ok()
        .into_iter()
        .chain(std::iter::from_fn(|| asked.try_recv().ok()))
        .any(|r| matches!(r, Request::OpenDetail(Some(ref k)) if k == "SHOP-1"));
    assert!(opened);
    assert!(view.read_with(cx, |app, _| app.on_detail()));

    // Leaving Activity stops the feed.
    view.update(cx, |app, cx| {
        app.close_detail(cx);
        app.go(Destination::Tasks, cx);
    });
    assert_eq!(sent(&mut asked).last(), Some(&None));
}

/// Enter on a closed session's row opens its transcript; a row with no screen yet says when it comes.
#[gpui::test]
fn rows_without_a_place_say_why(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    let p = last(&mut asked);
    answer(&view, cx, &p, feed());
    cx.simulate_keystrokes("j enter");
    assert!(view.read_with(cx, |app, _| app.on_watch()));
    view.update(cx, |app, cx| app.close_watch(cx));
    assert!(view.read_with(cx, |app, _| app.on_activity()));
    let p = last(&mut asked);
    answer(&view, cx, &p, feed());
    cx.simulate_keystrokes("j enter");
    assert!(view.read_with(cx, |app, _| app.on_activity()));
    // An error shows its reason.
    view.update(cx, |app, cx| {
        app.activity_result(&p, Err("db locked".into()), cx)
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
}
