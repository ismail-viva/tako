//! The stage executor (plan step 10.3): starts one stage of a workspace track in its task +
//! workspace + agent session and records how it ends.
//!
//! [`start`] claims the stage by inserting its `stage_execution` row (the next attempt; the
//! unique key refuses a duplicate start), finds or creates the session ([`scope`]), gathers the
//! outputs of the stages it takes input from, writes a handoff when the previous stage ran with
//! another agent, keeps what the route into it hands over ([`brief::received`]) and sends the session its whole prompt ([`brief::stage`]) as a stored message
//! from Tako, which the session's actor types at its next idle prompt. [`finish`] is `tako stage done|fail`: it closes the
//! caller's running stage with its outputs, artifacts and result, and moves the track to the
//! stage the graph names next (or ends it).
//!
//! Step 10.4: a failure is retried with the same stage (a new attempt) up to its
//! `max_retries`, then its fail transition is taken (e.g. Test fail → Fix), then an optional
//! stage set to skip goes on, and otherwise the track and its task block (the task remembers the
//! lifecycle state it left). A loop edge whose `max_attempts` is used up counts as missing.
//! [`expire`] times out attempts past their deadline, [`reassign`] and [`skip`] are the Runs
//! tab's actions. The scheduler that calls [`start`] and [`expire`] is step 10.5. A manual stage
//! (Human Approval, or any stage set to manual) gets no agent: [`open_manual`] opens a waiting
//! attempt and [`settle`] ends it when you decide (see [`super::gates`]).

use std::collections::BTreeMap;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Map, Value, json};
use tako_core::UnixMs;
use tako_core::ids::{
    AgentHandoffId, AgentId, SessionId, StageExecutionId, TaskId, TaskTransitionId,
    WorkspaceExecutionId,
};
use tako_core::machine::Guards;
use tako_core::machine::lifecycle::{self, LifecycleEvent};
use tako_core::status::{EntityType, MessageKind, StageStatus, TrackStatus, TransitionActor};
use tako_core::workflow::handoff;
use tako_core::workflow::{
    Condition, END, ExecutionMode, FailureAction, Graph, Group, Profile, Stage, StageType,
    WorkflowDoc,
};
use tako_db::repo::execution::{AgentHandoff, StageExecution, WorkspaceExecution};
use tako_db::repo::task_flow::{self, TaskTransition};
use tako_db::repo::workflow::WorkflowVersion;
use tako_db::repo::{self, Record};
use tako_proto::rpc::{ErrorCode, ErrorObject};

use super::{brief, files};
use crate::command::Change;
use crate::lifecycle::random_u128;
use crate::messaging::send;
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
    /// The named fields it passes on besides the summary.
    pub(crate) fields: BTreeMap<String, String>,
    /// What its worktree held when it ended.
    pub(crate) work: files::Work,
    /// You ended it, at a manual stage.
    pub(crate) yours: bool,
}

fn bad(message: impl Into<String>) -> anyhow::Error {
    ErrorObject::new(ErrorCode::InvalidParams, message).into()
}

/// The profile the run `run` started on.
///
/// # Errors
///
/// A database error, or no such run.
pub(crate) fn run_profile(c: &Connection, run: &str) -> Result<Profile> {
    let name: String = c.query_row(
        "SELECT profile FROM execution_run WHERE id = ?1",
        [run],
        |r| r.get(0),
    )?;
    Ok(name.parse().unwrap_or_default())
}

/// The track's row and the graph it runs: the one its run's profile picks from the workflow
/// version it snapshotted.
pub(crate) fn track_graph(
    c: &Connection,
    track: WorkspaceExecutionId,
) -> Result<(Record<WorkspaceExecution>, Graph)> {
    let row = repo::get::<WorkspaceExecution>(c, track)?
        .ok_or_else(|| anyhow!("no workspace execution {track}"))?;
    let version = repo::get::<WorkflowVersion>(c, row.data.workflow_version_id)?
        .ok_or_else(|| anyhow!("no workflow version {}", row.data.workflow_version_id))?;
    let profile = run_profile(c, &row.data.run_id.to_string())?;
    let doc = WorkflowDoc::from_json(&version.data.graph_json)?;
    let graph = doc.graph_for(profile).clone();
    Ok((row, graph))
}

pub(crate) fn stage_of<'g>(graph: &'g Graph, key: &str) -> Result<&'g Stage> {
    graph
        .stages
        .iter()
        .find(|s| s.key == key)
        .ok_or_else(|| bad(format!("the workflow has no stage {key:?}")))
}

/// Every attempt in the track, newest first (the order they were started in, reversed).
pub(crate) fn latest(
    c: &Connection,
    track: WorkspaceExecutionId,
) -> Result<Vec<Record<StageExecution>>> {
    let mut all = repo::list_by::<StageExecution>(c, "workspace_execution_id", &track)?;
    all.reverse();
    Ok(all)
}

