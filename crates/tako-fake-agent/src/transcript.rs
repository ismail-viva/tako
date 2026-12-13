//! Transcript lines in the `claude_jsonl` format.
//!
//! Claude Code keeps one JSON object per line. Each line has a `type`
//! (`user` or `assistant`), a `uuid` and the `parentUuid` of the line before
//! it, the `sessionId`, a `timestamp`, the `cwd` and a `message` in the
//! Messages API shape. Tool calls are `tool_use` content blocks in an
//! assistant message; their results are `tool_result` blocks in the next
//! user message. The fake agent writes the fields Tako's parser reads
//! (step 3.4) and nothing else.

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::script::EntryKind;

/// Builds transcript lines for one session, keeping the parent chain and
/// tool-use ids.
#[derive(Debug)]
pub(crate) struct TranscriptBuilder {
    session_id: String,
    cwd: String,
    model: String,
    /// Lines written so far in this session, used for line uuids.
    count: u64,
    /// Tool calls written so far, used for tool-use ids.
    tool_calls: u64,
    parent: Option<String>,
}

/// What to write in one entry.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Entry<'a> {
    pub(crate) kind: EntryKind,
    pub(crate) text: &'a str,
    pub(crate) tool: Option<&'a str>,
    pub(crate) input: Option<&'a toml::Table>,
    pub(crate) tokens: u64,
}

impl TranscriptBuilder {
    /// Starts a transcript for a session.
    pub(crate) fn new(session_id: &str, cwd: &str, model: &str) -> Self {
        Self {
            session_id: session_id.to_owned(),
            cwd: cwd.to_owned(),
            model: model.to_owned(),
            count: 0,
            tool_calls: 0,
            parent: None,
        }
    }

    /// Carries on from a transcript already on disk (a resumed session): line uuids, the parent
    /// chain and tool-use ids continue where it stopped.
    pub(crate) fn resume(&mut self, existing: &str) {
        for line in existing.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            self.count += 1;
            if let Some(uuid) = v["uuid"].as_str() {
                self.parent = Some(uuid.to_owned());
            }
        }
        self.tool_calls = existing
            .split("toolu_fake_")
            .skip(1)
            .filter_map(|rest| {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u64>().ok()
            })
            .max()
            .unwrap_or(0);
    }

    /// Returns the next line, without its trailing newline.
    pub(crate) fn line(&mut self, entry: Entry<'_>, timestamp: &str) -> String {
        self.count += 1;
        let uuid = self.line_uuid();
        let (line_type, message) = match entry.kind {
            EntryKind::User => ("user", json!({ "role": "user", "content": entry.text })),
            EntryKind::Assistant => (
                "assistant",
                json!({
                    "role": "assistant",
                    "model": self.model,
                    "content": [{ "type": "text", "text": entry.text }],
                    "usage": { "input_tokens": 0, "output_tokens": entry.tokens },
                }),
            ),
            EntryKind::ToolUse => {
                self.tool_calls += 1;
                let input = entry
                    .input
                    .and_then(|table| serde_json::to_value(table).ok())
                    .unwrap_or_else(|| json!({}));
                (
                    "assistant",
                    json!({
                        "role": "assistant",
                        "model": self.model,
                        "content": [{
                            "type": "tool_use",
                            "id": self.tool_use_id(),
                            "name": entry.tool.unwrap_or_default(),
                            "input": input,
                        }],
                        "usage": { "input_tokens": 0, "output_tokens": entry.tokens },
                    }),
                )
            }
            EntryKind::ToolResult => (
                "user",
                json!({
                    "role": "user",
                    "content": [{
                        "type": "tool_result",
                        "tool_use_id": self.tool_use_id(),
                        "content": entry.text,
                    }],
                }),
            ),
        };
        let parent = self
            .parent
            .replace(uuid.clone())
            .map_or(Value::Null, Value::from);
        json!({
            "type": line_type,
            "uuid": uuid,
            "parentUuid": parent,
            "sessionId": self.session_id,
            "timestamp": timestamp,
            "cwd": self.cwd,
            "message": message,
        })
        .to_string()
    }

    /// A uuid-shaped id that is unique within the session and stable across runs.
    fn line_uuid(&self) -> String {
        format!(
            "{:08x}-0000-4000-8000-{:012x}",
            fnv1a(&self.session_id) & 0xffff_ffff,
            self.count
        )
    }

    fn tool_use_id(&self) -> String {
        format!("toolu_fake_{}", self.tool_calls)
    }
}

/// A small stable hash, so line uuids differ between sessions.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The current time as an RFC 3339 UTC timestamp with milliseconds, the
/// way Claude Code writes it.
pub(crate) fn now_rfc3339() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    rfc3339_from_unix_millis(u64::try_from(millis).unwrap_or(u64::MAX))
}

/// Formats milliseconds since the Unix epoch as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub(crate) fn rfc3339_from_unix_millis(millis: u64) -> String {
    let secs = millis / 1000;
    let (year, month, day) = civil_from_days(secs / 86_400);
    let rem = secs % 86_400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60,
        millis % 1000
    )
}

