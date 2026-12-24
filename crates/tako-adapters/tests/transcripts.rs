//! Transcript parsers against the fixtures in tests/fixtures/transcripts (snapshots in
//! tests/snapshots), the pty_only cutter, and the locator.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use proptest::prelude::*;
use tako_adapters::transcript::locate::{self, Place};
use tako_adapters::transcript::{BODY_LIMIT, Cutter, Entry, Parser, body, gemini, summary};
use tako_core::status::{TranscriptFormat, TranscriptKind};

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/transcripts")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// One line per entry: time, kind, tool, file, tokens (with their model and kinds: input, cache
/// write, cache read, output), summary, body size.
fn render(entries: &[Entry]) -> String {
    let mut out = String::new();
    for e in entries {
        let _ = writeln!(
            out,
            "{} {} tool={} file={} tokens={} | {} | body {}",
            e.ts.map_or("-".to_owned(), |t| t.as_millis().to_string()),
            e.kind,
            e.tool_name.as_deref().unwrap_or("-"),
            e.file_path.as_deref().unwrap_or("-"),
            used(e),
            e.summary,
            e.body.as_ref().map_or(0, String::len),
        );
    }
    out
}

fn used(e: &Entry) -> String {
    let Some(tokens) = e.tokens else {
        return "-".to_owned();
    };
    let model = e.model.as_deref().unwrap_or("?");
    e.split.map_or(format!("{tokens} {model}"), |s| {
        format!(
            "{tokens} {model} {}/{}/{}/{}",
            s.input, s.cache_write, s.cache_read, s.output
        )
    })
}

fn kinds(entries: &[Entry]) -> Vec<TranscriptKind> {
    entries.iter().map(|e| e.kind).collect()
}

#[test]
fn claude_jsonl_parses_into_kinds() {
    let data = fixture("claude.jsonl");
    let fed = Parser::new(TranscriptFormat::ClaudeJsonl).feed(&data);
    // The last line has no newline yet: it waits.
    let last = data.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    assert_eq!(fed.consumed, last);
    insta::assert_snapshot!(render(&fed.entries));
    use TranscriptKind::*;
    assert_eq!(
        kinds(&fed.entries),
        [
            Summary,
            UserInput,
            System,
            Thinking,
            AssistantText,
            ToolCall,
            ToolResult,
            ToolCall,
            ToolResult,
            ToolCall,
            ToolResult,
            System,
            Error,
            AssistantText
        ]
    );
    // One API message spread over three lines counts its tokens once.
    let tokens: i64 = fed.entries.iter().filter_map(|e| e.tokens).sum();
    assert_eq!(tokens, 6540 + 6535 + 6668 + 35);
}

#[test]
fn split_reads_give_the_same_entries() {
    for (format, name) in [
        (TranscriptFormat::ClaudeJsonl, "claude.jsonl"),
        (TranscriptFormat::CodexJsonl, "codex.jsonl"),
    ] {
        let data = fixture(name);
        let whole = Parser::new(format).feed(&data);
        for step in [1, 7, 100, 4096] {
            let mut parser = Parser::new(format);
            let (mut entries, mut offset, mut end) = (Vec::new(), 0, 0);
            while end < data.len() {
                end = (end + step).min(data.len());
                let fed = parser.feed(&data[offset..end]);
                offset += fed.consumed;
                entries.extend(fed.entries);
            }
            assert_eq!(entries, whole.entries, "{name} in {step}-byte reads");
            assert_eq!(offset, whole.consumed);
        }
    }
}

