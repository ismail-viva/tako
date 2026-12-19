//! The stage executor (plan step 10.3): starts one stage of a workspace track in its task +
//! workspace + agent session and records how it ends.
//!
//! [`start`] claims the stage by inserting its `stage_execution` row (the next attempt; the
//! unique key refuses a duplicate start), finds or creates the session ([`scope`]), gathers the
//! outputs of the stages it takes input from, writes a handoff when the previous stage ran with
//! another agent, and sends the stage prompt to the session as a message from Tako, which the
//! delivery reactor pastes like any other. [`finish`] is `tako stage done|fail`: it closes the
//! caller's running stage with its outputs, artifacts and result, and moves the track to the
//! stage the graph names next (or ends it). Retries, timeouts and loops with limits are step
//! 10.4; the scheduler that calls [`start`] is step 10.5.

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Map, Value, json};
use tako_core::UnixMs;
use tako_core::ids::{AgentHandoffId, AgentId, SessionId, StageExecutionId, WorkspaceExecutionId};
use tako_core::status::{EntityType, MessageTarget, StageStatus, TrackStatus};
use tako_core::workflow::{Condition, END, Stage, WorkflowGraph};
use tako_db::repo::execution::{AgentHandoff, StageExecution, WorkspaceExecution};
use tako_db::repo::workflow::WorkflowVersion;
use tako_db::repo::{self, Record};
use tako_proto::rpc::{ErrorCode, ErrorObject};

use crate::command::Change;
use crate::lifecycle::random_u128;
use crate::messaging::send::{self, Target};
use crate::session::lifecycle::NewSession;
use crate::session::scope::{self, Scoped};

/// What [`start`] did.
#[derive(Debug)]
pub(crate) struct Started {
    /// The new attempt, running.
    pub(crate) stage: Record<StageExecution>,
    /// The scope's session: reused (maybe to resume) or created.
    pub(crate) session: Scoped,
    /// The prompt sent to the session.
    pub(crate) prompt: String,
    /// The handoff written for a change of agent, if any.
    pub(crate) handoff: Option<AgentHandoffId>,
}

/// How a stage ended, from `tako stage done|fail`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Finish {
    /// Done (true) or fail (false).
    pub(crate) passed: bool,
    /// The agent's summary (done) or reason (fail).
    pub(crate) text: String,
    /// A named result for conditional transitions.
    pub(crate) result: Option<String>,
    /// Files or links it produced.
    pub(crate) artifacts: Vec<String>,
}

fn bad(message: impl Into<String>) -> anyhow::Error {
    ErrorObject::new(ErrorCode::InvalidParams, message).into()
}

/// The track's row and the graph of the version it snapshotted.
pub(crate) fn track_graph(
    c: &Connection,
    track: WorkspaceExecutionId,
) -> Result<(Record<WorkspaceExecution>, WorkflowGraph)> {
    let row = repo::get::<WorkspaceExecution>(c, track)?
        .ok_or_else(|| anyhow!("no workspace execution {track}"))?;
    let version = repo::get::<WorkflowVersion>(c, row.data.workflow_version_id)?
        .ok_or_else(|| anyhow!("no workflow version {}", row.data.workflow_version_id))?;
    let graph = WorkflowGraph::from_json(&version.data.graph_json)?;
    Ok((row, graph))
}

fn stage_of<'g>(graph: &'g WorkflowGraph, key: &str) -> Result<&'g Stage> {
    graph
        .stages
        .iter()
        .find(|s| s.key == key)
        .ok_or_else(|| bad(format!("the workflow has no stage {key:?}")))
}

/// The newest attempt of every stage in the track, newest first.
fn latest(c: &Connection, track: WorkspaceExecutionId) -> Result<Vec<Record<StageExecution>>> {
    let mut all = repo::list_by::<StageExecution>(c, "workspace_execution_id", &track)?;
    all.sort_by_key(|s| std::cmp::Reverse(s.id));
    Ok(all)
}

/// The outputs of the stages `stage` takes input from (their newest passed attempt).
fn inputs(stage: &Stage, history: &[Record<StageExecution>]) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for key in &stage.inputs {
        if let Some(done) = history
            .iter()
            .find(|s| &s.data.stage_key == key && s.data.status == StageStatus::Passed)
        {
            out.insert(key.clone(), serde_json::from_str(&done.data.outputs_json)?);
        }
    }
    Ok(out)
}

