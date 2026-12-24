#![allow(clippy::unwrap_used, clippy::expect_used)]

use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext, size};
use tako_proto::usage::{
    Before, Bucket, Kinds, ModelPrice, ModelUsage, PriceSource, SessionUsage, Spend, StageRun,
};

use super::page::{About, NOT_RECORDED, NOT_REPORTED, PROJECT_WORK, Row};
use super::*;
use crate::connection::{Request, SetupCall};

/// 2027-01-15 08:00 UTC, a Friday.
const NOW: i64 = 1_800_000_000_000;
const MIN: i64 = 60_000;
const DAY: i64 = 24 * HOUR;

fn key(name: &str) -> Key {
    Key {
        name: name.into(),
        within: String::new(),
    }
}

fn time(running: i64, waiting: i64, idle: i64) -> Totals {
    Totals {
        tokens: 0,
        entries: 1,
        running_ms: running * MIN,
        waiting_ms: waiting * MIN,
        idle_ms: idle * MIN,
    }
}

/// `tokens`, a tenth of them output; at `rate` dollars a million when it has a price.
fn spend(tokens: i64, rate: Option<i64>) -> Spend {
    let kinds = Kinds {
        input: tokens * 2 / 10,
        cache_write: tokens / 10,
        cache_read: tokens * 6 / 10,
        output: tokens / 10,
    };
    let at = |n: i64| n * rate.unwrap_or(0);
    Spend {
        tokens,
        kinds,
        priced: if rate.is_some() { tokens } else { 0 },
        cost: Kinds {
            input: at(kinds.input),
            cache_write: at(kinds.cache_write),
            cache_read: at(kinds.cache_read),
            output: at(kinds.output),
        },
    }
}

fn session(
    id: &str,
    (project, workspace): (&str, Option<&str>),
    task: Option<&str>,
    (agent, cli): (&str, &str),
    times: &[(u32, Totals)],
    models: &[(Option<&str>, u32, Spend)],
) -> SessionUsage {
    let mut totals = Totals::default();
    for (_, t) in times {
        totals.add(t);
    }
    totals.tokens = models.iter().map(|(_, _, s)| s.tokens).sum();
    SessionUsage {
        session: id.into(),
        handle: format!("{}@x", agent.to_lowercase()),
        project: project.into(),
        workspace: workspace.map(Into::into),
        task: task.map(Into::into),
        agent: agent.into(),
        cli: cli.into(),
        totals,
        buckets: times
            .iter()
            .map(|(at, totals)| Bucket {
                at: *at,
                totals: *totals,
            })
            .collect(),
        models: models
            .iter()
            .map(|(m, at, s)| ModelUsage {
                model: m.map(Into::into),
                buckets: vec![(*at, *s)],
            })
            .collect(),
    }
}

fn run(session: Option<&str>, stage: &str, attempt: i64, status: &str, at: i64) -> StageRun {
    StageRun {
        session: session.map(Into::into),
        project: "Shop".into(),
        workspace: "Backend".into(),
        task: "SHOP-1".into(),
        agent: session.map(|_| "Nova".into()),
        cli: session.map(|_| "claude".into()),
        stage: stage.into(),
        attempt,
        status: status.into(),
        started_at: at,
        finished_at: Some(at + 5 * MIN),
        model: None,
        spend: spend(if session.is_some() { 1_000 } else { 0 }, Some(1)),
    }
}

