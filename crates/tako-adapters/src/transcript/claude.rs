//! claude_jsonl: Claude Code's `~/.claude/projects/<cwd slug>/<session id>.jsonl`.
//!
//! Each line is one record: `user` (a prompt, or tool results), `assistant` (text, thinking
//! and tool calls; one API message may span several lines, each repeating its usage), `system`
//! and `summary`. Other record types (file snapshots and the like) are skipped.

use std::collections::HashMap;

use serde_json::Value;
use tako_core::status::TranscriptKind;

use super::{Entry, count, text_of, time, tool_call, tool_result};

/// Most tool names remembered, by call id, for naming results.
const TOOLS_KEPT: usize = 4096;

#[derive(Debug, Default)]
pub(super) struct State {
    /// API message whose tokens were already counted.
    counted: Option<String>,
    /// Tool names by tool_use id.
    tools: HashMap<String, String>,
}

impl State {
    pub(super) fn line(&mut self, v: &Value, out: &mut Vec<Entry>) {
        let ts = v
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(time::parse);
        let message = v.get("message");
        let content = message.and_then(|m| m.get("content"));
        match v.get("type").and_then(Value::as_str) {
            Some("summary") => {
                let text = v.get("summary").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(Entry::text(ts, TranscriptKind::Summary, &text));
                }
            }
            Some("system") => {
                let text = v.get("content").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(Entry::text(ts, TranscriptKind::System, &text));
                }
            }
            Some("user") => {
                let meta = v.get("isMeta").and_then(Value::as_bool) == Some(true);
                let kind = if meta {
                    TranscriptKind::System
                } else {
                    TranscriptKind::UserInput
                };
                match content {
                    Some(Value::Array(blocks)) => {
                        for block in blocks {
                            self.user_block(ts, kind, block, out);
                        }
                    }
                    Some(other) => {
                        let text = text_of(other);
                        if !text.trim().is_empty() {
                            out.push(Entry::text(ts, kind, &text));
                        }
                    }
                    None => {}
                }
            }
            Some("assistant") => {
                let failed = v.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true);
                let first = out.len();
                if let Some(Value::Array(blocks)) = content {
                    for block in blocks {
                        self.assistant_block(ts, failed, block, out);
                    }
                } else if let Some(other) = content {
                    let text = text_of(other);
                    if !text.trim().is_empty() {
                        out.push(Entry::text(ts, TranscriptKind::AssistantText, &text));
                    }
                }
                let tokens = message.and_then(|m| self.tokens(m));
                if let (Some(tokens), Some(entry)) = (tokens, out.get_mut(first)) {
                    entry.tokens = Some(tokens);
                }
            }
            _ => {}
        }
    }

    fn user_block(
        &mut self,
        ts: Option<tako_core::UnixMs>,
        kind: TranscriptKind,
        block: &Value,
        out: &mut Vec<Entry>,
    ) {
        match block.get("type").and_then(Value::as_str) {
            Some("tool_result") => {
                let id = block.get("tool_use_id").and_then(Value::as_str);
                let name = id.and_then(|id| self.tools.get(id)).map(String::as_str);
                let output = block.get("content").map(text_of).unwrap_or_default();
                let failed = block.get("is_error").and_then(Value::as_bool) == Some(true);
                out.push(tool_result(ts, name, &output, failed));
            }
            Some("text") => {
                let text = block.get("text").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(Entry::text(ts, kind, &text));
                }
            }
            Some("image") => out.push(Entry::text(ts, kind, "[image]")),
            _ => {}
        }
    }

    fn assistant_block(
        &mut self,
        ts: Option<tako_core::UnixMs>,
        failed: bool,
        block: &Value,
        out: &mut Vec<Entry>,
    ) {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                let text = block.get("text").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    let kind = if failed {
                        TranscriptKind::Error
                    } else {
                        TranscriptKind::AssistantText
                    };
                    out.push(Entry::text(ts, kind, &text));
                }
            }
            Some("thinking") => {
                let text = block.get("thinking").map(text_of).unwrap_or_default();
                if !text.trim().is_empty() {
                    out.push(Entry::text(ts, TranscriptKind::Thinking, &text));
                }
            }
            Some("tool_use" | "server_tool_use") => {
                let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                if let Some(id) = block.get("id").and_then(Value::as_str) {
                    if self.tools.len() >= TOOLS_KEPT {
                        self.tools.clear();
                    }
                    self.tools.insert(id.to_owned(), name.to_owned());
                }
                let input = block.get("input").cloned().unwrap_or(Value::Null);
                out.push(tool_call(ts, name, &input));
            }
            _ => {}
        }
    }

    /// The message's tokens (input, cache and output), once per API message.
    fn tokens(&mut self, message: &Value) -> Option<i64> {
        let usage = message.get("usage")?;
        let id = message.get("id").and_then(Value::as_str);
        if let Some(id) = id {
            if self.counted.as_deref() == Some(id) {
                return None;
            }
            self.counted = Some(id.to_owned());
        }
        let total = [
            "input_tokens",
            "cache_creation_input_tokens",
            "cache_read_input_tokens",
            "output_tokens",
        ]
        .iter()
        .filter_map(|k| count(usage.get(*k)))
        .fold(0_i64, i64::saturating_add);
        Some(total)
    }
}
