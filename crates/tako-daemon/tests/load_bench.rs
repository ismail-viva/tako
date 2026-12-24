//! Step 8.3: the daemon under realistic load. One seeder fills a `TAKO_HOME` with 50 projects,
//! 5,000 tasks, 1,050 sessions (50 of them interrupted, 20 with a worktree to resume into) and
//! 1 million transcript entries; then a real takod is checked against the testing budgets:
//!
//! - start to ready with 50 interrupted sessions queued to resume (200 ms);
//! - memory per idle session with 10,000 lines of scrollback (15 MB, Linux);
//! - idle CPU with 20 idle sessions (1%, Linux);
//! - local RPC round trip, p99 of 2,000 pings (2 ms);
//! - transcript search over RPC across the 1 million entries, median of 5 (50 ms);
//! - the reads the app makes on every change (task board, dashboard, activity feed) with
//!   5,000 tasks, median, held to a guard (100 ms) so they can't quietly grow.
//!
//! Ignored in the normal run (the fill takes minutes); `cargo xtask bench` runs it in release.
//! `TAKO_BENCH_SLACK` multiplies the time and CPU budgets (CI's shared runners set it; memory
//! is never loosened). `TAKO_BENCH_HOME` keeps the seeded home there (and reuses it), so the
//! app can be profiled against it: `TAKO_HOME=<dir> tako-app`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use tako_client::Client;
use tako_core::ids::{AgentId, ProjectId, SessionId, TaskId, TranscriptEntryId};
use tako_core::status::{
    AgentStatus, CloseReason, LifecycleState, SessionStatus, StopReason, TranscriptKind,
    WorktreeMode,
};
use tako_core::{TaskKey, UnixMs};
use tako_db::repo::{
    self, agent::Agent, cli_adapter::CliAdapter, project::Project, session::AgentSession,
    task::Task, transcript,
};
use tako_proto::PROTOCOL_VERSION;
use tako_proto::detail::TaskRef;
use tako_proto::methods::{HelloParams, Ping};
use tako_proto::setup::{
    ActivityFeed, DashboardCounts, DashboardSummary, FeedParams, TaskBoard, TaskDetail,
};
use tako_proto::transcript::{QueryParams, TranscriptQuery};

const PROJECTS: u32 = 50;
const TASKS_PER_PROJECT: u32 = 100;
const AGENTS: u32 = 5;
const CLOSED_SESSIONS: u32 = 1_000;
const INTERRUPTED: u32 = 50;
const LIVE: u32 = 20;
const ENTRIES: u32 = 1_000_000;
const SCROLLBACK: usize = 10_000;
const T0: i64 = 1_800_000_000_000;

const START_BUDGET_MS: f64 = 200.0;
const MEMORY_PER_SESSION_MB: f64 = 15.0;
const IDLE_CPU_PERCENT: f64 = 1.0;
const RPC_P99_MS: f64 = 2.0;
const SEARCH_MS: f64 = 50.0;
/// Not a plan budget: a whole screen's list (5,000 tasks, about 1.8 MB) read in one answer.
const READ_MS: f64 = 100.0;

const WORDS: &[&str] = &[
    "the",
    "test",
    "login",
    "cookie",
    "session",
    "fix",
    "read",
    "file",
    "error",
    "build",
    "cargo",
    "function",
    "returns",
    "value",
    "struct",
    "module",
    "change",
    "commit",
    "branch",
    "merge",
    "review",
    "token",
    "handler",
    "request",
    "response",
    "query",
    "index",
    "table",
    "column",
    "migration",
    "schema",
    "parser",
    "render",
    "window",
    "button",
    "layout",
    "theme",
    "agent",
    "task",
    "worktree",
    "daemon",
    "socket",
    "frame",
    "event",
    "status",
    "idle",
    "permission",
];

/// A small xorshift, so every run fills the same database.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn words(&mut self, n: usize) -> String {
        (0..n)
            .map(|_| WORDS[usize::try_from(self.next() % WORDS.len() as u64).unwrap()])
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn slack() -> f64 {
    std::env::var("TAKO_BENCH_SLACK")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| *s >= 1.0)
        .unwrap_or(1.0)
}

