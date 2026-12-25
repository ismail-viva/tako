#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point, size};
use tako_proto::feed::{
    FeedApproval, FeedCall, FeedCheck, FeedCopy, FeedDetail, FeedMessage, FeedTools,
};
use tako_proto::setup::{Feed, FeedEntry, FeedParams};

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

fn entry(seq: i64, kind: &str, action: &str, ago: i64) -> FeedEntry {
    FeedEntry {
        seq,
        project_id: Some("P1".into()),
        actor_type: "daemon".into(),
        action: action.into(),
        entity_type: kind.into(),
        entity_id: format!("E{seq}"),
        task_key: Some("SHOP-1".into()),
        title: Some("Cart total".into()),
        created_at: NOW - ago * MIN,
        ..FeedEntry::default()
    }
}

/// Nova's tool calls now, a failed check, a question, a message, a session and a setting.
fn feed() -> Feed {
    let mut check = entry(5, "check_run", "check_run.failed", 1);
    check.agent = Some("Nova".into());
    check.detail = Some(FeedDetail::Check(FeedCheck {
        kind: "test".into(),
        summary: "1 of 14 tests failed".into(),
        details: Some("test_coupon FAILED".into()),
    }));
    let mut ask = entry(4, "approval", "approval.created", 6);
    ask.agent = Some("Nova".into());
    ask.detail = Some(FeedDetail::Approval(FeedApproval {
        kind: "clarification".into(),
        title: "Local dates or UTC?".into(),
        options: vec!["Local dates".into(), "UTC".into()],
        status: "pending".into(),
        answer: None,
    }));
    let mut message = entry(3, "message", "message.read", 20);
    message.detail = Some(FeedDetail::Message(FeedMessage {
        kind: "message".into(),
        from: Some("Orion".into()),
        body: "Please reset the retry count.".into(),
        sent_at: NOW - 21 * MIN,
        copies: vec![FeedCopy {
            agent: Some("Nova".into()),
            handle: Some("nova@SHOP-1.be".into()),
            state: "read".into(),
            ..FeedCopy::default()
        }],
    }));
    let mut session = entry(2, "session", "session.created", 30);
    session.session = Some("nova@SHOP-1.be".into());
    session.agent = Some("Nova".into());
    let mut setting = entry(1, "setting", "setting.changed", 3 * 24 * 60);
    setting.task_key = None;
    setting.actor_type = "user".into();
    Feed {
        seq: 5,
        now: NOW,
        entries: vec![check, ask, message, session, setting],
        more: false,
        tools: vec![FeedTools {
            session: "S1".into(),
            handle: "nova@SHOP-1.be".into(),
            agent: "Nova".into(),
            task_key: Some("SHOP-1".into()),
            slot: 9,
            at: NOW,
            running: true,
            calls: vec![FeedCall {
                tool: "Bash".into(),
                summary: "Bash: pytest -q".into(),
                at: NOW,
                ..FeedCall::default()
            }],
        }],
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn answer(view: &Entity<TakoApp>, cx: &mut VisualTestContext, p: &FeedParams, f: Feed) {
    view.update(cx, |app, cx| app.activity_result(p, Ok(f), cx));
    draw(cx);
}

fn selected(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> RowId {
    view.read_with(cx, |app, _| app.activity.at().unwrap().1.id.clone())
}

fn shown(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Vec<&'static str> {
    view.read_with(cx, |app, _| app.activity.shown().map(|r| r.kind).collect())
}

fn tools() -> RowId {
    RowId::Tools("S1".into(), 9)
}

/// Activity asks takod for the current project's feed, shows it under headings, and the keys
/// move, filter (dropping a stale answer) and open the related item.
#[gpui::test]
fn the_feed_filters_and_opens(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
    cx.simulate_resize(size(px(1440.0), px(900.0)));
    sent(&mut asked);
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    cx.run_until_parked();
    let first = last(&mut asked);
    assert_eq!(first.project_id.as_deref(), Some("P1"));
    assert_eq!(first.kind, None);
    assert!(first.tools);
    // Loading, then the answer.
    draw(cx);
    answer(&view, cx, &first, feed());
    let labels: Vec<&str> = view.read_with(cx, |app, _| {
        app.activity
            .items
            .iter()
            .filter_map(|i| match i {
                Item::Heading(h) => Some(*h),
                _ => None,
            })
            .collect()
    });
    assert_eq!(labels, ["Last 15 minutes", "Last hour", "This week"]);
    assert_eq!(
        shown(&view, cx),
        [
            "tool",
            "check_run",
            "approval",
            "message",
            "session",
            "setting"
        ]
    );
    assert_eq!(selected(&view, cx), tools());

    cx.simulate_keystrokes("j");
    assert_eq!(selected(&view, cx), RowId::Event(5));
    cx.simulate_keystrokes("k");
    assert_eq!(selected(&view, cx), tools());
    // $ goes to the oldest, 0 to the newest.
    cx.simulate_keystrokes("$");
    assert_eq!(selected(&view, cx), RowId::Event(1));
    cx.simulate_keystrokes("0");
    assert_eq!(selected(&view, cx), tools());

    // f picks Tasks; the old answer arriving late is dropped.
    cx.simulate_keystrokes("f");
    let tasks = last(&mut asked);
    assert_eq!(tasks.kind.as_deref(), Some("task"));
    assert_eq!(tasks.project_id.as_deref(), Some("P1"));
    assert!(!tasks.tools);
    answer(&view, cx, &first, feed());
    assert!(view.read_with(cx, |app, _| app.activity.feed.is_none()));

    // p cycles the project: none after the only one; Escape clears the rest.
    cx.simulate_keystrokes("p");
    assert_eq!(last(&mut asked).project_id, None);
    cx.simulate_keystrokes("escape");
    let all = last(&mut asked);
    assert_eq!(
        all,
        FeedParams {
            tools: true,
            ..FeedParams::default()
        }
    );
    answer(&view, cx, &all, feed());

    // Enter on the check opens its task; back again keeps the feed.
    cx.simulate_keystrokes("j enter");
    let opened = std::iter::from_fn(|| asked.try_recv().ok())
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

/// The cards, Minimal and the search narrow what is there without asking takod again; z a and a
/// click show the details, and y copies them.
#[gpui::test]
fn the_page_narrows_and_unfolds_what_it_has(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    cx.simulate_resize(size(px(1440.0), px(900.0)));
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    let p = last(&mut asked);
    answer(&view, cx, &p, feed());

    cx.simulate_keystrokes("s");
    assert_eq!(
        shown(&view, cx),
        ["approval"],
        "Needs you is the first card"
    );
    let card = cx.debug_bounds("activity-card-failed").unwrap();
    cx.simulate_click(card.center(), Modifiers::none());
    assert_eq!(shown(&view, cx), ["check_run"]);
    draw(cx);
    cx.simulate_click(card.center(), Modifiers::none());
    assert_eq!(shown(&view, cx).len(), 6, "pressed again it shows all");
    cx.simulate_keystrokes("m");
    assert_eq!(shown(&view, cx), ["check_run", "approval", "message"]);
    cx.simulate_keystrokes("/ r e t r y space c o");
    assert_eq!(shown(&view, cx), ["message"]);
    cx.simulate_keystrokes("backspace enter j");
    assert_eq!(
        view.read_with(cx, |app, _| app.activity.filters.search.clone()),
        "retry c",
        "Enter gives the keys back"
    );
    cx.simulate_keystrokes("/ escape m");
    assert_eq!(shown(&view, cx).len(), 6);
    assert!(sent(&mut asked).is_empty(), "takod wasn't asked again");

    // The details: by key, and by a click on the row.
    let open = |cx: &mut VisualTestContext| view.read_with(cx, |app, _| app.activity.open.len());
    cx.simulate_keystrokes("j z");
    assert_eq!(open(cx), 1);
    draw(cx);
    cx.simulate_keystrokes("y");
    let copied = cx
        .update(|_, cx| cx.read_from_clipboard())
        .and_then(|c| c.text())
        .unwrap();
    assert!(copied.contains("Nova checked Test: failed"), "{copied}");
    assert!(copied.contains("test_coupon FAILED"), "{copied}");
    draw(cx);
    let row = cx.debug_bounds("activity-row-e5").unwrap();
    cx.simulate_click(row.origin + point(px(300.0), px(12.0)), Modifiers::none());
    assert_eq!(open(cx), 0);

    // A new entry on top keeps what is selected.
    let mut more = feed();
    more.entries.insert(0, entry(6, "task", "task.created", 0));
    answer(&view, cx, &p, more);
    assert_eq!(selected(&view, cx), RowId::Event(5));
    assert_eq!(shown(&view, cx).len(), 7);

    // Decide goes to the question on Needs you.
    let decide = cx.debug_bounds("activity-decide").unwrap();
    cx.simulate_click(decide.center(), Modifiers::none());
    view.read_with(cx, |app, _| {
        assert_eq!(app.shell.destination, Destination::NeedsYou);
        assert_eq!(app.needs.selected.as_deref(), Some("E4"));
    });
}

/// A filter's list opens on a click, sets the filter, and closes on Escape without clearing the
/// others; every width and height draws.
#[gpui::test]
fn lists_and_small_windows(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    cx.simulate_resize(size(px(1100.0), px(800.0)));
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    let p = last(&mut asked);
    answer(&view, cx, &p, feed());
    // Too narrow for the tabs: the kind is a list too.
    assert!(cx.debug_bounds("activity-kind-1").is_none());
    let pill = cx.debug_bounds("activity-pick-Kind").unwrap();
    cx.simulate_click(pill.center(), Modifiers::none());
    draw(cx);
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| {
        assert_eq!(app.activity.menu, None);
        assert!(app.activity.filters.project.is_some());
    });
    cx.simulate_click(pill.center(), Modifiers::none());
    draw(cx);
    let checks = cx.debug_bounds("activity-option-5").unwrap();
    cx.simulate_click(checks.center(), Modifiers::none());
    let checks = last(&mut asked);
    assert_eq!(checks.kind.as_deref(), Some("check_run"));
    answer(&view, cx, &checks, feed());
    cx.simulate_keystrokes("$ z");
    for (w, h) in [
        (1920.0, 1080.0),
        (1440.0, 560.0),
        (800.0, 600.0),
        (420.0, 700.0),
    ] {
        cx.simulate_resize(size(px(w), px(h)));
        draw(cx);
        // Nothing reaches past the window.
        for o in Outcome::ALL {
            let name: &'static str = match o {
                Outcome::Needs => "activity-card-needs",
                Outcome::Failed => "activity-card-failed",
                Outcome::Interrupted => "activity-card-interrupted",
                Outcome::Running => "activity-card-running",
                Outcome::Done => "activity-card-done",
            };
            if let Some(card) = cx.debug_bounds(name) {
                assert!(card.right() <= px(w), "{name} at {w}");
            }
        }
    }
}

/// Enter on a closed session's row opens what it did, Escape comes back, and an error shows its reason.
#[gpui::test]
fn sessions_open_and_errors_show(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    let p = last(&mut asked);
    answer(&view, cx, &p, feed());
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert!(view.read_with(cx, |app, _| app.on_terminal() && app.wref().is_some()));
    cx.simulate_keystrokes("escape");
    assert!(view.read_with(cx, |app, _| app.on_activity()));
    let p = last(&mut asked);
    view.update(cx, |app, cx| {
        app.activity_result(&p, Err("db locked".into()), cx)
    });
    draw(cx);
}

/// Usage is the page's other tab: t and a click go between them, each reads its own data, and
/// the sidebar has one row for both.
#[gpui::test]
fn usage_is_the_other_tab(cx: &mut TestAppContext) {
    let (view, cx, _asked) = crate::tasks::tests::open(3, cx);
    view.update(cx, |app, cx| app.go(Destination::Activity, cx));
    let at = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
        view.read_with(cx, |app, _| app.shell.destination)
    };
    cx.simulate_keystrokes("t");
    assert_eq!(at(&view, cx), Destination::Usage);
    view.read_with(cx, |app, _| {
        assert!(app.on_usage() && app.activity.asked.is_none() && app.usage.asked.is_some());
        assert_eq!(app.shell.destination.sidebar_row(), Destination::Activity);
    });
    cx.simulate_keystrokes("t");
    assert_eq!(at(&view, cx), Destination::Activity);
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let tab = cx.debug_bounds("activity-pages-1").unwrap().center();
    cx.simulate_click(tab, Modifiers::default());
    assert_eq!(at(&view, cx), Destination::Usage);
}
