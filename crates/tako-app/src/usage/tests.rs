#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, TestAppContext, VisualTestContext};
use jiff::tz::TimeZone;
use tako_proto::usage::{Bucket, Report, ReportParams, SessionUsage, Totals};

use super::model::{self, Filter, Group, PROJECT_WORK, Range, Tab};
use super::*;
use crate::connection::Request;

/// 2027-01-15 08:00 UTC, a Friday.
const NOW: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;

fn totals(tokens: i64, entries: i64, running: i64, waiting: i64, idle: i64) -> Totals {
    Totals {
        tokens,
        entries,
        running_ms: running * MIN,
        waiting_ms: waiting * MIN,
        idle_ms: idle * MIN,
    }
}

fn session(
    id: &str,
    task: Option<&str>,
    agent: &str,
    cli: &str,
    buckets: &[(u32, Totals)],
) -> SessionUsage {
    let mut sum = Totals::default();
    for (_, t) in buckets {
        sum.add(t);
    }
    SessionUsage {
        session: id.into(),
        handle: format!("{}@x", agent.to_lowercase()),
        project: "Shop".into(),
        task: task.map(Into::into),
        agent: agent.into(),
        cli: cli.into(),
        totals: sum,
        buckets: buckets
            .iter()
            .map(|(at, totals)| Bucket {
                at: *at,
                totals: *totals,
            })
            .collect(),
    }
}

fn report(params: ReportParams) -> Report {
    Report {
        params,
        sessions: vec![
            session(
                "S1",
                Some("SHOP-1"),
                "Nova",
                "claude",
                &[
                    (5, totals(400, 1, 10, 0, 0)),
                    (6, totals(600, 3, 20, 10, 0)),
                ],
            ),
            session(
                "S2",
                Some("SHOP-1"),
                "Orion",
                "codex",
                &[(6, totals(500, 2, 20, 0, 5))],
            ),
            session(
                "S3",
                None,
                "Atlas",
                "claude",
                &[(2, totals(200, 1, 5, 0, 0))],
            ),
        ],
    }
}

fn keys(rows: &[model::Row]) -> Vec<&str> {
    rows.iter().map(|r| r.key.as_str()).collect()
}

/// Groupings, drill-in filters and the chart's buckets add up to takod's per-session totals.
#[test]
fn rows_group_drill_and_sum() {
    let r = report(ReportParams::default());
    let by_task = model::rows(&r, None, Group::Task, Tab::Tokens);
    assert_eq!(keys(&by_task), ["SHOP-1", PROJECT_WORK]);
    assert_eq!(by_task[0].totals.tokens, 1500);
    assert_eq!(by_task[0].sessions, 2);
    assert_eq!(by_task[0].sub, "Shop");
    assert_eq!(by_task[1].sub, "");

    let by_cli = model::rows(&r, None, Group::Cli, Tab::Tokens);
    assert_eq!(keys(&by_cli), ["claude", "codex"]);
    assert_eq!(by_cli[0].totals.tokens, 1200);

    let by_agent = model::rows(&r, None, Group::Agent, Tab::Time);
    assert_eq!(keys(&by_agent), ["Nova", "Orion", "Atlas"]);
    assert_eq!(by_agent[0].measure(Tab::Time), 40 * MIN);
    assert_eq!(by_agent[0].sub, "claude");

    // Drilling into a task shows its agents; the totals follow the filter.
    let f = Filter {
        group: Group::Task,
        key: "SHOP-1".into(),
    };
    assert_eq!(Group::Task.drill(), Group::Agent);
    assert_eq!(
        keys(&model::rows(&r, Some(&f), Group::Agent, Tab::Tokens)),
        ["Nova", "Orion"]
    );
    let (sum, n) = model::total(&r, Some(&f));
    assert_eq!((sum.tokens, sum.entries, n), (1500, 6, 2));
    assert_eq!(f.label(), "Task SHOP-1");

    let series = model::series(&r, None, 7);
    let tokens: Vec<i64> = series.iter().map(|s| s.tokens).collect();
    assert_eq!(tokens, [0, 0, 200, 0, 0, 400, 1100]);
    let (all, _) = model::total(&r, None);
    assert_eq!(tokens.iter().sum::<i64>(), all.tokens);
    assert_eq!(series[6].waiting_ms, 10 * MIN);
}

/// Each range asks for whole buckets ending after now, labelled in the local calendar.
#[test]
fn ranges_cover_now_in_local_buckets() {
    let tz = TimeZone::UTC;
    let (week, labels) = Range::Week.window(NOW, &tz);
    assert_eq!(week.bucket_ms, 24 * 60 * MIN);
    assert_eq!(labels, ["Sat", "Sun", "Mon", "Tue", "Wed", "Thu", "Fri"]);
    assert!(week.from < NOW && NOW < week.to);

    let (today, labels) = Range::Today.window(NOW, &tz);
    assert_eq!((today.to - today.from) / today.bucket_ms, 9);
    assert_eq!(labels.first().map(String::as_str), Some("0"));
    assert_eq!(labels.last().map(String::as_str), Some("8"));

    let (hour, labels) = Range::Hour.window(NOW, &tz);
    assert_eq!(labels.len(), 12);
    assert_eq!(hour.to - hour.from, 60 * MIN);
    assert!(hour.to > NOW);

    let (month, labels) = Range::Month.window(NOW, &tz);
    assert_eq!(labels.len(), 15);
    assert_eq!(labels[0], "Dec 17");
    assert!(month.to > NOW);
    for r in Range::ALL {
        let (p, l) = r.window(NOW, &tz);
        assert_eq!(
            usize::try_from((p.to - p.from) / p.bucket_ms).unwrap(),
            l.len(),
            "{r:?}"
        );
        assert!(l.len() as i64 <= tako_proto::usage::MAX_BUCKETS);
    }
    assert_eq!(Range::Week.step(1), Range::Month);
    assert_eq!(Range::Today.step(-1), Range::Month);
}

