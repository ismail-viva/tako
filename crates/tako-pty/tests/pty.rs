//! Step 3.1: the fake agent in a real PTY on every OS: its output reaches the
//! grid, input and paste reach it, resize reaches both sides, exits are
//! recorded, attached clients get updates, and 10 sessions printing 1 MB
//! each stay inside the CPU and memory budgets.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use tako_pty::{Pty, SpawnSpec};
use tako_testkit::{TempDir, scaled, temp_dir, workspace_bin, write_file};

const WAIT: Duration = Duration::from_secs(20);

fn agent() -> PathBuf {
    workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap()
}

/// Writes `script` to a temp dir and returns the spec that runs it.
fn spec(dir: &TempDir, script: &str, cols: u16, rows: u16) -> SpawnSpec {
    let path = dir.path().join("script.toml");
    write_file(&path, script).unwrap();
    SpawnSpec {
        argv: vec![
            agent().into_os_string(),
            OsString::from("--script"),
            path.into_os_string(),
        ],
        env: vec![(OsString::from("TAKO_TEST_VAR"), OsString::from("from-env"))],
        cwd: dir.path().to_path_buf(),
        cols,
        rows,
        scrollback: 10_000,
    }
}

/// Waits until a visible line contains `needle`, polling every 10 ms.
async fn wait_screen(pty: &Pty, needle: &str) {
    let deadline = Instant::now() + scaled(WAIT);
    while !pty.visible_text().iter().any(|line| line.contains(needle)) {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?}; screen: {:?}; exit: {:?}",
            pty.screen().text(),
            pty.exit_status()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn wait_exit(pty: &Pty) -> tako_pty::Exit {
    tokio::time::timeout(scaled(WAIT), pty.wait_exit())
        .await
        .expect("program exits")
}

#[tokio::test]
async fn fake_agent_output_shows_up_in_the_grid() {
    let dir = temp_dir().unwrap();
    let pty = Pty::spawn(spec(
        &dir,
        r#"
[[step]]
action = "print"
text = "hello from the fake agent"
[[step]]
action = "run"
argv = ["git", "--version"]
[[step]]
action = "exit"
code = 7
"#,
        80,
        24,
    ))
    .unwrap();
    assert!(pty.pid().is_some());
    wait_screen(&pty, "hello from the fake agent").await;
    wait_screen(&pty, "git version").await;
    let exit = wait_exit(&pty).await;
    assert_eq!(exit.code, 7);
    assert!(!exit.success());
    assert!(pty.bytes_read() > 0);
    // The screen outlives the program.
    let snapshot = tako_pty::Screen::from_zstd(&pty.snapshot().unwrap()).unwrap();
    assert!(snapshot.contains("hello from the fake agent"));
    assert_eq!((snapshot.cols, snapshot.rows), (80, 24));
    pty.kill().unwrap();
}

#[tokio::test]
async fn input_and_paste_reach_the_program() {
    let dir = temp_dir().unwrap();
    let pty = Pty::spawn(spec(
        &dir,
        r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "typed line"
[[step]]
action = "print"
text = "got typed"
[[step]]
action = "wait_input"
expect = "pasted line"
[[step]]
action = "print"
text = "got pasted"
[[step]]
action = "print"
text = "\u001b[?2004h"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "done"
[[step]]
action = "exit"
code = 0
"#,
        80,
        24,
    ))
    .unwrap();
    wait_screen(&pty, ">").await;
    pty.write_input(b"typed line\r").unwrap();
    wait_screen(&pty, "got typed").await;
    // A paste ends lines with carriage returns, as typing Enter does.
    pty.paste("pasted line\n").unwrap();
    wait_screen(&pty, "got pasted").await;
    // Once the program asks for bracketed paste, the grid knows. ConPTY may
    // keep the mode to itself, so only Unix checks it end to end (the grid
    // unit tests cover the encoding on every OS).
    let deadline = Instant::now() + scaled(WAIT);
    while cfg!(unix) && !pty.screen().bracketed_paste {
        assert!(Instant::now() < deadline, "bracketed paste never turned on");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pty.write_input(b"x\r").unwrap();
    wait_screen(&pty, "done").await;
    assert!(wait_exit(&pty).await.success());
}

#[tokio::test]
async fn resize_reaches_the_grid_and_the_program() {
    let dir = temp_dir().unwrap();
    let pty = Pty::spawn(spec(
        &dir,
        r#"
[[step]]
action = "print"
text = "ready"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "after resize"
[[step]]
action = "exit"
code = 0
"#,
        80,
        24,
    ))
    .unwrap();
    wait_screen(&pty, "ready").await;
    let (screen, mut updates) = pty.attach();
    assert_eq!((screen.cols, screen.rows), (80, 24));
    pty.resize(100, 30).unwrap();
    let screen = pty.screen();
    assert_eq!((screen.cols, screen.rows), (100, 30));
    assert!(screen.contains("ready"));
    // ConPTY may print between attach and resize, so look past other updates.
    let mut resized = false;
    while let Ok(update) = updates.try_recv() {
        resized |= update.full && (update.cols, update.rows) == (100, 30);
    }
    assert!(resized, "resize sends a full update");
    pty.write_input(b"go\r").unwrap();
    wait_screen(&pty, "after resize").await;
    // The attached client saw the new line arrive.
    let mut seen = false;
    while let Ok(update) = updates.try_recv() {
        seen |= update
            .lines
            .iter()
            .any(|(_, line)| line.text().contains("after resize"));
    }
    assert!(seen, "an update carried the new line");
    assert!(wait_exit(&pty).await.success());
}

#[tokio::test]
async fn quiet_time_grows_while_the_program_waits() {
    let dir = temp_dir().unwrap();
    let pty = Pty::spawn(spec(
        &dir,
        r#"
[[step]]
action = "print"
text = "now idle"
[[step]]
action = "wait_input"
"#,
        80,
        24,
    ))
    .unwrap();
    wait_screen(&pty, "now idle").await;
    let first = pty.quiet_for();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(pty.quiet_for() >= first + Duration::from_millis(250));
    pty.write_input(b"\r").unwrap();
    wait_exit(&pty).await;
}

#[tokio::test]
async fn kill_ends_the_program() {
    let dir = temp_dir().unwrap();
    let pty = Pty::spawn(spec(
        &dir,
        "[[step]]\naction = \"print\"\ntext = \"waiting\"\n[[step]]\naction = \"wait_input\"\n",
        80,
        24,
    ))
    .unwrap();
    wait_screen(&pty, "waiting").await;
    pty.kill().unwrap();
    assert!(!wait_exit(&pty).await.success());
    pty.kill().unwrap();
}

#[test]
fn spawn_refuses_an_empty_argv_and_a_missing_program() {
    let dir = temp_dir().unwrap();
    let mut empty = spec(&dir, "", 80, 24);
    empty.argv.clear();
    assert!(matches!(
        Pty::spawn(empty),
        Err(tako_pty::PtyError::EmptyArgv)
    ));
    let mut missing = spec(&dir, "", 80, 24);
    missing.argv = vec![dir.path().join("no-such-program").into_os_string()];
    assert!(Pty::spawn(missing).is_err());
}

/// The env and cwd from the spec reach the program; a shell would also
/// expand `$TAKO_TEST_VAR` in argv, which must stay literal.
#[tokio::test]
async fn argv_env_and_cwd_are_passed_without_a_shell() {
    let dir = temp_dir().unwrap();
    let marker = dir.path().join("marker.txt");
    write_file(&marker, "x").unwrap();
    let mut spec = spec(&dir, "", 80, 24);
    spec.argv = vec![
        agent().into_os_string(),
        OsString::from("--script"),
        OsString::from("$TAKO_TEST_VAR"),
    ];
    let pty = Pty::spawn(spec).unwrap();
    // The fake agent reports the script path it could not read, unexpanded.
    wait_screen(&pty, "$TAKO_TEST_VAR").await;
    wait_exit(&pty).await;
    assert!(Path::new(&marker).exists());
}

/// Budgets: daemon memory per idle session under 15 MB including 10,000
/// lines of scrollback; idle CPU under 1%. 10 sessions print 1 MB each.
#[tokio::test(flavor = "current_thread")]
async fn slow_ten_sessions_printing_1_mb_each_stay_in_budget() {
    let dir = temp_dir().unwrap();
    // 10,500 lines of 99 characters plus a newline: about 1 MB, enough to
    // fill 10,000 lines of scrollback.
    let line = format!("{}\\n", "x".repeat(99));
    let text = line.repeat(10_500);
    let script = format!(
        "[[step]]\naction = \"print\"\ntext = \"{text}\"\n[[step]]\naction = \"print\"\ntext = \"END-OF-OUTPUT\"\n[[step]]\naction = \"wait_input\"\n"
    );
    let before = rss_bytes();
    let started = Instant::now();
    let ptys: Vec<Pty> = (0..10)
        .map(|n| {
            let sub = dir.path().join(format!("s{n}"));
            std::fs::create_dir_all(&sub).unwrap();
            let path = sub.join("script.toml");
            write_file(&path, &script).unwrap();
            Pty::spawn(SpawnSpec {
                argv: vec![agent().into_os_string(), "--script".into(), path.into()],
                env: vec![],
                cwd: sub,
                cols: 120,
                rows: 40,
                scrollback: 10_000,
            })
            .unwrap()
        })
        .collect();
    for pty in &ptys {
        wait_screen(pty, "END-OF-OUTPUT").await;
    }
    let elapsed = started.elapsed();
    // 10 MB parsed well inside the test's time.
    eprintln!("10 x 1 MB parsed in {elapsed:?}");
    assert!(elapsed < scaled(Duration::from_secs(30)), "{elapsed:?}");

    if let (Some(before), Some(after)) = (before, rss_bytes()) {
        let per_session = after.saturating_sub(before) / 10;
        eprintln!("memory per session: {} KB", per_session / 1024);
        assert!(
            per_session < 15 * 1024 * 1024,
            "{per_session} bytes per session"
        );
    }
    for pty in &ptys {
        assert!(pty.bytes_read() >= 1_000_000, "{}", pty.bytes_read());
        assert_eq!(pty.screen().scrollback.len(), 10_000);
    }
    if let Some(cpu) = idle_cpu_share(Duration::from_secs(1)) {
        eprintln!("idle CPU with 10 sessions: {:.2}%", cpu * 100.0);
        assert!(cpu < 0.01, "idle CPU {cpu}");
    }
    for pty in &ptys {
        pty.kill().unwrap();
    }
}

/// Resident memory of this test process, where the OS makes it easy to read.
fn rss_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let kb: u64 = status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))?
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()?;
        Some(kb * 1024)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Share of one CPU this process used over `window` (Linux).
fn idle_cpu_share(window: Duration) -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        fn ticks() -> Option<u64> {
            let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
            let rest = stat.rsplit_once(')')?.1;
            let fields: Vec<&str> = rest.split_whitespace().collect();
            // utime and stime are fields 14 and 15; after the ")" they are 12 and 13.
            Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
        }
        let start = ticks()?;
        std::thread::sleep(window);
        let used = ticks()?.saturating_sub(start);
        // Linux reports CPU time in 1/100 s ticks (USER_HZ).
        #[allow(clippy::cast_precision_loss)]
        Some(used as f64 / 100.0 / window.as_secs_f64())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = window;
        None
    }
}
