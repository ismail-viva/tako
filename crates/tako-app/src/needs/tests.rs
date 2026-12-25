#![allow(clippy::unwrap_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, point, px, size};
use tako_proto::approval::{ApprovalRow, DecideParams};

use super::*;
use crate::shell::state::PanelMode;
use crate::store::Update;

fn row(id: &str, kind: &str, at: i64) -> ApprovalRow {
    let mut r = model::tests::row(id, kind, at);
    r.project_id = "P1".into();
    r
}

fn set(view: &Entity<TakoApp>, cx: &mut VisualTestContext, rows: Vec<ApprovalRow>) {
    view.update(cx, |app, cx| {
        if let Some(c) = app.store.counts.as_mut() {
            c.pending_approvals = rows.len() as u64;
        }
        app.store.apply(Update::Approvals(rows));
        app.needs_changed();
        app.update_menu_count(cx);
        cx.notify();
    });
    cx.run_until_parked();
}

/// takod decided `row` as `status`, and `rest` still waits.
fn answered(
    view: &Entity<TakoApp>,
    cx: &mut VisualTestContext,
    rest: &mut Vec<ApprovalRow>,
    id: &str,
    status: &str,
) {
    let at = rest.iter().position(|r| r.id == id).unwrap();
    let mut row = rest.remove(at);
    row.status = status.into();
    view.update(cx, |app, cx| app.decided(Ok(row), cx));
    set(view, cx, rest.clone());
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn resize(cx: &mut VisualTestContext, width: f32, height: f32) {
    cx.simulate_resize(size(px(width), px(height)));
    draw(cx);
}

/// The selected item's id.
fn on(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |app, _| app.needs_selected().map(|(_, i)| i.id))
}

/// Opens Needs you on `rows` in a wide window, with nothing asked of takod yet.
fn open<'a>(
    rows: &[ApprovalRow],
    cx: &'a mut TestAppContext,
) -> (
    Entity<TakoApp>,
    &'a mut VisualTestContext,
    UnboundedReceiver<Request>,
) {
    let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
    set(&view, cx, rows.to_vec());
    view.update(cx, |app, cx| app.go(Destination::NeedsYou, cx));
    resize(cx, 1440.0, 900.0);
    while asked.try_recv().is_ok() {}
    (view, cx, asked)
}

fn sent(
    asked: &mut UnboundedReceiver<Request>,
    id: &str,
    decision: &str,
    answer: Option<&str>,
    note: Option<&str>,
) {
    assert_eq!(
        asked.try_recv().unwrap(),
        Request::Decide(DecideParams {
            approval: id.into(),
            decision: decision.into(),
            answer: answer.map(Into::into),
            note: note.map(Into::into),
        })
    );
}

/// The status bar names what a, c and x do for the approval selected, as its buttons do.
#[gpui::test]
fn the_status_bar_hints_follow_the_approval(cx: &mut TestAppContext) {
    let (view, cx, _asked) = open(&[], cx);
    for kind in ["work", "merge", "permission", "clarification", "blocker"] {
        set(&view, cx, vec![row("a1", kind, 1)]);
        let hints = view.read_with(cx, |app, _| crate::shell::status_bar::hints(app));
        let hint = |key: &str| hints.iter().find(|h| h.keys == key).map(|h| h.what);
        let b = model::buttons(kind);
        let a = hint("a").unwrap_or_else(|| panic!("{kind}: no hint for a"));
        assert!(b.primary.to_lowercase().starts_with(a), "{kind}: a is {a}");
        assert_eq!(hint("c").is_some(), b.secondary.is_some(), "{kind}: c");
        assert_eq!(hint("x").is_some(), b.reject.is_some(), "{kind}: x");
    }
}

