//! The Dashboard in a window: its keys, clicks and charts.

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};
use tako_proto::approval::DecideParams;
use tako_proto::usage::Totals;

use super::*;

/// The Dashboard over the model's fixture, with its clock set and nothing asked yet.
fn open(
    cx: &mut TestAppContext,
) -> (
    Entity<TakoApp>,
    &mut VisualTestContext,
    UnboundedReceiver<Request>,
) {
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    while asked.try_recv().is_ok() {}
    view.update(cx, |app, cx| {
        app.store.projects[0].id = "p1".into();
        app.dash.clock = Some(work::tests::NOW);
        app.store.summary = Some(model::tests::summary());
        app.go(Destination::Dashboard, cx);
    });
    draw(cx);
    (view, cx, asked)
}

fn draw(cx: &mut VisualTestContext) {
    cx.run_until_parked();
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn selected(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> String {
    view.read_with(cx, |app, _| app.dashboard_selected_key().unwrap())
}

fn week(asked: &mut UnboundedReceiver<Request>) -> Vec<ReportParams> {
    let mut out = Vec::new();
    while let Ok(r) = asked.try_recv() {
        if let Request::WeekUsage(p) = r {
            out.push(p);
        }
    }
    out
}

/// A question about SHOP-1 with two options, as takod lists it.
fn question(view: &Entity<TakoApp>, cx: &mut VisualTestContext) {
    let mut q = crate::needs::model::tests::row("a1", "clarification", 1);
    q.options = vec!["Local dates".into(), "UTC".into()];
    view.update(cx, |app, cx| {
        app.store.approvals = Some(vec![q]);
        cx.notify();
    });
    draw(cx);
}

/// j and k go over the decisions and then the tasks; A filters, Enter opens.
#[gpui::test]
fn keys_move_filter_and_open(cx: &mut TestAppContext) {
    let (view, cx, _asked) = open(cx);
    assert_eq!(
        selected(&view, cx),
        "SHOP-3",
        "what has waited for you longest"
    );
    cx.simulate_keystrokes("j j");
    assert_eq!(selected(&view, cx), "SHOP-4");
    cx.simulate_keystrokes("k k k");
    assert_eq!(selected(&view, cx), "SHOP-2", "what runs is on top");
    cx.simulate_keystrokes("k");
    assert_eq!(
        selected(&view, cx),
        "SHOP-7",
        "before the first is the last"
    );
    cx.simulate_keystrokes("j");
    assert_eq!(selected(&view, cx), "SHOP-2", "after the last is the first");
    cx.simulate_keystrokes("$");
    assert_eq!(selected(&view, cx), "SHOP-7");
    cx.simulate_keystrokes("0");
    assert_eq!(selected(&view, cx), "SHOP-2");

    cx.simulate_keystrokes("shift-a");
    view.read_with(cx, |app, _| {
        assert!(app.active_only);
        assert_eq!(app.dashboard_model().unwrap().stops().count(), 3);
    });
    cx.simulate_keystrokes("j enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.shell.destination, Destination::Dashboard);
        assert_eq!(app.detail.as_ref().unwrap().task, "SHOP-1");
        assert!(app.on_detail(), "the detail opens over the Dashboard");
    });
    // On the detail, j is not the Dashboard's key.
    cx.simulate_keystrokes("j");
    view.read_with(cx, |app, _| assert_eq!(app.dash_sel, 2));

    // A decision the app doesn't hold opens Needs you.
    view.update(cx, |app, cx| {
        app.close_detail(cx);
        app.dashboard_need_decide("missing", Act::Approve, cx);
    });
    view.read_with(cx, |app, _| {
        assert_eq!(app.shell.destination, Destination::NeedsYou);
    });
}

/// Watch on a workspace's line opens the session at work there; w asks which when several are.
#[gpui::test]
fn watch_opens_the_session_at_work(cx: &mut TestAppContext) {
    use crate::store::{Finder, SessionRow, Update};
    let (view, cx, _asked) = open(cx);
    let track = |ws: &str, agent: &str, session: &str| tako_proto::setup::SummaryTrack {
        workspace: ws.into(),
        stage: "build".into(),
        status: "running".into(),
        agent: agent.into(),
        session: Some(session.into()),
        doing: "Editing export.rs".into(),
        ..Default::default()
    };
    view.update(cx, |app, cx| {
        let mut s = model::tests::summary();
        s.seq += 1;
        s.tasks[1].tracks = vec![track("be", "Nova", "s1"), track("fe", "Orion", "s2")];
        app.store.summary = Some(s);
        let row = |id: &str, agent: &str| SessionRow {
            id: id.into(),
            handle: format!("{}@SHOP-2", agent.to_lowercase()),
            status: "running".into(),
            task_key: "SHOP-2".into(),
            agent: agent.into(),
            ..SessionRow::default()
        };
        app.store.apply(Update::Finder(Finder {
            rows: vec![row("s1", "Nova"), row("s2", "Orion")],
            ..Finder::default()
        }));
        app.sessions_sync(cx);
        cx.notify();
    });
    draw(cx);
    let on = |cx: &mut VisualTestContext| {
        view.read_with(cx, |app, _| {
            assert!(app.on_terminal(), "Sessions is on show");
            app.sessions.cur().unwrap().session.clone()
        })
    };
    let second = cx.debug_bounds("dash-watch-SHOP-2-1").unwrap();
    cx.simulate_click(second.center(), Modifiers::none());
    draw(cx);
    assert_eq!(on(cx), "s2");
    view.update(cx, |app, cx| app.go(Destination::Dashboard, cx));
    draw(cx);
    cx.simulate_keystrokes("0 w");
    draw(cx);
    view.read_with(cx, |app, _| {
        assert!(app.picker.is_some(), "two are at work: which one?");
    });
    cx.simulate_keystrokes("enter");
    draw(cx);
    assert_eq!(on(cx), "s1");
}

/// The selected row stays selected when others come before it, and the next takes over when
/// it goes.
#[gpui::test]
fn the_selection_follows_its_row(cx: &mut TestAppContext) {
    let (view, cx, _asked) = open(cx);
    cx.simulate_keystrokes("j");
    assert_eq!(selected(&view, cx), "SHOP-1");
    let set = |cx: &mut VisualTestContext, first: Option<bool>| {
        view.update(cx, |app, _| {
            let mut s = model::tests::summary();
            match first {
                // SHOP-3 was decided: it is no longer above.
                Some(true) => {
                    s.tasks.retain(|t| t.key != "SHOP-3");
                    s.approvals.retain(|a| a.id != "a3");
                }
                Some(false) => {
                    s.tasks.retain(|t| t.key != "SHOP-1");
                    s.approvals.retain(|a| a.id != "a1");
                }
                None => {}
            }
            app.store.summary = Some(s);
        });
    };
    set(cx, Some(true));
    assert_eq!(selected(&view, cx), "SHOP-1");
    set(cx, None);
    set(cx, Some(false));
    assert_eq!(selected(&view, cx), "SHOP-4", "the row now in its place");
}

/// A question is answered with the option a digit or a click picked; what needs words opens
/// in Needs you.
#[gpui::test]
fn a_question_is_answered_in_place(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    question(&view, cx);
    cx.simulate_keystrokes("j");
    draw(cx);
    let answers = |asked: &mut UnboundedReceiver<Request>| {
        std::iter::from_fn(|| asked.try_recv().ok())
            .filter_map(|r| match r {
                Request::Decide(DecideParams {
                    approval,
                    decision,
                    answer,
                    ..
                }) => Some((approval, decision, answer.unwrap_or_default())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let sent = |text: &str| vec![("a1".to_owned(), "answer".to_owned(), text.to_owned())];
    cx.simulate_keystrokes("a");
    assert_eq!(answers(&mut asked), sent("Local dates"));
    cx.simulate_keystrokes("2 a");
    assert_eq!(answers(&mut asked), sent("UTC"));
    cx.simulate_keystrokes("9 a");
    assert_eq!(answers(&mut asked), sent("UTC"), "there is no option 9");
    draw(cx);
    let first = cx.debug_bounds("dash-option-0").unwrap();
    cx.simulate_click(first.center(), Modifiers::none());
    cx.simulate_keystrokes("a");
    assert_eq!(answers(&mut asked), sent("Local dates"));

    // A question can't be denied: Needs you says what it takes.
    cx.simulate_keystrokes("x");
    assert!(answers(&mut asked).is_empty());
    view.read_with(cx, |app, _| {
        assert_eq!(app.shell.destination, Destination::NeedsYou);
        assert_eq!(app.needs.selected.as_deref(), Some("a1"));
    });
}

/// The week's usage is asked once, read into the charts, and asked again as it ages; h, l and
/// m work the chart.
#[gpui::test]
fn the_charts_read_the_weeks_usage(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    draw(cx);
    let params = week(&mut asked);
    assert_eq!(params.len(), 1, "asked once, however often it draws");
    let mut report = work::tests::report(work::tests::NOW);
    view.update(cx, |app, cx| {
        assert!(app.dashboard_work().is_none());
        assert!(app.dash.asks(&params[0]));
        report.sessions[0].project = app.current_project().unwrap().name.clone();
        app.dashboard_usage_result(Ok(report), cx);
    });
    draw(cx);
    view.read_with(cx, |app, _| {
        assert_eq!(app.dashboard_work().unwrap().today(), 1_500);
        assert_eq!((app.dash.day, app.dash.tab()), (6, Tab::Time));
    });
    assert!(week(&mut asked).is_empty());
    cx.simulate_keystrokes("h h l h m");
    draw(cx);
    view.read_with(cx, |app, _| {
        assert_eq!((app.dash.day, app.dash.tab()), (4, Tab::Tokens));
        assert_eq!(
            app.dashboard_work().unwrap().days[4],
            Totals::default(),
            "a day without work"
        );
    });
    let day = cx.debug_bounds("dash-day-5").unwrap();
    cx.simulate_click(day.center(), Modifiers::none());
    view.read_with(cx, |app, _| assert_eq!(app.dash.day, 5));

    view.update(cx, |app, cx| {
        app.dash.clock = Some(work::tests::NOW + USAGE_AGE);
        app.dashboard_usage_result(Err("usage is being rebuilt".into()), cx);
    });
    draw(cx);
    assert_eq!(week(&mut asked).len(), 1, "asked again");
    view.read_with(cx, |app, _| {
        assert!(app.dashboard_work().is_none());
        assert_eq!(app.dash.failed(), Some("usage is being rebuilt"));
    });
}

/// The columns stand side by side where they fit and one over the other where they don't, and
/// nothing is wider than the page.
#[gpui::test]
fn the_page_fits_its_width(cx: &mut TestAppContext) {
    let (view, cx, _asked) = open(cx);
    question(&view, cx);
    for (width, beside) in [
        (1600.0, true),
        (1280.0, true),
        (820.0, false),
        (640.0, false),
    ] {
        cx.simulate_resize(size(px(width), px(2400.0)));
        draw(cx);
        let row = cx.debug_bounds("dash-row-0").unwrap();
        let day = cx.debug_bounds("dash-day-6").unwrap();
        assert_eq!(day.left() > row.right(), beside, "{width}");
        assert!(
            day.right() <= px(width) && row.right() <= px(width),
            "{width}"
        );
    }
}

/// A project without tasks asks for the first one.
#[gpui::test]
fn an_empty_project_asks_for_its_first_task(cx: &mut TestAppContext) {
    let (view, cx, _asked) = open(cx);
    view.update(cx, |app, cx| {
        app.store.projects[0].id = "p9".into();
        cx.notify();
    });
    draw(cx);
    view.read_with(cx, |app, _| {
        assert!(app.dashboard_model().unwrap().empty);
        assert_eq!(app.dashboard_selected_key(), None);
    });
    // Nothing to move over, open or decide.
    cx.simulate_keystrokes("j enter a 1");
    view.read_with(cx, |app, _| {
        assert!(!app.on_detail());
        assert_eq!(app.shell.destination, Destination::Dashboard);
    });
}
