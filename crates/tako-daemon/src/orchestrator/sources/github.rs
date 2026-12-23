//! GitHub issues through the `gh` CLI: `config_json` `{"repo": "owner/name"}`; write-back
//! comments, then closes the issue.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::{Adapter, Item};

fn repo(config: &Value) -> &str {
    config["repo"].as_str().unwrap_or_default()
}

/// Parses the GitHub REST answer for a list of issues.
///
/// # Errors
///
/// When the JSON isn't a list of issues.
pub(crate) fn parse_issues(json: &str) -> Result<Vec<Item>> {
    let rows: Vec<Value> = serde_json::from_str(json)?;
    rows.iter()
        .map(|r| {
            let number = r["number"]
                .as_u64()
                .ok_or_else(|| anyhow!("an issue without a number"))?;
            Ok(Item {
                external_id: number.to_string(),
                title: r["title"].as_str().unwrap_or_default().to_owned(),
                body: r["body"].as_str().unwrap_or_default().to_owned(),
                url: r["html_url"].as_str().unwrap_or_default().to_owned(),
                labels: r["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l["name"].as_str().map(str::to_owned))
                    .collect(),
                updated_at: r["updated_at"].as_str().unwrap_or_default().to_owned(),
                is_pr: r.get("pull_request").is_some_and(|p| !p.is_null()),
                open: r["state"].as_str() != Some("closed"),
            })
        })
        .collect()
}

/// GitHub through the `gh` CLI.
pub(crate) struct GhCli;

/// Checks an owner/name repository.
///
/// # Errors
///
/// When it isn't one.
pub(crate) fn valid_repo(repo: &str) -> Result<()> {
    let ok = repo.split_once('/').is_some_and(|(o, n)| {
        let part = |s: &str| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        part(o) && part(n)
    });
    if ok {
        Ok(())
    } else {
        bail!("{repo:?} isn't an owner/name GitHub repository")
    }
}

/// The request for a preview's issues.
fn preview_path(repo: &str) -> String {
    format!("repos/{repo}/issues?state=open&sort=updated&direction=desc&per_page=100")
}

fn gh(args: &[String], input: Option<&str>) -> Result<String> {
    super::cli::run("gh", "install the GitHub CLI and sign in", args, input)
}

impl Adapter for GhCli {
    fn check(&self, config: &Value) -> Result<()> {
        valid_repo(repo(config))
    }

    fn fetch(&self, config: &Value, since: Option<&str>) -> Result<Vec<Item>> {
        let repo = repo(config);
        valid_repo(repo)?;
        let mut path =
            format!("repos/{repo}/issues?state=all&sort=updated&direction=asc&per_page=100");
        if let Some(s) = since {
            path.push_str("&since=");
            path.push_str(&s.replace('+', "%2B"));
        }
        let out = gh(
            &["api".into(), "--paginate".into(), "--slurp".into(), path],
            None,
        )?;
        // --slurp wraps the pages in one array.
        let pages: Vec<Value> = serde_json::from_str(&out)?;
        let mut items = Vec::new();
        for page in pages {
            items.extend(parse_issues(&page.to_string())?);
        }
        Ok(items)
    }

    /// One page of open issues, newest first: a preview shows 50, and paging through every
    /// issue a large repository ever had took minutes.
    fn preview(&self, config: &Value) -> Result<Vec<Item>> {
        let repo = repo(config);
        valid_repo(repo)?;
        let out = gh(&["api".into(), preview_path(repo)], None)?;
        let mut items = parse_issues(&out)?;
        items.retain(|i| i.open);
        Ok(items)
    }

    fn write_back(&self, config: &Value, number: &str, comment: &str) -> Result<()> {
        let repo = repo(config);
        valid_repo(repo)?;
        if !number.chars().all(|c| c.is_ascii_digit()) || number.is_empty() {
            bail!("{number:?} isn't an issue number");
        }
        let body = json!({ "body": comment }).to_string();
        gh(
            &[
                "api".into(),
                "--method".into(),
                "POST".into(),
                format!("repos/{repo}/issues/{number}/comments"),
                "--input".into(),
                "-".into(),
            ],
            Some(&body),
        )?;
        gh(
            &[
                "api".into(),
                "--method".into(),
                "PATCH".into(),
                format!("repos/{repo}/issues/{number}"),
                "--input".into(),
                "-".into(),
            ],
            Some(r#"{"state":"closed","state_reason":"completed"}"#),
        )?;
        Ok(())
    }
}
