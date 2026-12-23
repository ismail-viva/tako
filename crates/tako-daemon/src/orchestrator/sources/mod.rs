//! Steps 10.9 and 12.1, task sources: the manual source, GitHub and GitLab issues, Slack
//! messages and Planio issues.
//!
//! A manual task (`task.create`) belongs to its project's manual source. Every other source has
//! an [`Adapter`] for its kind, reached through [`Adapters`]: it fetches the items changed since
//! the source's cursor and writes back once when an item's task is Done. On the queue tick each
//! source whose sync interval (`policies_json` `sync_minutes`, default 5) has passed is synced:
//! the items that pass its filters (`filters_json` `labels`, all of which an item must carry,
//! and `include_prs` for GitHub) become tasks in the source's initial state, with
//! its default type and priority, keyed by `task_external_ref` (source, item id), so a re-sync
//! updates a task's title and description instead of adding a second one. Intake then runs as
//! for any new task. When such a task is Done, the source writes back once: a comment with the
//! merge commits, then the item is closed (see each adapter).
//!
//! | kind | `config_json` | labels | write-back |
//! | --- | --- | --- | --- |
//! | github | `repo` (owner/name) | issue labels | comment, close |
//! | gitlab | `project` (group/name), `host` | issue labels | note, close |
//! | slack | `channel`, `token_env` | reactions | thread reply, check mark |
//! | planio | `host` (*.plan.io), `project`, `token_env`, `done_status_id` | tracker, category | note, done status |
//!
//! GitHub and GitLab are reached through the `gh` and `glab` CLIs (argv, never a shell), so their
//! tokens stay in those tools' credential stores. Slack and Planio take a token from the
//! environment variable that `token_env` names (`TAKO_*` only), sent to `curl` on its standard
//! input, so no token is kept in Tako's database or logs or shows in a process list. Tests use
//! recorded fixtures.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{TaskExternalRefId, TaskId, TaskSourceId};
use tako_core::status::{EntityType, TaskSourceKind};
use tako_db::repo;
use tako_db::repo::task_flow::TaskExternalRef;
use tako_proto::setup::TaskCreateParams;
use tracing::{info, warn};

use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;

mod cli;
pub(crate) mod github;
pub(crate) mod gitlab;
pub(crate) mod planio;
pub(crate) mod slack;

#[cfg(test)]
pub(crate) use github::{parse_issues, valid_repo};

const DAEMON: Actor = Actor::daemon();

/// How often a source syncs when its policies don't say.
const SYNC_MINUTES: i64 = 5;

/// One item from a source: an issue, a pull request or a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// The issue number or message id.
    pub(crate) external_id: String,
    pub(crate) title: String,
    pub(crate) body: String,
    pub(crate) url: String,
    pub(crate) labels: Vec<String>,
    /// The sync cursor: an ISO time, or a Slack message time.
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

/// What Tako needs from one kind of source.
pub(crate) trait Adapter {
    /// Checks a source's `config_json` before it is saved.
    ///
    /// # Errors
    ///
    /// What is missing or malformed.
    fn check(&self, config: &Value) -> Result<()>;
    /// The items changed at or after the cursor `since` (all when none), any state, oldest
    /// first.
    ///
    /// # Errors
    ///
    /// The service or its CLI failed.
    fn fetch(&self, config: &Value, since: Option<&str>) -> Result<Vec<Item>>;
    /// The open items to show before a source is saved, newest first. Everything is fetched
    /// unless the adapter can ask for less.
    ///
    /// # Errors
    ///
    /// The service or its CLI failed.
    fn preview(&self, config: &Value) -> Result<Vec<Item>> {
        let mut items = self.fetch(config, None)?;
        items.retain(|i| i.open);
        items.reverse();
        Ok(items)
    }
    /// Writes back once on Done: `comment` on item `external_id`, then closes it.
    ///
    /// # Errors
    ///
    /// The service or its CLI failed.
    fn write_back(&self, config: &Value, external_id: &str, comment: &str) -> Result<()>;
}

/// The adapter for each source kind.
pub(crate) trait Adapters: Sync {
    /// `None` for the manual source, which has nothing to fetch.
    fn adapter(&self, kind: TaskSourceKind) -> Option<&dyn Adapter>;
}

/// The real services: `gh`, `glab`, and Slack and Planio over `curl`.
pub(crate) struct Live;

