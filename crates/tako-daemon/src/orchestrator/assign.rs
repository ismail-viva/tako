//! Step 5.2, assignment: what happens to a task between `planned` and `in_progress`.
//!
//! 1. A planner (role defaults first, then by [`tako_core::ranking`]) gets a planning session on
//!    the task: a planner's session with no assignment or task workspace, like intake, started
//!    after the task entered `planned`. Its prompt ([`plan_prompt`]) asks it to add workspaces
//!    and work items with the step 4.3 commands, then run `tako done`, or `tako approval plan`
//!    when plan approval is on.
//! 2. When it completes and `automation.auto_assign` is on, every task workspace gets the
//!    agents its work needs (a developer, a tester for test items, a reviewer for review items),
//!    ranked by [`tako_core::ranking::rank`] with the load this pass adds counted, so no agent
//!    passes `max_concurrent_sessions`; a lead (the lead role default, else the most senior
//!    assigned agent); and every unassigned work item an assignment of the matching role. With
//!    `auto_assign` off, or when nobody fits, the task waits for you (`task.waiting_for_assignment`).
//! 3. Plan approval (the task's `plan_approval`, else its work mode's, else `automation.plan_approval`): Tako
//!    opens a plan approval unless the planner submitted one. Approved starts the task, changes
//!    requested plans it again, rejected cancels it.
//! 4. Start: the task branch and worktrees (step 3.6), `in_progress`, then one session per open
//!    assignment.
//!
//! Each pass reads the database alone, so a restart carries on where it stopped.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::{AgentId, ApprovalId, AssignmentId, ProjectId, TaskId, TaskWorkspaceId};
use tako_core::machine::Guards;
use tako_core::machine::task::TaskEvent;
use tako_core::ranking::{self, Candidate};
use tako_core::status::{
    AgentRole, ApprovalStatus, ApprovalType, AssignmentRole, EntityType, ProjectRole,
    SessionStatus, TaskStatus, TaskWorkspaceStatus, WorkItemKind, WorkItemStatus, WorktreeMode,
};
use tako_db::repo::agent::Agent;
use tako_db::repo::approval::Approval;
use tako_db::repo::task::{Assignment, Task, TaskWorkspace};
use tako_db::repo::work_item::WorkItem;
use tako_db::repo::work_mode::WorkMode;
use tako_db::repo::{self, Record};
use tako_git::worktree::{self, Layout, TaskRepo};
use tracing::{info, warn};

use super::queue::setting;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;
use crate::session::lifecycle::{LIVE, NewSession};

const DAEMON: Actor = Actor::daemon();

/// A new session's terminal size until someone attaches.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// The SQL test for a planner's project-level session `s` joined to its agent `a`.
const PLANNING: &str =
    "s.assignment_id IS NULL AND s.task_workspace_id IS NULL AND a.role = 'planner'";

fn live_sql() -> String {
    LIVE.iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A planned (or started) task.
#[derive(Debug, Clone)]
pub(crate) struct Planned {
    pub(crate) id: TaskId,
    pub(crate) project: ProjectId,
    pub(crate) key: String,
}

impl Planned {
    fn change(&self, action: &'static str, data: Value) -> Change {
        Change {
            project_id: Some(self.project),
            entity_type: EntityType::Task,
            entity_id: self.id.to_string(),
            action,
            data: Some(data),
        }
    }
}

/// Moves every planned task on as far as it can go now.
pub(crate) fn advance(registry: &Arc<Registry>, layout: &Layout) {
    let tasks = match planned(&command::lock(registry.db())) {
        Ok(t) => t,
        Err(e) => {
            warn!("assignment: listing planned tasks failed: {e:#}");
            return;
        }
    };
    for t in tasks {
        if let Err(e) = step(registry, layout, &t) {
            warn!(task = %t.key, "assignment: {e:#}");
        }
    }
}

fn planned(conn: &Connection) -> Result<Vec<Planned>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, key FROM task WHERE status = 'planned'
         ORDER BY priority, queued_at, rowid",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, project, key)| {
            Ok(Planned {
                id: id.parse()?,
                project: project.parse()?,
                key,
            })
        })
        .collect()
}

