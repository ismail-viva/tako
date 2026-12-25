//! What the agent that writes a task is asked and what it answers.
//!
//! It gets a structured prompt ([`prompt`]): what you wrote, the task as it stands, the task
//! types, workspaces, agents and workflows to pick from and the JSON to answer with. In mode
//! `goal` it clarifies the goal with you first ([`CLARIFY`]). It answers with `tako intake
//! submit` ([`submit`]): the proposal is
//! checked, each field is recorded as an `intake_decision` (decided by the agent, with its reason and
//! confidence), the task gets its text, type, priority, criteria, workspaces (workflow and stage agents
//! per workspace, workspace order) and task dependencies, and it is routed: it goes to Ready by
//! itself, unless it has open questions, it came from outside through a source you don't trust
//! (`auto_approve` in its policies, `automation.review_outside`), or its autonomy asks at every
//! step. Then it stays where it is and an approval asks you ([`super::asks::task`]).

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
    DecisionMaker, EntityType, LifecycleState, TaskCreateMode, TaskWorkspaceStatus,
    TransitionActor, WorktreeMode,
};
use tako_db::repo::agent::Agent;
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

/// The prompt a session that writes `task` starts with ([`prompt_with`]), with the note of your
/// last request for a rewrite.
///
/// # Errors
///
/// A database error.
pub(crate) fn prompt(c: &Connection, task: &Record<Task>, agent: &Agent) -> Result<String> {
    let note: Option<String> = c
        .query_row(
            "SELECT data_json ->> '$.note' FROM activity_log WHERE entity_type = 'task'
               AND entity_id = ?1 AND action = 'task.rewrite_requested'
             ORDER BY seq DESC LIMIT 1",
            [task.id.to_string()],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    prompt_with(c, task, agent, note.as_deref())
}

/// What the Analyst does before it writes: the method of the `grill-with-docs` skill, run as
/// that skill where the agent's CLI has it.
const CLARIFY: &str = "# Clarify the goal first
Use the `grill-with-docs` skill on this goal before you write anything. If your CLI doesn't have \
it, work the same way by hand:
- Read the code, the docs, `GLOSSARY.md` or `CONTEXT.md` and the decisions in `docs/adr` first. \
Answer from them whatever they can answer, and never ask the user about it.
- Then question the user, round by round, until you both mean the same thing: scope, behaviour, \
edge cases, what must not change. Start with what decides the most. Give your recommended answer \
with every question.
- Hold their words against the project's own terms and decisions. Say so when they clash, and \
settle one word for one thing.
Two things differ here, whichever way you work:
- Nobody watches this terminal. Send each round with `tako approval clarify \"...\"` (add \
`--options \"a,b\"` when the choices are few), then stop. The answer is typed here as a message.
- Don't change files. Put new terms, and decisions worth an ADR, in the description under \
\"Terms and decisions\", so the build records them with the change.
When another answer wouldn't change the task, write it.
";

/// The structured prompt for writing `task`: what you wrote, where the task stands, what the
/// project has to pick from and the JSON to answer with. In mode `goal` the agent clarifies the
/// goal with you first. `note` is what you asked to change.
///
/// # Errors
///
/// A database error.
pub(crate) fn prompt_with(
    c: &Connection,
    task: &Record<Task>,
    agent: &Agent,
    note: Option<&str>,
) -> Result<String> {
    let t = &task.data;
    let project = t.project_id.to_string();
    let types = rows(
        c,
        "SELECT code, name, description FROM task_type
         WHERE archived_at IS NULL AND (project_id = ?1 OR (project_id IS NULL AND code NOT IN
               (SELECT code FROM task_type WHERE project_id = ?1)))
         ORDER BY code",
        [&project],
    )?;
    let workspaces = rows(
        c,
        "SELECT short_code, name, path, description FROM workspace
         WHERE project_id = ?1 AND status = 'active' ORDER BY rowid",
        [&project],
    )?;
    let agents = rows(
        c,
        "SELECT code_name, CASE role WHEN 'planner' THEN 'lead' ELSE role END, ifnull(title, '')
         FROM agent WHERE status = 'active' AND ifnull(builtin, '') NOT IN ('writer', 'analyst')
         ORDER BY rank, rowid",
        [],
    )?;
    let workflows = rows(
        c,
        "SELECT name, description FROM workflow_definition WHERE current_version_id IS NOT NULL
           AND archived_at IS NULL
           AND (scope = 'global' OR (scope = 'project' AND scope_id = ?1)) ORDER BY name",
        [&project],
    )?;
    let (source, mode): (Option<String>, String) = c.query_row(
        "SELECT s.name || ' (' || s.kind || ')', t.create_mode FROM task t
         LEFT JOIN task_source s ON s.id = t.source_id WHERE t.id = ?1",
        [task.id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    // Words from an issue or a message aren't the user's, and the prompt says so.
    let outside = super::brief::outside(c, task.id)?;
    let (name, about): (String, Option<String>) = c.query_row(
        "SELECT name, description FROM project WHERE id = ?1",
        [&project],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let list = |rows: &[Vec<String>]| {
        rows.iter()
            .map(|r| {
                let parts: Vec<&str> = r
                    .iter()
                    .map(|p| p.trim())
                    .filter(|p| !p.is_empty())
                    .collect();
                format!("- {}", parts.join(": "))
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let key = &t.key;
    let mut out = format!(
        "You are {}, writing {key} for {name}. Other agents will build it from what you write, \
         without asking anyone, so it has to be complete.\n",
        agent.name
    );
    let mut part = |heading: &str, text: &str| {
        if !text.trim().is_empty() {
            out.push_str(&format!("\n# {heading}\n{}\n", text.trim()));
        }
    };
    part(
        "Your rules",
        agent.instructions.as_deref().unwrap_or_default(),
    );
    // Once written, the task's fields are the writer's; the words you typed are kept apart.
    match request(c, task.id)? {
        Some(words) => {
            match &outside {
                Some(who) => part("What it was first asked for", &format!("{who}\n\n{words}")),
                None => part("What the user first wrote", &words),
            }
            part(
                "The task as it stands",
                &super::brief::task_text(c, task.id)?,
            );
            part("How it is set up", &setup_text(c, task.id)?);
            part(
                "What the user wants now",
                note.unwrap_or(
                    "Go over the whole task again: make it clearer, fill what is missing and \
                     correct what no longer matches the code. Keep what is right.",
                ),
            );
        }
        None => {
            let words = t.goal.as_deref().unwrap_or(&t.title);
            match &outside {
                Some(who) => part("What it asks for", &format!("{who}\n\n{words}")),
                None => part("What the user wrote", words),
            }
            part("How it is set up", &setup_text(c, task.id)?);
            part("What the user added", note.unwrap_or_default());
        }
    }
    if let Some(source) = source {
        part("Where it came from", &source);
    }
    part("About the project", about.as_deref().unwrap_or_default());
    part("Task types (code: name: use)", &list(&types));
    part(
        "Workspaces (short code: name: folder: what it holds)",
        &list(&workspaces),
    );
    part("Agents (code name: role: title)", &list(&agents));
    part("Workflows (name: use)", &list(&workflows));
    if mode == TaskCreateMode::Goal.as_str() {
        out.push('\n');
        out.push_str(CLARIFY);
    }
    out.push_str(
        "\n# What to write\n\
         - title: one line that says what will be different.\n\
         - description: what it is about and why, with the files, screens or behaviour it \
         touches. Someone new to the project should understand it.\n\
         - goals: what it should achieve, in the user's terms.\n\
         - acceptance_criteria: checks with a yes or no answer that prove each goal.\n\
         - definition_of_done: what must also hold before it counts as done (tests, docs, no \
         regressions).\n\
         - type, priority (0 urgent to 4 low), and the tasks it waits for, if any. Judge them \
         from what the user wrote and the code; what the user set themselves is kept.\n\
         - workspaces: only those it changes, each with a reason. Name the workflow whose use fits the work, or \
         leave it out for the type's own; leave an agent role out to use the project's default agent. Roles: lead, \
         developer, tester, reviewer. Set depends_on when one workspace needs another's work \
         first.\n\
         - open_questions: only what the user alone can answer and the task can't go without. \
         They hold the task back.\n\
         - confidence: 0 to 100.\n\n\
         Look at the code first. Don't change any files.\n\n\
         # How to answer\n\
         Pipe one JSON object to `tako intake submit -`, then run `tako done \"written\"`:\n\
         {\"title\": \"...\", \"description\": \"...\", \"goals\": [\"...\"],\n \
         \"acceptance_criteria\": [\"...\"], \"definition_of_done\": [\"...\"], \
         \"risks\": [],\n \
         \"type\": \"feature\", \"type_reason\": \"...\", \"priority\": 2, \
         \"depends_on\": [],\n \
         \"workspaces\": [{\"workspace\": \"be\", \"reason\": \"...\", \
         \"workflow\": null,\n   \
         \"agents\": {\"developer\": \"nova\"}, \"depends_on\": null}],\n \
         \"open_questions\": [], \"confidence\": 80}\n",
    );
    Ok(out)
}

/// Whether a writer has submitted the task.
///
/// # Errors
///
/// A database error.
pub(crate) fn written(c: &Connection, task: TaskId) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM activity_log WHERE entity_type = 'task' AND entity_id = ?1
                        AND action = 'intake.submitted')",
        [task.to_string()],
        |r| r.get(0),
    )?)
}

/// Whether you set `field` last (on the task, or on `tw`), so the writer must keep it. A reset
/// (null) gives it back.
fn yours(c: &Connection, task: TaskId, tw: Option<TaskWorkspaceId>, field: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT decided_by = 'human' AND value_json <> 'null' FROM intake_decision
         WHERE task_id = ?1 AND task_workspace_id IS ?2 AND field = ?3
         ORDER BY created_at DESC, rowid DESC LIMIT 1",
        params![task.to_string(), tw.map(|t| t.to_string()), field],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(false))
}

/// The words the task was made from, once a writer has replaced them.
///
/// # Errors
///
/// A database error.
pub(crate) fn request(c: &Connection, task: TaskId) -> Result<Option<String>> {
    let json: Option<String> = c
        .query_row(
            "SELECT value_json FROM intake_decision WHERE task_id = ?1 AND field = 'request'
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
            [task.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(json.and_then(|j| serde_json::from_str(&j).ok()))
}

/// The task's workspaces with their workflow, agents and order, one line each.
fn setup_text(c: &Connection, task: TaskId) -> Result<String> {
    let found = rows(
        c,
        "SELECT w.short_code, ifnull(d.name, ''),
           ifnull((SELECT group_concat(twa.role || ' ' || a.code_name, ', ')
                   FROM task_workspace_agent twa JOIN agent a ON a.id = twa.agent_id
                   WHERE twa.task_workspace_id = tw.id AND twa.unassigned_at IS NULL), ''),
           ifnull((SELECT w2.short_code FROM task_workspace o
                   JOIN workspace w2 ON w2.id = o.workspace_id
                   WHERE o.id = tw.depends_on_task_workspace_id), ''),
           ifnull(tw.recommended_by, '')
         FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         LEFT JOIN workflow_definition d ON d.id = tw.workflow_override_id
         WHERE tw.task_id = ?1 ORDER BY tw.rowid",
        [task.to_string()],
    )?;
    Ok(found
        .iter()
        .map(|r| {
            let mut line = format!("- {}", r[0]);
            for (label, value) in [("workflow", &r[1]), ("agents", &r[2]), ("waits for", &r[3])] {
                if !value.is_empty() {
                    line.push_str(&format!(", {label} {value}"));
                }
            }
            if r[4] != "ai" {
                line.push_str(" (the user picked this workspace; keep it)");
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The task an intake session works on, checked to be still in intake.
fn intake_task(c: &Connection, session: SessionId) -> Result<Record<Task>> {
    let s =
        repo::get::<AgentSession>(c, session)?.ok_or_else(|| anyhow!("no session {session}"))?;
    if !is_intake(&s) {
        return Err(bad("only the session that writes the task can submit it"));
    }
    let id = s
        .data
        .task_id
        .ok_or_else(|| bad("this session has no task"))?;
    let task = repo::get::<Task>(c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
    let state: String = c.query_row(
        "SELECT lifecycle_state FROM task WHERE id = ?1",
        [id.to_string()],
        |r| r.get(0),
    )?;
    if !matches!(state.as_str(), "inbox" | "backlog") {
        return Err(bad(format!(
            "{} has started ({state}) and can't be rewritten",
            task.data.key
        )));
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

fn bullets(items: &[String]) -> String {
    items
        .iter()
        .map(|i| format!("- {}", i.trim().trim_start_matches("- ")))
        .collect::<Vec<_>>()
        .join("\n")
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
    let keep_type = yours(c, task.id, None, "type")?;
    let priority = if yours(c, task.id, None, "priority")? {
        None
    } else {
        p.priority
    };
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

    // The task itself. The words it was made from are kept before the first rewrite.
    if request(c, task.id)?.is_none() {
        let words = task
            .data
            .goal
            .clone()
            .unwrap_or_else(|| task.data.title.clone());
        repo::insert(
            c,
            IntakeDecisionId::from_parts(at, random_u128()),
            &IntakeDecision {
                task_id: task.id,
                task_workspace_id: None,
                field: "request".to_owned(),
                value_json: json!(words).to_string(),
                reason: None,
                confidence: None,
                decided_by: DecisionMaker::Human,
                overrides_id: None,
            },
        )?;
    }
    let clean = |t: &Option<String>| {
        t.as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    if let Some(title) = clean(&p.title) {
        task.data.title = title.lines().next().unwrap_or_default().to_owned();
        d.record(None, "title", &json!(task.data.title), None, at)?;
    }
    if let Some(text) = clean(&p.description) {
        task.data.description = Some(text);
    }
    if !p.goals.is_empty() {
        task.data.goal = Some(bullets(&p.goals));
    }
    if !p.definition_of_done.is_empty() {
        task.data.definition_of_done = Some(bullets(&p.definition_of_done));
    }
    if !p.risks.is_empty() {
        task.data.risks = Some(bullets(&p.risks));
    }
    if let Some(n) = priority {
        task.data.priority = u32::from(n);
    }
    if !p.acceptance_criteria.is_empty() {
        task.data.acceptance_criteria = Some(bullets(&p.acceptance_criteria));
    }
    repo::update(c, task.id, &task.data)?;
    let mut flow = task_flow::flow(c, task.id)?.ok_or_else(|| anyhow!("no task {}", task.id))?;
    if !keep_type {
        flow.task_type_id = Some(type_id);
        d.record(
            None,
            "type",
            &json!(p.task_type),
            Some(p.type_reason.as_str()),
            at,
        )?;
    }
    // Its questions are the ones it asks now.
    flow.needs_answer = false;
    task_flow::set_flow(c, task.id, &flow)?;
    if let Some(n) = priority {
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

    // Workspaces, their workflow and agents. An earlier proposal's workspaces that this one
    // leaves out go (yours stay), unless a run already used them.
    let earlier: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT tw.id, w.short_code FROM task_workspace tw
             JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.task_id = ?1 AND tw.recommended_by = 'ai'
               AND NOT EXISTS (SELECT 1 FROM workspace_execution x WHERE x.task_workspace_id = tw.id)
               AND NOT EXISTS (SELECT 1 FROM agent_session s WHERE s.task_workspace_id = tw.id)",
        )?;
        stmt.query_map([task.id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    for (tw, short) in earlier {
        c.execute(
            "UPDATE task_workspace SET depends_on_task_workspace_id = NULL
             WHERE depends_on_task_workspace_id = ?1",
            [&tw],
        )?;
        if !picked.contains(&short.as_str()) {
            c.execute("DELETE FROM task_workspace WHERE id = ?1", [&tw])?;
        }
    }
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
                c.execute(
                    "UPDATE task_workspace SET recommended_by = 'ai' WHERE id = ?1",
                    [id.to_string()],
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
        d.record(
            Some(tw),
            "workspace",
            &json!(w.workspace),
            Some(w.reason.as_str()),
            at,
        )?;
        if let Some(name) = &w.workflow
            && !yours(c, task.id, Some(tw), "workflow")?
        {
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
        for (role, code) in &w.agents {
            let role = crate::orchestrator::team::role(c, role).map_err(|e| bad(e.to_string()))?;
            let agent: String = c
                .query_row(
                    "SELECT id FROM agent WHERE code_name = ?1 AND status = 'active'",
                    [code],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| bad(format!("no active agent {code:?}")))?;
            c.execute(
                "UPDATE task_workspace_agent
                 SET unassigned_at = ?3, unassigned_reason = 'reassigned'
                 WHERE task_workspace_id = ?1 AND role = ?2 AND unassigned_at IS NULL
                   AND agent_id <> ?4",
                params![tw.to_string(), role, at.as_millis(), agent],
            )?;
            // One agent has one role on a workspace: the first it is named for.
            c.execute(
                "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
                 VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (task_workspace_id, agent_id) DO NOTHING",
                params![
                    AssignmentId::from_parts(at, random_u128()).to_string(),
                    tw.to_string(),
                    agent,
                    role,
                    role == tako_core::role::LEAD
                ],
            )?;
            d.record(
                Some(tw),
                "agent",
                &json!({ "role": role, "agent": code }),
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

    // Routing: it starts by itself unless something is for you to say.
    let (outside, trusted): (bool, bool) = c
        .query_row(
            "SELECT s.kind <> 'manual', ifnull(json_extract(s.policies_json, '$.auto_approve'), 0)
             FROM task_source s JOIN task t ON t.source_id = s.id WHERE t.id = ?1",
            [task.id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .unwrap_or((false, false));
    let strangers = outside
        && !trusted
        && super::queue::setting(c, project, "automation.review_outside")?
            .as_bool()
            .unwrap_or(true);
    let every_step = super::autonomy::gates(c, &task.id.to_string())?.task;
    let mut flow = task_flow::flow(c, task.id)?.ok_or_else(|| anyhow!("no task {}", task.id))?;
    if !p.open_questions.is_empty() || strangers || every_step {
        if !p.open_questions.is_empty() && !flow.needs_answer {
            flow.needs_answer = true;
            task_flow::set_flow(c, task.id, &flow)?;
        }
        changes.extend(super::asks::task(
            c,
            project,
            task.id,
            &p.open_questions,
            at,
        )?);
    } else {
        changes.extend(super::asks::forget_task(c, task.id, at)?);
        let why = "written, and nothing is left to ask";
        changes.extend(move_task(
            c,
            task.id,
            LifecycleEvent::Approve,
            TransitionActor::Rule,
            why,
            at,
        )?);
        flow = task_flow::flow(c, task.id)?.ok_or_else(|| anyhow!("no task {}", task.id))?;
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
