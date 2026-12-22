//! What an agent is told when it starts a stage: the whole job, every time.
//!
//! [`stage`] builds the prompt from the database alone, so the same text can be sent when the
//! stage starts, when its session is relaunched without its conversation, and after you clear
//! it. It has four parts:
//! 1. the `launch` template: who the agent is, where it works, the task ([`task_text`]) and its
//!    own rules. A template that doesn't show the task (an edited or older one) gets it added;
//! 2. the workflow: every stage of this track with who runs it and how it stands, and the
//!    task's other workspaces;
//! 3. the stage: what this kind of stage means ([`guidance`]), its own instructions and success
//!    criteria, the handoff, what earlier stages said and the failure it has to fix;
//! 4. how to work with the team and how to finish ([`team_rules`]).

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::Value;
use tako_config::lookup::{self, Context};
use tako_core::ids::{SessionId, StageExecutionId, TaskId};
use tako_core::status::{LifecycleState, StageStatus};
use tako_core::workflow::{Condition, END, ExecutionMode, Stage, StageType, WorkflowGraph};
use tako_db::repo::execution::StageExecution;
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Task, TaskNote};
use tako_db::repo::{self, Record};

use super::executor;
use crate::session::launch;

/// The task as an agent reads it: every field that has something in it, under its own heading.
///
/// # Errors
///
/// A database error, or no such task.
pub(crate) fn task_text(c: &Connection, id: TaskId) -> Result<String> {
    let task = repo::get::<Task>(c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
    let t = &task.data;
    let (kind, state): (Option<String>, String) = c.query_row(
        "SELECT tt.name, t.lifecycle_state FROM task t
         LEFT JOIN task_type tt ON tt.id = t.task_type_id WHERE t.id = ?1",
        [id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut out = format!("{}: {}\n", t.key, t.title);
    out.push_str(&format!(
        "Type: {}. Priority: {}.\n",
        kind.as_deref().unwrap_or("not set"),
        priority(t.priority)
    ));
    let done = match filled(t.definition_of_done.as_deref()) {
        Some(own) => Some(own.to_owned()),
        None if state == LifecycleState::Inbox.as_str() => None,
        None => {
            let ctx = Context {
                project: Some(t.project_id),
                ..Context::default()
            };
            lookup::get(c, "task.definition_of_done", ctx)?
                .value
                .as_str()
                .map(str::to_owned)
        }
    };
    let pinned = repo::list_by::<TaskNote>(c, "task_id", &id)?
        .into_iter()
        .filter(|n| n.data.pinned)
        .map(|n| format!("- {}", n.data.body))
        .collect::<Vec<_>>()
        .join("\n");
    // A task typed as one line has the same text as its title and its goal.
    let goal = filled(t.goal.as_deref()).filter(|g| *g != t.title);
    for (heading, text) in [
        ("Description", filled(t.description.as_deref())),
        ("Goals", goal),
        ("Scope", filled(t.scope.as_deref())),
        (
            "Acceptance criteria",
            filled(t.acceptance_criteria.as_deref()),
        ),
        ("Definition of done", filled(done.as_deref())),
        ("Risks", filled(t.risks.as_deref())),
        ("Pinned notes", filled(Some(&pinned))),
    ] {
        if let Some(text) = text {
            out.push_str(&format!("\n{heading}:\n{text}\n"));
        }
    }
    Ok(out.trim_end().to_owned())
}

fn filled(text: Option<&str>) -> Option<&str> {
    text.map(str::trim).filter(|t| !t.is_empty())
}

fn priority(n: u32) -> &'static str {
    match n {
        0 => "urgent",
        1 => "high",
        2 => "normal",
        3 => "low",
        _ => "lowest",
    }
}

/// The stage role as people say it: the planner role is the lead.
pub(crate) fn role_name(role: &str) -> &str {
    if role == "planner" { "lead" } else { role }
}

/// What each kind of stage is for, so a workflow whose stages carry no instructions of their
/// own still tells its agents what to do.
fn guidance(kind: StageType) -> &'static str {
    match kind {
        StageType::Analyze => {
            "Read the task and the code it touches. Work out what has to change, what could go \
             wrong and what is still unclear. Settle open points yourself where the code answers \
             them. Don't change code. Your summary is what the next agents work from: name the \
             files, the approach and anything they must not break."
        }
        StageType::Plan => {
            "Turn the analysis into a short, ordered plan the developer can follow without \
             asking you: the steps, the files, the tests that prove each acceptance criterion. \
             Don't change code. Put the whole plan in your summary."
        }
        StageType::GenerateTests => {
            "Write the tests that prove the acceptance criteria before the code exists. They \
             should fail now for the right reason. Commit them."
        }
        StageType::Build => {
            "Make the change in small steps, following the plan and the repository's own \
             conventions. Add or update tests with it, run them, and commit your work."
        }
        StageType::Test => {
            "Check the work against every acceptance criterion. Run the test suite and try the \
             change the way a user would. Don't fix what you find: fail the stage and say \
             exactly what is wrong and how to see it."
        }
        StageType::Fix => {
            "Fix what the failed check found, and only that. Add a test that would have caught \
             it, run the tests and commit."
        }
        StageType::Review => {
            "Read the diff of the task branch as a careful reviewer: correctness, edge cases, \
             security, clarity and tests. Don't change code. Fail the stage when something must \
             change, with each point and where it is; pass it when it is ready to merge."
        }
        StageType::Validate => {
            "Do the last check before delivery: every acceptance criterion and every point of \
             the definition of done holds on the committed work, across all the task's \
             workspaces. Fail the stage and name what doesn't."
        }
        StageType::HumanApproval | StageType::Custom => {
            "Do what the stage's name and instructions say, for this task only."
        }
    }
}

fn stands(status: Option<StageStatus>) -> &'static str {
    match status {
        Some(StageStatus::Passed) => " - done",
        Some(StageStatus::Failed | StageStatus::TimedOut) => " - failed, will run again",
        Some(StageStatus::Skipped) => " - skipped",
        _ => "",
    }
}