/// Where a planned task stands.
enum Stage {
    /// A planning session is live, or the last one ended without completing (step 5.3).
    Wait,
    /// No planning session since the task entered `planned` (or since you asked for changes).
    Plan,
    /// The planning session completed: assign, gate on plan approval, start.
    Settle,
}

/// The newest plan approval of `task` whose `approval.created` entry is after `since`: its id,
/// status and the seq of its last decision.
fn plan_approval_since(
    conn: &Connection,
    task: TaskId,
    since: i64,
) -> Result<Option<(ApprovalId, ApprovalStatus, i64)>> {
    let row = conn
        .query_row(
            "SELECT ap.id, ap.status,
                    ifnull((SELECT max(d.seq) FROM activity_log d
                            WHERE d.entity_type = 'approval' AND d.entity_id = ap.id
                              AND d.action = 'approval.decided'), 0)
             FROM approval ap
             JOIN activity_log l ON l.entity_type = 'approval' AND l.entity_id = ap.id
                                AND l.action = 'approval.created'
             WHERE ap.task_id = ?1 AND ap.type = 'plan' AND l.seq > ?2
             ORDER BY l.seq DESC LIMIT 1",
            params![task.to_string(), since],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            },
        )
        .optional()?;
    row.map(|(id, status, seq)| Ok((id.parse()?, status.parse()?, seq)))
        .transpose()
}

/// The seq from which planning counts: when the task entered `planned`, or when you last asked
/// for changes to its plan.
fn cutoff(conn: &Connection, task: TaskId) -> Result<i64> {
    let planned: i64 = conn.query_row(
        "SELECT ifnull(max(seq), 0) FROM activity_log
         WHERE entity_type = 'task' AND entity_id = ?1 AND action = 'task.status_changed'
           AND json_extract(data_json, '$.to') = 'planned'",
        [task.to_string()],
        |r| r.get(0),
    )?;
    Ok(match plan_approval_since(conn, task, planned)? {
        Some((_, ApprovalStatus::ChangesRequested, decided)) => decided.max(planned),
        _ => planned,
    })
}

/// The planning sessions of `task` created after `since`: agent and status, oldest first.
fn planning_sessions(
    conn: &Connection,
    task: TaskId,
    since: i64,
) -> Result<Vec<(AgentId, SessionStatus)>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT s.agent_id, s.status FROM agent_session s
         JOIN agent a ON a.id = s.agent_id
         JOIN activity_log l ON l.entity_type = 'session' AND l.entity_id = s.id
                            AND l.action = 'session.created'
         WHERE s.task_id = ?1 AND {PLANNING} AND l.seq > ?2
         ORDER BY l.seq"
    ))?;
    let rows = stmt
        .query_map(params![task.to_string(), since], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(a, s)| Ok((a.parse()?, s.parse()?)))
        .collect()
}

fn stage(conn: &Connection, t: &Planned) -> Result<(Stage, i64)> {
    let since = cutoff(conn, t.id)?;
    // Sessions closed by execution health (5.3) count as gone.
    let sessions: Vec<_> = planning_sessions(conn, t.id, since)?
        .into_iter()
        .filter(|(_, s)| *s != SessionStatus::Closed)
        .collect();
    let stage = if sessions.iter().any(|(_, s)| LIVE.contains(s)) {
        Stage::Wait
    } else if sessions.iter().any(|(_, s)| *s == SessionStatus::Completed) {
        Stage::Settle
    } else if sessions.is_empty() {
        Stage::Plan
    } else {
        Stage::Wait
    };
    Ok((stage, since))
}

fn step(registry: &Arc<Registry>, layout: &Layout, t: &Planned) -> Result<()> {
    let (stage, since) = stage(&command::lock(registry.db()), t)?;
    match stage {
        Stage::Wait => Ok(()),
        Stage::Plan => {
            let Some(new) = planning_session(&command::lock(registry.db()), t)? else {
                warn!(task = %t.key, "planning waits: no planner with room");
                return Ok(());
            };
            let handle = new.handle.clone();
            let id = registry.open(new)?;
            info!(session = %id, %handle, "planning started");
            Ok(())
        }
        Stage::Settle => {
            let go = command::run(registry.db(), registry.events(), &DAEMON, |c| {
                settle(c, t, since)
            })?;
            if go {
                start(registry, layout, t)?;
            }
            Ok(())
        }
    }
}

