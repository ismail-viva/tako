//! Transcript parsers (step 3.4): each CLI's transcript turned into Watch mode's entries.
//!
//! - claude_jsonl and codex_jsonl are append-only JSON lines: [`Parser::feed`] takes the bytes
//!   after the stored offset and parses whole lines only, so a line still being written waits.
//! - gemini_json is one JSON document the CLI rewrites: [`gemini`] parses it into one group of
//!   entries per message, and the daemon stores the messages it hasn't stored yet.
//! - pty_only has no file: [`Cutter`] cuts the terminal's new lines each time the CLI goes idle.
//!
//! [`locate`] turns a `transcript_locator` into the file to read. Parsers never fail: a line or
//! a field they can't read is skipped, so a CLI's format change loses entries, not the session.

mod claude;
mod codex;
mod gemini;
pub mod locate;
mod pty;
mod time;

use serde_json::Value;
use tako_core::UnixMs;
use tako_core::status::{TranscriptFormat, TranscriptKind};
use tako_core::tokens::Split;

pub use gemini::gemini;
pub use pty::Cutter;

/// Characters kept in an entry's one-line summary.
pub const SUMMARY_CHARS: usize = 200;
/// Bytes kept of an entry's body; longer bodies are cut, with a note saying so.
pub const BODY_LIMIT: usize = 256 * 1024;
/// Longest JSON line read; a longer one is skipped whole.
pub const LINE_LIMIT: usize = 16 * 1024 * 1024;

/// One parsed transcript entry, before it is stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Time in the CLI, when it says.
    pub ts: Option<UnixMs>,
    /// What kind of entry.
    pub kind: TranscriptKind,
    /// One line.
    pub summary: String,
    /// The full content.
    pub body: Option<String>,
    /// The tool, for tool calls and results.
    pub tool_name: Option<String>,
    /// The file a tool touched.
    pub file_path: Option<String>,
    /// Tokens the CLI reported for this turn.
    pub tokens: Option<i64>,
    /// The model that used them, when the CLI says.
    pub model: Option<String>,
    /// `tokens` by kind, when the CLI says.
    pub split: Option<Split>,
}

impl Entry {
    /// An entry whose summary is the first line of `text` and whose body is all of it.
    pub(crate) fn text(ts: Option<UnixMs>, kind: TranscriptKind, text: &str) -> Self {
        Self {
            ts,
            kind,
            summary: summary(text),
            body: body(text),
            tool_name: None,
            file_path: None,
            tokens: None,
            model: None,
            split: None,
        }
    }

    /// Says what the entry's turn used.
    pub(crate) fn used(&mut self, tokens: i64, model: Option<&str>, split: Option<Split>) {
        self.tokens = Some(tokens);
        self.model = model.and_then(model_name);
        self.split = split;
    }
}

/// Longest model name kept.
const MODEL_CHARS: usize = 100;

/// A model's name as stored: none when blank, or when it stands for no model at all (Claude
/// Code writes `<synthetic>` for messages it made up itself).
fn model_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty() && !name.starts_with('<')).then(|| name.chars().take(MODEL_CHARS).collect())
}

/// What [`Parser::feed`] read.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Fed {
    /// The entries, in order.
    pub entries: Vec<Entry>,
    /// Bytes used: up to and including the last whole line.
    pub consumed: usize,
}

/// A parser for an append-only JSON lines transcript (claude_jsonl, codex_jsonl). It keeps
/// what one line needs from earlier ones (tool names by call id, tokens already counted).
#[derive(Debug)]
pub struct Parser {
    format: TranscriptFormat,
    claude: claude::State,
    codex: codex::State,
}

impl Parser {
    /// A parser for `format`; gemini_json and pty_only lines yield nothing.
    pub fn new(format: TranscriptFormat) -> Self {
        Self {
            format,
            claude: claude::State::default(),
            codex: codex::State::default(),
        }
    }

    /// Says which model an earlier part of the transcript was on, for a parser that starts
    /// after it: codex_jsonl names the model only when a turn starts.
    pub fn on_model(&mut self, model: Option<String>) {
        self.codex.model = model;
    }