/// A week: Nova on two models, Orion on one with no price, Atlas with no model kept, and Mira
/// on a CLI that reports nothing, in another project's Backend.
fn report(params: ReportParams) -> Report {
    let shop = ("Shop", Some("Backend"));
    let sessions = vec![
        session(
            "S1",
            shop,
            Some("SHOP-1"),
            ("Nova", "claude"),
            &[(5, time(10, 0, 0)), (6, time(20, 10, 0))],
            &[
                (Some("opus"), 6, spend(600_000, Some(10))),
                (Some("haiku"), 5, spend(400_000, Some(1))),
            ],
        ),
        session(
            "S2",
            shop,
            Some("SHOP-1"),
            ("Orion", "codex"),
            &[(6, time(20, 0, 5))],
            &[(Some("new"), 6, spend(500_000, None))],
        ),
        session(
            "S3",
            ("Shop", None),
            None,
            ("Atlas", "claude"),
            &[(2, time(5, 0, 0))],
            &[(
                None,
                2,
                Spend {
                    tokens: 200_000,
                    ..Spend::default()
                },
            )],
        ),
        session(
            "S4",
            ("Fleet", Some("Backend")),
            Some("FLT-1"),
            ("Mira", "opencode"),
            &[(4, time(15, 3, 0))],
            &[],
        ),
    ];
    let day = |i: i64| params.from + i * DAY;
    let price = |model: &str, source, rate: Option<i64>| {
        let price = rate.map(|r| Kinds {
            input: r * 1_000_000,
            cache_write: r * 1_000_000,
            cache_read: r * 1_000_000,
            output: r * 1_000_000,
        });
        ModelPrice {
            model: model.into(),
            source,
            price,
            built_in: price,
            more_above: None,
        }
    };
    let old = |at: u32| {
        vec![session(
            "S0",
            shop,
            Some("SHOP-0"),
            ("Nova", "claude"),
            &[(at, time(60, 0, 0))],
            &[(Some("opus"), at, spend(500_000, Some(10)))],
        )]
    };
    let until = params.from - 7 * DAY + (NOW - params.from);
    Report {
        params,
        sessions,
        runs: vec![
            run(Some("S1"), "Build", 2, "passed", day(6) + HOUR),
            run(Some("S1"), "Build", 1, "failed", day(6)),
            run(None, "Plan", 1, "skipped", day(5)),
        ],
        prices: vec![
            price("haiku", PriceSource::BuiltIn, Some(1)),
            price("new", PriceSource::Missing, None),
            price("opus", PriceSource::BuiltIn, Some(10)),
        ],
        before: Before {
            sessions: old(6),
            so_far: old(0),
            until,
            runs: vec![
                run(Some("S0"), "Build", 1, "passed", until + HOUR),
                run(Some("S0"), "Build", 1, "passed", until - HOUR),
            ],
        },
    }
}

fn week() -> Report {
    report(Range::Week.window(NOW, &TimeZone::UTC, None).0)
}

fn shown(measure: Measure, group: Group, filters: &Filters, hot: Option<&(Group, Key)>) -> Page {
    page::page(
        &week(),
        Ask {
            measure,
            group,
            filters,
            hot,
        },
    )
}

fn names(rows: &[Row]) -> Vec<&str> {
    rows.iter().map(|r| r.key.name.as_str()).collect()
}

/// Every number is a sum of the same facts: the cards, the bars, and each grouping.
#[test]
fn a_page_adds_up() {
    let all = Filters::default();
    for m in Measure::ALL {
        let p = shown(m, Group::Task, &all, None);
        let total = m.of(&p.total);
        assert_eq!(p.bars.iter().map(|b| m.of(b)).sum::<i64>(), total, "{m:?}");
        for g in Group::ALL {
            let p = shown(m, g, &all, None);
            let rows: i64 = p.rows.iter().map(|r| m.of(&r.sum)).sum();
            assert_eq!(rows, total, "{m:?} by {g:?}");
        }
    }
    let p = shown(Measure::Tokens, Group::Task, &all, None);
    assert_eq!(p.sessions, 4);
    assert_eq!(p.total.spend.tokens, 1_700_000);
    assert_eq!(p.total.spend.priced, 1_000_000);
    // 600k at $10 and 400k at $1 a million.
    assert_eq!(p.total.spend.cost.total(), 6_400_000);
    assert_eq!((p.total.runs, p.total.passed, p.total.failed), (3, 1, 1));
    assert_eq!(names(&p.rows), ["SHOP-1", PROJECT_WORK, "FLT-1"]);
    assert_eq!((p.rows[0].sub.as_str(), p.rows[0].sessions), ("Shop", 2));
    assert_eq!(p.rows[0].sum.runs, 3);
    assert_eq!(p.rows[2].sum.tokens(), "—");
    assert_eq!(p.unpriced, ["new"]);

    // The part of last week that has passed of this one, and each of its bars.
    assert_eq!(p.before.spend.tokens, 500_000);
    assert_eq!(p.before.runs, 1);
    assert_eq!(p.was, [0, 0, 0, 0, 0, 0, 500_000]);
}