/// The agents' load: live sessions, plus open assignments of planned tasks that have no live
/// session yet (each will start one).
pub(crate) fn load(conn: &Connection) -> Result<HashMap<AgentId, u32>> {
    let live = live_sql();
    let mut stmt = conn.prepare(&format!(
        "SELECT agent_id, count(*) FROM (
           SELECT agent_id FROM agent_session WHERE status IN ({live})
           UNION ALL
           SELECT twa.agent_id FROM task_workspace_agent twa
           JOIN task_workspace tw ON tw.id = twa.task_workspace_id
           JOIN task t ON t.id = tw.task_id
           WHERE t.status = 'planned' AND twa.unassigned_at IS NULL
             AND NOT EXISTS (SELECT 1 FROM agent_session s
                             WHERE s.assignment_id = twa.id AND s.status IN ({live})))
         GROUP BY agent_id"
    ))?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(|(a, n)| Ok((a.parse()?, n))).collect()
}

/// Every agent as a ranking candidate for `role` in `project` (and `workspace`, when given).
pub(crate) fn candidates(
    conn: &Connection,
    project: ProjectId,
    workspace: Option<&str>,
    role: ProjectRole,
    load: &HashMap<AgentId, u32>,
) -> Result<Vec<Candidate>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.role, a.status, a.rank, a.capabilities_json, a.max_concurrent_sessions,
                (SELECT min(d.sort) FROM project_role_default d
                 WHERE d.agent_id = a.id AND d.project_id = ?1 AND d.role = ?2
                   AND (d.workspace_id IS NULL OR d.workspace_id = ?3))
         FROM agent a ORDER BY a.rowid",
    )?;
    let rows = stmt
        .query_map(
            params![project.to_string(), role.as_str(), workspace],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, u32>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                ))
            },
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, role, status, rank, caps, max, sort)| {
            let agent: AgentId = id.parse()?;
            Ok(Candidate {
                agent,
                role: role.parse()?,
                status: status.parse()?,
                rank,
                capabilities: serde_json::from_str(&caps).unwrap_or_default(),
                live_sessions: load.get(&agent).copied().unwrap_or(0),
                max_sessions: max,
                default_sort: sort,
            })
        })
        .collect()
}