/// When, and to which stage, a track was last sent back; what that stage is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reopened {
    pub(crate) at: UnixMs,
    pub(crate) stage: String,
    pub(crate) note: String,
}

/// Where the track was last sent back to, if it was.
///
/// # Errors
///
/// A database error, or no such track.
pub(crate) fn reopened(c: &Connection, track: WorkspaceExecutionId) -> Result<Option<Reopened>> {
    let row: (Option<i64>, Option<String>, String) = c.query_row(
        "SELECT reopened_at, reopened_stage, reopen_note FROM workspace_execution WHERE id = ?1",
        [track.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(match row {
        (Some(at), Some(stage), note) => Some(Reopened {
            at: UnixMs::from_millis(at),
            stage,
            note,
        }),
        _ => None,
    })
}

/// The attempts that count for where the track goes next, newest first: all of them, or those
/// since it was sent back. The stages before that one in its group count as skipped then, so
/// the group goes on from it.
pub(crate) fn counted(
    c: &Connection,
    track: WorkspaceExecutionId,
    graph: &Graph,
) -> Result<Vec<Record<StageExecution>>> {
    let mut all = latest(c, track)?;
    let Some(back) = reopened(c, track)? else {
        return Ok(all);
    };
    all.retain(|h| h.data.started_at.unwrap_or(h.created_at) >= back.at);
    if let Some(group) = graph.group_of(&back.stage) {
        let before = group.stages.iter().take_while(|m| **m != back.stage);
        for (i, key) in before.enumerate().collect::<Vec<_>>().into_iter().rev() {
            let id = StageExecutionId::from_parts(back.at, u128::try_from(i).unwrap_or(0));
            all.push(Record {
                id,
                data: StageExecution {
                    status: StageStatus::Skipped,
                    started_at: Some(back.at),
                    finished_at: Some(back.at),
                    ..blank(track, key, 0)
                },
                created_at: back.at,
                updated_at: back.at,
            });
        }
    }
    Ok(all)
}

/// The stage a track starts next: where the start edge points for a new track, else the node
/// it waits on; in a group, the first stage not done since the track came into the group, or its
/// first when all are (the group was sent round again). `None` when it has none.
///
/// # Errors
///
/// A database error.
pub(crate) fn on_stage(
    c: &Connection,
    track: WorkspaceExecutionId,
    graph: &Graph,
) -> Result<Option<Stage>> {
    let current: Option<String> = c.query_row(
        "SELECT current_stage_key FROM workspace_execution WHERE id = ?1",
        [track.to_string()],
        |r| r.get(0),
    )?;
    let Some(node) = current.or_else(|| graph.start().map(str::to_owned)) else {
        return Ok(None);
    };
    let Some(group) = graph.group(&node) else {
        return Ok(graph.stage(&node).cloned());
    };
    let history = counted(c, track, graph)?;
    let done = done_in_group(graph, group, &history);
    let left = group.stages.iter().find(|m| !done.contains(&m.as_str()));
    Ok(left
        .or(group.stages.first())
        .and_then(|k| graph.stage(k).cloned()))
}

/// An attempt nobody has started.
fn blank(track: WorkspaceExecutionId, stage: &str, attempt: u32) -> StageExecution {
    StageExecution {
        workspace_execution_id: track,
        stage_key: stage.to_owned(),
        attempt,
        agent_id: None,
        session_id: None,
        status: StageStatus::Pending,
        result: None,
        inputs_json: "{}".to_owned(),
        outputs_json: "{}".to_owned(),
        artifacts_json: "[]".to_owned(),
        error: None,
        started_at: None,
        finished_at: None,
        deadline_at: None,
        received: String::new(),
        start_commit: None,
        end_commit: None,
    }
}

/// The stage work that was sent back starts again at: the first Build stage, else the first Fix
/// stage. `None` for a workflow with neither.
pub(crate) fn rework_stage(graph: &Graph) -> Option<&Stage> {
    let first = |ty: StageType| {
        graph
            .stages
            .iter()
            .find(|s| s.stage_type == ty && s.mode != ExecutionMode::Manual)
    };
    first(StageType::Build).or_else(|| first(StageType::Fix))
}

/// Sends the track to `stage` again in the same run: attempts still going are cancelled, tries
/// and loops count from now on, and `note` is what the stage is told ([`brief::received`]).
/// An empty note keeps the one the stage already had.
///
/// # Errors
///
/// A database error.
pub(crate) fn reopen(
    c: &Connection,
    track: WorkspaceExecutionId,
    stage: &str,
    note: &str,
    at: UnixMs,
) -> Result<()> {
    let (_, graph) = track_graph(c, track)?;
    stage_of(&graph, stage)?;
    let was = reopened(c, track)?.filter(|b| b.stage == stage);
    let note = if note.trim().is_empty() {
        was.map(|b| b.note).unwrap_or_default()
    } else {
        note.trim().to_owned()
    };
    cancel_open(c, track, "sent back", at)?;
    c.execute(
        "UPDATE workspace_execution SET status = 'running', current_stage_key = ?2,
           finished_at = NULL, reopened_at = ?3, reopened_stage = ?2, reopen_note = ?4
         WHERE id = ?1",
        params![track.to_string(), stage, at.as_millis(), note],
    )?;
    let progress = progress(&graph, &latest(c, track)?, Some((stage, at)));
    c.execute(
        "UPDATE workspace_execution SET progress = ?2 WHERE id = ?1",
        params![track.to_string(), progress],
    )?;
    Ok(())
}

/// Cancels every attempt of `track` that is still going.
///
/// # Errors
///
/// A database error.
pub(crate) fn cancel_open(
    c: &Connection,
    track: WorkspaceExecutionId,
    why: &str,
    at: UnixMs,
) -> Result<()> {
    c.execute(
        "UPDATE stage_execution SET status = 'cancelled', error = ?2, finished_at = ?3
         WHERE workspace_execution_id = ?1 AND status IN ('pending', 'running', 'waiting')",
        params![track.to_string(), why, at.as_millis()],
    )?;
    Ok(())
}

/// The members of `group` that are done since the track last came into the group: passed,
/// skipped, or failed when the stage may be skipped on failure. A way back into a group, such as
/// a failed test returning to its developer, starts the group's stages over, and a stage that
/// ran again takes the ones after it with it; `history` is newest first.
pub(crate) fn done_in_group<'h>(
    graph: &Graph,
    group: &Group,
    history: &'h [Record<StageExecution>],
) -> Vec<&'h str> {
    let (mut seen, mut done): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
    // The earliest stage that ran again after the attempts still to read.
    let mut again = usize::MAX;
    for (i, h) in history.iter().enumerate() {
        let key = h.data.stage_key.as_str();
        let Some(at) = group.stages.iter().position(|m| m == key) else {
            // Something outside the group ran to an end: the group was entered after it.
            if h.data.finished_at.is_some() && h.data.status != StageStatus::Cancelled {
                break;
            }
            continue;
        };
        if sent_round(graph, group, &history[i..]) {
            break;
        }
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if at <= again
            && (matches!(h.data.status, StageStatus::Passed | StageStatus::Skipped)
                || (failed(h) && graph.stage(key).is_some_and(may_skip)))
        {
            done.push(key);
        }
        if h.data.status != StageStatus::Skipped {
            again = again.min(at);
        }
    }
    done
}