    /// Parses the whole lines in `data`. A line that isn't JSON is skipped; a line longer than
    /// [`LINE_LIMIT`] with no newline yet is skipped once it reaches the limit.
    pub fn feed(&mut self, data: &[u8]) -> Fed {
        let mut fed = Fed::default();
        let mut start = 0;
        while let Some(n) = data[start..].iter().position(|&b| b == b'\n') {
            let line = &data[start..start + n];
            start += n + 1;
            if let Ok(value) = serde_json::from_slice::<Value>(line) {
                self.line(&value, &mut fed.entries);
            }
        }
        if data.len() - start >= LINE_LIMIT {
            start = data.len();
        }
        fed.consumed = start;
        fed
    }

    fn line(&mut self, value: &Value, out: &mut Vec<Entry>) {
        match self.format {
            TranscriptFormat::ClaudeJsonl => self.claude.line(value, out),
            TranscriptFormat::CodexJsonl => self.codex.line(value, out),
            TranscriptFormat::GeminiJson | TranscriptFormat::PtyOnly => {}
        }
    }
}

/// The first non-blank line of `text`, trimmed and cut to [`SUMMARY_CHARS`].
pub fn summary(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut chars = line.chars();
    let mut out: String = chars.by_ref().take(SUMMARY_CHARS).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// `text` as a body: none when blank, cut to [`BODY_LIMIT`] bytes on a character boundary.
pub fn body(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return None;
    }
    if text.len() <= BODY_LIMIT {
        return Some(text.to_owned());
    }
    let mut end = BODY_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(format!(
        "{}\n[cut: {} more bytes]",
        &text[..end],
        text.len() - end
    ))
}

/// A JSON value's text: a string as is, text parts of an array joined, anything else as JSON.
pub(crate) fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts
            .iter()
            .map(|p| match p {
                Value::String(s) => s.clone(),
                Value::Object(o) => o
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| match o.get("type").and_then(Value::as_str) {
                        Some(t) => format!("[{t}]"),
                        None => p.to_string(),
                    }),
                other => other.to_string(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        other => other.to_string(),
    }
}

/// A tool call entry: `name: detail` as summary, the input as pretty JSON or text as body.
pub(crate) fn tool_call(ts: Option<UnixMs>, name: &str, input: &Value) -> Entry {
    let file_path = [
        "file_path",
        "path",
        "notebook_path",
        "absolute_path",
        "filePath",
    ]
    .iter()
    .find_map(|k| input.get(*k).and_then(Value::as_str))
    .map(str::to_owned);
    let detail = file_path.clone().or_else(|| {
        [
            "command",
            "cmd",
            "pattern",
            "query",
            "url",
            "description",
            "prompt",
        ]
        .iter()
        .find_map(|k| input.get(*k))
        .map(|v| match v {
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            other => text_of(other),
        })
    });
    let body_text = match input {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let head = match detail.as_deref().map(summary) {
        Some(d) if !d.is_empty() => format!("{name}: {d}"),
        _ => name.to_owned(),
    };
    Entry {
        ts,
        kind: TranscriptKind::ToolCall,
        summary: summary(&head),
        body: body(&body_text),
        tool_name: Some(name.to_owned()),
        file_path,
        tokens: None,
        model: None,
        split: None,
    }
}

/// A tool result entry for `name` (when known), marked as an error when `failed`.
pub(crate) fn tool_result(
    ts: Option<UnixMs>,
    name: Option<&str>,
    output: &str,
    failed: bool,
) -> Entry {
    let first = summary(output);
    let head = match (failed, first.is_empty()) {
        (true, _) if first.to_ascii_lowercase().starts_with("error") => first,
        (true, _) => format!("error: {first}"),
        (false, true) => "(no output)".to_owned(),
        (false, false) => first,
    };
    Entry {
        ts,
        kind: TranscriptKind::ToolResult,
        summary: summary(&head),
        body: body(output),
        tool_name: name.map(str::to_owned),
        file_path: None,
        tokens: None,
        model: None,
        split: None,
    }
}

/// A non-negative integer field.
pub(crate) fn count(value: Option<&Value>) -> Option<i64> {
    value.and_then(Value::as_i64).filter(|n| *n >= 0)
}
