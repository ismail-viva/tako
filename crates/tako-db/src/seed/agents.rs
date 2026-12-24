//! The built-in agents (`seed/agents.toml`): the team a new Tako starts with. Unlike the other
//! built-ins they are yours to change, so a start only adds the ones that are missing;
//! [`reset`] puts one back.

use rusqlite::{Connection, OptionalExtension as _, params};
use serde::Deserialize;
use tako_core::ids::AgentId;
use tako_core::status::{AgentStatus, WorktreeMode};

use super::{SEED_TIME, fixed_random};
use crate::DbError;
use crate::repo::agent::Agent;
use crate::repo::{self};

const FILE: &str = "agents.toml";
/// Built-in agents rank after yours: the first of them gets the next rank.
const RANK: i64 = 100;

#[derive(Deserialize)]
struct AgentFile {
    agent: Vec<AgentSeed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentSeed {
    builtin: String,
    name: String,
    role: String,
    title: String,
    color: String,
    instructions: String,
}

fn seeds() -> Result<Vec<AgentSeed>, DbError> {
    let file: AgentFile =
        toml::from_str(include_str!("../../seed/agents.toml")).map_err(|e| DbError::Seed {
            file: FILE,
            message: e.to_string(),
        })?;
    Ok(file.agent)
}

/// The CLI a new built-in agent runs: the one your first agent uses, else Claude Code.
fn cli(conn: &Connection) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT id FROM (
               SELECT cli_adapter_id AS id, 0 AS late, rank FROM agent
                 WHERE status = 'active' AND builtin IS NULL
               UNION ALL SELECT id, 1, 0 FROM cli_adapter WHERE code = 'claude'
               UNION ALL SELECT id, 2, 0 FROM cli_adapter)
             ORDER BY late, rank LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

/// Adds every built-in agent that is missing; answers how many.
pub(super) fn seed(conn: &Connection) -> Result<usize, DbError> {
    let Some(cli) = cli(conn)? else {
        return Ok(0);
    };
    let bad = |message: String| DbError::Seed {
        file: FILE,
        message,
    };
    let mut added = 0;
    for (i, a) in seeds()?.into_iter().enumerate() {
        let there: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM agent WHERE builtin = ?1)",
            [&a.builtin],
            |r| r.get(0),
        )?;
        if there {
            continue;
        }
        // Your own agent may already have the name.
        let taken: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM agent WHERE code_name = ?1)",
            [&a.builtin],
            |r| r.get(0),
        )?;
        let code = if taken {
            format!("tako-{}", a.builtin)
        } else {
            a.builtin.clone()
        };
        let id = AgentId::from_parts(SEED_TIME, fixed_random("agent", &a.builtin));
        repo::insert(
            conn,
            id,
            &Agent {
                name: a.name,
                code_name: code.parse().map_err(|_| bad(format!("bad code {code}")))?,
                role: a
                    .role
                    .parse::<tako_core::RoleCode>()
                    .map_err(|_| bad(format!("bad role {}", a.role)))?,
                title: Some(a.title),
                icon: None,
                color: Some(a.color),
                status: AgentStatus::Active,
                rank: RANK + 1 + i64::try_from(i).unwrap_or_default(),
                instructions: Some(a.instructions.trim().to_owned()),
                permissions_json: "{}".to_owned(),
                cli_adapter_id: cli.parse().map_err(|_| bad("bad cli id".to_owned()))?,
                model: None,
                model_economy: None,
                model_performance: None,
                extra_args: None,
                default_worktree_mode: WorktreeMode::Shared,
                max_concurrent_sessions: 3,
            },
        )?;
        conn.execute(
            "UPDATE agent SET builtin = ?2 WHERE id = ?1",
            params![id.to_string(), a.builtin],
        )?;
        added += 1;
    }
    Ok(added)
}

/// Puts the built-in agent `id` back as Tako ships it: its name, role, title, avatar,
/// colour and rules. Its CLI, model and limits stay yours. False when `id` isn't a built-in.
///
/// # Errors
///
/// [`DbError::Seed`] when the bundled file doesn't parse, or a database error.
pub fn reset(conn: &Connection, id: AgentId) -> Result<bool, DbError> {
    let code: Option<String> = conn
        .query_row(
            "SELECT builtin FROM agent WHERE id = ?1",
            [id.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(a) = seeds()?
        .into_iter()
        .find(|a| Some(&a.builtin) == code.as_ref())
    else {
        return Ok(false);
    };
    conn.execute(
        "UPDATE agent SET name = ?2, role = ?3, title = ?4, color = ?5, instructions = ?6,
             icon = NULL
         WHERE id = ?1",
        params![
            id.to_string(),
            a.name,
            a.role,
            a.title,
            a.color,
            a.instructions.trim()
        ],
    )?;
    Ok(true)
}
