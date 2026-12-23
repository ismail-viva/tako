//! Step 7.6's budget: typing latency, key press to frame, under 16 ms (8 ms on a 120 Hz
//! display). Measured from the key's encoding through the PTY (a real terminal echoing it) and
//! the grid's damage update to the pane's next frame of rows; the socket hop and GPUI's paint
//! are left out (measured on a Mac in ADR 0002). Ignored in the normal run; run with
//! `cargo xtask bench`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::ffi::OsString;
use std::time::{Duration, Instant};

use gpui::{Keystroke, Modifiers};
use tako_pty::{Pty, SpawnSpec};
use tokio::sync::broadcast::error::TryRecvError;

use super::model::Term;
use super::{Frame, TermPane};

const KEYS: usize = 300;

#[test]
#[ignore = "spawns a terminal and types 300 keys; run with `cargo xtask bench`"]
fn typing_latency_meets_the_budget() {
    let dir = tako_testkit::temp_dir().unwrap();
    let script = dir.path().join("script.toml");
    tako_testkit::write_file(
        &script,
        "[agent]\nidle_prompt = \"> \"\n[[step]]\naction = \"idle\"\n\
         [[step]]\naction = \"wait_input\"\ntimeout_ms = 120000\n",
    )
    .unwrap();
    let agent = tako_testkit::workspace_bin("tako-fake-agent", "tako-fake-agent").unwrap();
    let pty = Pty::spawn(SpawnSpec {
        argv: vec![
            agent.into_os_string(),
            OsString::from("--script"),
            script.into_os_string(),
        ],
        env: Vec::new(),
        cwd: dir.path().to_path_buf(),
        cols: 200,
        rows: 50,
        scrollback: 10_000,
    })
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    while !pty
        .visible_text()
        .iter()
        .any(|l| l.trim_end().ends_with('>'))
    {
        assert!(
            Instant::now() < deadline,
            "no prompt; screen: {:?}; exit: {:?}",
            pty.visible_text(),
            pty.exit_status()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let (screen, mut updates) = pty.attach();
    let mut pane = TermPane::new("s".into(), "bench".into(), false);
    pane.term = Some(Term::new(screen));
    let palette = crate::theme::Themes::builtin()
        .resolve(
            &crate::theme::Choice::default(),
            crate::theme::Appearance::Dark,
        )
        .terminal
        .clone();
    let mut samples = Vec::with_capacity(KEYS);
    for i in 0..KEYS {
        // A letter, then backspace, so the line never wraps and every key moves the cursor.
        let ks = if i % 2 == 0 {
            let ch = char::from(b'a' + u8::try_from(i % 26).unwrap()).to_string();
            Keystroke {
                modifiers: Modifiers::default(),
                key: ch.clone(),
                key_char: Some(ch),
            }
        } else {
            Keystroke {
                modifiers: Modifiers::default(),
                key: "backspace".into(),
                key_char: None,
            }
        };
        let before = pane.term.as_ref().unwrap().cursor;
        let start = Instant::now();
        let text = super::input::encode(&ks, &tako_pty::Modes::default()).unwrap();
        pty.write_input(text.as_bytes()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match updates.try_recv() {
                Ok(u) => {
                    pane.term.as_mut().unwrap().apply(&u);
                }
                Err(TryRecvError::Empty) => {
                    assert!(
                        Instant::now() < deadline,
                        "no echo of key {i}; screen: {:?}",
                        pty.visible_text()
                    );
                    std::thread::yield_now();
                    continue;
                }
                Err(TryRecvError::Lagged(_)) => continue,
                Err(e) => panic!("the stream ended: {e}"),
            }
            if pane.term.as_ref().unwrap().cursor != before {
                break;
            }
        }
        let frame = Frame::new(&pane, &palette);
        assert!(!frame.rows.is_empty());
        samples.push(start.elapsed());
    }
    samples.sort();
    let at = |q: f64| samples[((samples.len() as f64 * q) as usize).min(samples.len() - 1)];
    let (p50, p99) = (at(0.5), at(0.99));
    println!("typing latency over {KEYS} keys: p50 {p50:?}, p99 {p99:?}");
    // TAKO_BENCH_SLACK loosens the budget on shared CI runners.
    let slack = crate::perf::slack();
    assert!(
        p50.as_secs_f64() * 1000.0 < 8.0 * slack,
        "p50 {p50:?} is over 8 ms"
    );
    assert!(
        p99.as_secs_f64() * 1000.0 < 16.0 * slack,
        "p99 {p99:?} is over 16 ms"
    );
}