/// A session's time counts for the model it used most; tokens with no model, and sessions with
/// no tokens, say so.
#[test]
fn models_take_their_sessions_time() {
    let p = shown(Measure::Time, Group::Model, &Filters::default(), None);
    assert_eq!(
        names(&p.rows),
        ["opus", "new", NOT_REPORTED, NOT_RECORDED, "haiku"]
    );
    let of = |name: &str| p.rows.iter().find(|r| r.key.name == name).unwrap();
    assert_eq!(of("opus").sum.time.running_ms, 30 * MIN);
    assert_eq!(of("opus").sum.runs, 2);
    assert_eq!(of("new").sum.cost(), "No price");
    assert_eq!(of(NOT_RECORDED).sum.cost(), "—");
    let p = shown(Measure::Tokens, Group::Model, &Filters::default(), None);
    assert_eq!(
        names(&p.rows),
        ["opus", "new", "haiku", NOT_RECORDED, NOT_REPORTED]
    );
}

/// Filters narrow every part of the page, and two projects' workspaces of one name stay apart.
#[test]
fn filters_narrow_everything() {
    let all = shown(Measure::Tokens, Group::Workspace, &Filters::default(), None);
    let backends: Vec<&Key> = all.choices[1]
        .iter()
        .filter(|k| k.name == "Backend")
        .collect();
    assert_eq!(backends.len(), 2);
    let mut f = Filters::default();
    f.picks[1] = Some(backends[0].clone());
    assert_eq!(backends[0].within, "Fleet");
    let p = shown(Measure::Time, Group::Agent, &f, None);
    assert_eq!(names(&p.rows), ["Mira"]);
    assert!(p.history.is_empty());
    assert_eq!(p.choices, all.choices, "the lists keep what can be picked");

    // Nova, on haiku only: no time, which is opus's, and no runs.
    let mut f = Filters::default();
    f.picks[2] = Some(key("Nova"));
    f.picks[3] = Some(key("haiku"));
    let p = shown(Measure::Tokens, Group::Task, &f, None);
    assert_eq!(p.total.spend.tokens, 400_000);
    assert_eq!(p.total.time.running_ms, 0);
    f.picks[3] = None;
    f.drill = Some((Group::Task, key("SHOP-1")));
    let p = shown(Measure::Tokens, Group::Agent, &f, None);
    assert_eq!(p.total.spend.tokens, 1_000_000);
    assert_eq!(p.history, [0, 1]);
    f.drill = Some((Group::Task, key("FLT-1")));
    let p = shown(Measure::Tokens, Group::Agent, &f, None);
    assert!(p.empty && !p.blank);
}

/// What is pointed at is told apart in every bar.
#[test]
fn a_hot_model_splits_the_bars() {
    let hot = (Group::Model, key("opus"));
    let p = shown(
        Measure::Tokens,
        Group::Task,
        &Filters::default(),
        Some(&hot),
    );
    assert_eq!(p.hot, Some(vec![0, 0, 0, 0, 0, 0, 600_000]));
    assert_eq!(p.bars[6].spend.tokens, 1_100_000);
}

#[test]
fn what_is_worth_knowing() {
    let p = shown(Measure::Tokens, Group::Task, &Filters::default(), None);
    let said: Vec<(&str, &str)> = p
        .insights
        .iter()
        .map(|i| (i.head.as_str(), i.sub.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("opus is 94% of the cost", "It used 35% of the tokens."),
            ("Agents waited 13m for you", "Longest on SHOP-1: 10m."),
            (
                "1 repeat run used 1.0k tokens",
                "Stages run again, 0% of all tokens."
            ),
        ]
    );
    let note = page::price_note(&p);
    assert_eq!(note, "new has no price, so its tokens aren't in the cost.");
    let mut f = Filters::default();
    f.picks[2] = Some(key("Atlas"));
    let p = shown(Measure::Tokens, Group::Task, &f, None);
    assert_eq!(p.insights[0].about, About::Nothing);
    assert!(page::price_note(&p).starts_with("200k tokens were stored without"));
}