#[test]
fn numbers_read_short() {
    assert_eq!(model::tokens(950), "950");
    assert_eq!(model::tokens(12_400), "12.4k");
    assert_eq!(model::tokens(3_100_000), "3.1M");
    assert_eq!(model::duration(0), "0m");
    assert_eq!(model::duration(30_000), "<1m");
    assert_eq!(model::duration(185 * MIN), "3h 05m");
    assert_eq!(model::nice_max(0), 1);
    assert_eq!(model::nice_max(3), 5);
    assert_eq!(model::nice_max(7), 10);
    assert_eq!(model::nice_max(244_000), 250_000);
    assert_eq!(model::nice_max(260_000), 500_000);
    assert_eq!(model::percent(1, 3), 33);
    assert_eq!(model::percent(1, 0), 0);
    let rows = vec![model::Row {
        key: "a,\"b\"".into(),
        totals: totals(10, 2, 3, 4, 5),
        sessions: 1,
        ..model::Row::default()
    }];
    assert_eq!(
        model::csv(Group::Agent, &rows),
        "group,name,tokens,entries,sessions,running_min,waiting_min,idle_min\n\
         agent,\"a,\"\"b\"\"\",10,2,1,3,4,5\n"
    );
}

/// The Usage requests the app sent since the last look, oldest first.
fn sent(asked: &mut UnboundedReceiver<Request>) -> Vec<Option<ReportParams>> {
    let mut out = Vec::new();
    while let Ok(r) = asked.try_recv() {
        if let Request::Usage(p) = r {
            out.push(p);
        }
    }
    out
}

fn last(asked: &mut UnboundedReceiver<Request>) -> ReportParams {
    sent(asked).pop().flatten().expect("a usage request")
}

fn answer(view: &Entity<TakoApp>, cx: &mut VisualTestContext, p: &ReportParams) {
    view.update(cx, |app, cx| app.usage_result(p, Ok(report(*p)), cx));
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn row_keys(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |app, _| {
        app.usage_rows().into_iter().map(|r| r.key).collect()
    })
}

/// Usage asks takod for the week, draws the report, and the keys switch tabs, groupings and
/// ranges (dropping a stale answer), drill in and out, and export the breakdown.
#[gpui::test]
fn usage_keys_drill_and_export(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    view.update(cx, |app, cx| {
        app.usage.clock = Some(NOW);
        app.usage.export_dir = Some(dir.path().to_owned());
        app.go(Destination::Usage, cx);
    });
    cx.run_until_parked();
    let week = last(&mut asked);
    assert_eq!(week, Range::Week.window(NOW, &TimeZone::UTC).0);
    cx.update(|window, cx| window.draw(cx).clear(cx));
    answer(&view, cx, &week);
    assert_eq!(row_keys(&view, cx), ["SHOP-1", PROJECT_WORK]);

    // Working time, by agent: Nova, Orion, Atlas; Enter on Orion shows its tasks.
    cx.simulate_keystrokes("2 b");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    assert_eq!(row_keys(&view, cx), ["Nova", "Orion", "Atlas"]);
    cx.simulate_keystrokes("j enter");
    cx.update(|window, cx| window.draw(cx).clear(cx));
    let (filter, group) = view.read_with(cx, |app, _| (app.usage.filter.clone(), app.usage.group));
    assert_eq!(
        filter,
        Some(Filter {
            group: Group::Agent,
            key: "Orion".into()
        })
    );
    assert_eq!(group, Group::Task);
    assert_eq!(row_keys(&view, cx), ["SHOP-1"]);
    cx.simulate_keystrokes("x");
    assert_eq!(row_keys(&view, cx), ["SHOP-1", PROJECT_WORK]);

    // r asks for the month; the week's answer arriving late is dropped.
    cx.simulate_keystrokes("r");
    let month = last(&mut asked);
    assert_eq!(month, Range::Month.window(NOW, &TimeZone::UTC).0);
    answer(&view, cx, &week);
    assert!(view.read_with(cx, |app, _| app.usage.report.is_none()));
    cx.simulate_keystrokes("e");
    assert!(!dir.path().join("tako-usage.csv").exists());
    answer(&view, cx, &month);

    // e writes the breakdown on show.
    cx.simulate_keystrokes("e");
    let csv = std::fs::read_to_string(dir.path().join("tako-usage.csv")).unwrap();
    assert!(csv.starts_with("group,name,tokens"), "{csv}");
    assert!(csv.contains("task,SHOP-1,1500,6,2,50,10,5"), "{csv}");

    // An error shows its reason; leaving Usage stops the report.
    view.update(cx, |app, cx| {
        app.usage_result(&month, Err("db locked".into()), cx)
    });
    cx.update(|window, cx| window.draw(cx).clear(cx));
    view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
    assert_eq!(sent(&mut asked).last(), Some(&None));
}