fn summary(stage: &StageExecution) -> String {
    serde_json::from_str::<Value>(&stage.outputs_json)
        .ok()
        .and_then(|v| v.get("summary").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
}

/// The code name of the agent each role of the track's workspace has, for the stage list.
fn who(c: &Connection, tw: &str, stage: &Stage) -> Result<String> {
    if stage.mode == ExecutionMode::Manual {
        return Ok("the user".to_owned());
    }
    let role = stage.role.as_deref().unwrap_or("lead");
    let code = super::team::agent_for(c, tw.parse()?, stage.role.as_deref())?.map(|a| a.code);
    Ok(match code {
        Some(code) => format!("{}, {code}", role_name(role)),
        None => role_name(role).to_owned(),
    })
}

/// Part 2: the track's stages in order and the task's other workspaces. `me` is the code name of
/// the agent that reads it.
fn workflow_text(
    c: &Connection,
    row: &StageExecution,
    tw: &str,
    graph: &WorkflowGraph,
    history: &[Record<StageExecution>],
    me: &str,
) -> Result<String> {
    let (name, short, run): (String, String, String) = c.query_row(
        "SELECT d.name, w.short_code, we.run_id FROM workspace_execution we
         JOIN workflow_version v ON v.id = we.workflow_version_id
         JOIN workflow_definition d ON d.id = v.definition_id
         JOIN task_workspace tw ON tw.id = we.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id WHERE we.id = ?1",
        [row.workspace_execution_id.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let mut out =
        format!("# The workflow\n{name}, in {short}. Tako starts each stage by itself:\n");
    for (i, s) in graph.stages.iter().enumerate() {
        let newest = history
            .iter()
            .filter(|h| h.data.stage_key == s.key)
            .max_by_key(|h| h.data.attempt)
            .map(|h| h.data.status);
        let (who, here) = if s.key == row.stage_key {
            // Whoever got the stage, also when it isn't the role's own agent.
            let role = s.role.as_deref().unwrap_or("lead");
            (format!("{}, {me}", role_name(role)), " <- you are here")
        } else {
            (who(c, tw, s)?, stands(newest))
        };
        out.push_str(&format!("{}. {} ({who}){here}\n", i + 1, s.name));
    }
    let mut stmt = c.prepare(
        "SELECT w.short_code, w.name, we.status, ifnull(we.current_stage_key, '')
         FROM workspace_execution we JOIN task_workspace tw ON tw.id = we.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id
         WHERE we.run_id = ?1 AND we.id <> ?2 ORDER BY we.rowid",
    )?;
    let others = stmt
        .query_map(params![run, row.workspace_execution_id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !others.is_empty() {
        out.push_str("\nThe same task also runs in:\n");
        for (short, name, status, at) in others {
            let at = if at.is_empty() {
                String::new()
            } else {
                format!(", at {at}")
            };
            out.push_str(&format!("- {short} ({name}): {status}{at}\n"));
        }
    }
    Ok(out)
}

/// Part 3: what this stage is and what came before it. `history` is oldest first.
fn stage_text(
    c: &Connection,
    row: &Record<StageExecution>,
    stage: &Stage,
    graph: &WorkflowGraph,
    history: &[Record<StageExecution>],
) -> Result<String> {
    let mut out = format!(
        "# Your stage\nStage: {} ({})",
        stage.name,
        stage.stage_type.title()
    );
    if row.data.attempt > 1 {
        out.push_str(&format!(", attempt {}", row.data.attempt));
    }
    out.push('\n');
    out.push_str(guidance(stage.stage_type));
    out.push('\n');
    if let Some(own) = filled(Some(&stage.instructions)) {
        out.push_str(&format!("\n{own}\n"));
    }
    if !stage.success_criteria.is_empty() {
        out.push_str("\nDone when:\n");
        for c in &stage.success_criteria {
            out.push_str(&format!("- {c}\n"));
        }
    }

    let before: Vec<&Record<StageExecution>> = history
        .iter()
        .filter(|h| h.id != row.id && h.data.finished_at.is_some())
        .collect();
    let handoff: Option<(String, String, String, String)> = c
        .query_row(
            "SELECT s.stage_key, ifnull(a.name, 'you'), h.summary, h.artifacts_json
             FROM agent_handoff h JOIN stage_execution s ON s.id = h.from_stage_execution_id
             LEFT JOIN agent a ON a.id = h.from_agent_id
             WHERE h.to_stage_execution_id = ?1 ORDER BY h.rowid DESC LIMIT 1",
            [row.id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let mut told = None;
    if let Some((key, from, text, artifacts)) = handoff {
        if !text.is_empty() {
            out.push_str(&format!("\nHandoff from {from} ({key}):\n{text}\n"));
            told = Some(key);
        }
        let artifacts: Vec<String> = serde_json::from_str(&artifacts).unwrap_or_default();
        if !artifacts.is_empty() {
            out.push_str(&format!("Files and links: {}\n", artifacts.join(", ")));
        }
    }
    // The last word of every stage that passed, in workflow order.
    let mut results = String::new();
    for s in &graph.stages {
        if told.as_deref() == Some(s.key.as_str()) {
            continue;
        }
        let passed = before
            .iter()
            .rev()
            .find(|h| h.data.stage_key == s.key && h.data.status == StageStatus::Passed);
        if let Some(text) = passed.map(|h| summary(&h.data)).filter(|t| !t.is_empty()) {
            results.push_str(&format!("- {}: {text}\n", s.name));
        }
    }
    if !results.is_empty() {
        out.push_str(&format!("\nWhat earlier stages said:\n{results}"));
    }
    if let Some(last) = before.last()
        && matches!(
            last.data.status,
            StageStatus::Failed | StageStatus::TimedOut
        )
        && let Some(why) = filled(last.data.error.as_deref())
    {
        let name = graph
            .stages
            .iter()
            .find(|s| s.key == last.data.stage_key)
            .map_or(last.data.stage_key.as_str(), |s| s.name.as_str());
        out.push_str(&format!(
            "\n{name} (attempt {}) failed, and that is why you are here:\n{why}\n",
            last.data.attempt
        ));
    }
    Ok(out)
}

/// Part 4: how agents talk, ask and finish. The same for every stage.
fn team_rules(c: &Connection, tw: &str, stage: &Stage, graph: &WorkflowGraph) -> Result<String> {
    let node = graph
        .group_of(&stage.key)
        .map_or(stage.key.as_str(), |g| g.key.as_str());
    let next = graph
        .next(node, &Condition::Pass)
        .filter(|n| n != END)
        .and_then(|n| graph.stages.iter().find(|s| s.key == n));
    let after = match next {
        Some(s) => format!(
            "Tako then starts {} ({}) with your summary.",
            s.name,
            who(c, tw, s)?
        ),
        None => "It is the last stage here; Tako then takes the work to delivery.".to_owned(),
    };
    Ok(format!(
        "# Working with the team\n\
         - Do this stage only. Don't start other stages or other agents; Tako does the handoffs.\n\
         - Commit what you change on the task branch, in this folder. Don't push or merge.\n\
         - `tako claim <path>` before you edit a file someone else may touch.\n\
         - `tako status \"...\"` says what you are doing. `tako who` lists the team.\n\
         - `tako send @lead \"...\"`, or `@task` or a handle, reaches an agent; `tako inbox` \
         shows what they sent you.\n\
         - `tako approval clarify \"question\"` asks the user something only they can answer; \
         `tako approval blocker \"why\"` says you are stuck. The answer comes back here.\n\
         - Never stop and wait without one of these commands: nobody is watching this terminal.\n\n\
         # When you finish\n\
         Run `tako stage done \"summary\"`. {after} Write the summary for whoever comes next: \
         what you did, what you decided and what to watch out for. If the stage can't pass, run \
         `tako stage fail \"what is wrong and where\"`.\n"
    ))
}

/// The whole prompt for the stage attempt `id`, which has its session.
///
/// # Errors
///
/// A database error, a missing row, or a launch template that doesn't render.
pub(crate) fn stage(c: &Connection, id: StageExecutionId) -> Result<String> {
    let row = repo::get::<StageExecution>(c, id)?.ok_or_else(|| anyhow!("no stage {id}"))?;
    let session = row
        .data
        .session_id
        .ok_or_else(|| anyhow!("stage {id} has no session"))?;
    let (track, graph) = executor::track_graph(c, row.data.workspace_execution_id)?;
    let tw = track.data.task_workspace_id.to_string();
    let stage = executor::stage_of(&graph, &row.data.stage_key)?;
    let mut history = repo::list_by::<StageExecution>(c, "workspace_execution_id", &track.id)?;
    history.sort_by_key(|h| (h.data.finished_at, h.data.started_at));

    let s =
        repo::get::<AgentSession>(c, session)?.ok_or_else(|| anyhow!("no session {session}"))?;
    let task = s
        .data
        .task_id
        .ok_or_else(|| anyhow!("no task for {session}"))?;
    let about = task_text(c, task)?;
    let me: String = c.query_row(
        "SELECT code_name FROM agent WHERE id = ?1",
        [s.data.agent_id.to_string()],
        |r| r.get(0),
    )?;
    let intro = launch::intro(c, &s.data)?;
    // An agent without rules of its own gets no empty heading.
    let intro = intro.trim_end().trim_end_matches("# Your rules");
    let mut out = intro.trim_end().to_owned();
    if !out.contains(&about) {
        out.push_str(&format!("\n\n# The task\n{about}"));
    }
    for part in [
        workflow_text(c, &row.data, &tw, &graph, &history, &me)?,
        stage_text(c, &row, stage, &graph, &history)?,
        team_rules(c, &tw, stage, &graph)?,
    ] {
        out.push_str("\n\n");
        out.push_str(part.trim_end());
    }
    Ok(out)
}

/// The prompt a session needs again when its conversation is gone: its running stage's, or
/// `None` when it runs none.
///
/// # Errors
///
/// As [`stage`].
pub(crate) fn again(c: &Connection, session: SessionId) -> Result<Option<String>> {
    match executor::running_for(c, session)? {
        Some(row) => stage(c, row.id).map(Some),
        None => Ok(None),
    }
}
