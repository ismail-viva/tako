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
            let rows = palette::filter(palette::items(&map, &finder, &[], |_| true), query);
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

/// One frame at 120 Hz.
const DRAW_MS: f64 = 8.0;

/// The board and the list draw 5,000 tasks within a frame.
#[gpui::test]
#[ignore = "times frames; run with `cargo xtask bench`"]
fn frames_are_drawn_in_time(cx: &mut gpui::TestAppContext) {
    let budget = DRAW_MS * slack();
    let [board, list] =
        crate::tasks::tests::best_frames(5_000, cx).map(|d| d.as_secs_f64() * 1000.0);
    println!("one frame: board {board:.2} ms, list {list:.2} ms (budget {budget:.1} ms)");
    assert!(board < budget, "the board took {board:.2} ms");
    assert!(list < budget, "the list took {list:.2} ms");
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

const BURST: u32 = 10;
const BURST_MS: f64 = 500.0;
const REFRESH_MS: f64 = 50.0;

/// A home with 50 projects, 5,000 tasks, 5 agents and 1,000 closed sessions.
fn seed_home(home: &std::path::Path) -> Vec<String> {
    use tako_core::UnixMs;
    use tako_core::ids::{AgentId, ProjectId, SessionId, TaskId};
    use tako_core::status::{
        AgentStatus, CloseReason, LifecycleState, SessionStatus, StopReason, WorktreeMode,
    };
    use tako_db::repo::{
        self, agent::Agent, cli_adapter::CliAdapter, project::Project, session::AgentSession,
        task::Task,
    };

    let at = |n: u32| UnixMs::from_millis(1_800_000_000_000 + i64::from(n));
    let words = [
        "csv", "export", "login", "cookie", "build", "theme", "socket", "parser",
    ];
    let conn = tako_db::open(&home.join("tako.db")).unwrap();
    tako_db::seed::seed_builtins(&conn).unwrap();
    conn.execute_batch("BEGIN").unwrap();
    let adapter = repo::list::<CliAdapter>(&conn).unwrap().remove(0);
    let names = ["Nova", "Orion", "Vega", "Lyra", "Atlas"];
    let agents: Vec<AgentId> = (0..5u32)
        .map(|i| {
            let name = names[i as usize];
            repo::insert(
                &conn,
                AgentId::from_parts(at(i), u128::from(i)),
                &Agent {
                    name: name.into(),
                    code_name: name.to_lowercase().parse().unwrap(),
                    role: tako_core::role::DEVELOPER.parse().unwrap(),
                    title: None,
                    icon: None,
                    color: None,
                    status: AgentStatus::Active,
                    rank: i64::from(i) + 1,
                    instructions: None,
                    permissions_json: "{}".into(),
                    cli_adapter_id: adapter.id,
                    model: None,
                    model_economy: None,
                    model_performance: None,
                    extra_args: None,
                    default_worktree_mode: WorktreeMode::Shared,
                    max_concurrent_sessions: 50,
                },
            )
            .unwrap()
            .id
        })
        .collect();
    let states = [
        LifecycleState::Backlog,
        LifecycleState::Ready,
        LifecycleState::InProgress,
        LifecycleState::Blocked,
        LifecycleState::AwaitingApproval,
        LifecycleState::Done,
    ];
    let mut tasks = Vec::new();
    let mut projects = Vec::new();
    for p in 0..50u32 {
        let project = repo::insert(
            &conn,
            ProjectId::from_parts(at(p), u128::from(p)),
            &Project {
                name: format!("Project {p:02}"),
                key_prefix: format!("PR{p:02}").parse().unwrap(),
                description: Some(words.join(" ")),
                lead_agent_id: None,
                next_task_no: 1,
                archived_at: None,
            },
        )
        .unwrap()
        .id;
        projects.push(project);
        for t in 0..100u32 {
            let n = p * 100 + t;
            let i = n as usize;
            let state = states[i % 6];
            let id = TaskId::from_parts(at(n), u128::from(n));
            repo::task::insert(&conn, id, project, |key| Task {
                project_id: project,
                branch_name: format!("tako/{}", key.to_string().to_lowercase()),
                key,
                title: format!(
                    "{} {} {}",
                    words[i % 8],
                    words[(i / 8) % 8],
                    words[(i / 64) % 8]
                ),
                description: Some(words.join(" ").repeat(4)),
                goal: None,
                scope: None,
                acceptance_criteria: None,
                definition_of_done: None,
                risks: None,
                blocked_reason: None,
                priority: n % 5,
                lead_agent_id: Some(agents[i % 5]),
                iteration: 1,
                parent_task_id: None,
                created_by_agent_id: None,
                queued_at: (state == LifecycleState::Ready).then(|| at(n)),
                due_at: None,
                started_at: None,
                completed_at: None,
            })
            .unwrap();
            conn.execute(
                "UPDATE task SET lifecycle_state = ?2 WHERE id = ?1",
                [id.to_string(), state.to_string()],
            )
            .unwrap();
            tasks.push(id.to_string());
        }
    }
    for s in 0..1_000u32 {
        let i = s as usize;
        repo::insert(
            &conn,
            SessionId::from_parts(at(s), u128::from(s)),
            &AgentSession {
                assignment_id: None,
                project_id: projects[i % 50],
                agent_id: agents[i % 5],
                task_id: None,
                task_workspace_id: None,
                seq: s + 1,
                handle: format!("{}@PR{:02}.{}", names[i % 5].to_lowercase(), s % 50, s + 1),
                status: SessionStatus::Closed,
                stop_reason: Some(StopReason::Shutdown),
                worktree_mode: WorktreeMode::Shared,
                worktree_path: home.join("wt").display().to_string(),
                branch: format!("tako/s{s}"),
                pid: None,
                cols: Some(200),
                rows: Some(50),
                resume_token: None,
                transcript_path: None,
                transcript_offset: 0,
                token_hash: tako_proto::token::hash(&format!("t{s}")),
                last_output_at: None,
                last_heartbeat_at: None,
                last_attached_at: None,
                started_at: Some(at(0)),
                stopped_at: Some(at(1)),
                completed_at: None,
                closed_at: Some(at(2)),
                closed_reason: Some(CloseReason::TaskFinished),
                model: None,
            },
        )
        .unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();
    tasks
}

/// Applies every update until none comes for `quiet`: when the last one came, the time the
/// window's thread spent on them (the reducer, and the Tasks rows when the board changed), and
/// how many there were.
fn settle(
    rx: &mut futures::channel::mpsc::UnboundedReceiver<crate::store::Update>,
    store: &mut crate::store::Store,
    quiet: Duration,
) -> (Instant, Duration, u32) {
    let (mut last, mut work, mut n) = (Instant::now(), Duration::ZERO, 0);
    loop {
        match rx.try_recv() {
            Ok(update) => {
                let board = matches!(update, crate::store::Update::Board(_));
                let t = Instant::now();
                store.apply(update);
                if let Some(b) = store.board.as_ref().filter(|_| board) {
                    let _ = model::build(b, None, &Filters::default(), Sort::Priority);
                }
                work += t.elapsed();
                last = Instant::now();
                n += 1;
            }
            Err(futures::channel::mpsc::TryRecvError::Closed) => panic!("the connection ended"),
            Err(_) if last.elapsed() > quiet => return (last, work, n),
            Err(_) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// Phase B's budget: ten task changes at once on a 5,000-task home. The app is up to date
/// again within half a second, and the window's thread spends under 50 ms per change on it
/// (three frames; more reads as a stutter while typing or scrolling).
#[test]
#[ignore = "seeds 5,000 tasks and runs takod; run with `cargo xtask bench`"]
fn a_burst_of_task_events_meets_the_budget() {
    use crate::connection::{Request, spawn};
    use tako_proto::setup::TaskPriorityParams;

    let home = tako_testkit::temp_dir().unwrap();
    let tasks = seed_home(home.path());
    let launcher = tako_client::launch::Launcher {
        takod: tako_testkit::workspace_bin("takod", "tako-daemon").unwrap(),
        home: Some(home.path().to_path_buf()),
    };
    let paths = tako_client::paths::Paths::under(home.path());
    let (mut rx, control) = spawn(paths, launcher).unwrap();
    let mut store = crate::store::Store::default();
    let (_, _, first) = settle(&mut rx, &mut store, Duration::from_secs(3));
    assert_eq!(
        store.board.as_ref().map(|b| b.tasks.len()),
        Some(5_000),
        "the board after {first} updates"
    );

    let mut runs = Vec::new();
    for run in 0..3u32 {
        let started = Instant::now();
        for i in 0..BURST {
            let id = tasks[(run * BURST + i) as usize * 7].clone();
            let priority = (run + i) % 4 + if (run + i) % 5 == 0 { 1 } else { 0 };
            assert!(control.send(Request::SetPriority(TaskPriorityParams { id, priority })));
        }
        let (last, work, n) = settle(&mut rx, &mut store, Duration::from_secs(2));
        runs.push((last - started, work, n));
    }
    drop(control);
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    runs.sort_by_key(|r| r.0);
    let (total, work, n) = runs[1];
    let (budget, refresh) = (BURST_MS * slack(), REFRESH_MS * slack());
    let per_change = ms(work) / f64::from(BURST);
    println!(
        "{BURST} task changes at once: up to date after {:.0} ms (budget {budget:.0} ms), \
         {per_change:.1} ms of the window's thread per change (budget {refresh:.0} ms), {n} updates",
        ms(total)
    );
    assert!(ms(total) < budget, "took {total:?}");
    assert!(per_change < refresh, "{per_change:.1} ms per change");
}
