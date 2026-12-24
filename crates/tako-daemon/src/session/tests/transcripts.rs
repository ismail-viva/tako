//! Step 3.4: transcripts copied into `transcript_entry` while a session runs (claude_jsonl via
//! the fake agent, pty_only cut from the screen), a gemini document read message by message,
//! and the `transcript.*` answers.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::Value;
use tako_adapters::Adapter;
use tako_core::status::TranscriptKind;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::transcript::{self as entries, Filter};
use tako_proto::transcript::{QueryParams, QueryResult, UsageItem};

use super::*;
use crate::session::transcript::{self, Tail};

const UUID: &str = "5f1c2a9e-3b7d-4c61-9e0a-2d84f6b1c7a3";

impl Live {
    /// The built-in adapter `code`, with its transcript looked for at `locator`.
    fn adapter(&self, code: &str, locator: Option<&str>) -> Arc<Adapter> {
        let conn = command::lock(&self.db);
        let mut row = repo::list::<CliAdapter>(&conn)
            .unwrap()
            .into_iter()
            .find(|r| r.data.code == code)
            .unwrap()
            .data;
        if locator.is_some() {
            row.transcript_locator = locator.map(str::to_owned);
        }
        Arc::new(Adapter::new(&row).unwrap())
    }

    fn entries(&self, id: SessionId) -> Vec<entries::TranscriptEntry> {
        let conn = command::lock(&self.db);
        let filter = Filter {
            sessions: vec![id],
            ..Filter::default()
        };
        entries::query(&conn, &filter)
            .unwrap()
            .into_iter()
            .map(|r| r.data)
            .collect()
    }

