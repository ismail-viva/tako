//! Planio issues through its Redmine API over `curl`: `config_json` `{"host": "acme.plan.io",
//! "project": "shop", "token_env": "TAKO_PLANIO_TOKEN", "done_status_id": 5}`. An issue's labels
//! are its tracker and category names. Write-back adds a note and, when `done_status_id` is set,
//! moves the issue to that status. The API key is read from the environment, never stored, and
//! only sent to a `*.plan.io` host (see the module docs).

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::cli::{curl, encode, token};
use super::{Adapter, Item};

/// Planio's Redmine API.
pub(crate) struct PlanioApi;

const TOKEN: &str = "TAKO_PLANIO_TOKEN";
/// The most pages of 100 issues one sync reads.
const MAX_PAGES: u64 = 50;

fn host(config: &Value) -> Result<&str> {
    let h = config["host"].as_str().unwrap_or_default();
    let name = h.strip_suffix(".plan.io").unwrap_or_default();
    if !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.'))
    {
        Ok(h)
    } else {
        bail!("{h:?} isn't a Planio host like acme.plan.io")
    }
}

fn project(config: &Value) -> Result<&str> {
    let p = config["project"].as_str().unwrap_or_default();
    if !p.is_empty()
        && p.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
    {
        Ok(p)
    } else {
        bail!("{p:?} isn't a Planio project identifier (lower case, from the project's URL)")
    }
}

fn done_status(config: &Value) -> Result<Option<u64>> {
    match config.get("done_status_id") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| *n > 0)
            .map(Some)
            .ok_or_else(|| anyhow!("done_status_id is a status number, got {v}")),
    }
}

/// Parses an `issues.json` answer from `host`; answers the items and the total count.
///
/// # Errors
///
/// When the JSON isn't an issue list.
pub(crate) fn parse(host: &str, json: &str) -> Result<(Vec<Item>, u64)> {
    let v: Value = serde_json::from_str(json)?;
    let mut items = Vec::new();
    for r in v["issues"].as_array().ok_or_else(|| anyhow!("no issues"))? {
        let id = r["id"]
            .as_u64()
            .ok_or_else(|| anyhow!("an issue without an id"))?;
        items.push(Item {
            external_id: id.to_string(),
            title: r["subject"].as_str().unwrap_or_default().to_owned(),
            body: r["description"].as_str().unwrap_or_default().to_owned(),
            url: format!("https://{host}/issues/{id}"),
            labels: [&r["tracker"]["name"], &r["category"]["name"]]
                .into_iter()
                .filter_map(|n| n.as_str().map(str::to_owned))
                .collect(),
            updated_at: r["updated_on"].as_str().unwrap_or_default().to_owned(),
            is_pr: false,
            open: !r["status"]["is_closed"].as_bool().unwrap_or(false),
        });
    }
    Ok((items, v["total_count"].as_u64().unwrap_or(0)))
}

fn key(config: &Value) -> Result<String> {
    Ok(format!("X-Redmine-API-Key: {}", token(config, TOKEN)?))
}

impl Adapter for PlanioApi {
    fn check(&self, config: &Value) -> Result<()> {
        host(config)?;
        project(config)?;
        done_status(config)?;
        super::cli::token_env(config, TOKEN).map(drop)
    }

    fn fetch(&self, config: &Value, since: Option<&str>) -> Result<Vec<Item>> {
        let (h, p) = (host(config)?, project(config)?);
        let headers = [key(config)?];
        let mut items = Vec::new();
        for page in 0..MAX_PAGES {
            let mut url = format!(
                "https://{h}/issues.json?project_id={}&status_id=*&sort=updated_on&limit=100&offset={}",
                encode(p),
                page * 100
            );
            if let Some(s) = since {
                url.push_str(&format!("&updated_on={}", encode(&format!(">={s}"))));
            }
            let (more, total) = parse(h, &curl("GET", &url, &headers, None)?)?;
            let empty = more.is_empty();
            items.extend(more);
            if empty || (page + 1) * 100 >= total {
                break;
            }
        }
        Ok(items)
    }

    fn write_back(&self, config: &Value, external_id: &str, comment: &str) -> Result<()> {
        let h = host(config)?;
        if external_id.is_empty() || !external_id.chars().all(|c| c.is_ascii_digit()) {
            bail!("{external_id:?} isn't an issue number");
        }
        let mut issue = json!({ "notes": comment });
        if let Some(s) = done_status(config)? {
            issue["status_id"] = json!(s);
        }
        curl(
            "PUT",
            &format!("https://{h}/issues/{external_id}.json"),
            &[key(config)?, "Content-Type: application/json".into()],
            Some(&json!({ "issue": issue }).to_string()),
        )
        .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_projects_and_statuses_are_checked() {
        let a = PlanioApi;
        assert!(
            a.check(&json!({"host": "acme.plan.io", "project": "shop"}))
                .is_ok()
        );
        assert!(
            a.check(&json!({"host": "evil.example", "project": "shop"}))
                .is_err()
        );
        assert!(
            a.check(&json!({"host": ".plan.io", "project": "shop"}))
                .is_err()
        );
        assert!(
            a.check(&json!({"host": "acme.plan.io", "project": "Shop Web"}))
                .is_err()
        );
        assert!(
            a.check(&json!({"host": "acme.plan.io", "project": "shop", "done_status_id": "5"}))
                .is_err()
        );
    }
}