/// Each range asks for whole buckets ending after now, labelled in the local calendar.
#[test]
fn ranges_cover_now_in_local_buckets() {
    let tz = TimeZone::UTC;
    let short = |l: &[Label]| l.iter().map(|l| l.short.clone()).collect::<Vec<_>>();
    let (week, labels) = Range::Week.window(NOW, &tz, None);
    assert_eq!(week.bucket_ms, DAY);
    assert!(week.detail);
    assert_eq!(
        short(&labels),
        ["Sat", "Sun", "Mon", "Tue", "Wed", "Thu", "Fri"]
    );
    assert_eq!(labels[6].long, "Fri 15 Jan");
    assert!(week.from < NOW && NOW < week.to);

    let (today, labels) = Range::Today.window(NOW, &tz, None);
    assert_eq!((today.to - today.from) / today.bucket_ms, 9);
    assert_eq!(labels[0].short, "0");
    assert_eq!(labels[8].long, "Fri 15 Jan, 08:00");

    let (hour, labels) = Range::Hour.window(NOW, &tz, None);
    assert_eq!(labels.len(), 12);
    assert_eq!(hour.to - hour.from, 60 * MIN);
    assert!(hour.to > NOW);

    let (month, labels) = Range::Month.window(NOW, &tz, None);
    assert_eq!(labels.len(), 15);
    assert_eq!(labels[0].short, "Dec 17");
    assert!(month.to > NOW);
    for r in Range::ALL {
        let (p, l) = r.window(NOW, &tz, None);
        assert_eq!(
            usize::try_from((p.to - p.from) / p.bucket_ms).unwrap(),
            l.len(),
            "{r:?}"
        );
        assert!(l.len() as i64 <= tako_proto::usage::MAX_BUCKETS);
    }
    assert_eq!(Range::Week.step(1), Range::Month);
    assert_eq!(Range::Today.step(-1), Range::Custom);
}

/// A range of your own is by day up to a month, then by as many days as keep its bars few.
#[test]
fn your_own_range_stays_readable() {
    let tz = TimeZone::UTC;
    let day = |s: &str| s.parse::<Date>().unwrap();
    let days = |from: &str, to: &str| {
        let (p, l) = Range::Custom.window(NOW, &tz, Some((day(from), day(to))));
        assert_eq!((p.to - p.from) / p.bucket_ms, l.len() as i64);
        ((p.to - p.from) / DAY, p.bucket_ms / DAY, l)
    };
    let (long, step, labels) = days("2027-01-01", "2027-01-05");
    assert_eq!((long, step), (5, 1));
    assert_eq!(labels[0].short, "Jan 1");
    assert_eq!(labels[4].short, "5");
    assert_eq!(days("2027-01-05", "2027-01-05").2.len(), 1);
    let (long, step, labels) = days("2026-01-01", "2026-12-31");
    assert_eq!((step, labels.len()), (12, 31));
    assert!(long >= 365);

    let today = day("2027-01-15");
    let typed = |from: &str, to: &str| {
        Dates {
            text: [from.into(), to.into()],
            ..Dates::default()
        }
        .days(today)
        .map_err(|(at, _)| at)
    };
    assert!(typed("2027-01-15", "2027-01-15").is_ok());
    assert_eq!(typed("2027-01-1", "2027-01-15"), Err(0));
    assert_eq!(typed("2027-01-14", "2027-01-13"), Err(0));
    assert_eq!(typed("2027-01-14", "2027-01-16"), Err(1));
}

#[test]
fn exported_names_are_text() {
    assert_eq!(page::field("claude-opus-4-5"), "claude-opus-4-5");
    assert_eq!(page::field("a, \"b\""), "\"a, \"\"b\"\"\"");
    assert_eq!(page::field("=1+1"), "'=1+1");
    assert_eq!(page::field("@SUM(A1,A2)"), "\"'@SUM(A1,A2)\"");
}