impl Adapters for Live {
    fn adapter(&self, kind: TaskSourceKind) -> Option<&dyn Adapter> {
        match kind {
            TaskSourceKind::Manual => None,
            TaskSourceKind::Github => Some(&github::GhCli),
            TaskSourceKind::Gitlab => Some(&gitlab::GlabCli),
            TaskSourceKind::Slack => Some(&slack::SlackApi),
            TaskSourceKind::Planio => Some(&planio::PlanioApi),
        }
    }
}

/// `text` with nothing in it that an agent reads and you don't see when you approve the task:
/// without control characters, Unicode's tag letters, zero width spaces, blank fillers and the
/// marks that turn text around, and with Markdown's link definitions (`[x]: ...`, which draw
/// nothing) turned into plain lines. The joiners that emoji and scripts such as Bengali need stay.
fn visible(text: &str) -> String {
    let text: String = text
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| match c {
            '\n' | '\t' => true,
            '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{180b}'..='\u{180f}'
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{fe00}'..='\u{fe0d}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{e0000}'..='\u{e007f}'
            | '\u{e0100}'..='\u{e01ef}' => false,
            c => !c.is_control(),
        })
        .collect();
    text.split('\n')
        .map(|line| {
            // In a list or a quote it is a definition too.
            let at = line.len()
                - line
                    .trim_start_matches(|c: char| {
                        c.is_whitespace()
                            || c.is_ascii_digit()
                            || matches!(c, '>' | '-' | '*' | '+' | '.' | ')')
                    })
                    .len();
            let (lead, rest) = line.split_at(at);
            if rest.starts_with('[') && rest.contains("]:") {
                format!("{lead}\\{rest}")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Checks a source's kind and `config_json`.
///
/// # Errors
///
/// What is wrong with the config.
pub(crate) fn check(adapters: &dyn Adapters, kind: TaskSourceKind, config: &Value) -> Result<()> {
    adapters.adapter(kind).map_or(Ok(()), |a| a.check(config))
}

/// A source due to sync.
pub(crate) struct Due {
    pub(crate) id: TaskSourceId,
    pub(crate) kind: TaskSourceKind,
    pub(crate) name: String,
    pub(crate) config: Value,
    pub(crate) cursor: Option<String>,
    /// Its sync interval.
    pub(crate) every_ms: i64,
}

/// The sources (all but manual ones) whose sync interval has passed.
///
/// # Errors
///
/// A database error, or a source whose config isn't JSON.
pub(crate) fn due(c: &Connection, at: UnixMs) -> Result<Vec<Due>> {
    type Row = (
        String,
        String,
        String,
        String,
        Option<String>,
        Option<i64>,
        Option<i64>,
    );
    let rows: Vec<Row> = {
        let mut stmt = c.prepare(
            "SELECT id, kind, name, config_json, sync_cursor, last_synced_at,
                    json_extract(policies_json, '$.sync_minutes')
             FROM task_source WHERE kind <> 'manual' AND archived_at IS NULL ORDER BY rowid",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (id, kind, name, config, cursor, last, minutes) in rows {
        let every = minutes.unwrap_or(SYNC_MINUTES).max(1) * 60_000;
        if last.is_some_and(|l| at.as_millis() - l < every) {
            continue;
        }
        out.push(Due {
            id: id.parse()?,
            kind: kind.parse()?,
            name,
            config: serde_json::from_str(&config)?,
            cursor,
            every_ms: every,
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
        let (title, body) = (visible(&item.title), visible(&item.body));
        let title = title.trim();
        let text = if body.trim().is_empty() {
            title.to_owned()
        } else {
            format!("{title}\n\n{body}")
        };
        if let Some((ref_id, task)) = known {
            // Once the Writer has written the task its text is kept: the source's words are the
            // request it was written from. So is the text of a task you let start: whoever can
            // edit the issue must not change what the agents are told after you said yes.
            let changed = if super::triage::request(c, task.parse()?)?.is_some() {
                c.execute(
                    "UPDATE intake_decision SET value_json = ?2 WHERE task_id = ?1
                       AND field = 'request' AND value_json IS NOT ?2",
                    params![task, json!(text).to_string()],
                )?
            } else {
                c.execute(
                    "UPDATE task SET title = ?2, goal = ?3 WHERE id = ?1
                       AND lifecycle_state IN ('inbox', 'backlog')
                       AND (title IS NOT ?2 OR goal IS NOT ?3)",
                    params![task, title, text],
                )?
            };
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
            "UPDATE task SET lifecycle_state = ?2, source_id = ?3,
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

/// A Done task from a source, not yet written back: its task, source and comment.
pub(crate) struct WriteBack {
    pub(crate) task: TaskId,
    pub(crate) project: String,
    pub(crate) kind: TaskSourceKind,
    pub(crate) config: Value,
    pub(crate) external_id: String,
    pub(crate) comment: String,
}

/// The Done tasks from sources still to write back.
///
/// # Errors
///
/// A database error.
pub(crate) fn write_backs(c: &Connection) -> Result<Vec<WriteBack>> {
    type Row = (String, String, String, String, String, String);
    let rows: Vec<Row> = {
        let mut stmt = c.prepare(
            "SELECT t.id, t.project_id, t.key, s.kind, s.config_json, r.external_id
             FROM task t JOIN task_external_ref r ON r.task_id = t.id
             JOIN task_source s ON s.id = r.source_id
             WHERE s.kind <> 'manual' AND t.lifecycle_state = 'done'
               AND NOT EXISTS (SELECT 1 FROM activity_log l WHERE l.entity_type = 'task'
                               AND l.entity_id = t.id AND l.action = 'source.written_back')
             ORDER BY t.rowid",
        )?;
        stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut out = Vec::new();
    for (task, project, key, kind, config, external_id) in rows {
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
            kind: kind.parse()?,
            config: serde_json::from_str(&config)?,
            external_id,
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
            data: Some(json!({ "kind": w.kind.to_string(), "item": w.external_id })),
        }],
    ))
}

/// When a source's sync or a task's write-back last failed, by id. A failure is retried after
/// the source's interval (a write-back after [`SYNC_MINUTES`]) instead of on every tick, and is
/// kept out of the database so the source's health still shows when it last synced.
static FAILED: LazyLock<Mutex<HashMap<String, i64>>> = LazyLock::new(Mutex::default);

/// Whether `id` failed less than `every_ms` ago; forgets it otherwise.
fn backing_off(id: &str, every_ms: i64) -> bool {
    let at = now().as_millis();
    let mut failed = FAILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match failed.get(id) {
        Some(t) if at - t < every_ms => true,
        Some(_) => {
            failed.remove(id);
            false
        }
        None => false,
    }
}

fn failed(id: String) {
    FAILED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, now().as_millis());
}

/// One sources pass: sync the due sources, then write back Done tasks.
pub(crate) fn pass(registry: &Arc<Registry>, adapters: &dyn Adapters) {
    let due = match due(&command::lock(registry.db()), now()) {
        Ok(d) => d,
        Err(e) => {
            warn!("sources: listing sources failed: {e:#}");
            return;
        }
    };
    for d in due {
        let Some(adapter) = adapters.adapter(d.kind) else {
            continue;
        };
        if backing_off(&d.id.to_string(), d.every_ms) {
            continue;
        }
        let items = match adapter.fetch(&d.config, d.cursor.as_deref()) {
            Ok(items) => items,
            Err(e) => {
                warn!(source = %d.name, kind = %d.kind, "sources: sync failed: {e:#}");
                failed(d.id.to_string());
                continue;
            }
        };
        match command::run(registry.db(), registry.events(), &DAEMON, |c| {
            import(c, d.id, &items, now())
        }) {
            Ok((n, u)) if n + u > 0 => {
                info!(source = %d.name, created = n, updated = u, "sources: synced")
            }
            Ok(_) => {}
            Err(e) => warn!(source = %d.name, "sources: import failed: {e:#}"),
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
        let Some(adapter) = adapters.adapter(w.kind) else {
            continue;
        };
        if backing_off(&w.task.to_string(), SYNC_MINUTES * 60_000) {
            continue;
        }
        match adapter.write_back(&w.config, &w.external_id, &w.comment) {
            Ok(()) => {
                if let Err(e) = command::run(registry.db(), registry.events(), &DAEMON, |_| {
                    written_back(&w)
                }) {
                    warn!("sources: recording a write-back failed: {e:#}");
                }
            }
            Err(e) => {
                warn!(kind = %w.kind, item = %w.external_id, "sources: write-back failed: {e:#}");
                failed(w.task.to_string());
            }
        }
    }
}
