//! GitLab issues through the `glab` CLI: `config_json` `{"project": "group/name"}`, with
//! `"host"` for a self-managed GitLab (gitlab.com by default). Labels are the issue's labels.
//! Write-back adds a note, then closes the issue.

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use super::cli::{encode, run};
use super::{Adapter, Item};

/// GitLab through `glab`.
pub(crate) struct GlabCli;

fn project(config: &Value) -> &str {
    config["project"].as_str().unwrap_or_default()
}

fn valid_project(project: &str) -> Result<()> {
    let parts: Vec<&str> = project.split('/').collect();
    let ok = parts.len() >= 2
        && parts.iter().all(|s| {
            !s.is_empty()
                && !s.starts_with('.')
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });
    if ok {
        Ok(())
    } else {
        bail!("{project:?} isn't a group/name GitLab project")
    }
}

/// `--hostname` for a self-managed GitLab, checked.
fn host_args(config: &Value) -> Result<Vec<String>> {
    match config["host"].as_str().filter(|h| !h.is_empty()) {
        None => Ok(Vec::new()),
        Some(h)
            if !h.starts_with(['-', '.'])
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':')) =>
        {
            Ok(vec!["--hostname".into(), h.to_owned()])
        }
        Some(h) => bail!("{h:?} isn't a GitLab host name"),
    }
}

fn glab(config: &Value, args: &[String]) -> Result<String> {
    let mut all = vec!["api".to_owned()];
    all.extend(host_args(config)?);
    all.extend_from_slice(args);
    run("glab", "install the GitLab CLI and sign in", &all, None)
}

/// Parses GitLab issue lists: one JSON array, or several pages one after another.
///
/// # Errors
///
/// When the answer isn't lists of issues.
pub(crate) fn parse(json: &str) -> Result<Vec<Item>> {
    let mut items = Vec::new();
    for page in serde_json::Deserializer::from_str(json).into_iter::<Value>() {
        let page = page?;
        for r in page
            .as_array()
            .ok_or_else(|| anyhow!("not a list of issues"))?
        {
            let iid = r["iid"]
                .as_u64()
                .ok_or_else(|| anyhow!("an issue without an iid"))?;
            items.push(Item {
                external_id: iid.to_string(),
                title: r["title"].as_str().unwrap_or_default().to_owned(),
                body: r["description"].as_str().unwrap_or_default().to_owned(),
                url: r["web_url"].as_str().unwrap_or_default().to_owned(),
                labels: r["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|l| l.as_str().map(str::to_owned))
                    .collect(),
                updated_at: r["updated_at"].as_str().unwrap_or_default().to_owned(),
                is_pr: false,
                open: r["state"].as_str() != Some("closed"),
            });
        }
    }
    Ok(items)
}

fn iid(id: &str) -> Result<&str> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
        bail!("{id:?} isn't an issue number");
    }
    Ok(id)
}

impl Adapter for GlabCli {
    fn check(&self, config: &Value) -> Result<()> {
        valid_project(project(config))?;
        host_args(config).map(drop)
    }

    fn fetch(&self, config: &Value, since: Option<&str>) -> Result<Vec<Item>> {
        let p = project(config);
        valid_project(p)?;
        let mut path = format!(
            "projects/{}/issues?scope=all&state=all&order_by=updated_at&sort=asc&per_page=100",
            encode(p)
        );
        if let Some(s) = since {
            path.push_str("&updated_after=");
            path.push_str(&encode(s));
        }
        parse(&glab(config, &["--paginate".into(), path])?)
    }

    fn write_back(&self, config: &Value, external_id: &str, comment: &str) -> Result<()> {
        let p = project(config);
        valid_project(p)?;
        let issue = format!("projects/{}/issues/{}", encode(p), iid(external_id)?);
        glab(
            config,
            &[
                "--method".into(),
                "POST".into(),
                format!("{issue}/notes"),
                "--raw-field".into(),
                format!("body={comment}"),
            ],
        )?;
        glab(
            config,
            &[
                "--method".into(),
                "PUT".into(),
                issue,
                "--raw-field".into(),
                "state_event=close".into(),
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn projects_and_hosts_are_checked() {
        let a = GlabCli;
        assert!(a.check(&json!({"project": "acme/web/shop"})).is_ok());
        assert!(a.check(&json!({"project": "shop"})).is_err());
        assert!(a.check(&json!({"project": "acme/../x"})).is_err());
        assert!(
            a.check(&json!({"project": "acme/shop", "host": "gitlab.acme.dev"}))
                .is_ok()
        );
        assert!(
            a.check(&json!({"project": "acme/shop", "host": "--evil"}))
                .is_err()
        );
    }

    #[test]
    fn two_pages_parse_as_one_list() {
        let items =
            parse(r#"[{"iid": 1, "state": "opened"}][{"iid": 2, "state": "closed"}]"#).unwrap();
        assert_eq!(items.len(), 2);
        assert!(items[0].open && !items[1].open);
    }
}