fn failed(h: &Record<StageExecution>) -> bool {
    matches!(h.data.status, StageStatus::Failed | StageStatus::TimedOut)
}

/// Whether the workflow goes on without `stage` when it fails.
fn may_skip(stage: &Stage) -> bool {
    stage.optional && stage.on_failure == FailureAction::Skip
}

/// Whether `stage` has failed in `history` more often than it may be retried.
fn out_of_retries(stage: &Stage, history: &[Record<StageExecution>]) -> bool {
    failures(stage, history) > usize::try_from(stage.max_retries).unwrap_or(usize::MAX)
}

fn failures(stage: &Stage, history: &[Record<StageExecution>]) -> usize {
    history
        .iter()
        .filter(|h| h.data.stage_key == stage.key && failed(h))
        .count()
}

/// Whether the newest attempt in `history`, a stage of `group`, took an edge from the group back
/// to its own start.
fn sent_round(graph: &Graph, group: &Group, history: &[Record<StageExecution>]) -> bool {
    let Some(h) = history.first() else {
        return false;
    };
    let took =
        |on: &Condition| follow(graph, history, &group.key, on).is_some_and(|to| to == group.key);
    if let Some(name) = &h.data.result
        && took(&Condition::Result(name.clone()))
    {
        return true;
    }
    failed(h)
        && graph
            .stage(&h.data.stage_key)
            .is_some_and(|s| out_of_retries(s, history))
        && took(&Condition::Fail)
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

/// Starts the next attempt of `stage_key` in `track` with `agent`, in the session `new`
/// describes (task, task workspace and agent must match the track). `afresh` says the session
/// lost its conversation, so its agent is told everything. Run it inside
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
    afresh: bool,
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
    // Every stage has a limit, so an agent that hangs at work is noticed.
    let minutes = match stage.timeout_minutes {
        Some(m) => i64::from(m),
        None => super::queue::setting(c, new.project_id, "automation.stage_timeout_minutes")?
            .as_i64()
            .unwrap_or(120),
    };
    let deadline = Some(UnixMs::from_millis(at.as_millis() + minutes * 60_000));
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
        received: String::new(),
        start_commit: None,
        end_commit: None,
    };
    let mut stage_row = repo::insert(c, id, &data)?;

    // A different agent than the last finished stage's gets a handoff.
    let previous = history.iter().find(|s| s.data.finished_at.is_some());
    let mut handoff = None;
    if let Some(prev) = previous
        && prev.data.agent_id != Some(agent)
    {
        let hid = AgentHandoffId::from_parts(at, random_u128());
        repo::insert(
            c,
            hid,
            &AgentHandoff {
                from_stage_execution_id: prev.id,
                to_stage_execution_id: Some(id),
                from_agent_id: prev.data.agent_id,
                to_agent_id: Some(agent),
                summary: summary_of(prev),
                artifacts_json: prev.data.artifacts_json.clone(),
            },
        )?;
        handoff = Some(hid);
    }

    c.execute(
        "UPDATE workspace_execution SET status = 'running', current_stage_key = ?2, \
         started_at = ifnull(started_at, ?3) WHERE id = ?1",
        params![track.to_string(), stage_key, at.as_millis()],
    )?;

    let project = session.session().data.project_id;
    // What the route into this stage hands over, kept as the agent reads it.
    stage_row.data.received = brief::received(c, &stage_row, &graph)?;
    repo::update(c, id, &stage_row.data)?;
    // The whole job, stored as a message: it survives a restart and waits for the idle prompt.
    let text = brief::stage(c, id, afresh)?;
    changes.extend(send::prompt(c, session_id, MessageKind::Prompt, &text)?);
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
pub(crate) fn running_for(
    c: &Connection,
    session: SessionId,
) -> Result<Option<Record<StageExecution>>> {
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

/// Refuses a `done` or `fail` about a stage the agent hasn't been told of yet: its prompt still
/// waits to be typed. That is an answer about the attempt before it (one that ran out of time or
/// was cancelled, or was already reported), and must not end the new one.
///
/// # Errors
///
/// When the caller's running stage hasn't reached it, or a database error.
pub(crate) fn told(c: &Connection, session: SessionId) -> Result<()> {
    let Some(stage) = running_for(c, session)? else {
        return Ok(());
    };
    let untold: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM delivery d JOIN message m ON m.id = d.message_id
           WHERE d.recipient_session_id = ?1 AND d.state = 'queued' AND m.kind = 'prompt'
             AND m.created_at >= ?2)",
        params![
            session.to_string(),
            stage.data.started_at.map_or(0, UnixMs::as_millis)
        ],
        |r| r.get(0),
    )?;
    if untold {
        return Err(bad(format!(
            "the stage you report on is over (it ran out of time, was sent back or was already \
             reported). Your next one is {}: stop here and wait for its prompt",
            stage.data.stage_key
        )));
    }
    Ok(())
}

