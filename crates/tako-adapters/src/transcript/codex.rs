//! codex_jsonl: Codex's `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<session id>.jsonl`.
//!
//! Each line is `{timestamp, type, payload}`. `response_item` payloads carry the conversation
//! (messages, reasoning, function and custom tool calls and their outputs); `event_msg`
//! payloads repeat messages for the UI (skipped) and carry token counts and errors.

use std::collections::HashMap;

use serde_json::Value;
use tako_core::status::TranscriptKind;
use tako_core::tokens::Split;

use super::{Entry, count, text_of, time, tool_call, tool_result};

/// Most tool names remembered, by call id.
const TOOLS_KEPT: usize = 4096;

/// Text Codex adds to the conversation itself, shown as system entries.
const CONTEXT_PREFIXES: &[&str] = &[
    "<environment_context>",
    "<user_instructions>",
    "# AGENTS.md",
];

#[derive(Debug, Default)]
pub(super) struct State {
    /// The model of the turn being read.
    pub(super) model: Option<String>,
    tools: HashMap<String, String>,
}

impl State {
    pub(super) fn line(&mut self, v: &Value, out: &mut Vec<Entry>) {
        let ts = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(time::parse);
        let Some(p) = v.get("payload") else { return };
        let kind = p.get("type").and_then(Value::as_str);
        match v.get("type").and_then(Value::as_str) {
            Some("turn_context") => {
                if let Some(model) = p.get("model").and_then(Value::as_str) {
                    self.model = Some(model.to_owned());
                }
            }
            Some("response_item") => self.item(ts, kind, p, out),
            Some("event_msg") => match kind {
                Some("token_count") => {
                    let usage = p.get("info").and_then(|i| i.get("last_token_usage"));
                    if let Some(tokens) = usage.and_then(|u| count(u.get("total_tokens"))) {
                        let mut entry =
                            Entry::text(ts, TranscriptKind::System, &format!("{tokens} tokens"));
                        entry.used(tokens, self.model.as_deref(), usage.and_then(split));
                        out.push(entry);
                    }
                }
                Some("error" | "stream_error") => {
                    let text = p.get("message").map(text_of).unwrap_or_default();
                    out.push(Entry::text(ts, TranscriptKind::Error, &text));
                }
                _ => {}
            },
            Some("compacted") => {
                let text = p.get("message").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(Entry::text(ts, TranscriptKind::Summary, &text));
                }
            }
            _ => {}
        }
    }

    fn item(
        &mut self,
        ts: Option<tako_core::UnixMs>,
        kind: Option<&str>,
        p: &Value,
        out: &mut Vec<Entry>,
    ) {
        match kind {
            Some("message") => {
                let text = p.get("content").map(text_of).unwrap_or_default();
                if text.trim().is_empty() {
                    return;
                }
                let kind = match p.get("role").and_then(Value::as_str) {
                    Some("user")
                        if CONTEXT_PREFIXES
                            .iter()
                            .any(|c| text.trim_start().starts_with(c)) =>
                    {
                        TranscriptKind::System
                    }
                    Some("user") => TranscriptKind::UserInput,
                    Some("assistant") => TranscriptKind::AssistantText,
                    _ => TranscriptKind::System,
                };
                out.push(Entry::text(ts, kind, &text));
            }
            Some("reasoning") => {
                let text = p.get("summary").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(Entry::text(ts, TranscriptKind::Thinking, &text));
                }
            }
            Some("function_call" | "custom_tool_call" | "local_shell_call" | "web_search_call") => {
                let name = p.get("name").and_then(Value::as_str).unwrap_or(match kind {
                    Some("local_shell_call") => "shell",
                    Some("web_search_call") => "web_search",
                    _ => "tool",
                });
                let input = match p
                    .get("arguments")
                    .or_else(|| p.get("input"))
                    .or_else(|| p.get("action"))
                {
                    // function_call arguments are a JSON string.
                    Some(Value::String(s)) => serde_json::from_str::<Value>(s)
                        .ok()
                        .filter(Value::is_object)
                        .unwrap_or_else(|| Value::String(s.clone())),
                    Some(other) => other.clone(),
                    None => Value::Null,
                };
                if let Some(id) = p.get("call_id").and_then(Value::as_str) {
                    if self.tools.len() >= TOOLS_KEPT {
                        self.tools.clear();
                    }
                    self.tools.insert(id.to_owned(), name.to_owned());
                }
                let mut entry = tool_call(ts, name, &shell_input(&input));
                if entry.file_path.is_none()
                    && let Value::String(patch) = &input
                {
                    entry.file_path = patched_file(patch);
                    if let Some(path) = &entry.file_path {
                        entry.summary = super::summary(&format!("{name}: {path}"));
                    }
                }
                out.push(entry);
            }
            Some("function_call_output" | "custom_tool_call_output") => {
                let id = p.get("call_id").and_then(Value::as_str);
                let name = id.and_then(|id| self.tools.get(id)).map(String::as_str);
                let output = match p.get("output") {
                    Some(Value::Object(o)) => o.get("content").map(text_of).unwrap_or_default(),
                    Some(Value::String(s)) => serde_json::from_str::<Value>(s)
                        .ok()
                        .and_then(|v| v.get("output").map(text_of))
                        .unwrap_or_else(|| s.clone()),
                    Some(other) => text_of(other),
                    None => String::new(),
                };
                let failed = p
                    .get("output")
                    .and_then(|o| o.get("success"))
                    .and_then(Value::as_bool)
                    == Some(false);
                out.push(tool_result(ts, name, &output, failed));
            }
            _ => {}
        }
    }
}

/// The last request's tokens by kind. Codex counts cached tokens in the input and reasoning in
/// the output.
fn split(usage: &Value) -> Option<Split> {
    let input = count(usage.get("input_tokens"))?;
    let cached = count(usage.get("cached_input_tokens"))
        .unwrap_or(0)
        .min(input);
    Some(Split {
        input: input - cached,
        cache_read: cached,
        output: count(usage.get("output_tokens"))?,
        ..Split::default()
    })
}

/// Shell calls name their command as an argv; `bash -lc "<script>"` shows as the script.
fn shell_input(input: &Value) -> Value {
    let Some(Value::Array(argv)) = input.get("command") else {
        return input.clone();
    };
    let words: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
    let script = match words.as_slice() {
        [shell, flag, script] if shell.ends_with("sh") && flag.starts_with('-') => {
            (*script).to_owned()
        }
        _ => words.join(" "),
    };
    let mut out = input.clone();
    if let Some(o) = out.as_object_mut() {
        o.insert("command".into(), Value::String(script));
    }
    out
}

/// The first file an `apply_patch` input names.
fn patched_file(patch: &str) -> Option<String> {
    patch.lines().find_map(|l| {
        ["*** Update File: ", "*** Add File: ", "*** Delete File: "]
            .iter()
            .find_map(|p| l.strip_prefix(p))
            .map(|f| f.trim().to_owned())
    })
}