#[test]
fn codex_jsonl_parses_into_kinds() {
    let fed = Parser::new(TranscriptFormat::CodexJsonl).feed(&fixture("codex.jsonl"));
    insta::assert_snapshot!(render(&fed.entries));
    use TranscriptKind::*;
    assert_eq!(
        kinds(&fed.entries),
        [
            System,
            UserInput,
            Thinking,
            ToolCall,
            ToolResult,
            System,
            ToolCall,
            ToolResult,
            Error,
            AssistantText,
            System
        ]
    );
    let call = &fed.entries[3];
    assert_eq!(call.summary, "shell: rg -n 'fn report' src");
    let patch = &fed.entries[6];
    assert_eq!(patch.file_path.as_deref(), Some("src/cli/report.rs"));
    assert_eq!(fed.entries[7].tool_name.as_deref(), Some("apply_patch"));
}

#[test]
fn gemini_json_parses_one_group_per_message() {
    let groups = gemini(&fixture("gemini.json")).expect("a chat document");
    assert_eq!(groups.len(), 5);
    let entries: Vec<Entry> = groups.into_iter().flatten().collect();
    insta::assert_snapshot!(render(&entries));
    use TranscriptKind::*;
    assert_eq!(
        kinds(&entries),
        [
            UserInput,
            Thinking,
            ToolCall,
            ToolResult,
            ToolCall,
            ToolResult,
            AssistantText,
            System,
            Error
        ]
    );
    assert_eq!(entries[5].summary, "error: 1 failing");
    // Half a document (the CLI is writing it) is not a chat yet.
    let data = fixture("gemini.json");
    assert!(gemini(&data[..data.len() / 2]).is_none());
}

#[test]
fn pty_only_cuts_what_is_new_since_the_last_idle() {
    let text = String::from_utf8(fixture("pty.txt")).unwrap_or_default();
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let mut cutter = Cutter::new();
    let at = |l: &[String]| Some(l.len() - 3);
    let first = cutter.cut(&lines, at(&lines)).expect("a first cut");
    insta::assert_snapshot!(format!(
        "{}\n---\n{}",
        first.summary,
        first.body.unwrap_or_default()
    ));
    // Nothing new: no entry.
    assert!(cutter.cut(&lines, at(&lines)).is_none());
    // The prompt box is replaced by the next turn and a new box.
    let prompt = lines.split_off(lines.len() - 3);
    lines.extend([
        "> and the changelog".to_owned(),
        String::new(),
        "● Fixed CHANGELOG.md too.".to_owned(),
    ]);
    lines.extend(prompt);
    let second = cutter.cut(&lines, at(&lines)).expect("a second cut");
    assert_eq!(
        second.body.as_deref(),
        Some("> and the changelog\n\n● Fixed CHANGELOG.md too.")
    );
    assert_eq!(second.kind, TranscriptKind::AssistantText);
}

#[test]
fn summaries_and_bodies_are_bounded() {
    assert_eq!(summary("\n\n  first line  \nsecond"), "first line");
    let long = "é".repeat(300);
    assert_eq!(summary(&long).chars().count(), 201);
    assert!(body("  \n").is_none());
    let big = "x".repeat(BODY_LIMIT + 10);
    let cut = body(&big).unwrap_or_default();
    assert!(cut.len() < BODY_LIMIT + 40 && cut.ends_with("[cut: 10 more bytes]"));
}