/// Every approval type is decided from Needs you with keys, section by section, and each
/// decision goes to takod's approval.decide (whose daemon tests show the agent going on).
#[gpui::test]
fn each_type_is_decided_here(cx: &mut TestAppContext) {
    let mut clar = row("a2", "clarification", 2);
    clar.options = vec!["Use Stripe".into(), "Use PayPal".into()];
    let mut all = vec![
        row("a6", "blocker", 6),
        row("a1", "merge", 1),
        clar,
        row("a3", "permission", 3),
        row("a4", "work", 4),
        row("a5", "blocker", 5),
    ];
    let (view, cx, mut asked) = open(&all, cx);
    view.read_with(cx, |app, _| assert_eq!(app.menu_count, Some(6)));
    assert_eq!(on(&view, cx).as_deref(), Some("a5"), "blockers first");

    // Blocker: guidance typed, then a sends it as the answer.
    cx.simulate_keystrokes("n g o space o n");
    cx.run_until_parked();
    view.update(cx, |app, cx| app.needs_decide(Act::Approve, cx));
    cx.run_until_parked();
    sent(&mut asked, "a5", "answer", Some("go on"), None);
    answered(&view, cx, &mut all, "a5", "answered");

    // Another blocker: c says you saw it, without an answer.
    cx.simulate_keystrokes("c");
    cx.run_until_parked();
    sent(&mut asked, "a6", "acknowledge", None, None);
    answered(&view, cx, &mut all, "a6", "acknowledged");

    // Permission: x denies.
    cx.simulate_keystrokes("x");
    cx.run_until_parked();
    sent(&mut asked, "a3", "reject", None, None);
    answered(&view, cx, &mut all, "a3", "rejected");

    // Clarification: 2 picks the second option and a sends it as the answer.
    cx.simulate_keystrokes("2 a");
    cx.run_until_parked();
    sent(&mut asked, "a2", "answer", Some("Use PayPal"), None);
    answered(&view, cx, &mut all, "a2", "answered");

    // Merge: c needs a note first, then n, typing, and c sends the change request.
    cx.simulate_keystrokes("c");
    cx.run_until_parked();
    assert!(asked.try_recv().is_err(), "no note, nothing sent");
    view.read_with(cx, |app, _| {
        assert!(app.needs_warn("a1").is_some(), "the page says why");
    });
    cx.simulate_keystrokes("n a d d space t e s t s enter c");
    cx.run_until_parked();
    sent(&mut asked, "a1", "request_changes", None, Some("add tests"));
    answered(&view, cx, &mut all, "a1", "changes_requested");

    // Review: a approves.
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    sent(&mut asked, "a4", "approve", None, None);
    answered(&view, cx, &mut all, "a4", "approved");
    draw(cx);
    view.read_with(cx, |app, _| {
        assert_eq!(app.menu_count, Some(0));
        assert_eq!(
            app.needs.done.len(),
            6,
            "what was decided stays on the page"
        );
    });
}

/// After a decision the one below it is selected, not the top of the list.
#[gpui::test]
fn the_next_one_is_selected(cx: &mut TestAppContext) {
    let mut all = vec![
        row("a1", "work", 1),
        row("a2", "work", 2),
        row("a3", "work", 3),
    ];
    let (view, cx, mut asked) = open(&all, cx);
    cx.simulate_keystrokes("j a");
    cx.run_until_parked();
    sent(&mut asked, "a2", "approve", None, None);
    answered(&view, cx, &mut all, "a2", "approved");
    assert_eq!(on(&view, cx).as_deref(), Some("a3"));
    // The list can be read again before the answer to the decision comes.
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    sent(&mut asked, "a3", "approve", None, None);
    all.retain(|r| r.id != "a3");
    set(&view, cx, all);
    assert_eq!(on(&view, cx).as_deref(), Some("a1"));
}