/// Percent of the graph's required stages with a passed attempt. For a track that was sent back,
/// the stage it was sent to and the ones after it count only since then.
fn progress(
    graph: &Graph,
    history: &[Record<StageExecution>],
    back: Option<(&str, UnixMs)>,
) -> u32 {
    let place = |key: &str| graph.stages.iter().position(|s| s.key == key);
    let counts = |h: &Record<StageExecution>| {
        back.is_none_or(|(to, at)| {
            h.data.started_at.unwrap_or(h.created_at) >= at || place(&h.data.stage_key) < place(to)
        })
    };
    let required: Vec<&Stage> = graph.stages.iter().filter(|s| !s.optional).collect();
    if required.is_empty() {
        return 100;
    }
    let done = required
        .iter()
        .filter(|s| {
            history.iter().any(|h| {
                h.data.stage_key == s.key && h.data.status == StageStatus::Passed && counts(h)
            })
        })
        .count();
    u32::try_from(done * 100 / required.len()).unwrap_or(100)
}

/// How many times the outcome `on` of node `from` has been taken in this track: its finished
/// attempts that ended that way. A group fails or names a result with any of its stages, and
/// passes with its last one.
fn taken(graph: &Graph, history: &[Record<StageExecution>], from: &str, on: &Condition) -> u32 {
    let members: Vec<&str> = match graph.group(from) {
        None => vec![from],
        Some(g) if *on == Condition::Pass => {
            g.stages.last().map(String::as_str).into_iter().collect()
        }
        Some(g) => g.stages.iter().map(String::as_str).collect(),
    };
    let count = history
        .iter()
        .filter(|h| members.contains(&h.data.stage_key.as_str()))
        .filter(|h| match on {
            Condition::Pass => h.data.status == StageStatus::Passed && h.data.result.is_none(),
            Condition::Fail => failed(h),
            Condition::Result(name) => h.data.result.as_deref() == Some(name.as_str()),
        })
        .count();
    // A stage that is skipped when it fails goes on as if it passed.
    let skipped = match (on, members.as_slice()) {
        (Condition::Pass, [last]) if graph.next(from, &Condition::Fail).is_none() => {
            graph.stage(last).filter(|s| may_skip(s)).map_or(0, |s| {
                let tries = usize::try_from(s.max_retries).unwrap_or(0) + 1;
                failures(s, history) / tries
            })
        }
        _ => 0,
    };
    u32::try_from(count + skipped).unwrap_or(u32::MAX)
}

