//! gemini_json: Gemini CLI's `~/.gemini/tmp/<project hash>/chats/session-*.json`.
//!
//! One document, rewritten as the chat grows: `{sessionId, messages: [...]}`. A message is
//! `user`, `gemini` (content, thoughts, tool calls with their results, tokens), `info`,
//! `warning` or `error`.

use serde_json::Value;
use tako_core::status::TranscriptKind;
use tako_core::tokens::Split;

use super::{Entry, count, text_of, time, tool_call, tool_result};

/// The entries of each message in `document`, one group per message, or none when it isn't a
/// whole chat document yet (the CLI may be writing it).
pub fn gemini(document: &[u8]) -> Option<Vec<Vec<Entry>>> {
    let doc: Value = serde_json::from_slice(document).ok()?;
    let messages = doc.get("messages")?.as_array()?;
    Some(messages.iter().map(message).collect())
}

fn message(m: &Value) -> Vec<Entry> {
    let ts = m
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(time::parse);
    let content = m.get("content").map(text_of).unwrap_or_default();
    let mut out = Vec::new();
    let kind = match m.get("type").and_then(Value::as_str) {
        Some("user") => TranscriptKind::UserInput,
        Some("gemini") => TranscriptKind::AssistantText,
        Some("error") => TranscriptKind::Error,
        _ => TranscriptKind::System,
    };
    if let Some(Value::Array(thoughts)) = m.get("thoughts") {
        for t in thoughts {
            let subject = t.get("subject").map(text_of).unwrap_or_default();
            let description = t.get("description").map(text_of).unwrap_or_default();
            let text = if subject.is_empty() {
                description
            } else {
                format!("{subject}\n{description}")
            };
            if !text.trim().is_empty() {
                out.push(Entry::text(ts, TranscriptKind::Thinking, &text));
            }
        }
    }
    if !content.trim().is_empty() {
        out.push(Entry::text(ts, kind, &content));
    }
    if let Some(Value::Array(calls)) = m.get("toolCalls") {
        for call in calls {
            let name = call.get("name").and_then(Value::as_str).unwrap_or("tool");
            let args = call.get("args").cloned().unwrap_or(Value::Null);
            let call_ts = call
                .get("timestamp")
                .and_then(Value::as_str)
                .and_then(time::parse)
                .or(ts);
            out.push(tool_call(call_ts, name, &args));
            let output = call
                .get("resultDisplay")
                .filter(|v| v.as_str().is_some_and(|s| !s.is_empty()))
                .map(text_of)
                .or_else(|| call.get("result").map(result_text))
                .unwrap_or_default();
            let status = call.get("status").and_then(Value::as_str);
            if status.is_some() || !output.is_empty() {
                let failed = matches!(status, Some("error" | "cancelled"));
                out.push(tool_result(call_ts, Some(name), &output, failed));
            }
        }
    }
    let tokens = m.get("tokens").and_then(|t| count(t.get("total")));
    if let (Some(tokens), Some(first)) = (tokens, out.first_mut()) {
        let model = m.get("model").and_then(Value::as_str);
        first.used(tokens, model, m.get("tokens").and_then(split));
    }
    out
}

/// A message's tokens by kind. The CLI counts cached tokens in the input, and thoughts and tool
/// prompts apart from both.
fn split(tokens: &Value) -> Option<Split> {
    let n = |k: &str| count(tokens.get(k)).unwrap_or(0);
    let input = count(tokens.get("input"))?;
    let cached = n("cached").min(input);
    Some(Split {
        input: (input - cached).saturating_add(n("tool")),
        cache_read: cached,
        output: count(tokens.get("output"))?.saturating_add(n("thoughts")),
        ..Split::default()
    })
}

/// A tool result's text: the function responses' `output` fields, else the JSON.
fn result_text(result: &Value) -> String {
    let parts: Vec<String> = result
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter_map(|p| p.get("functionResponse")?.get("response"))
        .map(|r| {
            r.get("output")
                .or_else(|| r.get("error"))
                .map_or_else(|| r.to_string(), text_of)
        })
        .collect();
    if parts.is_empty() {
        text_of(result)
    } else {
        parts.join("\n")
    }
}
