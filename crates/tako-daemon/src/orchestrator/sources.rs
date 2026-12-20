//! Step 10.9, task sources: the manual source and GitHub Issues.
//!
//! A manual task (`task.create`) belongs to its project's manual source. A GitHub source
//! (`config_json` `{"repo": "owner/name"}`, `filters_json` `{"labels": [...], "include_prs":
//! false}`, `policies_json` `{"sync_minutes": 5, "auto_approve": false}`) is synced on the queue
//! tick: the issues changed since its cursor (the newest `updated_at` seen) that pass its filters
//! become workflow-engine tasks in the source's initial state, with its default type and
//! priority, keyed by `task_external_ref` (source, issue number), so a re-sync updates a task's
//! title and description instead of adding a second one. Intake then runs as for any new task.
//! When a GitHub task is Done, the source writes back once: a comment with the merge commits,
//! then the issue is closed.
//!
//! GitHub is reached through the `gh` CLI ([`GhCli`], argv, never a shell), so the token stays in
//! gh's own credential store and never in Tako's database or logs. Tests use [`GitHub`] with a
//! recorded fixture.

use std::process::{Command, Stdio};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{TaskExternalRefId, TaskId, TaskSourceId};
use tako_core::status::EntityType;
use tako_db::repo;
use tako_db::repo::task_flow::TaskExternalRef;
use tako_proto::setup::TaskCreateParams;
use tracing::{info, warn};

use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;

const DAEMON: Actor = Actor::daemon();

/// How often a GitHub source syncs when its policies don't say.
const SYNC_MINUTES: i64 = 5;

/// One issue (or pull request) from a source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// The issue number.
    pub(crate) external_id: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) url: String,
    pub(crate) labels: Vec<String>,
    /// ISO time, the sync cursor.
    pub(crate) updated_at: String,
    pub(crate) is_pr: bool,
    pub(crate) open: bool,
}