#[test]
fn locators_fill_placeholders_and_refuse_escapes() {
    let home = Path::new("/home/me");
    let place = |token| Place {
        home,
        cwd: Path::new("/work/shop.be"),
        resume_token: token,
    };
    let claude = locate::pattern(
        "~/.claude/projects/{cwd_slug}/{resume_token}.jsonl",
        place(Some("abc-1")),
    );
    assert_eq!(
        claude.ok(),
        Some(vec![
            "/home/me".into(),
            ".claude".into(),
            "projects".into(),
            "-work-shop-be".into(),
            "abc-1.jsonl".into()
        ])
    );
    // A Windows drive root stays the base.
    let drive = locate::pattern("C:/Users/me/x/{resume_token}.jsonl", place(Some("abc-1")));
    assert_eq!(
        drive.ok(),
        Some(vec![
            "C:/".into(),
            "Users".into(),
            "me".into(),
            "x".into(),
            "abc-1.jsonl".into()
        ])
    );
    let unknown = locate::pattern(
        "~/.claude/projects/{cwd_slug}/{resume_token}.jsonl",
        place(None),
    );
    assert_eq!(
        unknown.ok().and_then(|p| p.last().cloned()).as_deref(),
        Some("*.jsonl")
    );
    let gemini = locate::pattern(
        "~/.gemini/tmp/{project_hash}/chats/session-*.json",
        place(None),
    )
    .unwrap_or_default();
    // sha256("/work/shop.be")
    assert_eq!(gemini[3].len(), 64);
    assert!(locate::pattern("~/{nope}/x", place(None)).is_err());
    assert!(locate::pattern("~/../etc/passwd", place(None)).is_err());
    assert!(locate::pattern("~/{resume_token}", place(Some("../x"))).is_err());
    assert!(locate::pattern("~/{resume_token}", place(Some("a/b"))).is_err());
}