fn summary_of(stage: &Record<StageExecution>) -> String {
    serde_json::from_str::<Value>(&stage.data.outputs_json)
        .ok()
        .and_then(|v| v.get("summary").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default()
}

/// The text pasted into the session for a stage.
pub(crate) fn prompt(
    stage: &Stage,
    attempt: u32,
    inputs: &Map<String, Value>,
    handoff: Option<(&str, &str)>,
) -> String {
    let mut out = format!("Stage: {} ({})", stage.name, stage.stage_type.title());
    if attempt > 1 {
        out.push_str(&format!(", attempt {attempt}"));
    }
    out.push('\n');
    if !stage.instructions.trim().is_empty() {
        out.push_str(stage.instructions.trim());
        out.push('\n');
    }
    if !stage.success_criteria.is_empty() {
        out.push_str("Done when:\n");
        for c in &stage.success_criteria {
            out.push_str(&format!("- {c}\n"));
        }
    }
    if let Some((from, summary)) = handoff
        && !summary.is_empty()
    {
        out.push_str(&format!("Handoff from {from}: {summary}\n"));
    }
    for (key, value) in inputs {
        let summary = value.get("summary").and_then(Value::as_str).unwrap_or("");
        if !summary.is_empty() {
            out.push_str(&format!("From {key}: {summary}\n"));
        }
    }
    out.push_str(
        "When it is finished run `tako stage done \"what you did\"`; if it can't be done run \
         `tako stage fail \"why\"`.",
    );
    out
}

/// Starts the next attempt of `stage_key` in `track` with `agent`, in the session `new`
/// describes (task, task workspace and agent must match the track). Run it inside
/// [`crate::command::run`].
///
/// # Errors
///
/// When the track, version or stage doesn't exist, the session row doesn't fit the track, the
/// attempt was already started (a duplicate start), or a write fails.
pub(crate) fn start(
    c: &Connection,
    track: WorkspaceExecutionId,
    stage_key: &str,
    agent: AgentId,
    new: &NewSession,
    at: UnixMs,
) -> Result<(Started, Vec<Change>)> {
    let (row, graph) = track_graph(c, track)?;
    let stage = stage_of(&graph, stage_key)?.clone();
    if new.task_workspace_id != Some(row.data.task_workspace_id) || new.agent_id != agent {
        return Err(bad("the session doesn't belong to this track and agent"));
    }
    let history = latest(c, track)?;
    if history.iter().any(|s| {
        s.data.stage_key == stage_key
            && matches!(
                s.data.status,
                StageStatus::Pending | StageStatus::Running | StageStatus::Waiting
            )
    }) {
        return Err(bad(format!("stage {stage_key:?} is already started")));
    }
    let attempt = history
        .iter()
        .filter(|s| s.data.stage_key == stage_key)
        .map(|s| s.data.attempt)
        .max()
        .unwrap_or(0)
        + 1;
    let session = scope::lookup_or_create(c, new, at)?;
    let session_id = session.session().id;
    let mut changes = match &session {
        Scoped::Created { changes, .. } => changes.clone(),
        Scoped::Reuse { .. } => Vec::new(),
    };
    let inputs = inputs(&stage, &history)?;
    let deadline = stage
        .timeout_minutes
        .map(|m| UnixMs::from_millis(at.as_millis() + i64::from(m) * 60_000));
    let id = StageExecutionId::from_parts(at, random_u128());
    let data = StageExecution {
        workspace_execution_id: track,
        stage_key: stage_key.to_owned(),
        attempt,
        agent_id: Some(agent),
        session_id: Some(session_id),
        status: StageStatus::Running,
        result: None,
        inputs_json: Value::Object(inputs.clone()).to_string(),
        outputs_json: "{}".to_owned(),
        artifacts_json: "[]".to_owned(),
        error: None,
        started_at: Some(at),
        finished_at: None,
        deadline_at: deadline,
    };
    let stage_row = repo::insert(c, id, &data)?;

    // A different agent than the last finished stage's gets a handoff.
    let previous = history.iter().find(|s| s.data.finished_at.is_some());
    let mut handoff = None;
    let mut handoff_text = None;
    if let Some(prev) = previous
        && prev.data.agent_id != Some(agent)
    {
        let summary = summary_of(prev);
        let hid = AgentHandoffId::from_parts(at, random_u128());
        repo::insert(
            c,
            hid,
            &AgentHandoff {
                from_stage_execution_id: prev.id,
                to_stage_execution_id: Some(id),
                from_agent_id: prev.data.agent_id,
                to_agent_id: Some(agent),
                summary: summary.clone(),
                artifacts_json: prev.data.artifacts_json.clone(),
            },
        )?;
        handoff = Some(hid);
        handoff_text = Some((prev.data.stage_key.clone(), summary));
    }

    c.execute(
        "UPDATE workspace_execution SET status = 'running', current_stage_key = ?2, \
         started_at = ifnull(started_at, ?3) WHERE id = ?1",
        params![track.to_string(), stage_key, at.as_millis()],
    )?;

    let text = prompt(
        &stage,
        attempt,
        &inputs,
        handoff_text.as_ref().map(|(k, s)| (k.as_str(), s.as_str())),
    );
    let project = session.session().data.project_id;
    let code_name: String = c.query_row(
        "SELECT code_name FROM agent WHERE id = ?1",
        [agent.to_string()],
        |r| r.get(0),
    )?;
    let target = Target {
        kind: MessageTarget::Agent,
        to_ref: Some(code_name),
        sessions: vec![(session_id, session.session().data.handle.clone())],
    };
    let (_, sent) = send::post(c, project, new.task_id, None, &target, &text, false, None)?;
    changes.extend(sent);
    changes.push(Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: new.task_id.map(|t| t.to_string()).unwrap_or_default(),
        action: "stage.started",
        data: Some(json!({
            "stage": stage_key,
            "attempt": attempt,
            "track": track.to_string(),
            "session": session_id.to_string(),
        })),
    });
    Ok((
        Started {
            stage: stage_row,
            session,
            prompt: text,
            handoff,
        },
        changes,
    ))
}

