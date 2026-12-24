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
use tako_core::workflow::{ExecutionMode, WorkflowGraph};

use crate::lifecycle::random_u128;

/// An open assignment and its agent.
pub(crate) struct Assigned {
    pub(crate) assignment: AssignmentId,
    pub(crate) agent: AgentId,
    pub(crate) code: String,
}

/// The roles the orchestrator assigns an agent for. A stage that names any other role goes to
/// the workspace's lead (or to an agent whose own role it is, see [`agent_for`]). The role
/// column takes every code in the `role` table; step 3 of the workflow plan assigns for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum AssignmentRole {
    Developer,
    Tester,
    Reviewer,
    Lead,
}

impl AssignmentRole {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Developer => tako_core::role::DEVELOPER,
            Self::Tester => tako_core::role::TESTER,
            Self::Reviewer => tako_core::role::REVIEWER,
            Self::Lead => tako_core::role::LEAD,
        }
    }
}

impl std::str::FromStr for AssignmentRole {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        [Self::Developer, Self::Tester, Self::Reviewer, Self::Lead]
            .into_iter()
            .find(|r| r.as_str() == s)
            .ok_or(())
    }
}

/// The assignment role that runs stages for the agent role `role`: planning and any role with
/// no assignment of its own go to the lead.
fn assignment_role(role: Option<&str>) -> AssignmentRole {
    role.and_then(|r| r.parse().ok())
        .unwrap_or(AssignmentRole::Lead)
}

/// The open assignment of `tw` that runs a stage for `role`: the one with that role, else an
/// agent whose own role it is (designer, custom), else the lead, else the first.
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
             ORDER BY (a.role = ?3 AND ?3 IN ('designer', 'custom')) DESC, (twa.role = ?2) DESC,
                      twa.is_lead DESC, (twa.role = 'lead') DESC, twa.rowid
             LIMIT 1",
            params![
                tw.to_string(),
                assignment_role(role).as_str(),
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

/// The agent `role` gets on `tw` when nobody picked one (see the module docs).
fn default_agent(c: &Connection, tw: &str, role: AssignmentRole) -> Result<Option<String>> {
    // The lead is the project's own, then its lead defaults, then an agent that plans.
    let own = match role {
        AssignmentRole::Lead => "planner",
        other => other.as_str(),
    };
    Ok(c.query_row(
        "SELECT a.id FROM agent a
         JOIN task_workspace tw ON tw.id = ?1
         JOIN workspace w ON w.id = tw.workspace_id
         JOIN project p ON p.id = w.project_id
         LEFT JOIN project_role_default d ON d.agent_id = a.id AND d.project_id = w.project_id
           AND d.role = ?2 AND (d.workspace_id IS NULL OR d.workspace_id = w.id)
         WHERE a.status = 'active' AND (d.id IS NOT NULL OR a.role = ?3
                OR (?2 = 'lead' AND a.id = p.lead_agent_id))
           -- One agent has one role on a workspace.
           AND NOT EXISTS (SELECT 1 FROM task_workspace_agent x
                           WHERE x.task_workspace_id = tw.id AND x.agent_id = a.id
                             AND x.unassigned_at IS NULL)
         ORDER BY (?2 = 'lead' AND a.id IS p.lead_agent_id) DESC, d.id IS NULL, d.workspace_id IS NULL, d.sort, a.rank, a.rowid
         LIMIT 1",
        params![tw, role.as_str(), own],
        |r| r.get(0),
    )
    .optional()?)
}

/// Gives every role `graph` needs on `tw` an agent where none is assigned.
///
/// # Errors
///
/// A database error.
pub(crate) fn fill(
    c: &Connection,
    tw: TaskWorkspaceId,
    graph: &WorkflowGraph,
    at: UnixMs,
) -> Result<()> {
    let id = tw.to_string();
    let mut roles = vec![AssignmentRole::Lead];
    for s in &graph.stages {
        let role = assignment_role(s.role.as_deref());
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
            params![id, role.as_str()],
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
                role.as_str(),
                role == AssignmentRole::Lead
            ],
        )?;
    }
    Ok(())
}
