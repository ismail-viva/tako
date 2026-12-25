//! `project.open`: a repository's folder becomes a project with no form to fill in. The name and
//! key come from the folder, the branch from git, the check command from the repository
//! ([`crate::detect`]), the team is the built-in one, and all of it can be changed later.

use std::path::Path;

use anyhow::{Result, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_config::lookup::{self, Context};
use tako_core::ids::{ProjectId, WorkspaceId};
use tako_core::status::{ActivityActor, EntityType};
use tako_git::RepoInfo;
use tako_proto::setup::{
    CliFound, CreateParams, Fields, ProjectOpenParams, ProjectOpened, WorkspaceAddParams,
};

use super::{adapter, project, workspace};
use crate::command::{self, Actor, Change};
use crate::detect;
use crate::rpc::Shared;

/// The longest key prefix made from a name.
const KEY_MAX: usize = 4;

/// Reads the repository with git before taking the database lock, then opens it.
pub(super) fn open(shared: &Shared, params: Option<Value>) -> Result<Value> {
    let p: ProjectOpenParams = serde_json::from_value(params.unwrap_or(Value::Null))?;
    let typed = p.path.trim();
    if typed.is_empty() {
        bail!("name the folder of a git repository");
    }
    // A path typed the way a shell takes it.
    let path = match (typed.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home.join(rest.trim_start_matches(['/', '\\']))
        }
        _ => Path::new(typed).to_path_buf(),
    };
    let repo = tako_git::repo_info(&path)?;
    let actor = Actor {
        kind: ActivityActor::User,
        id: None,
    };
    command::run(&shared.db, &shared.events, &actor, |c| {
        let (opened, changes) = open_repo(c, &repo)?;
        Ok((json!(opened), changes))
    })
}

fn open_repo(c: &Connection, repo: &RepoInfo) -> Result<(ProjectOpened, Vec<Change>)> {
    let path = repo.path.to_string_lossy().into_owned();
    let known: Option<(String, String)> = c
        .query_row(
            "SELECT p.id, w.id FROM workspace w JOIN project p ON p.id = w.project_id
             WHERE w.path = ?1 AND w.status = 'active' AND p.archived_at IS NULL
             ORDER BY w.rowid LIMIT 1",
            [&path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let mut changes = Vec::new();
    let existing = known.is_some();
    let (project_id, workspace_id) = match known {
        Some(ids) => ids,
        None => {
            let folder = repo.path.file_name().unwrap_or_default().to_string_lossy();
            let name = title(&folder);
            let key = free_key(c, &name)?;
            let fields = Fields::from_iter([
                ("name".to_owned(), json!(name)),
                ("key_prefix".to_owned(), json!(key)),
            ]);
            let (row, more) = project::create(c, CreateParams { fields })?;
            changes.extend(more);
            let project = row["id"].as_str().unwrap_or_default().to_owned();
            let add = WorkspaceAddParams {
                project_id: project.clone(),
                name,
                path,
                ..WorkspaceAddParams::default()
            };
            let (row, more) = workspace::insert_row(c, add, repo)?;
            changes.extend(more);
            (project, row["id"].as_str().unwrap_or_default().to_owned())
        }
    };
    changes.extend(use_what_is_there(c)?);
    let (name, key_prefix, branch): (String, String, String) = c.query_row(
        "SELECT p.name, p.key_prefix, w.default_branch FROM project p, workspace w
         WHERE p.id = ?1 AND w.id = ?2",
        params![project_id, workspace_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let ctx = Context {
        project: Some(project_id.parse::<ProjectId>()?),
        workspace: Some(workspace_id.parse::<WorkspaceId>()?),
        ..Context::default()
    };
    let set = lookup::get(c, "verify.command", ctx)?.value;
    let set = set.as_str().unwrap_or_default().trim().to_owned();
    let (check, check_from) = if set.is_empty() {
        detect::verify(&repo.path).map_or((None, None), |f| (Some(f.command), Some(f.from)))
    } else {
        (Some(set), None)
    };
    let opened = ProjectOpened {
        project_id,
        name,
        key_prefix,
        workspace_id,
        branch,
        existing,
        check,
        check_from,
        clis: clis(c)?,
    };
    Ok((opened, changes))
}

/// `shop-api` as `Shop Api`.
fn title(folder: &str) -> String {
    let words: Vec<String> = folder
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut letters = w.chars();
            letters.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + letters.as_str()
            })
        })
        .collect();
    if words.is_empty() {
        "Project".to_owned()
    } else {
        words.join(" ")
    }
}