/// A planning session for `t`, by the best planner with room.
fn planning_session(conn: &Connection, t: &Planned) -> Result<Option<NewSession>> {
    let load = load(conn)?;
    // A planner whose planning session for this task was closed by execution health is not
    // tried again until the plan starts over.
    let since = cutoff(conn, t.id)?;
    let gone: BTreeSet<AgentId> = planning_sessions(conn, t.id, since)?
        .into_iter()
        .filter(|(_, s)| *s == SessionStatus::Closed)
        .map(|(a, _)| a)
        .collect();
    let cands: Vec<Candidate> = candidates(conn, t.project, None, ProjectRole::Planner, &load)?
        .into_iter()
        .filter(|c| !gone.contains(&c.agent))
        .collect();
    let Some(best) = ranking::rank(&cands, Some(AgentRole::Planner), &BTreeSet::new())
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    let agent =
        repo::get::<Agent>(conn, best.agent)?.ok_or_else(|| anyhow!("no agent {}", best.agent))?;
    let (path, branch) = conn
        .query_row(
            "SELECT path, default_branch FROM workspace
             WHERE project_id = ?1 AND status = 'active' ORDER BY rowid LIMIT 1",
            [t.project.to_string()],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        .unwrap_or_else(|| (std::env::temp_dir().display().to_string(), String::new()));
    Ok(Some(NewSession {
        assignment_id: None,
        project_id: t.project,
        agent_id: best.agent,
        task_id: Some(t.id),
        task_workspace_id: None,
        // `.plan`: the planner's intake session for this task keeps `code@KEY` (it stays live
        // as completed), and live handles are unique.
        handle: format!("{}@{}.plan", agent.data.code_name, t.key),
        worktree_mode: WorktreeMode::Shared,
        worktree_path: path,
        branch,
        cols: COLS,
        rows: ROWS,
        token_hash: String::new(),
    }))
}

/// Whether the task's plan needs your approval: the task says, else its work mode, else the
/// policy.
fn needs_plan_approval(conn: &Connection, task: &Task) -> Result<bool> {
    if let Some(on) = task.plan_approval {
        return Ok(on);
    }
    let mode = repo::get::<WorkMode>(conn, task.work_mode_id)?
        .ok_or_else(|| anyhow!("no work mode {}", task.work_mode_id))?;
    Ok(match mode.data.plan_approval {
        Some(on) => on,
        None => setting(conn, task.project_id, "automation.plan_approval")? == Value::Bool(true),
    })
}

/// Assigns, then gates on plan approval. True when the task may start now.
fn settle(conn: &Connection, t: &Planned, since: i64) -> Result<(bool, Vec<Change>)> {
    let mut changes = Vec::new();
    let task = repo::get::<Task>(conn, t.id)?.ok_or_else(|| anyhow!("no task {}", t.key))?;
    if task.data.status != TaskStatus::Planned {
        return Ok((false, changes));
    }
    let auto = setting(conn, t.project, "automation.auto_assign")? == Value::Bool(true);
    if auto {
        changes.extend(auto_assign(conn, t, &task.data)?);
    }
    let open: i64 = conn.query_row(
        "SELECT count(*) FROM task_workspace_agent twa
         JOIN task_workspace tw ON tw.id = twa.task_workspace_id
         WHERE tw.task_id = ?1 AND twa.unassigned_at IS NULL",
        [t.id.to_string()],
        |r| r.get(0),
    )?;
    if open == 0 {
        if !noted(conn, t.id, since, "task.waiting_for_assignment")? {
            changes.push(t.change(
                "task.waiting_for_assignment",
                json!({ "auto_assign": auto }),
            ));
        }
        return Ok((false, changes));
    }
    match plan_approval_since(conn, t.id, since)?.map(|(_, s, _)| s) {
        Some(ApprovalStatus::Approved) => Ok((true, changes)),
        Some(ApprovalStatus::Rejected) => {
            let (_, more) =
                command::transition_task(conn, t.id, TaskEvent::Cancel, &Guards::default())?;
            changes.extend(more);
            Ok((false, changes))
        }
        // Pending: waiting for you. Changes requested is never newer than the cutoff.
        Some(
            ApprovalStatus::Pending
            | ApprovalStatus::ChangesRequested
            | ApprovalStatus::Answered
            | ApprovalStatus::Acknowledged,
        ) => Ok((false, changes)),
        Some(ApprovalStatus::Cancelled | ApprovalStatus::Stale) | None => {
            if needs_plan_approval(conn, &task.data)? {
                changes.push(open_plan_approval(conn, t, &task.data, since)?);
                Ok((false, changes))
            } else {
                Ok((true, changes))
            }
        }
    }
}

/// Whether `action` was recorded on the task after `since`.
fn noted(conn: &Connection, task: TaskId, since: i64, action: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM activity_log
                        WHERE entity_type = 'task' AND entity_id = ?1 AND action = ?2 AND seq > ?3)",
        params![task.to_string(), action, since],
        |r| r.get(0),
    )?)
}

/// One open assignment in a task workspace.
#[derive(Debug, Clone)]
struct Open {
    id: AssignmentId,
    agent: AgentId,
    role: AssignmentRole,
    is_lead: bool,
    rank: i64,
}

fn open_assignments(conn: &Connection, tw: &str) -> Result<Vec<Open>> {
    let mut stmt = conn.prepare(
        "SELECT twa.id, twa.agent_id, twa.role, twa.is_lead, a.rank FROM task_workspace_agent twa
         JOIN agent a ON a.id = twa.agent_id
         WHERE twa.task_workspace_id = ?1 AND twa.unassigned_at IS NULL ORDER BY twa.rowid",
    )?;
    let rows = stmt
        .query_map([tw], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(id, agent, role, is_lead, rank)| {
            Ok(Open {
                id: id.parse()?,
                agent: agent.parse()?,
                role: role.parse()?,
                is_lead,
                rank,
            })
        })
        .collect()
}