/// Rejecting a merge archives its task, so it asks first, from the Dashboard too.
#[gpui::test]
fn rejecting_a_merge_asks_first(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(&[row("a1", "merge", 1)], cx);
    cx.simulate_keystrokes("x");
    draw(cx);
    assert!(asked.try_recv().is_err(), "nothing is sent yet");
    view.read_with(cx, |app, _| assert!(app.confirm.is_some()));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(asked.try_recv().is_err(), "Escape keeps the task");
    view.update(cx, |app, cx| app.needs_decide_id("a1", Act::Reject, "", cx));
    draw(cx);
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    sent(&mut asked, "a1", "reject", None, None);
}

/// Rejecting a stage's work throws it away, so it asks; denying one permission doesn't.
#[gpui::test]
fn rejecting_work_asks_first_and_a_deny_does_not(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(&[row("a1", "work", 1)], cx);
    cx.simulate_keystrokes("x");
    draw(cx);
    assert!(asked.try_recv().is_err(), "nothing is sent yet");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    sent(&mut asked, "a1", "reject", None, None);
    // The Dashboard decides the same way.
    view.update(cx, |app, cx| app.needs_decide_id("a1", Act::Reject, "", cx));
    assert!(view.read_with(cx, |app, _| app.confirm.is_some()));
    cx.simulate_keystrokes("escape");
    set(&view, cx, vec![row("a2", "permission", 1)]);
    cx.simulate_keystrokes("x");
    assert!(view.read_with(cx, |app, _| app.confirm.is_none()));
    cx.run_until_parked();
    assert!(asked.try_recv().is_ok(), "a deny goes at once");
}

/// A card's buttons decide it in one press, whichever card is selected.
#[gpui::test]
fn a_card_decides_itself(cx: &mut TestAppContext) {
    let mut clar = row("a2", "clarification", 2);
    clar.options = vec!["Local dates".into(), "UTC".into()];
    let all = [row("a1", "permission", 1), clar, row("a3", "work", 3)];
    let (view, cx, mut asked) = open(&all, cx);
    view.update(cx, |app, cx| {
        "for a1".clone_into(&mut app.needs.note);
        app.needs.selected = Some("a1".into());
        app.needs_press("a3", &Press::Decide(Act::Approve), cx);
    });
    sent(&mut asked, "a3", "approve", None, None);
    view.update(cx, |app, cx| {
        app.needs_press("a2", &Press::Option("UTC".into()), cx);
    });
    sent(&mut asked, "a2", "answer", Some("UTC"), None);
    view.read_with(cx, |app, _| {
        assert_eq!(app.needs.selected.as_deref(), Some("a1"), "it stays");
        assert_eq!(app.needs.note, "for a1");
    });
    // One that needs words opens its note.
    view.update(cx, |app, cx| {
        app.needs_press("a3", &Press::Decide(Act::Changes), cx);
    });
    assert!(asked.try_recv().is_err());
    view.read_with(cx, |app, _| {
        assert_eq!(app.needs.selected.as_deref(), Some("a3"));
        assert!(app.needs.typing && app.needs.note.is_empty());
        assert!(app.needs_warn("a3").is_some());
    });
}

/// A click on a card selects it; a click on its button only does what the button says.
#[gpui::test]
fn clicks_reach_the_card_or_its_button(cx: &mut TestAppContext) {
    let all = [row("a1", "work", 1), row("a2", "work", 2)];
    let (view, cx, mut asked) = open(&all, cx);
    let card = cx.debug_bounds("need-a2").unwrap();
    cx.simulate_click(
        card.origin + point(px(24.0), px(24.0)),
        Modifiers::default(),
    );
    cx.run_until_parked();
    assert_eq!(on(&view, cx).as_deref(), Some("a2"));
    assert!(asked.try_recv().is_err());
    // The first button is at the bottom, in line with the title.
    let card = cx.debug_bounds("need-a1").unwrap();
    let at = point(card.left() + px(75.0), card.bottom() - px(26.0));
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
    sent(&mut asked, "a1", "approve", None, None);
    assert_eq!(on(&view, cx).as_deref(), Some("a2"), "still selected");
}

