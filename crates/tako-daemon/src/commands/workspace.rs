//! Workspaces: add a git repo to a project, and mark workspaces missing (or back) at startup.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, bail};
use rusqlite::Connection;
use serde_json::{Value, json};
use tako_core::ids::WorkspaceId;
use tako_core::status::{ActivityActor, EntityType, SettingScope, WorkspaceStatus};
use tako_db::repo::{self, project::Project, workspace::Workspace};
use tako_git::RepoInfo;
use tako_proto::setup::{Fields, WorkspaceAddParams};
use tracing::warn;

use super::{change, insert, read_back, update};
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::rpc::Shared;

/// Workspace colours, handed out in order so a project's workspaces differ.
const PALETTE: &[&str] = &[
    "#4f8cff", "#f5a524", "#17c964", "#f31260", "#9353d3", "#06b7db", "#ff7a45", "#a3a3a3",
];

const ADD: &[&str] = &[
    "project_id",
    "name",
    "short_code",
    "color",
    "description",
    "path",
    "default_branch",
    "remote_url",
    "status",
];

/// Reads the repo with git before taking the database lock, then adds the row.
pub(super) fn add(shared: &Shared, params: Option<Value>) -> Result<Value> {
    let p: WorkspaceAddParams = serde_json::from_value(params.unwrap_or(Value::Null))?;
    let mut repo = tako_git::repo_info(Path::new(&p.path))?;
    if let Some(branch) = p.default_branch.as_deref() {
        if !tako_git::branch::exists(&repo.path, branch)? {
            bail!("{} has no branch {branch}", repo.path.display());
        }
        branch.clone_into(&mut repo.default_branch);
    }
    let actor = Actor {
        kind: ActivityActor::User,
        id: None,
    };
    command::run(&shared.db, &shared.events, &actor, |c| {
        insert_row(c, p, &repo)
    })
}

fn insert_row(
    c: &Connection,
    p: WorkspaceAddParams,
    repo: &RepoInfo,
) -> Result<(Value, Vec<Change>)> {
    let project = read_back::<Project>(c, p.project_id.parse()?)?;
    if project.data.archived_at.is_some() {
        bail!("project {} is archived", project.id);
    }
    let taken: Vec<(String, String)> = repo::list_by::<Workspace>(c, "project_id", &project.id)?
        .into_iter()
        .map(|w| (w.data.short_code.to_string(), w.data.color))
        .collect();
    let short_code = match p.short_code {
        Some(s) => s,
        None => derive_code(&p.name, taken.iter().map(|t| t.0.as_str())),
    };
    let color = p.color.unwrap_or_else(|| {
        let used: Vec<&str> = taken.iter().map(|t| t.1.as_str()).collect();
        let free = PALETTE.iter().find(|c| !used.contains(c));
        (*free.unwrap_or(&PALETTE[taken.len() % PALETTE.len()])).to_owned()
    });
    let fields = Fields::from_iter([
        ("project_id".to_owned(), json!(project.id.to_string())),
        ("name".to_owned(), json!(p.name)),
        ("short_code".to_owned(), json!(short_code)),
        ("color".to_owned(), json!(color)),
        ("description".to_owned(), json!(p.description)),
        ("path".to_owned(), json!(repo.path.to_string_lossy())),
        ("default_branch".to_owned(), json!(repo.default_branch)),
        ("remote_url".to_owned(), json!(repo.remote_url)),
        ("status".to_owned(), json!("active")),
    ]);
    let r = insert::<Workspace>(c, &fields, ADD)?;
    let mut changes = vec![change(
        Some(project.id),
        EntityType::Workspace,
        "workspace.added",
        &r,
    )];
    if let Some(command) = p.verify_command.filter(|v| !v.trim().is_empty()) {
        changes.push(super::setting::write(
            c,
            SettingScope::Workspace,
            &r.id.to_string(),
            "verify.command",
            json!(command),
        )?);
    }
    Ok((super::row_json(&r), changes))
}

/// `name`'s first letters as a short code, numbered until it is free in the project.
fn derive_code<'a>(name: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    let letters: String = name
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .skip_while(|c| !c.is_ascii_lowercase())
        .take(3)
        .collect();
    let base = if letters.is_empty() {
        "ws".to_owned()
    } else {
        letters
    };
    (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}{n}")
            }
        })
        .find(|code| !taken.clone().any(|t| t == code))
        .unwrap_or(base)
}

/// At startup: an active workspace whose path is gone becomes missing, and a missing one whose
/// path is back becomes active again.
/// Paths are checked without the database lock: a dead network mount can block for long.
pub(crate) fn check_paths(db: &Mutex<Connection>, events: &Bus) -> Result<()> {
    let actor = Actor {
        kind: ActivityActor::Daemon,
        id: None,
    };
    let workspaces = {
        let conn = command::lock(db);
        repo::list::<Workspace>(&conn)?
    };
    let present: Vec<(WorkspaceId, bool)> = workspaces
        .into_iter()
        .map(|w| (w.id, Path::new(&w.data.path).exists()))
        .collect();
    command::run(db, events, &actor, |c| {
        let mut changes = Vec::new();
        for (id, present) in present {
            let Some(w) = repo::get::<Workspace>(c, id)? else {
                continue;
            };
            let status = match (w.data.status, present) {
                (WorkspaceStatus::Active, false) => "missing",
                (WorkspaceStatus::Missing, true) => "active",
                _ => continue,
            };
            if status == "missing" {
                warn!(workspace = %w.id, "workspace path is gone; marked missing");
            }
            let fields = Fields::from_iter([("status".to_owned(), json!(status))]);
            let r = update::<Workspace>(c, &w.id.to_string(), &fields, &["status"])?;
            changes.push(change(
                Some(r.data.project_id),
                EntityType::Workspace,
                "workspace.status_changed",
                &r,
            ));
        }
        Ok(((), changes))
    })
}

#[cfg(test)]
mod tests {
    use super::derive_code;

    #[test]
    fn short_codes_come_from_the_name_and_stay_unique() {
        assert_eq!(derive_code("Backend", [].into_iter()), "bac");
        assert_eq!(derive_code("Backend", ["bac"].into_iter()), "bac2");
        assert_eq!(derive_code("42", [].into_iter()), "ws");
    }
}