/// Whether `item` passes a source's filters: every label named, and pull requests only when
/// `include_prs`.
pub(crate) fn passes(filters: &Value, item: &Item) -> bool {
    let prs = filters["include_prs"].as_bool().unwrap_or(false);
    (!item.is_pr || prs)
        && filters["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .all(|l| item.labels.iter().any(|x| x == l))
}

/// What Tako needs from GitHub.
pub(crate) trait GitHub {
    /// Issues of `repo` updated at or after `since` (all when none), any state.
    fn issues(&self, repo: &str, since: Option<&str>) -> Result<Vec<Item>>;
    /// Comments `comment` on issue `number`, then closes it.
    fn close(&self, repo: &str, number: &str, comment: &str) -> Result<()>;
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

fn gh(args: &[String], input: Option<&str>) -> Result<String> {
    use std::io::Write as _;
    let mut child = Command::new("gh")
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("can't run gh (install the GitHub CLI and sign in): {e}"))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(text.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "gh {} failed: {}",
            args.first().map_or("", String::as_str),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

impl GitHub for GhCli {
    fn issues(&self, repo: &str, since: Option<&str>) -> Result<Vec<Item>> {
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

    fn close(&self, repo: &str, number: &str, comment: &str) -> Result<()> {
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

/// A GitHub source due to sync.
pub(crate) struct Due {
    pub(crate) id: TaskSourceId,
    pub(crate) repo: String,
    pub(crate) cursor: Option<String>,
}

/// The GitHub sources whose sync interval has passed.
///
/// # Errors
///
/// A database error, or a source without a repository.
pub(crate) fn due(c: &Connection, at: UnixMs) -> Result<Vec<Due>> {
    type Row = (String, String, Option<String>, Option<i64>, Option<i64>);
    let rows: Vec<Row> = {
        let mut stmt = c.prepare(
            "SELECT id, json_extract(config_json, '$.repo'), sync_cursor, last_synced_at,
                    json_extract(policies_json, '$.sync_minutes')
             FROM task_source WHERE kind = 'github' AND archived_at IS NULL ORDER BY rowid",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (id, repo, cursor, last, minutes) in rows {
        let every = minutes.unwrap_or(SYNC_MINUTES).max(1) * 60_000;
        if last.is_some_and(|l| at.as_millis() - l < every) {
            continue;
        }
        out.push(Due {
            id: id.parse()?,
            repo,
            cursor,
        });
    }
    Ok(out)
}

/// Imports `items` into source `source` (see the module docs). Answers how many tasks were
/// created and updated.
///
/// # Errors
///
/// A database error.
pub(crate) fn import(
    c: &Connection,
    source: TaskSourceId,
    items: &[Item],
    at: UnixMs,
) -> Result<((usize, usize), Vec<Change>)> {
    type Source = (String, String, String, Option<String>, Option<u8>);
    let (project, filters, initial, ty, priority): Source = c.query_row(
        "SELECT project_id, filters_json, initial_state, default_type_id, default_priority
             FROM task_source WHERE id = ?1",
        [source.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;
    let filters: Value = serde_json::from_str(&filters)?;
    let (mut created, mut updated, mut changes) = (0, 0, Vec::new());
    let mut cursor: Option<&str> = None;
    for item in items {
        if cursor.is_none_or(|c| item.updated_at.as_str() > c) {
            cursor = Some(&item.updated_at);
        }
        let known: Option<(String, String)> = c
            .query_row(
                "SELECT r.id, r.task_id FROM task_external_ref r
                 WHERE r.source_id = ?1 AND r.external_id = ?2",
                params![source.to_string(), item.external_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let text = if item.body.trim().is_empty() {
            item.title.clone()
        } else {
            format!("{}\n\n{}", item.title, item.body)
        };
        if let Some((ref_id, task)) = known {
            let changed = c.execute(
                "UPDATE task SET title = ?2, goal = ?3 WHERE id = ?1
                   AND (title IS NOT ?2 OR goal IS NOT ?3)",
                params![task, item.title.trim(), text],
            )?;
            c.execute(
                "UPDATE task_external_ref SET synced_at = ?2, url = ?3 WHERE id = ?1",
                params![ref_id, at.as_millis(), item.url],
            )?;
            if changed > 0 {
                updated += 1;
                changes.push(Change {
                    project_id: Some(project.parse()?),
                    entity_type: EntityType::Task,
                    entity_id: task,
                    action: "task.source_updated",
                    data: Some(json!({ "external_id": item.external_id })),
                });
            }
            continue;
        }
        if !item.open || !passes(&filters, item) {
            continue;
        }
        let (row, more) = super::intake::create(
            c,
            TaskCreateParams {
                project: Some(project.clone()),
                goal: text,
                priority,
                ..TaskCreateParams::default()
            },
            &[],
        )?;
        changes.extend(more);
        let task: TaskId = row["id"]
            .as_str()
            .ok_or_else(|| anyhow!("task.create gave no id"))?
            .parse()?;
        c.execute(
            "UPDATE task SET engine = 'workflow', lifecycle_state = ?2, source_id = ?3,
                 task_type_id = ifnull(?4, task_type_id) WHERE id = ?1",
            params![task.to_string(), initial, source.to_string(), ty],
        )?;
        repo::insert(
            c,
            TaskExternalRefId::from_parts(at, random_u128()),
            &TaskExternalRef {
                task_id: task,
                source_id: source,
                external_id: item.external_id.clone(),
                url: Some(item.url.clone()).filter(|u| !u.is_empty()),
                synced_at: Some(at),
            },
        )?;
        created += 1;
    }
    c.execute(
        "UPDATE task_source SET last_synced_at = ?2, sync_cursor = ifnull(?3, sync_cursor)
         WHERE id = ?1",
        params![source.to_string(), at.as_millis(), cursor],
    )?;
    changes.push(Change {
        project_id: Some(project.parse()?),
        entity_type: EntityType::Project,
        entity_id: project,
        action: "source.synced",
        data: Some(json!({ "source": source.to_string(), "created": created, "updated": updated })),
    });
    Ok(((created, updated), changes))
}

/// A Done GitHub task not yet written back: its task, repo, issue and comment.
pub(crate) struct WriteBack {
    pub(crate) task: TaskId,
    pub(crate) project: String,
    pub(crate) repo: String,
    pub(crate) number: String,
    pub(crate) comment: String,
}

/// The Done GitHub tasks still to write back.
///
/// # Errors
///
/// A database error.
pub(crate) fn write_backs(c: &Connection) -> Result<Vec<WriteBack>> {
    let rows: Vec<(String, String, String, String, String)> = {
        let mut stmt = c.prepare(
            "SELECT t.id, t.project_id, t.key, json_extract(s.config_json, '$.repo'), r.external_id
             FROM task t JOIN task_external_ref r ON r.task_id = t.id
             JOIN task_source s ON s.id = r.source_id
             WHERE s.kind = 'github' AND t.engine = 'workflow' AND t.lifecycle_state = 'done'
               AND NOT EXISTS (SELECT 1 FROM activity_log l WHERE l.entity_type = 'task'
                               AND l.entity_id = t.id AND l.action = 'source.written_back')
             ORDER BY t.rowid",
        )?;
        stmt.query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (task, project, key, repo, number) in rows {
        let merges: Vec<String> = {
            let mut stmt = c.prepare(
                "SELECT w.name || ': ' || ifnull(tw.merge_commit, 'no changes')
                 FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
                 WHERE tw.task_id = ?1 ORDER BY tw.rowid",
            )?;
            stmt.query_map([&task], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut comment = format!("Done in Tako as {key}.");
        if !merges.is_empty() {
            comment.push_str("\n\nMerged:\n");
            for m in merges {
                comment.push_str(&format!("- {m}\n"));
            }
        }
        out.push(WriteBack {
            task: task.parse()?,
            project,
            repo,
            number,
            comment,
        });
    }
    Ok(out)
}

/// Records that `w` was written back, so it happens once.
///
/// # Errors
///
/// A bad project id.
pub(crate) fn written_back(w: &WriteBack) -> Result<((), Vec<Change>)> {
    Ok((
        (),
        vec![Change {
            project_id: Some(w.project.parse()?),
            entity_type: EntityType::Task,
            entity_id: w.task.to_string(),
            action: "source.written_back",
            data: Some(json!({ "issue": w.number, "repo": w.repo })),
        }],
    ))
}

/// One sources pass: sync the due GitHub sources, then write back Done tasks.
pub(crate) fn pass(registry: &Arc<Registry>, gh: &dyn GitHub) {
    let due = match due(&command::lock(registry.db()), now()) {
        Ok(d) => d,
        Err(e) => {
            warn!("sources: listing sources failed: {e:#}");
            return;
        }
    };
    for d in due {
        let items = match gh.issues(&d.repo, d.cursor.as_deref()) {
            Ok(items) => items,
            Err(e) => {
                warn!(repo = %d.repo, "sources: sync failed: {e:#}");
                // Try again after the interval, not on every tick.
                let _ = command::run(registry.db(), registry.events(), &DAEMON, |c| {
                    c.execute(
                        "UPDATE task_source SET last_synced_at = ?2 WHERE id = ?1",
                        params![d.id.to_string(), now().as_millis()],
                    )?;
                    Ok(((), Vec::new()))
                });
                continue;
            }
        };
        match command::run(registry.db(), registry.events(), &DAEMON, |c| {
            import(c, d.id, &items, now())
        }) {
            Ok((n, u)) if n + u > 0 => {
                info!(repo = %d.repo, created = n, updated = u, "sources: synced")
            }
            Ok(_) => {}
            Err(e) => warn!(repo = %d.repo, "sources: import failed: {e:#}"),
        }
    }
    let backs = match write_backs(&command::lock(registry.db())) {
        Ok(b) => b,
        Err(e) => {
            warn!("sources: listing write-backs failed: {e:#}");
            return;
        }
    };
    for w in backs {
        match gh.close(&w.repo, &w.number, &w.comment) {
            Ok(()) => {
                if let Err(e) = command::run(registry.db(), registry.events(), &DAEMON, |_| {
                    written_back(&w)
                }) {
                    warn!("sources: recording a write-back failed: {e:#}");
                }
            }
            Err(e) => warn!(repo = %w.repo, issue = %w.number, "sources: write-back failed: {e:#}"),
        }
    }
}