/// A key prefix for `name` that no project has: its words' first letters, or its own first ones.
fn free_key(c: &Connection, name: &str) -> Result<String> {
    let letters = |s: &str| -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .skip_while(|ch| !ch.is_ascii_alphabetic())
            .collect::<String>()
            .to_uppercase()
    };
    let first: String = letters(name.split(' ').next().unwrap_or_default());
    let initials: String = name
        .split(' ')
        .filter_map(|w| w.chars().next())
        .collect::<String>();
    let initials = letters(&initials);
    let base: String = if initials.len() >= 2 { initials } else { first }
        .chars()
        .take(KEY_MAX)
        .collect();
    let base = if base.len() < 2 {
        "PROJ".to_owned()
    } else {
        base
    };
    let taken = |key: &str| -> Result<bool> {
        Ok(c.query_row(
            "SELECT EXISTS (SELECT 1 FROM project WHERE key_prefix = ?1)",
            [key],
            |r| r.get(0),
        )?)
    };
    for n in 1..1000 {
        let key = if n == 1 {
            base.clone()
        } else {
            format!("{base}{n}")
        };
        if !taken(&key)? {
            return Ok(key);
        }
    }
    bail!("no free key for {name}: make the project with `tako project create`")
}

/// The agent CLIs Tako knows and whether they are on this machine, the team's first.
fn clis(c: &Connection) -> Result<Vec<CliFound>> {
    let mut stmt = c.prepare(
        "SELECT x.code, x.name, x.launch_cmd,
           EXISTS (SELECT 1 FROM agent a WHERE a.cli_adapter_id = x.id AND a.status = 'active')
         FROM cli_adapter x WHERE x.archived_at IS NULL ORDER BY 4 DESC, x.rowid",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, bool>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (code, name, launch, used) = row?;
        let Some(program) = adapter::program_of(&launch) else {
            continue;
        };
        let path = adapter::find(&program).map(|p| p.display().to_string());
        out.push(CliFound {
            code,
            name,
            program,
            path,
            used,
        });
    }
    Ok(out)
}

/// When none of the CLIs the built-in team runs on is here but another one is, the team moves to
/// that one: it couldn't start anything otherwise. Agents of your own stay as you set them.
fn use_what_is_there(c: &Connection) -> Result<Vec<Change>> {
    let all = clis(c)?;
    if all.iter().any(|x| x.used && x.path.is_some()) {
        return Ok(Vec::new());
    }
    let Some(there) = all.iter().find(|x| x.path.is_some()) else {
        return Ok(Vec::new());
    };
    let moved = c.execute(
        "UPDATE agent SET cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = ?1),
             model = NULL, model_economy = NULL, model_performance = NULL
         WHERE builtin IS NOT NULL AND status = 'active'",
        [&there.code],
    )?;
    Ok(if moved == 0 {
        Vec::new()
    } else {
        vec![Change {
            project_id: None,
            entity_type: EntityType::Setting,
            entity_id: there.code.clone(),
            action: "agents.cli_picked",
            data: Some(json!({ "cli": there.name, "agents": moved })),
        }]
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_folder_becomes_a_project_once() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shop-api");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("Cargo.toml"), "").unwrap();
        let repo = RepoInfo {
            path,
            default_branch: "main".into(),
        };
        let (a, changes) = open_repo(&c, &repo).unwrap();
        assert_eq!(
            (a.name.as_str(), a.key_prefix.as_str(), a.branch.as_str()),
            ("Shop Api", "SA", "main")
        );
        assert_eq!(a.check.as_deref(), Some("cargo test"));
        assert_eq!(a.check_from.as_deref(), Some("Cargo.toml"));
        assert!(!a.existing && !a.clis.is_empty() && changes.len() >= 2);
        let (b, _) = open_repo(&c, &repo).unwrap();
        assert!(b.existing);
        assert_eq!(b.project_id, a.project_id);
        // Another folder of that name gets a key of its own.
        let repo = RepoInfo {
            path: dir.path().join("x").join("shop-api"),
            default_branch: "main".into(),
        };
        assert_eq!(open_repo(&c, &repo).unwrap().0.key_prefix, "SA2");
    }

    #[test]
    fn names_and_keys_come_from_the_folder() {
        assert_eq!(title("shop-api"), "Shop Api");
        assert_eq!(title("tako"), "Tako");
        assert_eq!(title("--"), "Project");
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        assert_eq!(free_key(&c, "Tako").unwrap(), "TAKO");
        assert_eq!(free_key(&c, "9 Lives").unwrap(), "PROJ");
        // SHOP is the fixture's.
        assert_eq!(free_key(&c, "Shop").unwrap(), "SHOP2");
    }
}
