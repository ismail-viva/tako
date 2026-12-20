//! Slack messages through the Web API over `curl`: `config_json` `{"channel": "C0123ABCD",
//! "token_env": "TAKO_SLACK_TOKEN", "lookback_days": 7}`. A message's labels are its reactions'
//! names, so `filters_json` `{"labels": ["tako"]}` imports the messages someone reacted to with
//! :tako:. Reactions come after the message, so each sync reads back `lookback_days` (1 to 30,
//! default 7) before its cursor; known messages are only updated. Write-back replies in the
//! message's thread, then adds a check mark. The token is read from the environment, never
//! stored (see the module docs).

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::cli::{curl, encode, token};
use super::{Adapter, Item};

/// Slack's Web API.
pub(crate) struct SlackApi;

const TOKEN: &str = "TAKO_SLACK_TOKEN";
const API: &str = "https://slack.com/api";
/// The most history pages one sync reads.
const MAX_PAGES: usize = 20;

fn channel(config: &Value) -> Result<&str> {
    let c = config["channel"].as_str().unwrap_or_default();
    if c.len() >= 9
        && c.starts_with(['C', 'G', 'D'])
        && c.chars()
            .all(|x| x.is_ascii_uppercase() || x.is_ascii_digit())
    {
        Ok(c)
    } else {
        bail!("{c:?} isn't a Slack channel id (like C0123ABCD, from the channel's details)")
    }
}

fn lookback_secs(config: &Value) -> Result<u64> {
    match config.get("lookback_days") {
        None | Some(Value::Null) => Ok(7 * 86_400),
        Some(d) => match d.as_u64() {
            Some(d @ 1..=30) => Ok(d * 86_400),
            _ => bail!("lookback_days is 1 to 30, got {d}"),
        },
    }
}

fn valid_ts(ts: &str) -> Result<&str> {
    let ok = ts.split_once('.').is_some_and(|(a, b)| {
        !a.is_empty() && !b.is_empty() && (a.to_owned() + b).chars().all(|c| c.is_ascii_digit())
    });
    if ok {
        Ok(ts)
    } else {
        bail!("{ts:?} isn't a Slack message time")
    }
}

/// Fails on Slack's `{"ok": false, "error": ...}`.
fn ok(answer: &str) -> Result<Value> {
    let v: Value = serde_json::from_str(answer)?;
    if v["ok"].as_bool() == Some(true) {
        Ok(v)
    } else {
        bail!("Slack said {}", v["error"].as_str().unwrap_or("not ok"))
    }
}

/// The messages worth a task: plain, bot, broadcast and file messages, not joins or topics.
fn wanted(m: &Value) -> bool {
    matches!(
        m["subtype"].as_str(),
        None | Some("bot_message" | "thread_broadcast" | "file_share" | "me_message")
    )
}

/// Parses a `conversations.history` answer for `channel`, oldest first.
///
/// # Errors
///
/// When Slack answered an error or the JSON isn't a history.
pub(crate) fn parse(channel: &str, json: &str) -> Result<Vec<Item>> {
    let v = ok(json)?;
    let mut items = Vec::new();
    for m in v["messages"]
        .as_array()
        .ok_or_else(|| anyhow!("no messages"))?
    {
        if !wanted(m) {
            continue;
        }
        let ts = m["ts"]
            .as_str()
            .ok_or_else(|| anyhow!("a message without a ts"))?;
        let text = m["text"].as_str().unwrap_or_default().trim();
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        let title: String = first.trim().chars().take(100).collect();
        items.push(Item {
            external_id: valid_ts(ts)?.to_owned(),
            title: if title.is_empty() {
                format!("Slack message {ts}")
            } else {
                title
            },
            body: rest.trim().to_owned(),
            url: format!(
                "https://slack.com/archives/{channel}/p{}",
                ts.replace('.', "")
            ),
            labels: m["reactions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|r| r["name"].as_str().map(str::to_owned))
                .collect(),
            updated_at: ts.to_owned(),
            is_pr: false,
            open: true,
        });
    }
    // Slack lists newest first; the time strings have equal-length seconds, so they sort.
    items.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
    Ok(items)
}

fn auth(config: &Value) -> Result<Vec<String>> {
    Ok(vec![format!(
        "Authorization: Bearer {}",
        token(config, TOKEN)?
    )])
}

fn post(config: &Value, method: &str, body: &Value) -> Result<Value> {
    let mut headers = auth(config)?;
    headers.push("Content-Type: application/json; charset=utf-8".into());
    ok(&curl(
        "POST",
        &format!("{API}/{method}"),
        &headers,
        Some(&body.to_string()),
    )?)
}

impl Adapter for SlackApi {
    fn check(&self, config: &Value) -> Result<()> {
        channel(config)?;
        lookback_secs(config)?;
        super::cli::token_env(config, TOKEN).map(drop)
    }

    fn fetch(&self, config: &Value, since: Option<&str>) -> Result<Vec<Item>> {
        let ch = channel(config)?;
        let headers = auth(config)?;
        let oldest = since
            .and_then(|s| s.split('.').next()?.parse::<u64>().ok())
            .map(|s| s.saturating_sub(lookback_secs(config).unwrap_or(0)));
        let mut items = Vec::new();
        let mut cursor = String::new();
        for _ in 0..MAX_PAGES {
            let mut url = format!("{API}/conversations.history?channel={ch}&limit=200");
            if let Some(o) = oldest {
                url.push_str(&format!("&oldest={o}"));
            }
            if !cursor.is_empty() {
                url.push_str(&format!("&cursor={}", encode(&cursor)));
            }
            let answer = curl("GET", &url, &headers, None)?;
            items.extend(parse(ch, &answer)?);
            let v: Value = serde_json::from_str(&answer)?;
            cursor = v["response_metadata"]["next_cursor"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            if cursor.is_empty() {
                break;
            }
        }
        items.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
        Ok(items)
    }

    fn write_back(&self, config: &Value, external_id: &str, comment: &str) -> Result<()> {
        let ch = channel(config)?;
        let ts = valid_ts(external_id)?;
        post(
            config,
            "chat.postMessage",
            &json!({ "channel": ch, "thread_ts": ts, "text": comment }),
        )?;
        match post(
            config,
            "reactions.add",
            &json!({ "channel": ch, "timestamp": ts, "name": "white_check_mark" }),
        ) {
            Err(e) if e.to_string().contains("already_reacted") => Ok(()),
            other => other.map(drop),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_lookback_and_token_names_are_checked() {
        let a = SlackApi;
        assert!(a.check(&json!({"channel": "C0123ABCD"})).is_ok());
        assert!(a.check(&json!({"channel": "general"})).is_err());
        assert!(
            a.check(&json!({"channel": "C0123ABCD", "lookback_days": 90}))
                .is_err()
        );
        assert!(
            a.check(&json!({"channel": "C0123ABCD", "token_env": "HOME"}))
                .is_err()
        );
        assert!(valid_ts("1734567890.000100").is_ok());
        assert!(valid_ts("17345;rm").is_err());
    }

    #[test]
    fn an_error_answer_is_an_error() {
        let e = parse("C0123ABCD", r#"{"ok": false, "error": "not_in_channel"}"#).unwrap_err();
        assert!(e.to_string().contains("not_in_channel"));
    }
}