/// The caller session's running stage, newest first.
fn running_for(c: &Connection, session: SessionId) -> Result<Option<Record<StageExecution>>> {
    let id: Option<String> = c
        .query_row(
            "SELECT id FROM stage_execution WHERE session_id = ?1 AND status = 'running' \
             ORDER BY id DESC LIMIT 1",
            [session.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    match id {
        Some(id) => Ok(repo::get::<StageExecution>(c, id.parse()?)?),
        None => Ok(None),
    }
}

/// Percent of the graph's required stages with a passed attempt.
fn progress(graph: &WorkflowGraph, history: &[Record<StageExecution>]) -> u32 {
    let required: Vec<&Stage> = graph.stages.iter().filter(|s| !s.optional).collect();
    if required.is_empty() {
        return 100;
    }
    let done = required
        .iter()
        .filter(|s| {
            history
                .iter()
                .any(|h| h.data.stage_key == s.key && h.data.status == StageStatus::Passed)
        })
        .count();
    u32::try_from(done * 100 / required.len()).unwrap_or(100)
}

/// Where the track goes after `stage` ends: a named result's transition first, then pass or
/// fail. `None` when nothing handles a failure.
fn next_node(graph: &WorkflowGraph, stage: &str, finish: &Finish) -> Option<String> {
    let node = graph
        .group_of(stage)
        .map_or(stage.to_owned(), |g| g.key.clone());
    if let Some(name) = &finish.result
        && let Some(to) = graph.next(&node, &Condition::Result(name.clone()))
    {
        return Some(to);
    }
    let on = if finish.passed {
        Condition::Pass
    } else {
        Condition::Fail
    };
    graph.next(&node, &on)
}

/// `tako stage done|fail` from `session`: closes its running stage and moves the track on.
/// Answers the stage, its status and the next stage (or `end`). Run it inside
/// [`crate::command::run`].
///
/// # Errors
///
/// When the session has no running stage, or a write fails.
pub(crate) fn finish(
    c: &Connection,
    session: SessionId,
    f: &Finish,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let Some(mut stage) = running_for(c, session)? else {
        return Err(bad("you have no running stage"));
    };
    let track = stage.data.workspace_execution_id;
    let (row, graph) = track_graph(c, track)?;
    let mut outputs = Map::new();
    if f.passed {
        outputs.insert("summary".to_owned(), Value::String(f.text.clone()));
    }
    stage.data.status = if f.passed {
        StageStatus::Passed
    } else {
        StageStatus::Failed
    };
    stage.data.outputs_json = Value::Object(outputs).to_string();
    stage.data.artifacts_json = json!(f.artifacts).to_string();
    stage.data.result.clone_from(&f.result);
    stage.data.error = (!f.passed).then(|| f.text.clone());
    stage.data.finished_at = Some(at);
    repo::update(c, stage.id, &stage.data)?;

    let history = latest(c, track)?;
    let next = next_node(&graph, &stage.data.stage_key, f);
    let (status, current) = match next.as_deref() {
        Some(END) => (TrackStatus::Done, None),
        Some(node) => (TrackStatus::Running, Some(node.to_owned())),
        None => (TrackStatus::Blocked, Some(stage.data.stage_key.clone())),
    };
    let progress = if status == TrackStatus::Done {
        100
    } else {
        progress(&graph, &history)
    };
    c.execute(
        "UPDATE workspace_execution SET status = ?2, current_stage_key = ?3, progress = ?4, \
         finished_at = ?5 WHERE id = ?1",
        params![
            track.to_string(),
            status.as_str(),
            current,
            progress,
            (status == TrackStatus::Done).then_some(at.as_millis()),
        ],
    )?;
    let task: Option<String> = c.query_row(
        "SELECT task_id FROM task_workspace WHERE id = ?1",
        [row.data.task_workspace_id.to_string()],
        |r| r.get(0),
    )?;
    let answer = json!({
        "stage": stage.data.stage_key,
        "attempt": stage.data.attempt,
        "status": stage.data.status.as_str(),
        "next": next.unwrap_or_default(),
        "track": status.as_str(),
    });
    let change = Change {
        project_id: None,
        entity_type: EntityType::Task,
        entity_id: task.unwrap_or_default(),
        action: if f.passed {
            "stage.passed"
        } else {
            "stage.failed"
        },
        data: Some(answer.clone()),
    };
    Ok((answer, vec![change]))
}