/// In a narrow window the list and the details take turns, and the sidebar makes room.
#[gpui::test]
fn a_narrow_window_shows_one_pane(cx: &mut TestAppContext) {
    let all = [row("a1", "work", 1), row("a2", "work", 2)];
    let (view, cx, _asked) = open(&all, cx);
    let mode = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
        view.read_with(cx, |app, _| app.sidebar_mode())
    };
    assert_eq!(mode(&view, cx), PanelMode::Full);
    assert!(cx.debug_bounds("needs-note").is_some(), "both show");

    resize(cx, 1024.0, 768.0);
    assert_eq!(mode(&view, cx), PanelMode::Icons);
    assert!(cx.debug_bounds("needs-note").is_some());

    resize(cx, 768.0, 1024.0);
    assert!(cx.debug_bounds("needs-note").is_none(), "the list alone");
    let card = cx.debug_bounds("need-a2").unwrap();
    cx.simulate_click(
        card.origin + point(px(24.0), px(24.0)),
        Modifiers::default(),
    );
    draw(cx);
    assert!(cx.debug_bounds("needs-note").is_some(), "its details");
    assert!(cx.debug_bounds("need-a2").is_none());
    cx.simulate_keystrokes("j");
    draw(cx);
    assert_eq!(on(&view, cx).as_deref(), Some("a1"), "round to the first");
    assert!(cx.debug_bounds("needs-note").is_some(), "still the details");
    cx.simulate_keystrokes("escape");
    draw(cx);
    assert!(cx.debug_bounds("need-a2").is_some(), "back to the list");

    resize(cx, 390.0, 800.0);
    assert_eq!(mode(&view, cx), PanelMode::Hidden);
    let menu = cx.debug_bounds("needs-menu").unwrap();
    cx.simulate_click(menu.center(), Modifiers::default());
    draw(cx);
    assert_eq!(mode(&view, cx), PanelMode::Full, "over the page");
    let right = point(px(380.0), px(400.0));
    cx.simulate_click(right, Modifiers::default());
    draw(cx);
    assert_eq!(mode(&view, cx), PanelMode::Hidden);
    assert_eq!(on(&view, cx).as_deref(), Some("a1"), "nothing under it");

    // Other screens keep your sidebar.
    view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
    draw(cx);
    assert_eq!(mode(&view, cx), PanelMode::Full);
}

/// Nothing is cut off at the right at any size.
#[gpui::test]
fn cards_fit_every_width(cx: &mut TestAppContext) {
    let mut clar = row("a2", "clarification", 2);
    clar.title = "Should the export use the customer's local dates or the UTC ones?".into();
    clar.options = vec![
        "Local dates".into(),
        "UTC".into(),
        "Both, side by side".into(),
    ];
    let all = [row("a1", "merge", 1), clar, row("a3", "permission", 3)];
    let (_view, cx, _asked) = open(&all, cx);
    for (w, h) in [
        (360.0, 640.0),
        (390.0, 844.0),
        (640.0, 480.0),
        (860.0, 600.0),
        (1024.0, 768.0),
        (1180.0, 800.0),
        (1440.0, 900.0),
        (1900.0, 1080.0),
        (3440.0, 1440.0),
    ] {
        resize(cx, w, h);
        for id in ["need-a1", "need-a2", "need-a3", "needs-project"] {
            let b = cx.debug_bounds(id).unwrap_or_else(|| panic!("{id} at {w}"));
            assert!(b.left() >= px(0.0) && b.right() <= px(w), "{id} at {w}");
        }
        if let Some(note) = cx.debug_bounds("needs-note") {
            assert!(note.right() <= px(w) && note.bottom() <= px(h), "at {w}");
        }
    }
}