/// Where the edge for `on` out of `node` goes, unless its maximum of tries is used up.
fn follow(
    graph: &Graph,
    history: &[Record<StageExecution>],
    node: &str,
    on: &Condition,
) -> Option<String> {
    let edge = graph.next(node, on)?;
    if let Some(max) = edge.max_tries
        && taken(graph, history, node, on) > max
    {
        return None;
    }
    Some(edge.to.clone())
}

/// How a stage ended: passed, failed, or ran out of time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    Passed,
    Failed,
    TimedOut,
}

/// Where the track goes after `stage` ends, from the stage's history (the ended attempt
/// included): `Ok(next)` with a node or [`END`], or `Err(reason)` when the track blocks.
///
/// A named result's transition wins. A failure is retried with the same stage until it has
/// failed `max_retries + 1` times; then its fail transition is taken, then an optional stage
/// set to skip goes on as if it passed, and anything else blocks. A loop edge whose
/// `max_attempts` is used up counts as missing.
fn route(
    graph: &Graph,
    stage: &Stage,
    attempt: &StageExecution,
    ending: Ending,
    history: &[Record<StageExecution>],
) -> Result<String, String> {
    let node = graph
        .group_of(&stage.key)
        .map_or(stage.key.clone(), |g| g.key.clone());
    if let Some(name) = &attempt.result
        && let Some(to) = follow(graph, history, &node, &Condition::Result(name.clone()))
    {
        return Ok(to);
    }
    if ending == Ending::Passed {
        if let Some(group) = unfinished(graph, stage, history) {
            return Ok(group);
        }
        return follow(graph, history, &node, &Condition::Pass)
            .ok_or_else(|| format!("the loop after {} reached its limit", stage.key));
    }
    if !out_of_retries(stage, history) {
        return Ok(stage.key.clone());
    }
    if let Some(to) = follow(graph, history, &node, &Condition::Fail) {
        return Ok(to);
    }
    if may_skip(stage) {
        if let Some(group) = unfinished(graph, stage, history) {
            return Ok(group);
        }
        return follow(graph, history, &node, &Condition::Pass)
            .ok_or_else(|| format!("the loop after {} reached its limit", stage.key));
    }
    Err(match ending {
        Ending::TimedOut => format!("{} timed out", stage.key),
        _ => format!("{} failed", stage.key),
    })
}

/// Where the track goes when you turn a manual stage down: its fail transition, or it blocks.
/// Your no is never retried, and never skipped as if it were a yes.
fn turned_down(
    graph: &Graph,
    stage: &Stage,
    history: &[Record<StageExecution>],
) -> Result<String, String> {
    follow(graph, history, graph.node_of(&stage.key), &Condition::Fail)
        .ok_or_else(|| format!("you turned {} down", stage.name))
}

/// The group of `stage` while stages of it are still to run: a group moves on only once every
/// stage in it is done.
fn unfinished(graph: &Graph, stage: &Stage, history: &[Record<StageExecution>]) -> Option<String> {
    let group = graph.group_of(&stage.key)?;
    let done = done_in_group(graph, group, history);
    group
        .stages
        .iter()
        .any(|m| !done.contains(&m.as_str()))
        .then(|| group.key.clone())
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
    let Some(stage) = running_for(c, session)? else {
        return Err(bad("you have no running stage"));
    };
    let ending = if f.passed {
        Ending::Passed
    } else {
        Ending::Failed
    };
    let (_, graph) = track_graph(c, stage.data.workspace_execution_id)?;
    handoff::check_passed(
        stage_of(&graph, &stage.data.stage_key)?,
        &f.fields,
        f.passed,
    )
    .map_err(bad)?;
    close(c, stage, ending, f, at)
}

