//! Step 10.8, the intake service for workflow-engine tasks (legacy tasks keep
//! [`super::intake`]'s planner flow).
//!
//! The project's planner gets a structured intake prompt ([`prompt`]): the task text, the task
//! type registry, the workspaces with their descriptions, the agents, the task's source and the
//! JSON it must answer with. It answers with `tako intake submit` ([`submit`]): the proposal is
//! checked, each field is recorded as an `intake_decision` (decided by the agent, with its reason and
//! confidence), the task gets its type, priority, criteria, workspaces (workflow and stage agents
//! per workspace, workspace order) and task dependencies, and it is routed: open questions or a
//! confidence under [`CONFIDENT`] go to Backlog (Needs answer when there are questions); a source
//! whose policies say `auto_approve` sends it to Ready; otherwise it stays in Inbox for you.

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{
    AssignmentId, IntakeDecisionId, SessionId, TaskDependencyId, TaskId, TaskTypeId,
    TaskWorkspaceId,
};
use tako_core::machine::lifecycle::LifecycleEvent;
use tako_core::status::{
    AssignmentRole, DecisionMaker, EntityType, LifecycleState, TaskWorkspaceStatus,
    TransitionActor, WorktreeMode,
};
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Task, TaskWorkspace};
use tako_db::repo::task_flow::{self, IntakeDecision};
use tako_db::repo::{self, Record};
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::work::{IntakeOutcome, IntakeProposal};

use super::intake::is_intake;
use super::parent::move_task;
use crate::command::Change;
use crate::lifecycle::random_u128;

/// Below this confidence a proposal goes to Backlog for review.
pub(crate) const CONFIDENT: u8 = 60;

fn bad(message: impl Into<String>) -> anyhow::Error {
    ErrorObject::new(ErrorCode::InvalidParams, message.into()).into()
}

