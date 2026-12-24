//! The task detail's Run and Delivery tabs (step 11.4): reads a workflow task's execution
//! runs (tracks, the snapshotted stages and loops, every attempt and handoff), its newest
//! delivery run, its lifecycle moves and setup decisions; and `stage.action`, which retries,
//! skips, reassigns or resumes one stage of a running track.

use crate::orchestrator::team::AssignmentRole;
use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, ToSql, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{AssignmentId, StageExecutionId, TaskId, WorkspaceExecutionId};
use tako_core::machine::lifecycle::{LifecycleEvent, LifecycleState, unblock_event};
use tako_core::status::{EntityType, StageStatus, TransitionActor};
use tako_core::workflow::{Condition, WorkflowGraph};
use tako_db::repo::execution::StageExecution;
use tako_db::repo::{self, task_flow};
use tako_proto::detail::{
    DetailDecision, DetailDelivery, DetailEdge, DetailFile, DetailRun, DetailStage, DetailTrack,
    DetailTransition, StageActionParams,
};

use super::detail::rows;
use crate::command::Change;
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::{executor, parent::move_task};

/// What the detail adds for a workflow task.
pub(crate) struct Flow {
    /// Runs, newest first.
    pub(crate) runs: Vec<DetailRun>,
    /// The newest delivery run.
    pub(crate) delivery: Option<DetailDelivery>,
    /// Lifecycle moves, newest first.
    pub(crate) transitions: Vec<DetailTransition>,
    /// Setup decisions, newest first.
    pub(crate) decisions: Vec<DetailDecision>,
}

