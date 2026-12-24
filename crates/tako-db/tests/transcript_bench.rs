//! Step 3.4's budget: transcript search under 50 ms over 1 million entries (FTS5). Ignored in
//! the normal run (it fills a database for about three minutes); `cargo xtask bench` runs it in
//! release.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::time::{Duration, Instant};

use tako_core::UnixMs;
use tako_core::ids::{SessionId, TranscriptEntryId};
use tako_core::status::TranscriptKind;
use tako_db::repo::transcript::{self, Filter, NewEntry};

const ENTRIES: u32 = 1_000_000;
const SESSIONS: u32 = 1_000;
/// Sessions run 10 at a time, their entries interleaved, then the next 10 start.
const LIVE: u32 = 10;
const PER_SESSION: u32 = ENTRIES / SESSIONS;
const BUDGET: Duration = Duration::from_millis(50);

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
    "approval",
    "message",
    "deliver",
    "retry",
    "timeout",
    "panic",
    "unwrap",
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

fn session_of(n: u32) -> u32 {
    n / (LIVE * PER_SESSION) * LIVE + n % LIVE
}

#[test]
#[ignore = "fills 1M entries; run with `cargo xtask bench`"]
fn search_over_a_million_entries_meets_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    // TAKO_BENCH_DB keeps the filled database there, and reuses it when it exists.
    let kept = std::env::var_os("TAKO_BENCH_DB").map(std::path::PathBuf::from);
    let path = kept.clone().unwrap_or_else(|| dir.path().join("tako.db"));
    let reuse = path.exists();
    let conn = tako_db::open(&path).unwrap();
    // Entries only: the sessions they point at don't matter to search.
    conn.execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    let sessions: Vec<SessionId> = (0..SESSIONS)
        .map(|i| SessionId::from_parts(UnixMs::from_millis(1_800_000_000_000), u128::from(i)))
        .collect();
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let started = Instant::now();
    conn.execute_batch("BEGIN").unwrap();
    for n in (0..ENTRIES).filter(|_| !reuse) {
        let kind = match n % 5 {
            0 => TranscriptKind::UserInput,
            1 | 2 => TranscriptKind::ToolCall,
            3 => TranscriptKind::ToolResult,
            _ => TranscriptKind::AssistantText,
        };
        // One entry in 100,000 holds a rare word, so a rare search has ~10 hits.
        let rare = if n % 100_000 == 7 { " zanzibar" } else { "" };
        let summary = format!("{}{rare}", rng.words(8));
        let body = rng.words(40);
        let path = format!("src/{}/{}.rs", rng.words(1), rng.words(1));
        transcript::insert(
            &conn,
            TranscriptEntryId::from_parts(
                UnixMs::from_millis(1_800_000_000_000 + i64::from(n)),
                u128::from(n),
            ),
            &NewEntry {
                session_id: sessions[usize::try_from(session_of(n)).unwrap()],
                seq: n / LIVE % PER_SESSION,
                ts: UnixMs::from_millis(1_800_000_000_000 + i64::from(n)),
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
    println!(
        "filled {ENTRIES} entries in {:.1}s",
        started.elapsed().as_secs_f64()
    );

    let searches: &[(&str, Filter)] = &[
        (
            "rare word",
            Filter {
                search: Some("zanzibar".into()),
                ..Filter::default()
            },
        ),
        (
            "common word, newest 100",
            Filter {
                search: Some("cookie".into()),
                limit: Some(100),
                ..Filter::default()
            },
        ),
        (
            "phrase",
            Filter {
                search: Some("\"login cookie\"".into()),
                limit: Some(100),
                ..Filter::default()
            },
        ),
        (
            "prefix",
            Filter {
                search: Some("migr*".into()),
                limit: Some(100),
                ..Filter::default()
            },
        ),
        (
            "two words",
            Filter {
                search: Some("socket AND timeout".into()),
                limit: Some(100),
                ..Filter::default()
            },
        ),
        (
            "one session, word and kind",
            Filter {
                sessions: vec![sessions[42]],
                kinds: vec![TranscriptKind::ToolCall],
                search: Some("handler".into()),
                limit: Some(100),
                ..Filter::default()
            },
        ),
    ];
    let mut worst = Duration::ZERO;
    for (name, filter) in searches {
        // Warm once, then take the slowest of 10.
        let hits = transcript::query(&conn, filter).unwrap().len();
        let slowest = (0..10)
            .map(|_| {
                let t = Instant::now();
                transcript::query(&conn, filter).unwrap();
                t.elapsed()
            })
            .max()
            .unwrap();
        println!(
            "{name}: {hits} hits, slowest {:.2} ms",
            slowest.as_secs_f64() * 1000.0
        );
        assert!(hits > 0, "{name} found nothing");
        worst = worst.max(slowest);
    }
    // TAKO_BENCH_SLACK loosens the budget on shared CI runners.
    let slack = std::env::var("TAKO_BENCH_SLACK")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| *s >= 1.0)
        .unwrap_or(1.0);
    assert!(
        worst.as_secs_f64() < BUDGET.as_secs_f64() * slack,
        "slowest search took {worst:?}, budget {BUDGET:?}"
    );
}