/// Opens the waiting attempt of the manual stage `stage` on `track` (the next attempt, with
/// its inputs) and puts the track in `waiting` on it. Answers the attempt with the handoff you
/// read. [`super::gates`] asks you through an approval.
///
/// # Errors
///
/// A database error.
pub(crate) fn open_manual(
    c: &Connection,
    track: WorkspaceExecutionId,
    graph: &Graph,
    stage: &Stage,
    at: UnixMs,
) -> Result<Record<StageExecution>> {
    let history = latest(c, track)?;
    let attempt = history
        .iter()
        .filter(|s| s.data.stage_key == stage.key)
        .map(|s| s.data.attempt)
        .max()
        .unwrap_or(0)
        + 1;
    let given = inputs(stage, &history)?;
    let data = StageExecution {
        workspace_execution_id: track,
        stage_key: stage.key.clone(),
        attempt,
        agent_id: None,
        session_id: None,
        status: StageStatus::Waiting,
        result: None,
        inputs_json: Value::Object(given).to_string(),
        outputs_json: "{}".to_owned(),
        artifacts_json: "[]".to_owned(),
        error: None,
        started_at: Some(at),
        finished_at: None,
        deadline_at: None,
        received: String::new(),
        start_commit: None,
        end_commit: None,
    };
    let mut row = repo::insert(c, StageExecutionId::from_parts(at, random_u128()), &data)?;
    row.data.received = brief::received(c, &row, graph)?;
    repo::update(c, row.id, &row.data)?;
    let node = graph
        .group_of(&stage.key)
        .map_or_else(|| stage.key.clone(), |g| g.key.clone());
    c.execute(
        "UPDATE workspace_execution SET status = 'waiting', current_stage_key = ?2,
           started_at = ifnull(started_at, ?3) WHERE id = ?1",
        params![track.to_string(), node, at.as_millis()],
    )?;
    Ok(row)
}

/// Ends a manual stage's waiting attempt as you decided: passed (approved) or failed (changes
/// requested or rejected, which then retries, follows the fail path or blocks like any failure),
/// with your note as its summary or reason.
///
/// # Errors
///
/// When the attempt isn't waiting, or a write fails.
pub(crate) fn settle(
    c: &Connection,
    stage: Record<StageExecution>,
    passed: bool,
    text: &str,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    if stage.data.status != StageStatus::Waiting {
        return Err(bad(format!(
            "{} isn't waiting for you (it is {})",
            stage.data.stage_key, stage.data.status
        )));
    }
    let ending = if passed {
        Ending::Passed
    } else {
        Ending::Failed
    };
    let f = Finish {
        passed,
        text: text.to_owned(),
        yours: true,
        ..Finish::default()
    };
    close(c, stage, ending, &f, at)
}