    async fn wait_entries(&self, id: SessionId, n: usize) -> Vec<entries::TranscriptEntry> {
        let deadline = Instant::now() + scaled(WAIT);
        loop {
            let got = self.entries(id);
            if got.len() >= n {
                return got;
            }
            assert!(Instant::now() < deadline, "{} entries, want {n}", got.len());
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn ask(&self, method: &str, params: &QueryParams) -> Value {
        transcript::call(&self.db, method, params).unwrap()
    }
}

const CLAUDE_SCRIPT: &str = r#"[agent]
idle_prompt = "╭─────────╮\n│ >       │\n╰─────────╯\n  ? for shortcuts\n"
[[step]]
action = "transcript"
kind = "user"
text = "Fix the login test"
[[step]]
action = "transcript"
kind = "tool_use"
tool = "Read"
input = { file_path = "src/auth/login.rs" }
tokens = 12
[[step]]
action = "transcript"
kind = "tool_result"
text = "fn login() {}"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "go on"
[[step]]
action = "transcript"
kind = "assistant"
text = "Fixed the cookie race."
tokens = 30
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

#[tokio::test(flavor = "current_thread")]
async fn claude_transcript_is_copied_as_it_grows() {
    let live = live();
    let dir = live.dir.path().join("claude-projects");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{UUID}.jsonl"));
    // An absolute locator; the session id isn't on the row (no flag pick), so the newest file
    // written since the session started is taken.
    let locator = format!("{}/{{resume_token}}.jsonl", dir.display()).replace('\\', "/");
    let mut launch = live.launch(CLAUDE_SCRIPT);
    launch.argv.extend([
        "--session-id".into(),
        UUID.into(),
        "--transcript".into(),
        dir.join("{session_id}.jsonl").into_os_string(),
    ]);
    launch.adapter = Some(live.adapter("claude", Some(&locator)));
    let id = live.registry.start(new_session(&live.f), launch).unwrap();
    live.wait_status(id, SessionStatus::Idle).await;
    let first = live.wait_entries(id, 3).await;
    let kinds: Vec<_> = first.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        [
            TranscriptKind::UserInput,
            TranscriptKind::ToolCall,
            TranscriptKind::ToolResult
        ]
    );
    assert_eq!(first[1].tool_name.as_deref(), Some("Read"));
    assert_eq!(first[1].file_path.as_deref(), Some("src/auth/login.rs"));
    assert_eq!(first[2].tool_name.as_deref(), Some("Read"));
    let row = live.row(id);
    assert_eq!(row.transcript_path.map(PathBuf::from), Some(file.clone()));

    live.registry.input(id, "go on\r", false).unwrap();
    let all = live.wait_entries(id, 4).await;
    assert_eq!(all[3].kind, TranscriptKind::AssistantText);
    assert_eq!(all[3].summary, "Fixed the cookie race.");
    assert_eq!(all.iter().map(|e| e.seq).collect::<Vec<_>>(), [0, 1, 2, 3]);
    let len = std::fs::metadata(&file).unwrap().len();
    assert_eq!(u64::try_from(live.row(id).transcript_offset).unwrap(), len);

    // Watch mode's queries.
    let ask = |p: QueryParams| -> QueryResult {
        serde_json::from_value(live.ask("transcript.query", &p)).unwrap()
    };
    let session = Some(id.to_string());
    let calls = ask(QueryParams {
        session: session.clone(),
        kinds: vec!["tool_call".into()],
        ..QueryParams::default()
    });
    assert_eq!(calls.entries.len(), 1);
    assert_eq!(calls.sessions.len(), 1);
    let by_path = ask(QueryParams {
        session: session.clone(),
        path: Some("src/auth".into()),
        ..QueryParams::default()
    });
    assert_eq!(by_path.entries.len(), 1);
    let found = ask(QueryParams {
        session: session.clone(),
        search: Some("cookie".into()),
        bodies: true,
        ..QueryParams::default()
    });
    assert_eq!(found.entries.len(), 1);
    assert_eq!(
        found.entries[0].body.as_deref(),
        Some("Fixed the cookie race.")
    );
    let after = ask(QueryParams {
        session: session.clone(),
        after: Some(calls.entries[0].id.clone()),
        ..QueryParams::default()
    });
    assert_eq!(
        after.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [2, 3]
    );
    let last_two = ask(QueryParams {
        session: session.clone(),
        limit: Some(2),
        ..QueryParams::default()
    });
    assert_eq!(
        last_two.entries.iter().map(|e| e.seq).collect::<Vec<_>>(),
        [2, 3]
    );
    let by_task = ask(QueryParams {
        task: Some("SHOP-1".into()),
        agent: Some("nova".into()),
        ..QueryParams::default()
    });
    assert!(by_task.entries.len() >= 4);
    let bad = transcript::call(
        &live.db,
        "transcript.query",
        &QueryParams {
            search: Some("\"unclosed".into()),
            ..QueryParams::default()
        },
    );
    assert!(bad.is_err());
    let usage: Vec<UsageItem> = serde_json::from_value(live.ask(
        "transcript.usage",
        &QueryParams {
            session,
            ..QueryParams::default()
        },
    ))
    .unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!((usage[0].entries, usage[0].tokens), (4, 42));
    // usage.report (step 7.14) counts the same tokens, and refuses a bad range.
    let report = |from: i64, to: i64, bucket_ms: i64| {
        crate::session::usage::report(
            &live.db,
            tako_proto::usage::ReportParams {
                from,
                to,
                bucket_ms,
                detail: false,
            },
        )
    };
    let now = crate::lifecycle::now().as_millis();
    let r: tako_proto::usage::Report =
        serde_json::from_value(report(now - 86_400_000, now + 3_600_000, 3_600_000).unwrap())
            .unwrap();
    let tokens: i64 = r.sessions.iter().map(|s| s.totals.tokens).sum();
    assert_eq!(tokens, 42);
    assert!(report(now, now, 1).is_err());
    assert!(report(0, now, 1_000).is_err());
    live.registry.stop(id).unwrap();

    // Watch mode on a finished session: the entries outlive the agent's files and worktree.
    // (Windows may still hold the file for a moment; the store doesn't need it either way.)
    let _ = std::fs::remove_dir_all(&dir);
    let kept = ask(QueryParams {
        session: Some(id.to_string()),
        search: Some("\"cook\"*".into()),
        bodies: true,
        ..QueryParams::default()
    });
    assert_eq!(kept.entries.len(), 1);
    assert_eq!(kept.entries[0].summary, "Fixed the cookie race.");
}

#[tokio::test(flavor = "current_thread")]
async fn pty_only_cuts_the_screen_each_time_it_goes_idle() {
    let live = live();
    let script = "[agent]\nidle_prompt = \"\\n>\\n\"\n\
        [[step]]\naction = \"print\"\ntext = \"hello from opencode\"\n\
        [[step]]\naction = \"idle\"\n[[step]]\naction = \"wait_input\"\nexpect = \"more\"\n\
        [[step]]\naction = \"print\"\ntext = \"second answer\"\n\
        [[step]]\naction = \"idle\"\n[[step]]\naction = \"wait_input\"\n";
    let mut launch = live.launch(script);
    launch.adapter = Some(live.adapter("opencode", None));
    let id = live.registry.start(new_session(&live.f), launch).unwrap();
    let first = live.wait_entries(id, 1).await;
    assert_eq!(first[0].kind, TranscriptKind::AssistantText);
    let body = entries::body(&first[0]).unwrap().unwrap_or_default();
    assert!(body.contains("hello from opencode"), "{body}");
    live.wait_status(id, SessionStatus::Idle).await;
    live.registry.input(id, "more\r", false).unwrap();
    let both = live.wait_entries(id, 2).await;
    let body = entries::body(&both[1]).unwrap().unwrap_or_default();
    assert!(
        body.contains("second answer") && !body.contains("hello from opencode"),
        "{body}"
    );
    live.registry.stop(id).unwrap();
}

#[test]
fn gemini_document_is_stored_message_by_message() {
    let live = live();
    let dir = live.dir.path().join("gemini");
    std::fs::create_dir_all(&dir).unwrap();
    let doc = |n: usize| {
        let messages: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"id":"m{i}","timestamp":"2026-12-14T09:00:0{i}Z","type":"{}","content":"message {i}"}}"#, if i % 2 == 0 { "user" } else { "gemini" }))
            .collect();
        format!(r#"{{"sessionId":"s","messages":[{}]}}"#, messages.join(","))
    };
    let path = dir.join("session-1.json");
    std::fs::write(&path, doc(2)).unwrap();
    let locator = format!("{}/session-*.json", dir.display()).replace('\\', "/");
    let adapter = live.adapter("gemini", Some(&locator));
    let id = {
        let conn = command::lock(&live.db);
        lifecycle::create(&conn, &new_session(&live.f), now())
            .unwrap()
            .0
            .id
    };
    let (db, events) = (&live.db, &bus::new(bus::CAPACITY));
    let mut tail = Tail::open(&command::lock(db), id, Some(&adapter)).unwrap();
    // The last message may still be growing: only the first is stored.
    tail.poll(db, events, false).unwrap();
    assert_eq!(live.entries(id).len(), 1);
    assert_eq!(live.row(id).transcript_offset, 1);
    std::fs::write(&path, doc(4)).unwrap();
    // The session ends: everything is stored, once.
    tail.poll(db, events, true).unwrap();
    tail.poll(db, events, true).unwrap();
    let all = live.entries(id);
    assert_eq!(
        all.iter().map(|e| e.summary.as_str()).collect::<Vec<_>>(),
        ["message 0", "message 1", "message 2", "message 3"]
    );
    assert_eq!(live.row(id).transcript_offset, 4);
    // A reader opened later (a daemon restart) carries on from the row.
    let mut again = Tail::open(&command::lock(db), id, Some(&adapter)).unwrap();
    std::fs::write(&path, doc(5)).unwrap();
    again.poll(db, events, true).unwrap();
    assert_eq!(live.entries(id).len(), 5);
    assert_eq!(live.entries(id)[4].seq, 4);
}