/// Converts days since 1970-01-01 to a (year, month, day) date
/// (Howard Hinnant's `civil_from_days`, for non-negative days).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::{Entry, TranscriptBuilder, rfc3339_from_unix_millis};
    use crate::script::EntryKind;
    use serde_json::{Value, json};

    fn entry(kind: EntryKind, text: &str) -> Entry<'_> {
        Entry {
            kind,
            text,
            tool: None,
            input: None,
            tokens: 0,
        }
    }

    fn parse(line: &str) -> Value {
        serde_json::from_str(line).unwrap()
    }

    #[test]
    fn timestamps_are_rfc3339_utc() {
        assert_eq!(rfc3339_from_unix_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            rfc3339_from_unix_millis(951_782_400_123),
            "2000-02-29T00:00:00.123Z"
        );
        assert_eq!(
            rfc3339_from_unix_millis(1_797_155_696_789),
            "2026-12-13T09:54:56.789Z"
        );
    }

    #[test]
    fn user_and_assistant_lines_chain_by_parent() {
        let mut builder = TranscriptBuilder::new("s1", "/work", "fake-model");
        let first = parse(&builder.line(entry(EntryKind::User, "hi"), "T1"));
        let mut answer = entry(EntryKind::Assistant, "hello");
        answer.tokens = 5;
        let second = parse(&builder.line(answer, "T2"));

        assert_eq!(first["type"], "user");
        assert_eq!(first["parentUuid"], Value::Null);
        assert_eq!(first["sessionId"], "s1");
        assert_eq!(first["cwd"], "/work");
        assert_eq!(first["timestamp"], "T1");
        assert_eq!(first["message"], json!({ "role": "user", "content": "hi" }));

        assert_eq!(second["type"], "assistant");
        assert_eq!(second["parentUuid"], first["uuid"]);
        assert_ne!(second["uuid"], first["uuid"]);
        assert_eq!(second["message"]["model"], "fake-model");
        assert_eq!(
            second["message"]["content"],
            json!([{ "type": "text", "text": "hello" }])
        );
        assert_eq!(second["message"]["usage"]["output_tokens"], 5);
    }

    #[test]
    fn tool_results_point_at_the_last_tool_use() {
        let mut builder = TranscriptBuilder::new("s1", "/work", "m");
        let mut input = toml::Table::new();
        input.insert("command".to_owned(), toml::Value::from("ls -la"));
        let call = Entry {
            kind: EntryKind::ToolUse,
            text: "",
            tool: Some("Bash"),
            input: Some(&input),
            tokens: 3,
        };
        let call = parse(&builder.line(call, "T"));
        let result = parse(&builder.line(entry(EntryKind::ToolResult, "a\nb"), "T"));

        let block = &call["message"]["content"][0];
        assert_eq!(call["type"], "assistant");
        assert_eq!(block["type"], "tool_use");
        assert_eq!(block["name"], "Bash");
        assert_eq!(block["input"], json!({ "command": "ls -la" }));

        assert_eq!(result["type"], "user");
        let result_block = &result["message"]["content"][0];
        assert_eq!(result_block["type"], "tool_result");
        assert_eq!(result_block["tool_use_id"], block["id"]);
        assert_eq!(result_block["content"], "a\nb");
    }

    #[test]
    fn each_line_is_one_line_of_json() {
        let mut builder = TranscriptBuilder::new("s1", "C:\\work", "m");
        let line = builder.line(entry(EntryKind::User, "two\nlines \"quoted\""), "T");
        assert!(!line.contains('\n'));
        assert_eq!(parse(&line)["message"]["content"], "two\nlines \"quoted\"");
    }

    #[test]
    fn a_resumed_transcript_continues_ids_and_the_parent_chain() {
        let mut first = TranscriptBuilder::new("s1", "/w", "m");
        let mut text = String::new();
        for kind in [EntryKind::User, EntryKind::ToolUse] {
            text.push_str(&first.line(entry(kind, "x"), "t"));
            text.push('\n');
        }
        let mut again = TranscriptBuilder::new("s1", "/w", "m");
        again.resume(&text);
        let next = parse(&again.line(entry(EntryKind::ToolUse, "y"), "t"));
        let last = parse(text.lines().last().unwrap());
        assert_eq!(next["parentUuid"], last["uuid"]);
        assert_ne!(next["uuid"], last["uuid"]);
        assert!(next.to_string().contains("toolu_fake_2"), "{next}");
    }

    #[test]
    fn line_ids_differ_between_sessions() {
        let mut a = TranscriptBuilder::new("a", "/", "m");
        let mut b = TranscriptBuilder::new("b", "/", "m");
        let a = parse(&a.line(entry(EntryKind::User, "x"), "T"));
        let b = parse(&b.line(entry(EntryKind::User, "x"), "T"));
        assert_ne!(a["uuid"], b["uuid"]);
    }
}
