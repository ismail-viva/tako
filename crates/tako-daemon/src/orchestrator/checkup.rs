//! How merges are checked in a workspace, when neither you nor the repository says: Tako asks
//! once, in Needs you, and your answer becomes the workspace's `verify.command`.

use std::path::PathBuf;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_config::lookup::Context;
use tako_core::UnixMs;
use tako_core::ids::{ApprovalId, ProjectId, WorkspaceId};
use tako_core::status::{ApprovalStatus, ApprovalType, EntityType, SettingScope};
use tako_db::repo::{self, approval::Approval};

use crate::command::Change;
use crate::detect;
use crate::lifecycle::random_u128;

/// The answers offered besides your own.
const OPTIONS: &str = r#"["Nothing to run"]"#;

/// The workspace's project, name and folder.
fn place(c: &Connection, ws: WorkspaceId) -> Result<(ProjectId, String, PathBuf)> {
    let (project, name, path): (String, String, String) = c.query_row(
        "SELECT project_id, name, path FROM workspace WHERE id = ?1",
        [ws.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok((project.parse()?, name, path.into()))
}

/// Whether merges in the workspace can be checked: a command is set, or one is in its
/// repository.
fn known(c: &Connection, ws: WorkspaceId) -> Result<bool> {
    let (project, _, path) = place(c, ws)?;
    let ctx = Context {
        project: Some(project),
        workspace: Some(ws),
        ..Context::default()
    };
    Ok(detect::verify_for(c, ctx, &path)?.is_some())
}

/// Asks how merges in `ws` are checked, unless that is already asked.
///
/// # Errors
///
/// A database error.
pub(crate) fn ask(c: &Connection, ws: WorkspaceId, at: UnixMs) -> Result<Vec<Change>> {
    let asked: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM approval WHERE workspace_id = ?1 AND status = 'pending')",
        [ws.to_string()],
        |r| r.get(0),
    )?;
    if asked {
        return Ok(Vec::new());
    }
    let (project, name, _) = place(c, ws)?;
    let id = ApprovalId::from_parts(at, random_u128());
    repo::insert(
        c,
        id,
        &Approval {
            project_id: project,
            task_id: None,
            requested_by_agent_id: None,
            approval_type: ApprovalType::Clarification,
            title: format!("Which command checks {name} before a merge?"),
            body: Some(
                "Tako looked for tests in Cargo.toml, package.json, pyproject.toml, go.mod and \
                 the Makefile and found none. Answer with the command that must pass, like \
                 `npm test`. Agents go on meanwhile; only merges wait."
                    .to_owned(),
            ),
            options_json: Some(OPTIONS.to_owned()),
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: None,
        },
    )?;
    c.execute(
        "UPDATE approval SET workspace_id = ?2 WHERE id = ?1",
        params![id.to_string(), ws.to_string()],
    )?;
    Ok(vec![Change {
        project_id: Some(project),
        entity_type: EntityType::Approval,
        entity_id: id.to_string(),
        action: "approval.created",
        data: Some(json!({ "type": "clarification", "workspace": ws.to_string() })),
    }])
}

/// Asks about `ws` when nothing says how its merges are checked and it was never asked.
///
/// # Errors
///
/// A database error.
pub(crate) fn look(c: &Connection, ws: WorkspaceId, at: UnixMs) -> Result<Vec<Change>> {
    let before: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM approval WHERE workspace_id = ?1)",
        [ws.to_string()],
        |r| r.get(0),
    )?;
    if before || known(c, ws)? {
        return Ok(Vec::new());
    }
    ask(c, ws, at)
}

/// Your answer to a question of [`ask`]: the workspace's check command from now on.
///
/// # Errors
///
/// A database error, or an answer that can't be a command.
pub(crate) fn answered(c: &Connection, approval: ApprovalId, answer: &str) -> Result<Vec<Change>> {
    let ws: Option<String> = c
        .query_row(
            "SELECT workspace_id FROM approval WHERE id = ?1",
            [approval.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(ws) = ws else {
        return Ok(Vec::new());
    };
    let answer = answer.trim().trim_matches('`').trim();
    let command = if answer.eq_ignore_ascii_case("nothing to run") {
        detect::NONE
    } else {
        super::delivery::argv(answer)?;
        answer
    };
    Ok(vec![crate::commands::set_setting(
        c,
        SettingScope::Workspace,
        &ws,
        "verify.command",
        json!(command),
    )?])
}

/// The pending questions that need no answer any more: the command was set or turned up.
///
/// # Errors
///
/// A database error.
pub(crate) fn settled(c: &Connection) -> Result<Vec<ApprovalId>> {
    let rows: Vec<(String, String)> = c
        .prepare_cached(
            "SELECT id, workspace_id FROM approval
             WHERE status = 'pending' AND workspace_id IS NOT NULL",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, ws) in rows {
        if known(c, ws.parse()?)? {
            out.push(id.parse()?);
        }
    }
    Ok(out)
}