/// Opens (or reopens) the assignment of `agent` in `tw`.
pub(crate) fn assign(
    conn: &Connection,
    tw: TaskWorkspaceId,
    agent: AgentId,
    role: AssignmentRole,
    is_lead: bool,
) -> Result<AssignmentId> {
    let existing: Option<String> = conn
        .query_row(
            "SELECT id FROM task_workspace_agent WHERE task_workspace_id = ?1 AND agent_id = ?2",
            params![tw.to_string(), agent.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let data = Assignment {
        task_workspace_id: tw,
        agent_id: agent,
        role,
        is_lead,
        worktree_mode: None,
        assigned_by_agent_id: None,
        unassigned_at: None,
        unassigned_reason: None,
    };
    match existing {
        Some(id) => {
            let id: AssignmentId = id.parse()?;
            repo::update(conn, id, &data)?;
            Ok(id)
        }
        None => {
            let id = AssignmentId::from_parts(now(), random_u128());
            repo::insert(conn, id, &data)?;
            Ok(id)
        }
    }
}

fn code_name(conn: &Connection, agent: AgentId) -> Result<String> {
    Ok(repo::get::<Agent>(conn, agent)?
        .ok_or_else(|| anyhow!("no agent {agent}"))?
        .data
        .code_name
        .to_string())
}

/// The assignment role that does work items of `kind`.
pub(crate) const fn role_for(kind: WorkItemKind) -> AssignmentRole {
    match kind {
        WorkItemKind::Test => AssignmentRole::Tester,
        WorkItemKind::Review => AssignmentRole::Reviewer,
        WorkItemKind::Implement | WorkItemKind::Fix | WorkItemKind::Verify => {
            AssignmentRole::Developer
        }
    }
}

/// Fills every task workspace of `t` with the agents its work needs, a lead, and an
/// assignment for each unassigned work item.
#[expect(
    clippy::too_many_lines,
    reason = "one pass over each workspace, in order"
)]
fn auto_assign(conn: &Connection, t: &Planned, task: &Task) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    let mut load = load(conn)?;
    let tws: Vec<(String, String, String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT tw.id, w.id, w.name, w.short_code || ' ' || w.description
             FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.task_id = ?1 AND tw.status NOT IN ('merged', 'abandoned')
             ORDER BY tw.rowid",
        )?;
        stmt.query_map([t.id.to_string()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let mut first_lead = None;
    for (tw_text, ws_id, ws_name, ws_text) in tws {
        let tw: TaskWorkspaceId = tw_text.parse()?;
        let (item_ids, items): (Vec<_>, Vec<WorkItem>) =
            repo::list_by::<WorkItem>(conn, "task_workspace_id", &tw)?
                .into_iter()
                .map(|r| (r.id, r.data))
                .unzip();
        let text = ranking::words(&format!(
            "{ws_name} {ws_text} {} {} {} {}",
            task.title,
            task.goal.as_deref().unwrap_or_default(),
            task.scope.as_deref().unwrap_or_default(),
            items
                .iter()
                .map(|i| i.title.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        ));
        let mut needed = vec![AssignmentRole::Developer];
        for role in [AssignmentRole::Tester, AssignmentRole::Reviewer] {
            if items.iter().any(|i| role_for(i.kind) == role) {
                needed.push(role);
            }
        }
        let mut open = open_assignments(conn, &tw_text)?;
        for role in needed {
            if open.iter().any(|o| o.role == role) {
                continue;
            }
            let prole: ProjectRole = role.as_str().parse()?;
            let arole: AgentRole = role.as_str().parse()?;
            let cands: Vec<Candidate> = candidates(conn, t.project, Some(&ws_id), prole, &load)?
                .into_iter()
                .filter(|c| !open.iter().any(|o| o.agent == c.agent))
                .collect();
            let Some(best) = ranking::rank(&cands, Some(arole), &text).into_iter().next() else {
                warn!(task = %t.key, workspace = %ws_name, %role, "no agent with room to assign");
                continue;
            };
            let id = assign(conn, tw, best.agent, role, false)?;
            *load.entry(best.agent).or_default() += 1;
            let rank = repo::get::<Agent>(conn, best.agent)?.map_or(0, |a| a.data.rank);
            open.push(Open {
                id,
                agent: best.agent,
                role,
                is_lead: false,
                rank,
            });
            changes.push(t.change(
                "task.agent_assigned",
                json!({ "agent": code_name(conn, best.agent)?, "workspace": ws_name,
                        "role": role.to_string(), "lead": false, "by": "tako" }),
            ));
        }
        // The lead: the lead role default (assigned already, else with room), else the most
        // senior agent assigned here.
        if !open.iter().any(|o| o.is_lead) && !open.is_empty() {
            let mut defaults = candidates(conn, t.project, Some(&ws_id), ProjectRole::Lead, &load)?;
            defaults.retain(|c| c.default_sort.is_some());
            defaults.sort_by_key(|c| c.default_sort);
            let lead = if let Some(i) = defaults
                .iter()
                .find_map(|d| open.iter().position(|o| o.agent == d.agent))
            {
                Some(i)
            } else if let Some(best) = ranking::rank(&defaults, None, &text).into_iter().next() {
                let id = assign(conn, tw, best.agent, AssignmentRole::Lead, false)?;
                *load.entry(best.agent).or_default() += 1;
                let rank = repo::get::<Agent>(conn, best.agent)?.map_or(0, |a| a.data.rank);
                open.push(Open {
                    id,
                    agent: best.agent,
                    role: AssignmentRole::Lead,
                    is_lead: false,
                    rank,
                });
                Some(open.len() - 1)
            } else {
                let ranks: Vec<(AgentId, i64)> = open.iter().map(|o| (o.agent, o.rank)).collect();
                ranking::senior(&ranks).and_then(|a| open.iter().position(|o| o.agent == a))
            };
            if let Some(i) = lead {
                let mut row = repo::get::<Assignment>(conn, open[i].id)?
                    .ok_or_else(|| anyhow!("no assignment {}", open[i].id))?;
                row.data.is_lead = true;
                repo::update(conn, open[i].id, &row.data)?;
                open[i].is_lead = true;
                changes.push(t.change(
                    "task.lead_chosen",
                    json!({ "agent": code_name(conn, open[i].agent)?, "workspace": ws_name }),
                ));
            }
        }
        if first_lead.is_none() {
            first_lead = open.iter().find(|o| o.is_lead).map(|o| o.agent);
        }
        // Work items nobody holds go to the matching role, else the lead.
        for (item, id) in items.iter().zip(item_ids) {
            if item.assignment_id.is_some() || item.status != WorkItemStatus::Todo {
                continue;
            }
            let want = role_for(item.kind);
            let Some(holder) = open
                .iter()
                .find(|o| o.role == want)
                .or_else(|| open.iter().find(|o| o.is_lead))
            else {
                continue;
            };
            let mut row = item.clone();
            row.assignment_id = Some(holder.id);
            repo::update(conn, id, &row)?;
        }
    }
    if task.lead_agent_id.is_none()
        && let Some(lead) = first_lead
    {
        let mut row = repo::get::<Task>(conn, t.id)?.ok_or_else(|| anyhow!("no task"))?;
        row.data.lead_agent_id = Some(lead);
        repo::update(conn, t.id, &row.data)?;
    }
    Ok(changes)
}

/// Tako's own plan approval for `t`, asked in the last planner's name, listing who does what.
fn open_plan_approval(conn: &Connection, t: &Planned, task: &Task, since: i64) -> Result<Change> {
    let planner = planning_sessions(conn, t.id, since)?
        .into_iter()
        .rev()
        .find(|(_, s)| *s == SessionStatus::Completed)
        .map(|(a, _)| a);
    let mut lines = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT w.name, a.code_name, twa.role, twa.is_lead FROM task_workspace_agent twa
         JOIN task_workspace tw ON tw.id = twa.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id JOIN agent a ON a.id = twa.agent_id
         WHERE tw.task_id = ?1 AND twa.unassigned_at IS NULL ORDER BY tw.rowid, twa.rowid",
    )?;
    let rows = stmt
        .query_map([t.id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (ws, agent, role, lead) in rows {
        let lead = if lead { ", lead" } else { "" };
        lines.push(format!("{ws}: {agent} ({role}{lead})"));
    }
    let items: Vec<(String, String)> = conn
        .prepare("SELECT kind, title FROM work_item WHERE task_id = ?1 ORDER BY rowid")?
        .query_map([t.id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (kind, title) in items {
        lines.push(format!("- {kind}: {title}"));
    }
    let id = ApprovalId::from_parts(now(), random_u128());
    repo::insert(
        conn,
        id,
        &Approval {
            project_id: t.project,
            task_id: Some(t.id),
            requested_by_agent_id: planner,
            approval_type: ApprovalType::Plan,
            title: format!("Plan for {}: {}", t.key, task.title),
            body: Some(lines.join("\n")),
            options_json: None,
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: None,
        },
    )?;
    Ok(Change {
        project_id: Some(t.project),
        entity_type: EntityType::Approval,
        entity_id: id.to_string(),
        action: "approval.created",
        data: Some(json!({ "type": ApprovalType::Plan.to_string(), "by": "tako" })),
    })
}

/// One session to start.
struct Launch {
    assignment: AssignmentId,
    agent: AgentId,
    tw: TaskWorkspaceId,
    handle: String,
    mode: WorktreeMode,
    path: String,
    branch: String,
}

/// The checkouts for every open assignment of `t` that has no session yet: rows are read, then
/// the task branch and worktrees are made outside the database lock.
fn launches(registry: &Arc<Registry>, layout: &Layout, t: &Planned) -> Result<Vec<Launch>> {
    struct Row {
        assignment: AssignmentId,
        agent: AgentId,
        code: String,
        mode: Option<WorktreeMode>,
        tw: TaskWorkspaceId,
        tw_row: TaskWorkspace,
        repo: String,
        short: String,
    }
    let rows: Vec<Row> = {
        let conn = command::lock(registry.db());
        let mut stmt = conn.prepare(
            "SELECT twa.id, twa.agent_id, a.code_name, twa.worktree_mode, tw.id, w.path,
                    w.short_code
             FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id
             JOIN workspace w ON w.id = tw.workspace_id JOIN agent a ON a.id = twa.agent_id
             WHERE tw.task_id = ?1 AND twa.unassigned_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM agent_session s
                               WHERE s.assignment_id = twa.id AND s.closed_at IS NULL)
             ORDER BY tw.rowid, twa.is_lead DESC, twa.rowid",
        )?;
        let raw = stmt
            .query_map([t.id.to_string()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut rows = Vec::new();
        for (a, agent, code, mode, tw, path, short) in raw {
            let tw: TaskWorkspaceId = tw.parse()?;
            rows.push(Row {
                assignment: a.parse()?,
                agent: agent.parse()?,
                code,
                mode: mode.map(|m| m.parse()).transpose()?,
                tw,
                tw_row: repo::get::<TaskWorkspace>(&conn, tw)?
                    .ok_or_else(|| anyhow!("no task workspace {tw}"))?
                    .data,
                repo: path,
                short,
            });
        }
        rows
    };
    // Git, outside the database lock.
    let mut launches = Vec::new();
    for r in &rows {
        let repo = Path::new(&r.repo);
        tako_git::branch::create(repo, &r.tw_row.branch, &r.tw_row.base_commit)?;
        let mode = r.mode.unwrap_or(r.tw_row.worktree_mode);
        let checkout = worktree::prepare(
            layout,
            TaskRepo {
                repo,
                workspace: &r.short,
                key: &t.key,
                task_branch: &r.tw_row.branch,
            },
            mode,
            &r.code,
        )?;
        launches.push(Launch {
            assignment: r.assignment,
            agent: r.agent,
            tw: r.tw,
            handle: format!("{}@{}.{}", r.code, t.key, r.short),
            mode,
            path: checkout.path.display().to_string(),
            branch: checkout.branch,
        });
    }
    Ok(launches)
}

/// Creates the branch and worktrees, moves the task to `in_progress` and starts a session for
/// each open assignment that has none.
fn start(registry: &Arc<Registry>, layout: &Layout, t: &Planned) -> Result<()> {
    let launches = launches(registry, layout, t)?;
    let started = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let mut task = repo::get::<Task>(c, t.id)?.ok_or_else(|| anyhow!("no task {}", t.key))?;
        if task.data.status != TaskStatus::Planned {
            return Ok((false, Vec::new()));
        }
        let (_, changes) = command::transition_task(c, t.id, TaskEvent::Start, &Guards::default())?;
        task = repo::get::<Task>(c, t.id)?.ok_or_else(|| anyhow!("no task {}", t.key))?;
        task.data.started_at = Some(now());
        repo::update(c, t.id, &task.data)?;
        for l in &launches {
            let mut tw = repo::get::<TaskWorkspace>(c, l.tw)?
                .ok_or_else(|| anyhow!("no task workspace {}", l.tw))?;
            tw.data.status = TaskWorkspaceStatus::Active;
            if l.mode != WorktreeMode::Own {
                tw.data.shared_worktree_path = Some(l.path.clone());
            }
            repo::update(c, l.tw, &tw.data)?;
        }
        Ok((true, changes))
    })?;
    if !started {
        return Ok(());
    }
    info!(task = %t.key, sessions = launches.len(), "task started");
    open(registry, t, launches);
    Ok(())
}

/// Opens a session for every open assignment of the started task `t` that has none (an agent
/// the lead added, or one that took over reassigned work). Returns how many were opened.
///
/// # Errors
///
/// When a row can't be read or the branch or a worktree can't be made.
pub(crate) fn staff(registry: &Arc<Registry>, layout: &Layout, t: &Planned) -> Result<usize> {
    let launches = launches(registry, layout, t)?;
    let n = launches.len();
    if n > 0 {
        info!(task = %t.key, sessions = n, "sessions added");
    }
    open(registry, t, launches);
    Ok(n)
}

fn open(registry: &Arc<Registry>, t: &Planned, launches: Vec<Launch>) {
    for l in launches {
        let new = NewSession {
            assignment_id: Some(l.assignment),
            project_id: t.project,
            agent_id: l.agent,
            task_id: Some(t.id),
            task_workspace_id: Some(l.tw),
            handle: l.handle.clone(),
            worktree_mode: l.mode,
            worktree_path: l.path,
            branch: l.branch,
            cols: COLS,
            rows: ROWS,
            token_hash: String::new(),
        };
        if let Err(e) = registry.open(new) {
            warn!(handle = %l.handle, "starting the session failed: {e:#}");
        }
    }
}

/// The planning prompt for `task`, given to its planner when the task gets a slot.
///
/// # Errors
///
/// When a row can't be read.
pub(crate) fn plan_prompt(conn: &Connection, task: &Record<Task>, agent: &Agent) -> Result<String> {
    let t = &task.data;
    let key = t.key.to_string();
    let workspaces: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT short_code, name, description FROM workspace
             WHERE project_id = ?1 AND status = 'active' ORDER BY rowid",
        )?
        .query_map([t.project_id.to_string()], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let list = workspaces
        .iter()
        .map(|(code, name, desc)| format!("- {code} ({name}): {desc}"))
        .collect::<Vec<_>>()
        .join("\n");
    let auto = setting(conn, t.project_id, "automation.auto_assign")? == Value::Bool(true);
    let assigning = if auto {
        "Tako assigns agents by role and capabilities to whatever you leave open; assign one \
         yourself with `tako assign <agent> --workspace <ws> [--role tester|reviewer] [--lead]` \
         when you know better."
    } else {
        "Automatic assignment is off: assign the agents with `tako assign <agent> --workspace \
         <ws> [--role tester|reviewer] [--lead]`, or leave it to the person."
    };
    let finish = if needs_plan_approval(conn, t)? {
        "Then submit the plan for approval with `tako approval plan \"<one-line summary>\"`."
    } else {
        "Then run `tako done`; the agents start right away."
    };
    Ok(format!(
        "PLAN {key}: {title}\n\
         You are {name}, the planner. {key} has a free slot; split it into work.\n\n\
         Goal:\n{goal}\n\nAcceptance criteria:\n{criteria}\n\n\
         Workspaces:\n{list}\n\n\
         Add each workspace it touches with `tako task workspace add <ws>` (if it isn't there \
         yet), then the work items with `tako work add \"<title>\" --workspace <ws> \
         [--kind test|review] [--after wN]`. {assigning} {finish}",
        title = t.title,
        name = agent.name,
        goal = t.goal.as_deref().unwrap_or_default(),
        criteria = t.acceptance_criteria.as_deref().unwrap_or_default(),
    ))
}