#[test]
fn find_walks_wildcards_and_pick_takes_the_newest_untaken() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let root = dir.path();
    let make = |p: &str| {
        let path = root.join(p);
        std::fs::create_dir_all(path.parent().unwrap_or(root)).unwrap_or_default();
        std::fs::write(&path, b"{}\n").unwrap_or_default();
        path
    };
    let a = make("sessions/2026/12/13/rollout-1-aaa.jsonl");
    let b = make("sessions/2026/12/14/rollout-2-bbb.jsonl");
    make("sessions/2026/12/14/other.txt");
    let place = Place {
        home: root,
        cwd: Path::new("/w"),
        resume_token: None,
    };
    let parts =
        locate::pattern("~/sessions/**/rollout-*-{resume_token}.jsonl", place).unwrap_or_default();
    let mut found = locate::find(&parts);
    found.sort();
    assert_eq!(found, vec![a.clone(), b.clone()]);
    let with_token = Place {
        resume_token: Some("bbb"),
        ..place
    };
    let parts = locate::pattern("~/sessions/**/rollout-*-{resume_token}.jsonl", with_token)
        .unwrap_or_default();
    assert_eq!(locate::find(&parts), vec![b.clone()]);
    let old = SystemTime::now() - Duration::from_secs(3600);
    let set = |p: &PathBuf, t: SystemTime| {
        let f = std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap_or_else(|e| panic!("{e}"));
        f.set_modified(t).unwrap_or_default();
    };
    set(&a, SystemTime::now());
    set(&b, old);
    assert_eq!(locate::pick(found.clone(), old, &[]), Some(a.clone()));
    assert_eq!(
        locate::pick(found.clone(), old, std::slice::from_ref(&a)),
        Some(b.clone())
    );
    // Files from before the session started are someone else's.
    assert_eq!(
        locate::pick(found, SystemTime::now() + Duration::from_secs(60), &[]),
        None
    );
    assert!(locate::wildcard("session-*.json", "session-2026-ab.json"));
    assert!(!locate::wildcard("session-*.json", "session.json"));
    assert!(locate::wildcard("a*b*c", "aXbYc"));
    assert!(!locate::wildcard("a*b*c", "aXcYb"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Any bytes: no panic, never more consumed than given, and every summary is one line.
    #[test]
    fn parsers_take_any_bytes(data in proptest::collection::vec(any::<u8>(), 0..2048)) {
        for format in [TranscriptFormat::ClaudeJsonl, TranscriptFormat::CodexJsonl] {
            let fed = Parser::new(format).feed(&data);
            prop_assert!(fed.consumed <= data.len());
            prop_assert!(fed.entries.iter().all(|e| !e.summary.contains('\n')));
        }
        let _ = gemini(&data);
        let text = String::from_utf8_lossy(&data);
        let lines: Vec<String> = text.lines().map(str::to_owned).collect();
        let _ = Cutter::new().cut(&lines, lines.len().checked_sub(2));
        let _ = Cutter::new().cut(&lines, Some(usize::MAX));
    }

    /// JSON-shaped lines of the right record types never panic either.
    #[test]
    fn json_lines_of_any_shape(kind in "(user|assistant|summary|system|response_item|event_msg)", inner in "[a-z_]{0,12}", value in "[ -~]{0,40}") {
        let line = format!(
            "{{\"type\":\"{kind}\",\"timestamp\":\"{value}\",\"message\":{{\"content\":[{{\"type\":\"{inner}\",\"input\":\"{value}\"}}]}},\"payload\":{{\"type\":\"{inner}\",\"arguments\":\"{value}\"}}}}\n"
        ).replace("\\", "");
        for format in [TranscriptFormat::ClaudeJsonl, TranscriptFormat::CodexJsonl] {
            let _ = Parser::new(format).feed(line.as_bytes());
        }
    }
}

fn feed(format: TranscriptFormat, lines: &[&str]) -> Vec<Entry> {
    let mut data = lines.join("\n");
    data.push('\n');
    Parser::new(format).feed(data.as_bytes()).entries
}

#[test]
fn a_claude_message_that_starts_with_nothing_to_show_keeps_its_tokens() {
    let usage = r#""usage":{"input_tokens":1,"cache_creation_input_tokens":20,"cache_creation":{"ephemeral_5m_input_tokens":5,"ephemeral_1h_input_tokens":15},"cache_read_input_tokens":300,"output_tokens":4000}"#;
    let line = |content: &str| {
        format!(
            r#"{{"type":"assistant","message":{{"id":"m1","model":"claude-opus-5-6","content":[{content}],{usage}}}}}"#
        )
    };
    let entries = feed(
        TranscriptFormat::ClaudeJsonl,
        &[
            &line(r#"{"type":"thinking","thinking":""}"#),
            &line(r#"{"type":"text","text":"Done."}"#),
            &line(r#"{"type":"text","text":"Really."}"#),
        ],
    );
    assert_eq!(entries.len(), 2);
    assert_eq!(used(&entries[0]), "4321 claude-opus-5-6 1/20/300/4000");
    assert_eq!(entries[0].split.unwrap().cache_write_long, 15);
    assert_eq!(entries[1].tokens, None);
}

#[test]
fn a_made_up_claude_message_names_no_model() {
    let entries = feed(
        TranscriptFormat::ClaudeJsonl,
        &[
            r#"{"type":"assistant","isApiErrorMessage":true,"message":{"id":"m1","model":"<synthetic>","content":[{"type":"text","text":"API Error"}],"usage":{"input_tokens":0,"output_tokens":0}}}"#,
        ],
    );
    assert_eq!(entries[0].model, None);
}

#[test]
fn codex_tokens_are_the_model_s_of_their_turn() {
    let turn =
        |model: &str| format!(r#"{{"type":"turn_context","payload":{{"model":"{model}"}}}}"#);
    let count = r#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"input_tokens":100,"cached_input_tokens":60,"output_tokens":7,"total_tokens":107}}}}"#;
    let entries = feed(
        TranscriptFormat::CodexJsonl,
        &[&turn("gpt-6.2-sol"), count, &turn("gpt-6-luna"), count],
    );
    let got: Vec<String> = entries.iter().map(used).collect();
    assert_eq!(
        got,
        ["107 gpt-6.2-sol 40/0/60/7", "107 gpt-6-luna 40/0/60/7"]
    );
    // A parser that starts after the turn did is told.
    let mut late = Parser::new(TranscriptFormat::CodexJsonl);
    late.on_model(Some("gpt-6.2-sol".into()));
    let fed = late.feed(format!("{count}\n").as_bytes());
    assert_eq!(used(&fed.entries[0]), "107 gpt-6.2-sol 40/0/60/7");
}