/// Fails every running attempt whose deadline has passed, as timed out, and moves their tracks
/// on like any failure (a retry, the fail path, or a block). The scheduler calls it on its tick.
///
/// # Errors
///
/// A database error.
pub(crate) fn expire(c: &Connection, at: UnixMs) -> Result<(Vec<Value>, Vec<Change>)> {
    let ids: Vec<String> = c
        .prepare(
            "SELECT id FROM stage_execution WHERE status = 'running' \
             AND deadline_at IS NOT NULL AND deadline_at <= ?1
             -- One that waits for your answer isn't late.
             AND NOT EXISTS (SELECT 1 FROM approval a WHERE a.session_id = stage_execution.session_id
                             AND a.status = 'pending' AND a.requested_by_agent_id IS NOT NULL)
             ORDER BY id",
        )?
        .query_map([at.as_millis()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let (mut answers, mut changes) = (Vec::new(), Vec::new());
    for id in ids {
        let Some(stage) = repo::get::<StageExecution>(c, id.parse()?)? else {
            continue;
        };
        let f = Finish {
            text: "the stage ran past its timeout".to_owned(),
            ..Finish::default()
        };
        let (answer, mut ch) = close(c, stage, Ending::TimedOut, &f, at)?;
        answers.push(answer);
        changes.append(&mut ch);
    }
    Ok((answers, changes))
}

/// Takes a stage off its agent so the scheduler starts it again with another one: the running
/// or waiting attempt is cancelled (kept in the history) and the track waits on that stage.
///
/// # Errors
///
/// When the attempt doesn't exist or isn't running, or a write fails.
pub(crate) fn reassign(
    c: &Connection,
    stage: StageExecutionId,
    to: AgentId,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let mut row = repo::get::<StageExecution>(c, stage)?
        .ok_or_else(|| bad(format!("no stage execution {stage}")))?;
    if !matches!(
        row.data.status,
        StageStatus::Pending | StageStatus::Running | StageStatus::Waiting
    ) {
        return Err(bad("only a stage that is still going can be reassigned"));
    }
    row.data.status = StageStatus::Cancelled;
    row.data.error = Some(format!("reassigned to agent {to}"));
    row.data.finished_at = Some(at);
    repo::update(c, row.id, &row.data)?;
    c.execute(
        "UPDATE workspace_execution SET status = 'waiting', current_stage_key = ?2 WHERE id = ?1",
        params![
            row.data.workspace_execution_id.to_string(),
            row.data.stage_key
        ],
    )?;
    let answer =
        json!({ "stage": row.data.stage_key, "attempt": row.data.attempt, "to": to.to_string() });
    let change = stage_change(c, &row, "stage.reassigned", &answer)?;
    Ok((answer, vec![change]))
}

/// Skips an optional stage that hasn't passed: records a skipped attempt and moves the track
/// on as if it passed.
///
/// # Errors
///
/// When the stage isn't optional, or a write fails.
pub(crate) fn skip(
    c: &Connection,
    track: WorkspaceExecutionId,
    stage_key: &str,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let (_, graph) = track_graph(c, track)?;
    let stage = stage_of(&graph, stage_key)?.clone();
    if !stage.optional {
        return Err(bad(format!("{stage_key} is required and can't be skipped")));
    }
    let history = latest(c, track)?;
    let open = history.iter().find(|s| {
        s.data.stage_key == stage_key
            && matches!(
                s.data.status,
                StageStatus::Pending | StageStatus::Running | StageStatus::Waiting
            )
    });
    let mut row = match open {
        Some(r) => r.clone(),
        None => {
            let attempt = history
                .iter()
                .filter(|s| s.data.stage_key == stage_key)
                .map(|s| s.data.attempt)
                .max()
                .unwrap_or(0)
                + 1;
            let data = StageExecution {
                workspace_execution_id: track,
                stage_key: stage_key.to_owned(),
                attempt,
                agent_id: None,
                session_id: None,
                status: StageStatus::Pending,
                result: None,
                inputs_json: "{}".to_owned(),
                outputs_json: "{}".to_owned(),
                artifacts_json: "[]".to_owned(),
                error: None,
                started_at: None,
                finished_at: None,
                deadline_at: None,
                received: String::new(),
                start_commit: None,
                end_commit: None,
            };
            repo::insert(c, StageExecutionId::from_parts(at, random_u128()), &data)?
        }
    };
    row.data.status = StageStatus::Skipped;
    row.data.finished_at = Some(at);
    repo::update(c, row.id, &row.data)?;
    let history = counted(c, track, &graph)?;
    let next = unfinished(&graph, &stage, &history)
        .or_else(|| graph.goes(graph.node_of(stage_key), &Condition::Pass))
        .unwrap_or_else(|| END.to_owned());
    let answer = move_track(c, &graph, &row, Ok(next), at)?;
    let change = stage_change(c, &row, "stage.skipped", &answer)?;
    Ok((answer, vec![change]))
}

fn stage_change(
    c: &Connection,
    row: &Record<StageExecution>,
    action: &'static str,
    data: &Value,
) -> Result<Change> {
    let task: String = c.query_row(
        "SELECT tw.task_id FROM workspace_execution we \
         JOIN task_workspace tw ON tw.id = we.task_workspace_id WHERE we.id = ?1",
        [row.data.workspace_execution_id.to_string()],
        |r| r.get(0),
    )?;
    Ok(Change {
        project_id: None,
        entity_type: EntityType::Task,
        entity_id: task,
        action,
        data: Some(data.clone()),
    })
}

/// Records how an attempt ended and moves its track.
fn close(
    c: &Connection,
    mut stage: Record<StageExecution>,
    ending: Ending,
    f: &Finish,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let track = stage.data.workspace_execution_id;
    let (_, graph) = track_graph(c, track)?;
    let def = stage_of(&graph, &stage.data.stage_key)?.clone();
    let mut outputs: Map<String, Value> = f
        .fields
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.trim().to_owned())))
        .collect();
    if ending == Ending::Passed {
        outputs.insert("summary".to_owned(), Value::String(f.text.clone()));
    }
    stage.data.status = match ending {
        Ending::Passed => StageStatus::Passed,
        Ending::Failed => StageStatus::Failed,
        Ending::TimedOut => StageStatus::TimedOut,
    };
    stage.data.outputs_json = Value::Object(outputs).to_string();
    stage.data.artifacts_json = json!(f.artifacts).to_string();
    stage.data.result.clone_from(&f.result);
    stage.data.error = (ending != Ending::Passed).then(|| f.text.clone());
    stage.data.finished_at = Some(at);
    stage.data.end_commit.clone_from(&f.work.commit);
    repo::update(c, stage.id, &stage.data)?;
    files::keep(c, stage.id, &f.work.files, at)?;

    let history = counted(c, track, &graph)?;
    let routed = if f.yours && ending != Ending::Passed {
        turned_down(&graph, &def, &history)
    } else {
        route(&graph, &def, &stage.data, ending, &history)
    };
    let mut answer = move_track(c, &graph, &stage, routed.clone(), at)?;
    let mut changes = Vec::new();
    match &routed {
        Err(reason) => {
            changes.extend(block_task(c, track, reason, at)?);
            answer["reason"] = Value::String(reason.clone());
        }
        Ok(_) if ending == Ending::Passed => {
            changes.extend(super::asks::plan(c, &stage, &def, &f.text, at)?);
        }
        Ok(_) => {}
    }
    let action = match ending {
        Ending::Passed => "stage.passed",
        Ending::Failed => "stage.failed",
        Ending::TimedOut => "stage.timed_out",
    };
    changes.insert(0, stage_change(c, &stage, action, &answer)?);
    Ok((answer, changes))
}