/// Reads the runs, delivery, transitions and decisions of task `id`.
///
/// # Errors
///
/// A database error, or a snapshotted graph that doesn't parse.
pub(crate) fn read(c: &Connection, id: &str) -> Result<Flow> {
    let id = &id as &dyn ToSql;
    let mut runs: Vec<DetailRun> = rows(
        c,
        "SELECT id, run_no, status, reason, started_at, finished_at FROM execution_run
         WHERE task_id = ?1 ORDER BY run_no DESC",
        &[id],
    )?;
    for run in &mut runs {
        let run_id = &run.id as &dyn ToSql;
        let mut tracks: Vec<(DetailTrack, String)> = rows::<TrackRow>(
            c,
            "SELECT we.id, w.short_code AS workspace, wd.name AS workflow, wv.version,
               we.resolved_from, we.status, we.progress, we.current_stage_key, wv.graph_json
             FROM workspace_execution we
             JOIN task_workspace tw ON tw.id = we.task_workspace_id
             JOIN workspace w ON w.id = tw.workspace_id
             JOIN workflow_version wv ON wv.id = we.workflow_version_id
             JOIN workflow_definition wd ON wd.id = wv.definition_id
             WHERE we.run_id = ?1 ORDER BY tw.rowid",
            &[run_id],
        )?
        .into_iter()
        .map(|r| (r.track, r.graph_json))
        .collect();
        for (track, graph) in &mut tracks {
            let graph = WorkflowGraph::from_json(graph)?;
            shape(track, &graph);
            let tid = &track.id as &dyn ToSql;
            track.attempts = rows(
                c,
                "SELECT s.id, s.stage_key, s.attempt, a.name AS agent, s.session_id,
                   (SELECT handle FROM agent_session WHERE id = s.session_id) AS session,
                   s.status, s.result, s.inputs_json, s.outputs_json, s.artifacts_json, s.error,
                   s.started_at, s.finished_at, s.received, s.start_commit, s.end_commit
                 FROM stage_execution s LEFT JOIN agent a ON a.id = s.agent_id
                 WHERE s.workspace_execution_id = ?1 ORDER BY s.rowid",
                &[tid],
            )?;
            for f in rows::<FileRow>(
                c,
                "SELECT f.stage_execution_id AS owner, f.path, f.kind, f.added, f.removed
                 FROM stage_file f JOIN stage_execution s ON s.id = f.stage_execution_id
                 WHERE s.workspace_execution_id = ?1 ORDER BY f.path",
                &[tid],
            )? {
                if let Some(a) = track.attempts.iter_mut().find(|a| a.id == f.owner) {
                    a.files.push(f.file);
                }
            }
            track.handoffs = rows(
                c,
                "SELECT h.from_stage_execution_id AS from_id, h.to_stage_execution_id AS to_id,
                   (SELECT name FROM agent WHERE id = h.from_agent_id) AS from_agent,
                   (SELECT name FROM agent WHERE id = h.to_agent_id) AS to_agent,
                   h.summary, h.created_at
                 FROM agent_handoff h JOIN stage_execution s ON s.id = h.from_stage_execution_id
                 WHERE s.workspace_execution_id = ?1 ORDER BY h.rowid",
                &[tid],
            )?;
        }
        run.tracks = tracks.into_iter().map(|(t, _)| t).collect();
    }
    let mut delivery: Option<DetailDelivery> = rows(
        c,
        "SELECT id, status, started_at, finished_at FROM delivery_run
         WHERE task_id = ?1 ORDER BY id DESC LIMIT 1",
        &[id],
    )?
    .into_iter()
    .next();
    if let Some(d) = &mut delivery {
        d.steps = rows(
            c,
            "SELECT (SELECT w.short_code FROM task_workspace tw
                     JOIN workspace w ON w.id = tw.workspace_id
                     WHERE tw.id = s.task_workspace_id) AS workspace,
               s.step, s.position, s.status, s.detail_json, s.started_at, s.finished_at,
               (SELECT w.default_branch FROM task_workspace tw
                JOIN workspace w ON w.id = tw.workspace_id
                WHERE tw.id = s.task_workspace_id) AS target_branch
             FROM delivery_step s WHERE s.delivery_run_id = ?1 ORDER BY s.position, s.rowid",
            &[&d.id as &dyn ToSql],
        )?;
    }
    let transitions = rows(
        c,
        "SELECT t.from_state, t.to_state, t.event, t.actor_kind,
           CASE WHEN t.actor_kind = 'agent' THEN (SELECT name FROM agent WHERE id = t.actor_id)
           END AS actor, t.reason, t.created_at
         FROM task_transition t WHERE t.task_id = ?1
         ORDER BY t.created_at DESC, t.rowid DESC LIMIT 100",
        &[id],
    )?;
    let decisions = rows(
        c,
        "SELECT d.field, (SELECT w.short_code FROM task_workspace tw
                          JOIN workspace w ON w.id = tw.workspace_id
                          WHERE tw.id = d.task_workspace_id) AS workspace,
           d.value_json, d.reason, d.confidence, d.decided_by,
           d.overrides_id IS NOT NULL AS overrides, d.created_at
         FROM intake_decision d WHERE d.task_id = ?1
         ORDER BY d.created_at DESC, d.rowid DESC LIMIT 100",
        &[id],
    )?;
    Ok(Flow {
        runs,
        delivery,
        transitions,
        decisions,
    })
}

/// A track row with its graph, before the graph is read.
#[derive(serde::Deserialize)]
struct TrackRow {
    #[serde(flatten)]
    track: DetailTrack,
    graph_json: String,
}

/// A changed file with the attempt or commit it belongs to.
#[derive(serde::Deserialize)]
pub(crate) struct FileRow {
    pub(crate) owner: String,
    #[serde(flatten)]
    pub(crate) file: DetailFile,
}

/// Fills a track's stages and edges from its snapshotted graph.
fn shape(track: &mut DetailTrack, graph: &WorkflowGraph) {
    track.stages = graph
        .stages
        .iter()
        .map(|s| DetailStage {
            key: s.key.clone(),
            name: s.name.clone(),
            kind: s.stage_type.as_str().to_owned(),
            role: s.role.clone(),
            optional: s.optional,
            manual: s.mode == tako_core::workflow::ExecutionMode::Manual,
            group: graph.group_of(&s.key).map(|g| g.key.clone()),
            retries: s.max_retries,
        })
        .collect();
    let nodes = graph.nodes();
    // The pass edges stage order implies count too, so the app can draw the graph as it runs.
    let passes = nodes.iter().filter_map(|n| {
        Some(DetailEdge {
            from: n.clone(),
            to: graph.next(n, &Condition::Pass)?,
            on: Condition::Pass.to_string(),
            max_attempts: graph
                .transitions
                .iter()
                .find(|e| e.from == *n && e.on == Condition::Pass)
                .and_then(|e| e.max_attempts),
        })
    });
    let others = graph
        .transitions
        .iter()
        .filter(|e| e.on != Condition::Pass)
        .map(|e| DetailEdge {
            from: e.from.clone(),
            to: e.to.clone(),
            on: e.on.to_string(),
            max_attempts: e.max_attempts,
        });
    track.edges = passes.chain(others).collect();
}