#[test]
fn numbers_read_short() {
    assert_eq!(model::tokens(950), "950");
    assert_eq!(model::tokens(12_400), "12.4k");
    assert_eq!(model::tokens(3_100_000), "3.1M");
    assert_eq!(model::duration(0), "0m");
    assert_eq!(model::duration(30_000), "<1m");
    assert_eq!(model::duration(185 * MIN), "3h 05m");
    assert_eq!(model::dollars(0), "$0.00");
    assert_eq!(model::dollars(900), "<$0.01");
    assert_eq!(model::dollars(12_404_999), "$12.40");
    assert_eq!(model::dollars(12_995_000), "$13.00");
    assert_eq!(model::nice_max(0), 1);
    assert_eq!(model::nice_max(3), 5);
    assert_eq!(model::nice_max(7), 10);
    assert_eq!(model::nice_max(244_000), 250_000);
    assert_eq!(model::nice_max(260_000), 500_000);
    assert_eq!(model::percent(1, 3), 33);
    assert_eq!(model::percent(1, 0), 0);
    assert_eq!(page::change(150, 100), Some((true, 50)));
    assert_eq!(page::change(50, 100), Some((false, 50)));
    assert_eq!(page::change(50, 0), None);

    // The axis' thirds are round, whatever is measured.
    let ticks = |m: Measure, max: i64| {
        let step = m.step(max);
        assert!(step * 3 >= max, "{m:?} {max}");
        (1..4).map(|i| m.tick(step * i, step)).collect::<Vec<_>>()
    };
    assert_eq!(ticks(Measure::Cost, 6_400_000), ["$2.50", "$5.00", "$7.50"]);
    assert_eq!(ticks(Measure::Cost, 26_000_000), ["$10", "$20", "$30"]);
    assert_eq!(ticks(Measure::Cost, 0), ["$0.01", "$0.02", "$0.03"]);
    assert_eq!(ticks(Measure::Runs, 7), ["5", "10", "15"]);
    assert_eq!(ticks(Measure::Tokens, 1_100_000), ["500k", "1M", "1.5M"]);
    assert_eq!(ticks(Measure::Time, 8 * HOUR), ["5h", "10h", "15h"]);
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

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

fn answer(view: &Entity<TakoApp>, cx: &mut VisualTestContext, p: &ReportParams) {
    view.update(cx, |app, cx| app.usage_result(p, Ok(report(*p)), cx));
    draw(cx);
}

fn row_names(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Vec<String> {
    draw(cx);
    view.read_with(cx, |app, _| {
        let rows = &app.usage.page.rows;
        rows.iter().map(|r| r.key.name.clone()).collect()
    })
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    draw(cx);
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}"));
    cx.simulate_click(at.center(), Modifiers::default());
    draw(cx);
}

fn open_week<'a>(
    dir: &std::path::Path,
    cx: &'a mut TestAppContext,
) -> (
    Entity<TakoApp>,
    &'a mut VisualTestContext,
    UnboundedReceiver<Request>,
    ReportParams,
) {
    let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
    cx.simulate_resize(size(px(1440.0), px(1300.0)));
    view.update(cx, |app, cx| {
        app.usage.clock = Some(NOW);
        app.usage.export_dir = Some(dir.to_owned());
        app.go(Destination::Usage, cx);
    });
    cx.run_until_parked();
    let week = last(&mut asked);
    assert_eq!(week, Range::Week.window(NOW, &TimeZone::UTC, None).0);
    draw(cx);
    answer(&view, cx, &week);
    (view, cx, asked, week)
}