/// Writes the track's new status, stage and progress after `stage`; answers what happened.
fn move_track(
    c: &Connection,
    graph: &Graph,
    stage: &Record<StageExecution>,
    routed: Result<String, String>,
    at: UnixMs,
) -> Result<Value> {
    let track = stage.data.workspace_execution_id;
    let (status, current, next) = match routed.as_deref() {
        Ok(END) => (TrackStatus::Done, None, END.to_owned()),
        Ok(node) => (TrackStatus::Running, Some(node.to_owned()), node.to_owned()),
        Err(_) => (
            TrackStatus::Blocked,
            Some(stage.data.stage_key.clone()),
            String::new(),
        ),
    };
    let progress = if status == TrackStatus::Done {
        100
    } else {
        let back = reopened(c, track)?;
        let back = back.as_ref().map(|b| (b.stage.as_str(), b.at));
        progress(graph, &latest(c, track)?, back)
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
    Ok(json!({
        "stage": stage.data.stage_key,
        "attempt": stage.data.attempt,
        "status": stage.data.status.as_str(),
        "next": next,
        "track": status.as_str(),
    }))
}

/// Ends an attempt whose session can't go on, as failed with `why`: the workflow retries it,
/// follows its fail path or blocks the task.
///
/// # Errors
///
/// A database error, or a bad snapshotted graph.
pub(crate) fn lose(
    c: &Connection,
    stage: Record<StageExecution>,
    why: &str,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let f = Finish {
        text: why.to_owned(),
        ..Finish::default()
    };
    close(c, stage, Ending::Failed, &f, at)
}

/// Blocks a track before `stage` could start, with its task: nobody can run the stage, or its
/// session didn't open. Resuming the track tries again.
///
/// # Errors
///
/// A database error.
pub(crate) fn block_track(
    c: &Connection,
    track: WorkspaceExecutionId,
    stage: &str,
    why: &str,
    at: UnixMs,
) -> Result<Vec<Change>> {
    c.execute(
        "UPDATE workspace_execution SET status = 'blocked',
           current_stage_key = ifnull(current_stage_key, ?2) WHERE id = ?1",
        params![track.to_string(), stage],
    )?;
    block_task(c, track, why, at)
}

/// Moves the track's task to Blocked, remembering the state it was in, with a transition row.
fn block_task(
    c: &Connection,
    track: WorkspaceExecutionId,
    reason: &str,
    at: UnixMs,
) -> Result<Vec<Change>> {
    let task: TaskId = c
        .query_row(
            "SELECT tw.task_id FROM workspace_execution we \
             JOIN task_workspace tw ON tw.id = we.task_workspace_id WHERE we.id = ?1",
            [track.to_string()],
            |r| r.get::<_, String>(0),
        )?
        .parse()?;
    let Some(mut flow) = task_flow::flow(c, task)? else {
        return Ok(Vec::new());
    };
    let from = flow.lifecycle_state;
    let Ok(to) = lifecycle::transition(from, LifecycleEvent::Block, &Guards::default()) else {
        // Already blocked, or in a state that can't block (the track still shows blocked).
        return Ok(Vec::new());
    };
    flow.lifecycle_state = to;
    flow.blocked_from_state = Some(from);
    task_flow::set_flow(c, task, &flow)?;
    repo::insert(
        c,
        TaskTransitionId::from_parts(at, random_u128()),
        &TaskTransition {
            task_id: task,
            from_state: Some(from),
            to_state: to,
            event: LifecycleEvent::Block.as_str().to_owned(),
            actor_kind: TransitionActor::Scheduler,
            actor_id: None,
            reason: Some(reason.to_owned()),
        },
    )?;
    Ok(vec![Change {
        project_id: None,
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "task.lifecycle_changed",
        // Agents of the project read events: the rest stays in the transition.
        data: Some(json!({
            "from": from.as_str(),
            "to": to.as_str(),
            "reason": reason.lines().next().unwrap_or_default(),
        })),
    }])
}
