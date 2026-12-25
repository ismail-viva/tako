//! Who does what on a task workspace.
//!
//! Intake and you pick agents per workspace; [`fill`], run when a task starts, fills every role
//! its workflow needs that nobody picked, so a task never waits for an agent without saying so.
//! The order is: the project's default agents for the role (the workspace's own first), then the
//! active agents with that role by rank (Tako's built-in ones rank last). The stage role
//! `planner` is the lead: it analyses and plans, so it goes first in every built-in workflow.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_core::UnixMs;
use tako_core::ids::{AgentId, AssignmentId, TaskWorkspaceId};
use tako_core::role::LEAD;
use tako_core::workflow::{ExecutionMode, Graph};

use crate::lifecycle::random_u128;

/// An open assignment and its agent.
pub(crate) struct Assigned {
    pub(crate) assignment: AssignmentId,
    pub(crate) agent: AgentId,
    pub(crate) code: String,
}

/// The role code `text` names, when it is one of the roles you can assign (built in or your
/// own, not archived).
///
/// # Errors
///
/// A database error, or no such role.
pub(crate) fn role(c: &Connection, text: &str) -> Result<String> {
    if tako_db::repo::role::is_live(c, text)? {
        Ok(text.to_owned())
    } else {
        Err(anyhow::anyhow!("no agent role {text:?}"))
    }
}

/// The role an agent is assigned under to run stages for `role`: planning, and a stage that
/// names no role, go to the lead.
pub(crate) fn assignment_role(role: Option<&str>) -> &str {
    match role {
        None | Some(tako_core::role::PLANNER) => LEAD,
        Some(other) => other,
    }
}

/// The open assignment of `tw` that runs a stage for `role`: the one with that role, else an
/// assigned agent whose own role it is, else the lead, else the first.
///
/// # Errors
///
/// A database error.
pub(crate) fn agent_for(
    c: &Connection,
    tw: TaskWorkspaceId,
    role: Option<&str>,
) -> Result<Option<Assigned>> {
    let row: Option<(String, String, String)> = c
        .query_row(
            "SELECT twa.id, twa.agent_id, a.code_name FROM task_workspace_agent twa
             JOIN agent a ON a.id = twa.agent_id
             WHERE twa.task_workspace_id = ?1 AND twa.unassigned_at IS NULL
               AND a.status = 'active'
             ORDER BY (twa.role = ?2) DESC, (a.role = ?3) DESC,
                      twa.is_lead DESC, (twa.role = 'lead') DESC, twa.rowid
             LIMIT 1",
            params![
                tw.to_string(),
                assignment_role(role),
                role.unwrap_or_default()
            ],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    row.map(|(assignment, agent, code)| {
        Ok(Assigned {
            assignment: assignment.parse()?,
            agent: agent.parse()?,
            code,
        })
    })
    .transpose()
}

/// Gives `role` on `tw` to `agent`, in place of whoever had it.
///
/// # Errors
///
/// A database error.
pub(crate) fn hand_over(
    c: &Connection,
    tw: &str,
    role: &str,
    agent: AgentId,
    at: UnixMs,
) -> Result<()> {
    let agent = agent.to_string();
    c.execute(
        "UPDATE task_workspace_agent SET unassigned_at = ?3, unassigned_reason = 'reassigned'
         WHERE task_workspace_id = ?1 AND role = ?2 AND unassigned_at IS NULL AND agent_id <> ?4",
        params![tw, role, i64::from(at), agent],
    )?;
    c.execute(
        "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (task_workspace_id, agent_id) DO UPDATE SET role = excluded.role,
           unassigned_at = NULL, unassigned_reason = NULL",
        params![
            AssignmentId::from_parts(at, random_u128()).to_string(),
            tw,
            agent,
            role,
            role == LEAD
        ],
    )?;
    Ok(())
}

/// The active agent `code` names: its id and name.
///
/// # Errors
///
/// A database error, or no such agent.
pub(crate) fn active(c: &Connection, code: &str) -> Result<(AgentId, String)> {
    let (id, name): (String, String) = c
        .query_row(
            "SELECT id, name FROM agent WHERE code_name = ?1 AND status = 'active'",
            [code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("no active agent {code:?}"))?;
    Ok((id.parse()?, name))
}

/// The agent `role` gets on `tw` when nobody picked one (see the module docs).
fn default_agent(c: &Connection, tw: &str, role: &str) -> Result<Option<String>> {
    // The lead is the project's own, then its lead defaults, then an agent that plans.
    let own = if role == LEAD {
        tako_core::role::PLANNER
    } else {
        role
    };
    Ok(c.query_row(
        "SELECT a.id FROM agent a
         JOIN task_workspace tw ON tw.id = ?1
         JOIN workspace w ON w.id = tw.workspace_id
         JOIN project p ON p.id = w.project_id
         LEFT JOIN project_role_default d ON d.agent_id = a.id AND d.project_id = w.project_id
           AND d.role = ?2 AND (d.workspace_id IS NULL OR d.workspace_id = w.id)
         WHERE a.status = 'active' AND (d.id IS NOT NULL OR a.role = ?3
                OR (?2 = 'lead' AND (a.id = p.lead_agent_id OR a.role = 'lead')))
           -- One agent has one role on a workspace.
           AND NOT EXISTS (SELECT 1 FROM task_workspace_agent x
                           WHERE x.task_workspace_id = tw.id AND x.agent_id = a.id
                             AND x.unassigned_at IS NULL)
         ORDER BY (?2 = 'lead' AND a.id IS p.lead_agent_id) DESC, d.id IS NULL, d.workspace_id IS NULL, d.sort, a.rank, a.rowid
         LIMIT 1",
        params![tw, role, own],
        |r| r.get(0),
    )
    .optional()?)
}

/// Gives every role `graph` needs on `tw` an agent where none is assigned.
///
/// # Errors
///
/// A database error.
pub(crate) fn fill(c: &Connection, tw: TaskWorkspaceId, graph: &Graph, at: UnixMs) -> Result<()> {
    let id = tw.to_string();
    let mut roles = vec![LEAD];
    for s in &graph.stages {
        // A group's role is its stages' role.
        let role = assignment_role(graph.role_of(&s.key));
        if s.mode == ExecutionMode::Automatic && !roles.contains(&role) {
            roles.push(role);
        }
    }
    for role in roles {
        let taken: bool = c.query_row(
            "SELECT EXISTS (SELECT 1 FROM task_workspace_agent twa
                            JOIN agent a ON a.id = twa.agent_id AND a.status = 'active'
                            WHERE twa.task_workspace_id = ?1 AND twa.unassigned_at IS NULL
                              AND (twa.role = ?2 OR (?2 = 'lead' AND twa.is_lead = 1)))",
            params![id, role],
            |r| r.get(0),
        )?;
        if taken {
            continue;
        }
        let Some(agent) = default_agent(c, &id, role)? else {
            continue;
        };
        c.execute(
            "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (task_workspace_id, agent_id) DO UPDATE SET role = excluded.role,
               is_lead = excluded.is_lead, unassigned_at = NULL, unassigned_reason = NULL",
            params![
                AssignmentId::from_parts(at, random_u128()).to_string(),
                id,
                agent,
                role,
                role == LEAD
            ],
        )?;
    }
    Ok(())
}