fn at(n: i64) -> UnixMs {
    UnixMs::from_millis(T0 + n)
}

/// The fake agent's resume script: 10,000 lines of output, then idle until stdin closes.
fn agent_script() -> String {
    let mut text = String::new();
    for i in 0..SCROLLBACK {
        let _ = writeln!(
            text,
            "{i:05} compiling tako-daemon v0.1.0 checking module {} of the workspace",
            i % 97
        );
    }
    format!(
        "[agent]\nidle_prompt = \"\\n> \"\n\n[[step]]\naction = \"print\"\ntext = '''\n{text}'''\n\n\
         [[step]]\naction = \"idle\"\n\n[[step]]\naction = \"wait_input\"\ntimeout_ms = 3600000\n"
    )
}

/// What a task has around it, for every task: one or two workspaces with an agent each, three
/// work items, two of the agent's intake decisions, a pending approval while it waits for one,
/// and, once started, two runs of four stages (ended, so the scheduler has nothing to do).
/// Every fifth waits for another task.
const AROUND_TASKS: &str = r#"
CREATE TEMP TABLE pick AS SELECT rowid AS n, id AS task, project_id AS project, lifecycle_state AS state FROM task;
INSERT INTO workspace (id, project_id, name, short_code, color, description, path, default_branch)
  SELECT printf('%026d', row_number() OVER ()), p.id, w.name, w.name, '#3B82F6', 'bench', '/nowhere/' || p.key_prefix || '/' || w.name, 'main'
  FROM project p, (SELECT 'api' AS name UNION ALL SELECT 'web') w;
INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode, commits_read_at)
  SELECT printf('%026d', row_number() OVER ()), p.task, w.id, 'tako/bench', '0', 'own', 1
  FROM pick p JOIN workspace w ON w.project_id = p.project AND (w.short_code = 'api' OR p.n % 2 = 0);
INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
  SELECT printf('%026d', row_number() OVER ()), tw.id, t.lead_agent_id, 'developer', 1 FROM task_workspace tw JOIN task t ON t.id = tw.task_id;
INSERT INTO work_item (id, task_id, kind, title, status)
  SELECT printf('%026d', row_number() OVER ()), p.task, 'implement', 'bench', s.status
  FROM pick p, (SELECT 'done' AS status UNION ALL SELECT 'done' UNION ALL SELECT 'cancelled') s;
INSERT INTO approval (id, project_id, task_id, type, title)
  SELECT printf('%026d', row_number() OVER ()), p.project, p.task, 'work', 'Ready to deliver?' FROM pick p WHERE p.state = 'awaiting_approval';
INSERT INTO intake_decision (id, task_id, field, value_json, decided_by)
  SELECT printf('%026d', row_number() OVER ()), p.task, f.field, '"x"', 'agent' FROM pick p, (SELECT 'type' AS field UNION ALL SELECT 'priority') f;
INSERT INTO task_dependency (id, task_id, depends_on_task_id)
  SELECT printf('%026d', row_number() OVER ()), a.task, b.task FROM pick a JOIN pick b ON b.n = a.n - 1 AND b.project = a.project WHERE a.n % 5 = 0;
INSERT INTO execution_run (id, task_id, run_no, status)
  SELECT printf('%026d', row_number() OVER ()), p.task, r.no, r.status
  FROM pick p, (SELECT 1 AS no, 'superseded' AS status UNION ALL SELECT 2, 'succeeded') r
  WHERE p.state NOT IN ('backlog', 'ready');
INSERT INTO workspace_execution (id, run_id, task_workspace_id, workflow_version_id, resolved_from, status, progress, current_stage_key)
  SELECT printf('%026d', row_number() OVER ()), r.id, tw.id, (SELECT id FROM workflow_version LIMIT 1), 'global', 'done', 100, 'review'
  FROM execution_run r JOIN task_workspace tw ON tw.task_id = r.task_id;