/// The keys pick what is measured, how it's grouped and which range it's of (dropping a stale
/// answer), drill in and out, and export the list on show.
#[gpui::test]
fn usage_keys_drill_and_export(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx, mut asked, week) = open_week(dir.path(), cx);
    assert_eq!(row_names(&view, cx), ["SHOP-1", PROJECT_WORK, "FLT-1"]);

    // Working time, by agent; Enter on the second shows its tasks.
    cx.simulate_keystrokes("2 b");
    assert_eq!(
        row_names(&view, cx),
        ["Nova", "Orion", "Mira", "Atlas", "No agent"]
    );
    cx.simulate_keystrokes("j enter");
    assert_eq!(row_names(&view, cx), ["SHOP-1"]);
    view.read_with(cx, |app, _| {
        assert_eq!(app.usage.filters.drill, Some((Group::Agent, key("Orion"))));
        assert_eq!(app.usage.group, Group::Task);
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(row_names(&view, cx).len(), 3);

    // a goes through the agents, m through the models, and Escape clears both.
    cx.simulate_keystrokes("a a m");
    view.read_with(cx, |app, _| {
        let picks = &app.usage.filters.picks;
        assert_eq!(picks[2], Some(key("Mira")));
        assert_eq!(picks[3], Some(key(NOT_RECORDED)));
        assert!(app.usage.page.empty);
    });
    draw(cx);
    cx.simulate_keystrokes("escape");

    // 4 shows the runs, newest first; Enter opens a run's task.
    cx.simulate_keystrokes("4");
    draw(cx);
    view.read_with(cx, |app, _| {
        assert_eq!(app.usage.list, List::History);
        assert_eq!(app.usage.page.history, [0, 1, 2]);
    });
    cx.simulate_keystrokes("e v");
    let csv = std::fs::read_to_string(dir.path().join("tako-stage-runs.csv")).unwrap();
    assert!(
        csv.contains("2027-01-15T01:00:00Z,2027-01-15T01:05:00Z,Build,2,SHOP-1,Shop,Backend,Nova"),
        "{csv}"
    );

    // r asks for the month; the week's answer arriving late is dropped.
    cx.simulate_keystrokes("r");
    let month = last(&mut asked);
    assert_eq!(month, Range::Month.window(NOW, &TimeZone::UTC, None).0);
    answer(&view, cx, &week);
    assert!(view.read_with(cx, |app, _| app.usage.report.is_none()));
    cx.simulate_keystrokes("e");
    assert!(!dir.path().join("tako-usage.csv").exists());
    answer(&view, cx, &month);
    cx.simulate_keystrokes("e");
    let csv = std::fs::read_to_string(dir.path().join("tako-usage.csv")).unwrap();
    assert!(csv.starts_with("group,name,project,tokens"), "{csv}");
    assert!(
        csv.contains("task,SHOP-1,Shop,1500000,300000,150000,900000,150000,6.4000,2,50,10,5,3,1"),
        "{csv}"
    );

    // An error shows its reason; leaving Usage stops the report.
    view.update(cx, |app, cx| {
        app.usage_result(&month, Err("db locked".into()), cx)
    });
    draw(cx);
    view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
    assert_eq!(sent(&mut asked).last(), Some(&None));
}

/// The mouse does it all too: a card, a filter's list, a model beside the chart, a bar.
#[gpui::test]
fn usage_answers_the_mouse(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx, _asked, _) = open_week(dir.path(), cx);
    click(cx, "usage-card-2");
    view.read_with(cx, |app, _| assert_eq!(app.usage.measure, Measure::Cost));

    click(cx, "usage-pick-w");
    view.read_with(cx, |app, _| assert_eq!(app.usage.menu, Some(1)));
    click(cx, "usage-option-1");
    view.read_with(cx, |app, _| {
        let picked = app.usage.filters.picks[1].clone().unwrap();
        assert_eq!(
            (picked.name.as_str(), picked.within.as_str()),
            ("Backend", "Fleet")
        );
        assert_eq!(app.usage.menu, None);
    });
    click(cx, "usage-clear");
    view.read_with(cx, |app, _| assert!(!app.usage.filters.any()));

    // Pointing at a model splits the bars; a click keeps only it, another one lets go.
    let at = cx.debug_bounds("usage-rank-model-0").unwrap().center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    draw(cx);
    view.read_with(cx, |app, _| {
        assert_eq!(app.usage.hot, Some((Group::Model, key("opus"))));
        assert!(app.usage.page.hot.is_some());
    });
    click(cx, "usage-rank-model-0");
    view.read_with(cx, |app, _| {
        assert_eq!(app.usage.filters.picks[3], Some(key("opus")));
    });
    click(cx, "usage-rank-model-0");
    view.read_with(cx, |app, _| assert!(!app.usage.filters.any()));

    let at = cx.debug_bounds("usage-bar-6").unwrap().center();
    cx.simulate_mouse_move(at, None, Modifiers::default());
    draw(cx);
    view.read_with(cx, |app, _| assert_eq!(app.usage.bar, Some(6)));

    // Every size and measure draws.
    for w in [1440.0, 1000.0, 680.0, 380.0] {
        cx.simulate_resize(size(px(w), px(800.0)));
        for k in ["1", "2", "3", "4", "v", "v"] {
            cx.simulate_keystrokes(k);
            draw(cx);
        }
    }
}