/// With `detail`, `usage.report` prices each model's tokens (yours over the built-in price),
/// and sets the part of the range before that has passed beside the whole of it.
#[test]
fn a_detailed_report_prices_models_and_looks_back() {
    use tako_core::ids::TranscriptEntryId;
    use tako_core::time::UnixMs;
    use tako_core::tokens::Split;
    use tako_proto::usage::{PriceSource, Report, ReportParams};
    const HOUR: i64 = 3_600_000;
    let live = live();
    let id = {
        let conn = command::lock(&live.db);
        lifecycle::create(&conn, &new_session(&live.f), now())
            .unwrap()
            .0
            .id
    };
    let now = crate::lifecycle::now().as_millis();
    // Half of this range has passed.
    let (from, to) = (now - 10 * HOUR, now + 10 * HOUR);
    let entry = |seq: u32, ts: i64, model: &str, input: i64| {
        let split = Split {
            input,
            output: 100_000,
            ..Split::default()
        };
        let conn = command::lock(&live.db);
        let new = entries::NewEntry {
            session_id: id,
            seq,
            kind: TranscriptKind::AssistantText,
            tool_name: None,
            file_path: None,
            summary: "work",
            body: None,
            tokens: Some(split.total()),
            model: Some(model),
            split: Some(split),
            ts: UnixMs::from_millis(ts),
        };
        entries::insert(
            &conn,
            TranscriptEntryId::from_parts(UnixMs::from_millis(ts), u128::from(seq)),
            &new,
        )
        .unwrap();
    };
    entry(0, from - 19 * HOUR, "claude-opus-4-5", 1_000_000);
    entry(1, from - HOUR, "claude-opus-4-5", 2_000_000);
    entry(2, from + HOUR, "claude-opus-4-5", 1_000_000);
    entry(3, from + 2 * HOUR, "homemade", 1_000_000);
    let report = || -> Report {
        let params = ReportParams {
            from,
            to,
            bucket_ms: 10 * HOUR,
            detail: true,
        };
        serde_json::from_value(crate::session::usage::report(&live.db, params).unwrap()).unwrap()
    };
    let cost = |r: &Report, model: &str| {
        let m = r.sessions[0]
            .models
            .iter()
            .find(|m| m.model.as_deref() == Some(model));
        m.unwrap().buckets[0].1
    };
    let r = report();
    // $5 a million in, $25 a million out.
    assert_eq!(cost(&r, "claude-opus-4-5").cost.input, 5_000_000);
    assert_eq!(cost(&r, "claude-opus-4-5").cost.output, 2_500_000);
    let homemade = cost(&r, "homemade");
    assert_eq!((homemade.tokens, homemade.priced), (1_100_000, 0));
    let sources: Vec<_> = r
        .prices
        .iter()
        .map(|p| (p.model.as_str(), p.source))
        .collect();
    assert_eq!(
        sources,
        [
            ("claude-opus-4-5", PriceSource::BuiltIn),
            ("homemade", PriceSource::Missing)
        ]
    );
    let tokens =
        |s: &[tako_proto::usage::SessionUsage]| -> i64 { s.iter().map(|s| s.totals.tokens).sum() };
    assert_eq!(tokens(&r.before.sessions), 3_200_000);
    assert_eq!(tokens(&r.before.so_far), 1_100_000);
    assert!((r.before.until - (from - 10 * HOUR)).abs() < 60_000);

    // Yours replace both, from the next report on.
    {
        let conn = command::lock(&live.db);
        let yours = serde_json::json!({
            "homemade": {"input": 1, "output": 10},
            "claude-opus-4-5": {"input": 2, "output": 2},
        });
        conn.execute(
            "UPDATE setting SET value_json = ?2 WHERE scope = 'global' AND key = ?1",
            (tako_config::prices::SETTING, yours.to_string()),
        )
        .unwrap();
    }
    let r = report();
    assert_eq!(cost(&r, "homemade").cost.total(), 2_000_000);
    assert_eq!(cost(&r, "claude-opus-4-5").cost.total(), 2_200_000);
    assert!(r.prices.iter().all(|p| p.source == PriceSource::Yours));
}