INSERT INTO stage_execution (id, workspace_execution_id, stage_key, attempt, status, started_at, finished_at)
  SELECT printf('%026d', row_number() OVER ()), we.id, s.k, 1, 'passed', 1, 2
  FROM workspace_execution we, (SELECT 'plan' AS k UNION ALL SELECT 'build' UNION ALL SELECT 'test' UNION ALL SELECT 'review') s;
DROP TABLE pick;"#;

/// Fills `home` with the load. Returns how long it took.
fn seed(home: &Path) -> Duration {
    let started = Instant::now();
    let fake = tako_testkit::workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap();
    let script = home.join("bench-agent.toml");
    tako_testkit::write_file(&script, agent_script()).unwrap();
    let conn = tako_db::open(&home.join("tako.db")).unwrap();
    tako_db::seed::seed_builtins(&conn).unwrap();
    conn.execute_batch("BEGIN").unwrap();

    // Every agent runs the fake agent; a resume prints the scrollback and idles.
    let cmd = format!(
        "'{}' --script '{}' --resume {{resume_token}}",
        fake.display(),
        script.display()
    );
    let mut adapter = repo::list::<CliAdapter>(&conn).unwrap().remove(0);
    adapter.data.launch_cmd.clone_from(&cmd);
    adapter.data.resume_cmd = Some(cmd);
    adapter.data.idle_pattern = "(?m)^>".into();
    adapter.data.transcript_locator = None;
    repo::update(&conn, adapter.id, &adapter.data).unwrap();
    for (key, value) in [("resume.max_parallel", "20"), ("resume.recap", "false")] {
        set_global(&conn, key, value);
    }

    let agents: Vec<AgentId> = (0..AGENTS)
        .map(|i| {
            let name = ["Nova", "Orion", "Vega", "Lyra", "Atlas"][i as usize];
            repo::insert(
                &conn,
                AgentId::from_parts(at(i64::from(i)), u128::from(i)),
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
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut projects = Vec::new();
    for p in 0..PROJECTS {
        let project = repo::insert(
            &conn,
            ProjectId::from_parts(at(i64::from(p)), u128::from(p)),
            &Project {
                name: format!("Project {p:02} {}", rng.words(1)),
                key_prefix: format!("PR{p:02}").parse().unwrap(),
                description: Some(rng.words(12)),
                lead_agent_id: None,
                next_task_no: 1,
                archived_at: None,
            },
        )
        .unwrap()
        .id;
        projects.push(project);
        for t in 0..TASKS_PER_PROJECT {
            let n = p * TASKS_PER_PROJECT + t;
            let state = states[(n % 6) as usize];
            let title = format!("{} {}", rng.words(3), rng.words(2));
            let id = TaskId::from_parts(at(i64::from(n)), u128::from(n));
            repo::task::insert(&conn, id, project, |key: TaskKey| Task {
                project_id: project,
                branch_name: format!("tako/{}", key.to_string().to_lowercase()),
                key,
                title,
                description: Some(rng.words(30)),
                goal: None,
                scope: None,
                acceptance_criteria: None,
                definition_of_done: None,
                risks: None,
                blocked_reason: None,
                priority: n % 5,
                lead_agent_id: Some(agents[(n % AGENTS) as usize]),
                iteration: 1,
                parent_task_id: None,
                created_by_agent_id: None,
                queued_at: (state == LifecycleState::Ready).then(|| at(i64::from(n))),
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
        }
    }

    conn.execute_batch(AROUND_TASKS).unwrap();

    // 1,000 closed sessions hold the transcript; 50 interrupted ones wait to resume, the
    // first 20 with a worktree (the rest have lost theirs and stay watch only).
    let mut sessions = Vec::new();
    for s in 0..CLOSED_SESSIONS + INTERRUPTED {
        let interrupted = s >= CLOSED_SESSIONS;
        let k = s - CLOSED_SESSIONS.min(s);
        let worktree = home.join("wt").join(format!("s{s}"));
        if interrupted && k < LIVE {
            std::fs::create_dir_all(&worktree).unwrap();
        }
        let project = projects[(s % PROJECTS) as usize];
        let agent = agents[(s % AGENTS) as usize];
        let id = SessionId::from_parts(at(i64::from(s)), u128::from(s));
        repo::insert(
            &conn,
            id,
            &AgentSession {
                assignment_id: None,
                project_id: project,
                agent_id: agent,
                task_id: None,
                task_workspace_id: None,
                seq: s + 1,
                handle: format!(
                    "{}@PR{:02}.{}",
                    ["nova", "orion", "vega", "lyra", "atlas"][(s % AGENTS) as usize],
                    s % PROJECTS,
                    s + 1
                ),
                status: if interrupted {
                    SessionStatus::Interrupted
                } else {
                    SessionStatus::Closed
                },
                stop_reason: Some(StopReason::Shutdown),
                worktree_mode: WorktreeMode::Shared,
                worktree_path: worktree.display().to_string(),
                branch: format!("tako/s{s}"),
                pid: None,
                cols: Some(200),
                rows: Some(50),
                resume_token: Some(format!("bench-{s}")),
                transcript_path: None,
                transcript_offset: 0,
                token_hash: tako_proto::token::hash(&format!("t{s}")),
                last_output_at: None,
                last_heartbeat_at: None,
                last_attached_at: None,
                started_at: Some(at(0)),
                stopped_at: Some(at(1)),
                completed_at: None,
                closed_at: (!interrupted).then(|| at(2)),
                closed_reason: (!interrupted).then_some(CloseReason::TaskFinished),
                model: None,
            },
        )
        .unwrap();
        if !interrupted {
            sessions.push(id);
        }
    }

    for n in 0..ENTRIES {
        let kind = match n % 5 {
            0 => TranscriptKind::UserInput,
            1 | 2 => TranscriptKind::ToolCall,
            3 => TranscriptKind::ToolResult,
            _ => TranscriptKind::AssistantText,
        };
        let rare = if n % 100_000 == 7 { " zanzibar" } else { "" };
        let summary = format!("{}{rare}", rng.words(8));
        let body = rng.words(40);
        let path = format!("src/{}/{}.rs", rng.words(1), rng.words(1));
        let per = ENTRIES / CLOSED_SESSIONS;
        transcript::insert(
            &conn,
            TranscriptEntryId::from_parts(at(i64::from(n)), u128::from(n)),
            &transcript::NewEntry {
                session_id: sessions[(n / per) as usize],
                seq: n % per,
                ts: at(i64::from(n)),
                kind,
                summary: &summary,
                body: Some(&body),
                tool_name: (kind == TranscriptKind::ToolCall).then_some("Read"),
                file_path: (kind == TranscriptKind::ToolCall).then_some(path.as_str()),
                tokens: Some(i64::from(n % 900)),
                model: None,
                split: None,
            },
        )
        .unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    started.elapsed()
}

struct Daemon {
    child: Child,
    socket: String,
    ready_after: Duration,
}

impl Daemon {
    fn start(home: &Path) -> Self {
        let started = Instant::now();
        let mut child = Command::new(env!("CARGO_BIN_EXE_takod"))
            .arg("--exit-on-stdin-close")
            .env("TAKO_HOME", home)
            .env_remove("TAKO_TOKEN")
            .env_remove("TAKO_SOCKET")
            .env_remove("TAKO_SESSION_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _n = BufReader::new(stdout).read_line(&mut line);
            let _sent = tx.send((line, started.elapsed()));
        });
        let (ready, ready_after) = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("takod never said ready");
        let socket = ready
            .trim_end()
            .split_once(" socket=")
            .expect("ready line names the socket")
            .1
            .to_owned();
        Self {
            child,
            socket,
            ready_after,
        }
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn stop(mut self) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(60);
        while self.child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "takod didn't stop");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Resident memory in MB (Linux only).
fn rss_mb(pid: u32) -> Option<f64> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb: f64 = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))?
        .trim()
        .trim_end_matches("kB")
        .trim()
        .parse()
        .ok()?;
    Some(kb / 1024.0)
}

/// CPU time used so far in seconds (Linux only; assumes 100 clock ticks a second).
fn cpu_secs(pid: u32) -> Option<f64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = rest.split_whitespace().collect();
    let utime: f64 = fields.get(11)?.parse().ok()?;
    let stime: f64 = fields.get(12)?.parse().ok()?;
    Some((utime + stime) / 100.0)
}

fn count(db: &Path, sql: &str) -> i64 {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.busy_timeout(Duration::from_secs(5)).unwrap();
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Sets a global setting (the builtins seed every `resume.*` key).
fn set_global(conn: &Connection, key: &str, value: &str) {
    let changed = conn
        .execute(
            "UPDATE setting SET value_json = ?2 WHERE scope = 'global' AND scope_id = '' AND key = ?1",
            rusqlite::params![key, value],
        )
        .unwrap();
    assert_eq!(changed, 1, "no global setting {key}");
}

fn set_resume_on_start(db: &Path, on: bool) {
    let conn = tako_db::open(db).unwrap();
    set_global(&conn, "resume.on_start", if on { "true" } else { "false" });
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

#[test]
#[ignore = "seeds 5,000 tasks and 1M transcript entries; run with `cargo xtask bench`"]
fn daemon_meets_the_budgets_under_load() {
    let temp = tempfile::tempdir().unwrap();
    let kept = std::env::var_os("TAKO_BENCH_HOME").map(PathBuf::from);
    let home = kept.unwrap_or_else(|| temp.path().to_path_buf());
    std::fs::create_dir_all(&home).unwrap();
    let db = home.join("tako.db");
    if db.exists() {
        println!("reusing the seeded home {}", home.display());
    } else {
        let took = seed(&home);
        println!(
            "seeded {PROJECTS} projects, {} tasks, {} sessions, {ENTRIES} transcript entries in {:.1}s",
            PROJECTS * TASKS_PER_PROJECT,
            CLOSED_SESSIONS + INTERRUPTED,
            took.as_secs_f64()
        );
    }
    let slack = slack();
    let mut failures = Vec::new();
    let mut check = |name: &str, value: f64, budget: f64, unit: &str| {
        let verdict = if value < budget { "ok" } else { "OVER" };
        println!("{name}: {value:.2} {unit} (budget {budget:.2} {unit}) {verdict}");
        if value >= budget {
            failures.push(format!(
                "{name}: {value:.2} {unit}, budget {budget:.2} {unit}"
            ));
        }
    };

    // A baseline daemon with nothing running (no auto-resume): its memory, and a warm cache.
    set_resume_on_start(&db, false);
    let base = Daemon::start(&home);
    std::thread::sleep(Duration::from_secs(2));
    let base_rss = rss_mb(base.pid());
    base.stop();

    // The real start: 50 interrupted sessions queued; 20 resume, 30 stay watch only.
    set_resume_on_start(&db, true);
    let daemon = Daemon::start(&home);
    check(
        "start to ready (50 interrupted queued)",
        ms(daemon.ready_after),
        START_BUDGET_MS * slack,
        "ms",
    );
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let idle = count(
            &db,
            "SELECT count(*) FROM agent_session WHERE status = 'idle'",
        );
        if idle == i64::from(LIVE) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "only {idle} of {LIVE} sessions went idle"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    // Let the screens and heartbeats settle.
    std::thread::sleep(Duration::from_secs(15));

    let pid = daemon.pid();
    match (base_rss, rss_mb(pid)) {
        (Some(base), Some(live)) => {
            println!("daemon memory: {base:.1} MB idle, {live:.1} MB with {LIVE} sessions");
            check(
                "memory per idle session (10,000 lines scrollback)",
                (live - base) / f64::from(LIVE),
                MEMORY_PER_SESSION_MB,
                "MB",
            );
        }
        _ => println!("memory per idle session: not measured on this OS"),
    }
    if let Some(before) = cpu_secs(pid) {
        let window = Duration::from_secs(60);
        std::thread::sleep(window);
        let used = cpu_secs(pid).unwrap() - before;
        check(
            "daemon idle CPU (20 idle sessions)",
            used / window.as_secs_f64() * 100.0,
            IDLE_CPU_PERCENT * slack,
            "%",
        );
    } else {
        println!("daemon idle CPU: not measured on this OS");
    }

    let token = std::fs::read_to_string(home.join("user.token")).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let hello = HelloParams {
            protocol_version: PROTOCOL_VERSION,
            client: "bench".into(),
            agent: None,
            user_token: Some(token.trim().to_owned()),
        };
        let (mut client, _) = Client::connect(&daemon.socket, &hello).await.unwrap();

        for _ in 0..200 {
            client.call::<Ping>(&()).await.unwrap();
        }
        let mut rtt: Vec<Duration> = Vec::with_capacity(2_000);
        for _ in 0..2_000 {
            let t = Instant::now();
            client.call::<Ping>(&()).await.unwrap();
            rtt.push(t.elapsed());
        }
        rtt.sort();
        check(
            "RPC round trip p99",
            ms(rtt[rtt.len() * 99 / 100]),
            RPC_P99_MS * slack,
            "ms",
        );

        // Watch search: the median of 5 after a warm-up, per query.
        for (name, search) in [
            ("rare word", "zanzibar"),
            ("common word, newest 100", "cookie"),
            ("phrase", "\"login cookie\""),
            ("prefix", "migr*"),
        ] {
            let params = QueryParams {
                search: Some(search.into()),
                limit: Some(100),
                ..QueryParams::default()
            };
            let hits = client
                .call::<TranscriptQuery>(&params)
                .await
                .unwrap()
                .entries
                .len();
            assert!(hits > 0, "{name} found nothing");
            let mut took = Vec::with_capacity(5);
            for _ in 0..5 {
                let t = Instant::now();
                client.call::<TranscriptQuery>(&params).await.unwrap();
                took.push(t.elapsed());
            }
            took.sort();
            check(
                &format!(
                    "transcript search over RPC, {name} ({hits} hits; slowest {:.2} ms)",
                    ms(took[4])
                ),
                ms(took[2]),
                SEARCH_MS * slack,
                "ms",
            );
        }

        // The app's reads on every change, with 5,000 tasks.
        let mut time = Vec::new();
        // The third task is in progress.
        let detail = TaskRef {
            task: "PR00-3".into(),
        };
        for _ in 0..6 {
            let t = Instant::now();
            let board = client.call::<TaskBoard>(&()).await.unwrap();
            time.push(("task board", t.elapsed(), board.tasks.len()));
            let t = Instant::now();
            client.call::<DashboardSummary>(&()).await.unwrap();
            time.push(("dashboard summary", t.elapsed(), 0));
            let t = Instant::now();
            client.call::<DashboardCounts>(&()).await.unwrap();
            time.push(("dashboard counts", t.elapsed(), 0));
            let t = Instant::now();
            client
                .call::<ActivityFeed>(&FeedParams {
                    tools: true,
                    ..FeedParams::default()
                })
                .await
                .unwrap();
            time.push(("activity feed", t.elapsed(), 0));
            let t = Instant::now();
            client.call::<TaskDetail>(&detail).await.unwrap();
            time.push(("task page", t.elapsed(), 0));
        }
        let board_len = time.iter().find(|t| t.0 == "task board").map_or(0, |t| t.2);
        assert_eq!(
            board_len,
            usize::try_from(PROJECTS * TASKS_PER_PROJECT).unwrap(),
            "the board holds every task"
        );
        for name in [
            "task board",
            "dashboard summary",
            "dashboard counts",
            "activity feed",
            "task page",
        ] {
            // The median, skipping the first (cold) call of each.
            let mut took: Vec<Duration> = time
                .iter()
                .filter(|t| t.0 == name)
                .skip(1)
                .map(|t| t.1)
                .collect();
            took.sort();
            check(
                &format!(
                    "{name} (5,000 tasks; slowest {:.2} ms)",
                    ms(took[took.len() - 1])
                ),
                ms(took[took.len() / 2]),
                READ_MS * slack,
                "ms",
            );
        }
    });
    daemon.stop();
    assert!(failures.is_empty(), "over budget:\n{}", failures.join("\n"));
}