/// Custom takes two days; bad ones say why and keep the range that shows.
#[gpui::test]
fn your_own_days(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx, mut asked, _) = open_week(dir.path(), cx);
    cx.simulate_keystrokes("r r");
    let two_weeks = last(&mut asked);
    assert_eq!((two_weeks.to - two_weeks.from) / DAY, 14);
    // Its keys go to the days, not to the page.
    cx.simulate_keystrokes("tab backspace backspace 0 1 enter");
    draw(cx);
    view.read_with(cx, |app, _| {
        let d = app.usage.dates.as_ref().unwrap();
        assert_eq!(d.text, ["2027-01-02", "2027-01-01"]);
        assert_eq!((d.at, d.error.is_some()), (0, true));
        assert_eq!(app.usage.measure, Measure::Tokens);
    });
    assert!(sent(&mut asked).is_empty());
    cx.simulate_keystrokes("backspace 1 enter");
    draw(cx);
    let day = last(&mut asked);
    assert_eq!((day.to - day.from, day.bucket_ms), (DAY, DAY));
    view.read_with(cx, |app, _| assert!(app.usage.dates.is_none()));
    // Opened again, Escape leaves the range as it was.
    click(cx, "usage-range-6");
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| {
        assert!(app.usage.dates.is_none());
        assert_eq!(app.usage.range, Range::Custom);
    });
    assert!(sent(&mut asked).is_empty());
}

/// c opens the prices; typing one and Enter saves it, and takod's answer closes the sheet.
#[gpui::test]
fn prices_are_saved(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (view, cx, mut asked, _) = open_week(dir.path(), cx);
    cx.simulate_keystrokes("c");
    draw(cx);
    cx.simulate_keystrokes("2 enter");
    draw(cx);
    view.read_with(cx, |app, _| {
        let s = app.usage.sheet.as_ref().unwrap();
        assert_eq!((s.at, s.saving), ((1, 3), false));
        assert!(s.error.is_some());
    });
    cx.simulate_keystrokes("1 0 enter");
    let mut call = None;
    while let Ok(r) = asked.try_recv() {
        if let Request::Setup(SetupCall::SetSetting(p)) = r {
            call = Some(p);
        }
    }
    let call = call.expect("setting.set");
    assert_eq!(call.key, "usage.model_prices");
    assert_eq!(
        call.value,
        serde_json::json!({"new": {"input": 2.0, "output": 10.0}})
    );
    view.update(cx, |app, cx| app.setup_done(Err("read-only".into()), cx));
    view.read_with(cx, |app, _| {
        let s = app.usage.sheet.as_ref().unwrap();
        assert_eq!(s.error.as_deref(), Some("read-only"));
    });
    cx.simulate_keystrokes("enter");
    view.update(cx, |app, cx| app.setup_done(Ok("saved".into()), cx));
    view.read_with(cx, |app, _| assert!(app.usage.sheet.is_none()));
    // Escape drops what was typed.
    cx.simulate_keystrokes("c 9 escape");
    view.read_with(cx, |app, _| assert!(app.usage.sheet.is_none()));
}