/// The filters narrow the list, and a link to a request shows it whatever they are.
#[gpui::test]
fn filters_narrow_the_list(cx: &mut TestAppContext) {
    let mut other = row("a3", "work", 3);
    other.project_id = "P2".into();
    let all = [row("a1", "permission", 1), row("a2", "work", 2), other];
    let (view, cx, _asked) = open(&all, cx);
    let ids = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
        view.read_with(cx, |app, _| {
            let items = app.needs_items();
            items.into_iter().map(|i| i.id).collect::<Vec<_>>()
        })
    };
    let chip = cx.debug_bounds("needs-filter-Approvals").unwrap();
    cx.simulate_click(chip.center(), Modifiers::default());
    cx.run_until_parked();
    assert_eq!(ids(&view, cx), ["a2", "a3"]);
    view.update(cx, |app, _| app.needs.project = Some("P2".into()));
    assert_eq!(ids(&view, cx), ["a3"]);
    view.update(cx, |app, cx| app.needs_open_id("a1", "", cx));
    assert_eq!(ids(&view, cx), ["a1", "a2", "a3"]);
    assert_eq!(on(&view, cx).as_deref(), Some("a1"));
}

/// Decided asks takod for the decided requests and decides nothing itself.
#[gpui::test]
fn decided_shows_what_was_decided(cx: &mut TestAppContext) {
    let all = [row("a1", "work", 1)];
    let (view, cx, mut asked) = open(&all, cx);
    view.update(cx, |app, cx| app.needs_view_decided(true, cx));
    assert_eq!(asked.try_recv().unwrap(), Request::DecidedList);
    draw(cx);
    let mut old = row("a0", "work", 0);
    old.status = "approved".into();
    old.decided_at = Some(5);
    view.update(cx, |app, cx| app.decided_listed(Ok(vec![old]), cx));
    draw(cx);
    assert!(cx.debug_bounds("done-a0").is_some());
    cx.simulate_keystrokes("a x j");
    cx.run_until_parked();
    assert!(asked.try_recv().is_err(), "nothing is selected here");
    // Another decision, here or elsewhere, reads it again.
    set(&view, cx, Vec::new());
    assert_eq!(asked.try_recv().unwrap(), Request::DecidedList);
    view.update(cx, |app, cx| app.decided_listed(Err("away".into()), cx));
    draw(cx);
    assert!(cx.debug_bounds("done-a0").is_some(), "what is there stays");
}

/// A task that is stuck though no agent asked opens; there is nothing to decide.
#[gpui::test]
fn a_stuck_task_only_opens(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(&[], cx);
    view.update(cx, |app, cx| {
        let board = app.store.board.as_mut().unwrap();
        board.tasks[1].lifecycle = "blocked".into();
        board.tasks[1].pending = 0;
        cx.notify();
    });
    draw(cx);
    let item = view.read_with(cx, |app, _| app.needs_selected().unwrap().1);
    assert_eq!(item.section, Section::Stuck);
    cx.simulate_keystrokes("a c x n");
    cx.run_until_parked();
    assert!(asked.try_recv().is_err());
    view.read_with(cx, |app, _| assert!(!app.needs.typing && !app.on_detail()));
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    view.read_with(cx, |app, _| assert!(app.on_detail()));
}

/// a on the Dashboard approves the selected task's oldest approval.
#[gpui::test]
fn dashboard_a_approves(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
    view.update(cx, |app, cx| {
        let mut summary = crate::dashboard::model::tests::summary();
        for t in &mut summary.tasks {
            if t.project_id == "p1" {
                t.project_id = "P1".into();
            }
        }
        app.store.summary = Some(summary);
        app.go(Destination::Dashboard, cx);
    });
    draw(cx);
    let key = view.read_with(cx, |app, _| app.dashboard_selected_key().unwrap());
    let mut merge = row("b1", "merge", 1);
    merge.task = Some(key);
    set(&view, cx, vec![merge]);
    // The Dashboard asked for its charts.
    while asked.try_recv().is_ok() {}
    cx.simulate_keystrokes("a");
    cx.run_until_parked();
    sent(&mut asked, "b1", "approve", None, None);
}