/// `stage.action`: retry, skip, reassign or resume a stage of a running track, or approve or
/// reject a stage that waits for you.
///
/// # Errors
///
/// When the track, stage or agent doesn't exist, the run is over, the action doesn't fit the
/// stage, or a write fails.
pub(crate) fn action(c: &Connection, p: &StageActionParams) -> Result<(Value, Vec<Change>)> {
    let at = now();
    let track: WorkspaceExecutionId = p
        .track
        .parse()
        .map_err(|_| anyhow!("no track {}", p.track))?;
    let (row, graph) = executor::track_graph(c, track)?;
    let (task, running): (String, bool) = c
        .query_row(
            "SELECT tw.task_id, er.status = 'running' FROM workspace_execution we
             JOIN execution_run er ON er.id = we.run_id
             JOIN task_workspace tw ON tw.id = we.task_workspace_id WHERE we.id = ?1",
            [track.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no track {track}"))?;
    if !running {
        bail!("this run is over; start a new run to change it");
    }
    let stage = if p.stage.is_empty() {
        row.data
            .current_stage_key
            .clone()
            .ok_or_else(|| anyhow!("the track has no current stage"))?
    } else {
        p.stage.clone()
    };
    let is_group = graph.parallel.iter().any(|g| g.key == stage);
    if !is_group && !graph.stages.iter().any(|s| s.key == stage) {
        bail!("the workflow has no stage {stage:?}");
    }
    let open = open_attempts(c, track, &stage, &graph)?;
    let (answer, mut changes) = match p.action.as_str() {
        "retry" | "resume" => {
            if p.action == "resume" && !open.is_empty() {
                bail!("{stage} is already going; retry it to start it over");
            }
            for mut a in open {
                a.data.status = StageStatus::Cancelled;
                a.data.error = Some("you retried the stage".to_owned());
                a.data.finished_at = Some(at);
                repo::update(c, a.id, &a.data)?;
            }
            let node = graph
                .group_of(&stage)
                .map_or_else(|| stage.clone(), |g| g.key.clone());
            c.execute(
                "UPDATE workspace_execution SET status = 'running', current_stage_key = ?2,
                   finished_at = NULL WHERE id = ?1",
                params![track.to_string(), node],
            )?;
            let action = if p.action == "retry" {
                "stage.retried"
            } else {
                "track.resumed"
            };
            let answer = json!({ "stage": stage, "action": p.action });
            (answer.clone(), vec![change(&task, action, answer)])
        }
        "skip" => {
            if is_group {
                bail!("skip one stage of the group, not the group");
            }
            executor::skip(c, track, &stage, at)?
        }
        "reassign" => {
            if is_group {
                bail!("reassign one stage of the group, not the group");
            }
            let code = p.agent.as_deref().unwrap_or_default();
            reassign(c, &graph, track, &stage, code, open, at)?
        }
        "approve" | "reject" => {
            if is_group {
                bail!("decide one stage of the group, not the group");
            }
            let note = p.note.as_deref().map(str::trim).filter(|n| !n.is_empty());
            crate::orchestrator::gates::decide(c, track, &stage, p.action == "approve", note, at)?
        }
        other => bail!(
            "unknown stage action {other:?}: use retry, skip, reassign, resume, approve or reject"
        ),
    };
    changes.extend(unblock(c, &task, at)?);
    Ok((answer, changes))
}

/// The attempts of `stage` (or of every member, for a group) that are still going.
fn open_attempts(
    c: &Connection,
    track: WorkspaceExecutionId,
    stage: &str,
    graph: &WorkflowGraph,
) -> Result<Vec<repo::Record<StageExecution>>> {
    let members: Vec<String> = graph
        .parallel
        .iter()
        .find(|g| g.key == stage)
        .map_or_else(|| vec![stage.to_owned()], |g| g.stages.clone());
    Ok(
        repo::list_by::<StageExecution>(c, "workspace_execution_id", &track)?
            .into_iter()
            .filter(|s| {
                members.contains(&s.data.stage_key)
                    && matches!(
                        s.data.status,
                        StageStatus::Pending | StageStatus::Running | StageStatus::Waiting
                    )
            })
            .collect(),
    )
}

/// Gives `stage` to the agent `code`: its role's assignment on the track's workspace moves to
/// that agent, any attempt still going is cancelled, and the scheduler starts the next one.
fn reassign(
    c: &Connection,
    graph: &WorkflowGraph,
    track: WorkspaceExecutionId,
    stage: &str,
    code: &str,
    open: Vec<repo::Record<StageExecution>>,
    at: UnixMs,
) -> Result<(Value, Vec<Change>)> {
    let (agent, name): (String, String) = c
        .query_row(
            "SELECT id, name FROM agent WHERE code_name = ?1 AND status = 'active'",
            [code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no active agent {code:?}"))?;
    let tw: String = c.query_row(
        "SELECT task_workspace_id FROM workspace_execution WHERE id = ?1",
        [track.to_string()],
        |r| r.get(0),
    )?;
    let role = graph
        .stages
        .iter()
        .find(|s| s.key == stage)
        .and_then(|s| s.role.as_deref())
        .and_then(|r| r.parse::<AssignmentRole>().ok())
        .unwrap_or(AssignmentRole::Lead);
    c.execute(
        "UPDATE task_workspace_agent SET unassigned_at = ?3, unassigned_reason = 'reassigned'
         WHERE task_workspace_id = ?1 AND role = ?2 AND unassigned_at IS NULL AND agent_id <> ?4",
        params![tw, role.as_str(), i64::from(at), agent],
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
            role.as_str(),
            role == AssignmentRole::Lead
        ],
    )?;
    let mut changes = Vec::new();
    let agent_id = agent.parse()?;
    for a in open {
        let id: StageExecutionId = a.id;
        let (_, mut ch) = executor::reassign(c, id, agent_id, at)?;
        changes.append(&mut ch);
    }
    let node = graph
        .group_of(stage)
        .map_or_else(|| stage.to_owned(), |g| g.key.clone());
    c.execute(
        "UPDATE workspace_execution SET status = 'running', current_stage_key = ?2,
           finished_at = NULL WHERE id = ?1 AND status IN ('waiting', 'blocked', 'failed')",
        params![track.to_string(), node],
    )?;
    let answer = json!({ "stage": stage, "action": "reassign", "agent": name });
    let task: String = c.query_row(
        "SELECT task_id FROM task_workspace WHERE id = ?1",
        [&tw],
        |r| r.get(0),
    )?;
    changes.push(change(&task, "stage.reassigned", answer.clone()));
    Ok((answer, changes))
}

/// Takes a blocked task back to the state it was blocked in once none of its running run's
/// tracks is blocked any more.
fn unblock(c: &Connection, task: &str, at: UnixMs) -> Result<Vec<Change>> {
    let id: TaskId = task.parse()?;
    let Some(flow) = task_flow::flow(c, id)? else {
        return Ok(Vec::new());
    };
    if flow.lifecycle_state != LifecycleState::Blocked {
        return Ok(Vec::new());
    }
    let still: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM workspace_execution we
           JOIN execution_run er ON er.id = we.run_id AND er.status = 'running'
           WHERE er.task_id = ?1 AND we.status = 'blocked')",
        [task],
        |r| r.get(0),
    )?;
    if still {
        return Ok(Vec::new());
    }
    let event = flow
        .blocked_from_state
        .and_then(unblock_event)
        .unwrap_or(LifecycleEvent::UnblockInProgress);
    Ok(move_task(
        c,
        id,
        event,
        TransitionActor::Human,
        "you resumed a stage",
        at,
    )?
    .into_iter()
    .collect())
}

fn change(task: &str, action: &'static str, data: Value) -> Change {
    Change {
        project_id: None,
        entity_type: EntityType::Task,
        entity_id: task.to_owned(),
        action,
        data: Some(data),
    }
}
