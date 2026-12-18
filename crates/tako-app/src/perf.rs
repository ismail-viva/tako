//! Step 8.3: the app's searches under realistic load. Every key typed into the ⌘K palette or
//! the Tasks filter rebuilds its rows, so each keystroke has to fit in a frame (16 ms) with
//! 5,000 tasks, 1,050 sessions and the agents. Ignored in the normal run; `cargo xtask bench`
//! runs it in release. `TAKO_BENCH_SLACK` multiplies the budget on shared CI runners.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::{Duration, Instant};

use crate::keys::bindings::Keymap;
use crate::keys::palette;
use crate::store::{Finder, Found};
use crate::tasks::model::{self, Filters, Sort};

const FRAME_MS: f64 = 16.0;

/// `TAKO_BENCH_SLACK`: how much the time budgets loosen (at least 1).
pub(crate) fn slack() -> f64 {
    std::env::var("TAKO_BENCH_SLACK")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| *s >= 1.0)
        .unwrap_or(1.0)
}

fn finder() -> Finder {
    let words = [
        "csv", "export", "login", "cookie", "build", "theme", "socket", "parser",
    ];
    Finder {
        tasks: (0..5_000)
            .map(|i| Found {
                id: format!("t{i}"),
                label: format!(
                    "PR{:02}-{} {} {} {}",
                    i / 100,
                    i % 100 + 1,
                    words[i % 8],
                    words[(i / 8) % 8],
                    words[(i / 64) % 8]
                ),
                hint: ["backlog", "todo", "in progress", "testing", "done"][i % 5].into(),
            })
            .collect(),
        sessions: (0..1_050)
            .map(|i| Found {
                id: format!("s{i}"),
                label: format!("{}@PR{:02}.{}", ["nova", "orion", "vega"][i % 3], i % 50, i),
                hint: "idle".into(),
            })
            .collect(),
        agents: ["Nova", "Orion", "Vega", "Lyra", "Atlas"]
            .iter()
            .map(|n| Found {
                id: (*n).into(),
                label: (*n).into(),
                hint: "developer".into(),
            })
            .collect(),
        rows: Vec::new(),
    }
}

/// The slowest of `runs` calls of `f`, after one warm-up.
fn slowest(runs: usize, mut f: impl FnMut()) -> Duration {
    f();
    (0..runs)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .max()
        .unwrap()
}

#[test]
#[ignore = "times searches over 5,000 tasks; run with `cargo xtask bench`"]
fn searches_fit_a_frame_per_keystroke() {
    let budget = FRAME_MS * slack();
    let map = Keymap::builtin("mac");
    let finder = finder();
    let board = model::tests::seeded(5_000);
    let typed = "csv export";
    let mut worst_palette = Duration::ZERO;
    let mut worst_tasks = Duration::ZERO;
    for end in 0..=typed.len() {
        let query = &typed[..end];
        worst_palette = worst_palette.max(slowest(5, || {
            let rows = palette::filter(palette::items(&map, &finder, None), query);
            assert!(!rows.is_empty());
        }));
        let f = Filters {
            all_projects: true,
            query: query.into(),
            ..Filters::default()
        };
        worst_tasks = worst_tasks.max(slowest(5, || {
            let _ = model::build(&board, None, &f, Sort::Priority);
        }));
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    println!(
        "palette per keystroke: {:.2} ms; task filter per keystroke: {:.2} ms (budget {budget:.1} ms)",
        ms(worst_palette),
        ms(worst_tasks)
    );
    assert!(ms(worst_palette) < budget, "palette took {worst_palette:?}");
    assert!(ms(worst_tasks) < budget, "task filter took {worst_tasks:?}");
}

const COLD_START_MS: f64 = 400.0;

/// Step 8.3: spawn to first frame of the release app, the median of 5 runs, with a daemon
/// already running (as when you open Tako). Needs a display: on Linux run it under Xvfb.
#[test]
#[ignore = "launches the app 6 times; run with `cargo xtask bench` (Linux: under xvfb-run)"]
fn cold_start_meets_the_budget() {
    use std::io::{BufRead as _, BufReader};
    use std::process::{Command, Stdio};

    if cfg!(target_os = "linux")
        && std::env::var_os("DISPLAY").is_none()
        && std::env::var_os("WAYLAND_DISPLAY").is_none()
    {
        println!("cold start: no display, not measured (run under xvfb-run)");
        return;
    }
    let home = tako_testkit::temp_dir().unwrap();
    let takod = tako_testkit::workspace_bin("takod", "tako-daemon").unwrap();
    let app = tako_testkit::workspace_bin("tako-app", "tako-app").unwrap();
    let mut daemon = Command::new(takod)
        .arg("--exit-on-stdin-close")
        .env("TAKO_HOME", home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut ready = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert!(ready.starts_with("ready "), "takod said {ready:?}");
    let mut runs: Vec<f64> = (0..6)
        .map(|_| {
            // Spawn to the line the app prints once its first frame is drawn.
            let t = Instant::now();
            let mut child = Command::new(&app)
                .arg("--first-frame")
                .env("TAKO_HOME", home.path())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut seen = None;
            for line in BufReader::new(child.stdout.take().unwrap()).lines() {
                if line.unwrap().starts_with("first frame after") {
                    seen = Some(t.elapsed().as_secs_f64() * 1000.0);
                    break;
                }
            }
            let _ = child.wait();
            seen.expect("the app never reported its first frame")
        })
        .skip(1)
        .collect();
    drop(daemon.stdin.take());
    let _ = daemon.wait();
    runs.sort_by(f64::total_cmp);
    let median = runs[runs.len() / 2];
    let budget = COLD_START_MS * slack();
    println!(
        "cold start to first frame: median {median:.1} ms, max {:.1} ms (budget {budget:.0} ms)",
        runs[runs.len() - 1]
    );
    assert!(median < budget, "cold start median {median:.1} ms");
}