fn rows(c: &Connection, sql: &str, p: impl rusqlite::Params) -> Result<Vec<Vec<String>>> {
    let mut stmt = c.prepare(sql)?;
    let n = stmt.column_count();
    let out = stmt
        .query_map(p, |r| {
            (0..n)
                .map(|i| r.get::<_, Option<String>>(i).map(Option::unwrap_or_default))
                .collect()
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(out)
}

/// The structured intake prompt for a workflow-engine task.
///
/// # Errors
///
/// A database error.
pub(crate) fn prompt(c: &Connection, task: &Record<Task>, agent: &str) -> Result<String> {
    let t = &task.data;
    let project = t.project_id.to_string();
    let types = rows(
        c,
        "SELECT code, name, description FROM task_type
         WHERE project_id = ?1 OR (project_id IS NULL AND code NOT IN
               (SELECT code FROM task_type WHERE project_id = ?1))
         ORDER BY code",
        [&project],
    )?;
    let workspaces = rows(
        c,
        "SELECT short_code, name, description FROM workspace
         WHERE project_id = ?1 AND status = 'active' ORDER BY rowid",
        [&project],
    )?;
    let agents = rows(
        c,
        "SELECT code_name, role, ifnull(title, '') FROM agent WHERE status = 'active'
         ORDER BY rank, rowid",
        [],
    )?;
    let workflows = rows(
        c,
        "SELECT name FROM workflow_definition WHERE current_version_id IS NOT NULL
           AND (scope = 'global' OR (scope = 'project' AND scope_id = ?1)) ORDER BY name",
        [&project],
    )?;
    let source = c
        .query_row(
            "SELECT s.kind, s.name FROM task_source s JOIN task t ON t.source_id = s.id
             WHERE t.id = ?1",
            [task.id.to_string()],
            |r| {
                Ok(format!(
                    "{} ({})",
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(0)?
                ))
            },
        )
        .optional()?
        .unwrap_or_else(|| "manual".to_owned());
    let list = |rows: &[Vec<String>]| {
        rows.iter()
            .map(|r| format!("- {}", r.join(": ")))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let text = [
        Some(t.title.as_str()),
        t.goal.as_deref(),
        t.description.as_deref(),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.trim().is_empty())
    .collect::<Vec<_>>()
    .join("\n\n");
    Ok(format!(
        "You are {agent}, running intake for {key} (source: {source}).\n\n\
         The task:\n{text}\n\n\
         Task types (code: name: description):\n{types}\n\n\
         Workspaces (short code: name: what it holds):\n{workspaces}\n\n\
         Agents (code name: role: title):\n{agents}\n\n\
         Workflows you may name (otherwise each workspace inherits its default):\n{workflows}\n\n\
         Decide the task type, the workspaces it really touches (only those) with a reason \
         each, acceptance criteria, priority (0 urgent to 4 low), the tasks it waits for, any \
         questions only a person can answer, and your confidence (0 to 100). For each \
         workspace you may name a workflow, agents by role (developer, tester, reviewer, lead) \
         and another picked workspace it waits for.\n\n\
         Answer with one JSON object on stdin to `tako intake submit -`, then run `tako done`:\n\
         {{\"type\": \"feature\", \"type_reason\": \"...\", \"workspaces\": [{{\"workspace\": \
         \"be\", \"reason\": \"...\", \"workflow\": null, \"agents\": {{\"developer\": \
         \"nova\"}}, \"depends_on\": null}}], \"acceptance_criteria\": [\"...\"], \"priority\": \
         2, \"depends_on\": [], \"open_questions\": [], \"confidence\": 80}}\n",
        key = t.key,
        types = list(&types),
        workspaces = list(&workspaces),
        agents = list(&agents),
        workflows = list(&workflows),
    ))
}

/// The task an intake session works on, checked to be a workflow task still in intake.
fn intake_task(c: &Connection, session: SessionId) -> Result<Record<Task>> {
    let s =
        repo::get::<AgentSession>(c, session)?.ok_or_else(|| anyhow!("no session {session}"))?;
    if !is_intake(c, &s)? {
        return Err(bad("only the task's intake session can submit intake"));
    }
    let id = s
        .data
        .task_id
        .ok_or_else(|| bad("this session has no task"))?;
    let task = repo::get::<Task>(c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
    let (engine, state): (String, String) = c.query_row(
        "SELECT engine, lifecycle_state FROM task WHERE id = ?1",
        [id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    if engine != "workflow" {
        return Err(bad(format!(
            "{} isn't on the workflow engine; use tako task update",
            task.data.key
        )));
    }
    if !matches!(state.as_str(), "inbox" | "backlog") {
        return Err(bad(format!("{} is past intake ({state})", task.data.key)));
    }
    Ok(task)
}

/// The workspaces a proposal adds to its task, with their repo path and default branch, so the
/// caller can resolve their heads off the lock.
///
/// # Errors
///
/// When the session can't submit, or a workspace is unknown.
pub(crate) fn new_workspaces(
    c: &Connection,
    session: SessionId,
    p: &IntakeProposal,
) -> Result<Vec<(String, String, String)>> {
    let task = intake_task(c, session)?;
    let mut out = Vec::new();
    for w in &p.workspaces {
        let row: Option<(String, String, bool)> = c
            .query_row(
                "SELECT w.path, w.default_branch,
                        EXISTS (SELECT 1 FROM task_workspace tw
                                WHERE tw.task_id = ?3 AND tw.workspace_id = w.id)
                 FROM workspace w WHERE w.project_id = ?1 AND w.short_code = ?2
                   AND w.status = 'active'",
                params![
                    task.data.project_id.to_string(),
                    w.workspace,
                    task.id.to_string()
                ],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match row {
            None => {
                return Err(bad(format!(
                    "no workspace {:?} in this project",
                    w.workspace
                )));
            }
            Some((_, _, true)) => {}
            Some((path, branch, false)) => out.push((w.workspace.clone(), path, branch)),
        }
    }
    Ok(out)
}

struct Decide<'a> {
    c: &'a Connection,
    task: TaskId,
    confidence: u32,
}

impl Decide<'_> {
    fn record(
        &self,
        tw: Option<TaskWorkspaceId>,
        field: &str,
        value: &Value,
        reason: Option<&str>,
        at: UnixMs,
    ) -> Result<()> {
        repo::insert(
            self.c,
            IntakeDecisionId::from_parts(at, random_u128()),
            &IntakeDecision {
                task_id: self.task,
                task_workspace_id: tw,
                field: field.to_owned(),
                value_json: value.to_string(),
                reason: reason.filter(|r| !r.trim().is_empty()).map(str::to_owned),
                confidence: Some(self.confidence),
                decided_by: DecisionMaker::Agent,
                overrides_id: None,
            },
        )?;
        Ok(())
    }
}

/// `tako intake submit` from `session`: checks, records and routes the proposal (see the module
/// docs). `bases` holds the head commit of each workspace the proposal adds, by short code.
///
/// # Errors
///
/// When the session can't submit or the proposal names something that doesn't exist.
#[allow(clippy::too_many_lines)]
pub(crate) fn submit(
    c: &Connection,
    session: SessionId,
    p: &IntakeProposal,
    bases: &HashMap<String, String>,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let mut task = intake_task(c, session)?;
    let project = task.data.project_id;
    if p.workspaces.is_empty() {
        return Err(bad("pick at least one workspace"));
    }
    if p.confidence > 100 {
        return Err(bad("confidence runs from 0 to 100"));
    }
    if p.priority.is_some_and(|n| n > 4) {
        return Err(bad("priority runs from 0 (urgent) to 4"));
    }
    let picked: Vec<&str> = p.workspaces.iter().map(|w| w.workspace.as_str()).collect();
    let type_id: TaskTypeId = c
        .query_row(
            "SELECT id FROM task_type WHERE code = ?1 AND (project_id = ?2 OR project_id IS NULL)
             ORDER BY project_id IS NULL LIMIT 1",
            params![p.task_type, project.to_string()],
            |r| r.get::<_, String>(0),
        )
        .optional()?
        .ok_or_else(|| bad(format!("no task type {:?}", p.task_type)))?
        .parse()?;
    let d = Decide {
        c,
        task: task.id,
        confidence: u32::from(p.confidence),
    };
    let mut changes = Vec::new();

    // The task itself.
    if let Some(n) = p.priority {
        task.data.priority = u32::from(n);
    }
    if !p.acceptance_criteria.is_empty() {
        task.data.acceptance_criteria = Some(
            p.acceptance_criteria
                .iter()
                .map(|a| format!("- {a}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    repo::update(c, task.id, &task.data)?;
    let mut flow = task_flow::flow(c, task.id)?.ok_or_else(|| anyhow!("no task {}", task.id))?;
    flow.task_type_id = Some(type_id);
    task_flow::set_flow(c, task.id, &flow)?;
    d.record(
        None,
        "type",
        &json!(p.task_type),
        Some(p.type_reason.as_str()),
        at,
    )?;
    if let Some(n) = p.priority {
        d.record(None, "priority", &json!(n), None, at)?;
    }
    if !p.acceptance_criteria.is_empty() {
        d.record(
            None,
            "acceptance_criteria",
            &json!(p.acceptance_criteria),
            None,
            at,
        )?;
    }

    // Workspaces, their workflow and agents.
    let mut tws: HashMap<&str, TaskWorkspaceId> = HashMap::new();
    for w in &p.workspaces {
        let (ws_id, existing): (String, Option<String>) = c
            .query_row(
                "SELECT w.id, (SELECT tw.id FROM task_workspace tw
                               WHERE tw.task_id = ?3 AND tw.workspace_id = w.id)
                 FROM workspace w WHERE w.project_id = ?1 AND w.short_code = ?2
                   AND w.status = 'active'",
                params![project.to_string(), w.workspace, task.id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| bad(format!("no workspace {:?} in this project", w.workspace)))?;
        let tw = match existing {
            Some(id) => id.parse()?,
            None => {
                let base = bases
                    .get(&w.workspace)
                    .ok_or_else(|| anyhow!("no head for workspace {}", w.workspace))?;
                let id = TaskWorkspaceId::from_parts(at, random_u128());
                repo::insert(
                    c,
                    id,
                    &TaskWorkspace {
                        task_id: task.id,
                        workspace_id: ws_id.parse()?,
                        branch: task.data.branch_name.clone(),
                        base_commit: base.clone(),
                        worktree_mode: WorktreeMode::Shared,
                        shared_worktree_path: None,
                        status: TaskWorkspaceStatus::Pending,
                        merged_at: None,
                        merge_commit: None,
                    },
                )?;
                changes.push(Change {
                    project_id: Some(project),
                    entity_type: EntityType::Task,
                    entity_id: task.id.to_string(),
                    action: "task.workspace_added",
                    data: Some(json!({ "key": task.data.key.to_string(), "workspace": w.workspace, "by": "intake" })),
                });
                id
            }
        };
        c.execute(
            "UPDATE task_workspace SET recommended_by = 'ai' WHERE id = ?1",
            [tw.to_string()],
        )?;
        d.record(
            Some(tw),
            "workspace",
            &json!(w.workspace),
            Some(w.reason.as_str()),
            at,
        )?;
        if let Some(name) = &w.workflow {
            let def: String = c
                .query_row(
                    "SELECT id FROM workflow_definition WHERE name = ?1
                       AND current_version_id IS NOT NULL
                       AND (scope = 'global' OR (scope = 'project' AND scope_id = ?2))
                     ORDER BY scope = 'global' LIMIT 1",
                    params![name, project.to_string()],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| bad(format!("no workflow {name:?}")))?;
            c.execute(
                "UPDATE task_workspace SET workflow_override_id = ?2 WHERE id = ?1",
                params![tw.to_string(), def],
            )?;
            d.record(Some(tw), "workflow", &json!(name), None, at)?;
        }
        let has_lead = w.agents.contains_key("lead");
        let mut lead_set = false;
        for (role, code) in &w.agents {
            let role: AssignmentRole = role
                .parse()
                .map_err(|_| bad(format!("no agent role {role:?}")))?;
            let agent: String = c
                .query_row(
                    "SELECT id FROM agent WHERE code_name = ?1 AND status = 'active'",
                    [code],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| bad(format!("no active agent {code:?}")))?;
            let lead = role == AssignmentRole::Lead
                || (!has_lead && !lead_set && role == AssignmentRole::Developer);
            lead_set |= lead;
            c.execute(
                "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (task_workspace_id, agent_id) DO NOTHING",
                params![
                    AssignmentId::from_parts(at, random_u128()).to_string(),
                    tw.to_string(),
                    agent,
                    role.as_str(),
                    lead
                ],
            )?;
            d.record(
                Some(tw),
                "agent",
                &json!({ "role": role.as_str(), "agent": code }),
                None,
                at,
            )?;
        }
        tws.insert(w.workspace.as_str(), tw);
    }
    for w in &p.workspaces {
        if let Some(dep) = &w.depends_on {
            if !picked.contains(&dep.as_str()) || dep == &w.workspace {
                return Err(bad(format!(
                    "{} can only wait for another picked workspace, not {dep:?}",
                    w.workspace
                )));
            }
            c.execute(
                "UPDATE task_workspace SET depends_on_task_workspace_id = ?2 WHERE id = ?1",
                params![
                    tws[w.workspace.as_str()].to_string(),
                    tws[dep.as_str()].to_string()
                ],
            )?;
            d.record(
                Some(tws[w.workspace.as_str()]),
                "depends_on",
                &json!(dep),
                None,
                at,
            )?;
        }
    }

    // Task dependencies.
    for key in &p.depends_on {
        let dep: String = c
            .query_row(
                "SELECT id FROM task WHERE key = ?1 AND project_id = ?2",
                params![key, project.to_string()],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| bad(format!("no task {key} in this project")))?;
        let dep: TaskId = dep.parse()?;
        if dep == task.id {
            return Err(bad("a task can't wait for itself"));
        }
        let exists: bool = c.query_row(
            "SELECT EXISTS (SELECT 1 FROM task_dependency WHERE task_id = ?1
                            AND depends_on_task_id = ?2)",
            params![task.id.to_string(), dep.to_string()],
            |r| r.get(0),
        )?;
        if !exists {
            repo::task::add_dependency(
                c,
                TaskDependencyId::from_parts(at, random_u128()),
                task.id,
                dep,
            )?;
        }
    }
    if !p.depends_on.is_empty() {
        d.record(None, "depends_on", &json!(p.depends_on), None, at)?;
    }
    if !p.open_questions.is_empty() {
        d.record(None, "open_questions", &json!(p.open_questions), None, at)?;
    }

    // Routing.
    let auto_approve: bool = c
        .query_row(
            "SELECT ifnull(json_extract(s.policies_json, '$.auto_approve'), 0)
             FROM task_source s JOIN task t ON t.source_id = s.id WHERE t.id = ?1",
            [task.id.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false);
    let review = !p.open_questions.is_empty() || p.confidence < CONFIDENT;
    let event = if review {
        Some(LifecycleEvent::Triage)
    } else if auto_approve {
        Some(LifecycleEvent::Approve)
    } else {
        None
    };
    let why = if p.open_questions.is_empty() {
        format!("intake confidence {}", p.confidence)
    } else {
        match p.open_questions.len() {
            1 => "1 open question".to_owned(),
            n => format!("{n} open questions"),
        }
    };
    if let Some(event) = event
        && let Some(change) = move_task(c, task.id, event, TransitionActor::Rule, &why, at)?
    {
        changes.push(change);
    }
    let mut flow = task_flow::flow(c, task.id)?.ok_or_else(|| anyhow!("no task {}", task.id))?;
    if !p.open_questions.is_empty() && !flow.needs_answer {
        flow.needs_answer = true;
        task_flow::set_flow(c, task.id, &flow)?;
    }
    let route = match flow.lifecycle_state {
        LifecycleState::Ready => "ready",
        LifecycleState::Backlog => "backlog",
        _ => "inbox",
    };
    let mut workspaces: Vec<String> = picked.iter().map(|s| (*s).to_owned()).collect();
    workspaces.sort();
    let outcome = IntakeOutcome {
        task: task.data.key.to_string(),
        route: route.to_owned(),
        workspaces,
    };
    changes.push(Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.id.to_string(),
        action: "intake.submitted",
        data: Some(json!({ "route": route, "type": p.task_type, "confidence": p.confidence })),
    });
    Ok((serde_json::to_value(outcome)?, changes))
}
