//! The delivery pipeline of a task: what happens once every workspace's workflow is done.
//!
//! [`begin`] takes a pending `delivery_run` (opened by [`super::parent`]), snapshots the pipeline
//! into it and writes its steps. [`deliver`] then does them in order, each marked running before
//! it runs and written down right after, so a restart knows where it was:
//! 1. trial: each task branch is merged into its target branch in a short-lived worktree and
//!    checked there with the workspace's check command ([`crate::detect`]); nothing moves;
//! 2. the merge approval gate, unless the task's autonomy says otherwise
//!    ([`super::autonomy`]): the question says what the trial found, and [`gate`] reads your
//!    decision. Request changes sends every workspace back to Build in the same run
//!    ([`super::control`]), reject cancels the task;
//! 3. merge, in dependency order: only once every workspace merged and checked do the target
//!    branches move. What you approved is merged and nothing newer; when a target branch moved
//!    since the trial the result is checked again, and when a task branch did, the trial and
//!    the question start over;
//! 4. `delivery.health_command`, `delivery.deploy_command` (with `TAKO_DEPLOY_ENV`), the release
//!    tag, and only after all of that the clean-up; then the task is Done.
//!
//! Work that doesn't merge or doesn't pass its check goes back to its developer with the reason,
//! `automation.send_backs` times; anything else that goes wrong blocks the task, and you say how
//! it goes on. A deploy that Tako was stopped in the middle of is never repeated by itself.
//!
//! [`pass`] (the orchestrator's loop) reads and writes the database only; the work runs on a
//! thread of its own, one per project, so a long check holds up no other task's agents.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Map, Value, json};
use tako_config::lookup::{self, Context};
use tako_core::UnixMs;
use tako_core::ids::{
    ApprovalId, DeliveryRunId, DeliveryStepId, ProjectId, SessionId, TaskId, TaskWorkspaceId,
};
use tako_core::machine::lifecycle::LifecycleEvent;
use tako_core::status::{
    ApprovalStatus, ApprovalType, DeliveryRunStatus, DeliveryStepKind, DeliveryStepStatus,
    EntityType, TransitionActor,
};
use tako_db::repo::approval::Approval;
use tako_db::repo::execution::DeliveryStep;
use tako_db::repo::task::Task;
use tako_db::repo::{self, Record};
use tako_git::merge::{Candidate, Delivery, prepare_delivery};
use tako_git::worktree::{self, Layout, TaskRepo};
use tracing::{info, warn};

use super::delivery::{self, Fault, Target};
use super::parent::move_task;
use super::{autonomy, checkup, control};
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::detect;
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;

const DAEMON: Actor = Actor::daemon();
const SCHEDULER: TransitionActor = TransitionActor::Scheduler;

/// How long a check command may run in one workspace.
const VERIFY_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How long `delivery.health_command` may run in one workspace.
const HEALTH_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long `delivery.deploy_command` may run in one workspace.
const DEPLOY_LIMIT: Duration = Duration::from_secs(30 * 60);
/// How often a merge is made again because its target branch moved while it was checked.
const MERGE_TRIES: u32 = 3;

/// The task's workspaces, each after the one it depends on (then in insert order).
fn in_order(c: &Connection, task: TaskId) -> Result<Vec<TaskWorkspaceId>> {
    let rows: Vec<(String, Option<String>)> = {
        let mut stmt = c.prepare(
            "SELECT id, depends_on_task_workspace_id FROM task_workspace
             WHERE task_id = ?1 AND status <> 'abandoned' ORDER BY rowid",
        )?;
        stmt.query_map([task.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let ids: Vec<String> = rows.iter().map(|(id, _)| id.clone()).collect();
    let mut out: Vec<String> = Vec::new();
    let mut left = rows;
    while !left.is_empty() {
        let before = left.len();
        left.retain(|(id, dep)| {
            // A dependency counts only when it is one of this task's workspaces.
            let ready = dep
                .as_ref()
                .is_none_or(|d| out.contains(d) || !ids.contains(d));
            if ready {
                out.push(id.clone());
            }
            !ready
        });
        if left.len() == before {
            // A cycle: keep insert order for the rest.
            out.extend(left.drain(..).map(|(id, _)| id));
        }
    }
    out.iter().map(|s| Ok(s.parse()?)).collect()
}

fn add_step(
    c: &Connection,
    run: DeliveryRunId,
    tw: Option<TaskWorkspaceId>,
    kind: DeliveryStepKind,
    position: u32,
    at: UnixMs,
) -> Result<()> {
    let done = kind == DeliveryStepKind::ChangesReady;
    repo::insert(
        c,
        DeliveryStepId::from_parts(at, random_u128()),
        &DeliveryStep {
            delivery_run_id: run,
            task_workspace_id: tw,
            step: kind,
            position,
            status: if done {
                DeliveryStepStatus::Passed
            } else {
                DeliveryStepStatus::Pending
            },
            detail_json: "{}".to_owned(),
            started_at: done.then_some(at),
            finished_at: done.then_some(at),
        },
    )?;
    Ok(())
}

/// Snapshots and starts every pending delivery (see the module docs).
///
/// # Errors
///
/// A database error.
pub(crate) fn begin(c: &Connection, at: UnixMs) -> Result<(Vec<DeliveryRunId>, Vec<Change>)> {
    let rows: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT id, task_id FROM delivery_run WHERE status = 'pending' ORDER BY rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut started, mut changes) = (Vec::new(), Vec::new());
    for (id, task) in rows {
        let (id, task): (DeliveryRunId, TaskId) = (id.parse()?, task.parse()?);
        let row = repo::get::<Task>(c, task)?.ok_or_else(|| anyhow!("no task {task}"))?;
        let project = row.data.project_id;
        let approval = autonomy::gates(c, &task.to_string())?.merge;
        let order = in_order(c, task)?;
        let source: Option<String> = c.query_row(
            "SELECT source_id FROM task WHERE id = ?1",
            [task.to_string()],
            |r| r.get(0),
        )?;
        let base = Context {
            project: Some(project),
            source: source.map(|s| s.parse()).transpose()?,
            task: Some(task),
            ..Context::default()
        };
        let read = |key: &str, ctx: Context| -> Result<String> {
            Ok(lookup::get(c, key, ctx)?
                .value
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned())
        };
        let release_tag = read(
            "delivery.release_tag",
            Context {
                project: Some(project),
                ..Context::default()
            },
        )?;
        let mut workspaces = Vec::new();
        for tw in &order {
            let ws: String = c.query_row(
                "SELECT workspace_id FROM task_workspace WHERE id = ?1",
                [tw.to_string()],
                |r| r.get(0),
            )?;
            let ctx = Context {
                workspace: Some(ws.parse()?),
                ..base
            };
            workspaces.push(json!({
                "task_workspace": tw.to_string(),
                "health": read("delivery.health_command", ctx)?,
                "deploy": read("delivery.deploy_command", ctx)?,
                "deploy_env": read("delivery.deploy_env", ctx)?,
            }));
        }
        let pipeline = json!({
            "merge_approval": approval,
            "workspaces": workspaces,
            "release_tag": release_tag,
            "cleanup": "after success",
        });
        use DeliveryStepKind as K;
        add_step(c, id, None, K::ChangesReady, 0, at)?;
        for (i, tw) in order.iter().enumerate() {
            let i = u32::try_from(i.min(250)).unwrap_or(0);
            add_step(c, id, Some(*tw), K::Trial, 100 + i, at)?;
            add_step(c, id, Some(*tw), K::Merge, 500 + i, at)?;
        }
        if approval {
            add_step(c, id, None, K::MergeApproval, 400, at)?;
        }
        if workspaces
            .iter()
            .any(|w| !w["deploy"].as_str().unwrap_or_default().is_empty())
        {
            add_step(c, id, None, K::Deploy, 800, at)?;
        }
        if !release_tag.is_empty() {
            add_step(c, id, None, K::Release, 900, at)?;
        }
        add_step(c, id, None, K::Cleanup, 910, at)?;
        add_step(c, id, None, K::Complete, 920, at)?;
        c.execute(
            "UPDATE delivery_run SET status = 'running', pipeline_json = ?2, started_at = ?3
             WHERE id = ?1",
            params![id.to_string(), pipeline.to_string(), at.as_millis()],
        )?;
        changes.push(task_change(
            project,
            task,
            "delivery.started",
            json!({ "delivery": id.to_string() }),
        ));
        started.push(id);
    }
    Ok((started, changes))
}

/// The steps the delivery of `task` will have with the settings as they are, for its page:
/// `trial`, `merge_approval`, `merge`, `deploy`, `release`.
///
/// # Errors
///
/// A database error, or no such task.
pub(crate) fn planned(c: &Connection, task: TaskId) -> Result<Vec<String>> {
    let id = task.to_string();
    let (project, source): (String, Option<String>) = c.query_row(
        "SELECT project_id, source_id FROM task WHERE id = ?1",
        [&id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let project: ProjectId = project.parse()?;
    let base = Context {
        project: Some(project),
        source: source.map(|s| s.parse()).transpose()?,
        task: Some(task),
        ..Context::default()
    };
    let set = |key: &str, ctx: Context| -> Result<bool> {
        let v = lookup::get(c, key, ctx)?.value;
        Ok(!v.as_str().unwrap_or_default().trim().is_empty())
    };
    let places: Vec<String> = c
        .prepare_cached("SELECT workspace_id FROM task_workspace WHERE task_id = ?1")?
        .query_map([&id], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut deploy = false;
    for ws in &places {
        let ctx = Context {
            workspace: Some(ws.parse()?),
            ..base
        };
        deploy = deploy || set("delivery.deploy_command", ctx)?;
    }
    use DeliveryStepKind as K;
    let mut out = vec![K::Trial];
    if autonomy::gates(c, &id)?.merge {
        out.push(K::MergeApproval);
    }
    out.push(K::Merge);
    if deploy {
        out.push(K::Deploy);
    }
    let whole = Context {
        project: Some(project),
        ..Context::default()
    };
    if set("delivery.release_tag", whole)? {
        out.push(K::Release);
    }
    Ok(out.iter().map(|k| k.as_str().to_owned()).collect())
}

fn task_change(project: ProjectId, task: TaskId, action: &'static str, data: Value) -> Change {
    Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action,
        data: Some(data),
    }
}

/// Ends a delivery.
///
/// # Errors
///
/// A database error.
pub(crate) fn end_run(
    c: &Connection,
    run: DeliveryRunId,
    status: DeliveryRunStatus,
    at: UnixMs,
) -> Result<()> {
    c.execute(
        "UPDATE delivery_run SET status = ?2, finished_at = ?3 WHERE id = ?1",
        params![run.to_string(), status.as_str(), at.as_millis()],
    )?;
    Ok(())
}

/// Applies your decision on each delivery waiting at the merge approval gate. Answers the
/// sessions to stop (of a task you cancelled there).
///
/// # Errors
///
/// A database error.
pub(crate) fn gate(c: &Connection, at: UnixMs) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let rows: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT id, task_id FROM delivery_run WHERE status = 'awaiting_approval' ORDER BY rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut kill, mut changes) = (Vec::new(), Vec::new());
    for (id, task) in rows {
        let (id, task): (DeliveryRunId, TaskId) = (id.parse()?, task.parse()?);
        let decision: Option<(String, Option<String>)> = c
            .query_row(
                "SELECT status, decision_note FROM approval
                 WHERE task_id = ?1 AND type = 'merge' ORDER BY rowid DESC LIMIT 1",
                [task.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((status, note)) = decision else {
            continue;
        };
        let settle = |passed: bool| {
            write_step(
                c,
                id,
                DeliveryStepKind::MergeApproval,
                None,
                if passed {
                    DeliveryStepStatus::Passed
                } else {
                    DeliveryStepStatus::Failed
                },
                Some(&json!({ "note": note })),
                at,
            )
        };
        match status.parse::<ApprovalStatus>()? {
            ApprovalStatus::Approved => {
                settle(true)?;
                c.execute(
                    "UPDATE delivery_run SET status = 'running' WHERE id = ?1",
                    [id.to_string()],
                )?;
                changes.extend(move_task(
                    c,
                    task,
                    LifecycleEvent::Approve,
                    TransitionActor::Human,
                    "merge approved",
                    at,
                )?);
            }
            ApprovalStatus::ChangesRequested => {
                settle(false)?;
                let note = note.unwrap_or_else(|| "Changes were requested.".to_owned());
                changes.extend(control::rework(c, task, &note, at)?);
            }
            ApprovalStatus::Rejected => {
                settle(false)?;
                let why = "you rejected the merge";
                let (gone, more) = control::cancel(c, task, LifecycleEvent::Reject, why, at)?;
                kill.extend(gone);
                changes.extend(more);
            }
            _ => {}
        }
    }
    Ok((kill, changes))
}

/// The deliveries with something to do now: running ones that don't wait for you to say how a
/// workspace's merges are checked. Of one project, the oldest comes first.
///
/// # Errors
///
/// A database error.
pub(crate) fn due(c: &Connection) -> Result<Vec<(ProjectId, DeliveryRunId)>> {
    let mut stmt = c.prepare(
        "SELECT t.project_id, d.id FROM delivery_run d JOIN task t ON t.id = d.task_id
         WHERE d.status = 'running' AND NOT EXISTS (
           SELECT 1 FROM delivery_step s JOIN task_workspace tw ON tw.id = s.task_workspace_id
             JOIN approval a ON a.workspace_id = tw.workspace_id AND a.status = 'pending'
           WHERE s.delivery_run_id = d.id AND s.status = 'pending'
             AND s.detail_json ->> '$.waits' = 'check command')
         ORDER BY d.rowid",
    )?;
    let ids = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ids.iter()
        .map(|(p, d)| Ok((p.parse()?, d.parse()?)))
        .collect()
}

/// One step as [`deliver`] reads it.
#[derive(Debug, Clone)]
struct Step {
    kind: DeliveryStepKind,
    tw: Option<TaskWorkspaceId>,
    status: DeliveryStepStatus,
    detail: Map<String, Value>,
}

/// A workspace of the delivery with what it runs after the merge.
#[derive(Debug, Clone)]
struct Place {
    target: Target,
    health: String,
    deploy: String,
    deploy_env: String,
}

/// A delivery as it stands, read under the lock.
struct Plan {
    task: Record<Task>,
    /// In dependency order.
    places: Vec<Place>,
    release_tag: String,
    steps: Vec<Step>,
}

impl Plan {
    /// `None` when the delivery doesn't run (any more).
    fn read(c: &Connection, id: DeliveryRunId) -> Result<Option<Self>> {
        let (task, pipeline, status): (String, String, String) = c.query_row(
            "SELECT task_id, pipeline_json, status FROM delivery_run WHERE id = ?1",
            [id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        if status != DeliveryRunStatus::Running.as_str() {
            return Ok(None);
        }
        let task: TaskId = task.parse()?;
        let task = repo::get::<Task>(c, task)?.ok_or_else(|| anyhow!("no task {task}"))?;
        let pipeline: Value = serde_json::from_str(&pipeline)?;
        let mut all = delivery::targets(c, &task)?;
        let mut places = Vec::new();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        for w in pipeline["workspaces"].as_array().into_iter().flatten() {
            let tw = w["task_workspace"].as_str().unwrap_or_default();
            if let Some(i) = all.iter().position(|t| t.tw.to_string() == tw) {
                places.push(Place {
                    target: all.remove(i),
                    health: text(&w["health"]),
                    deploy: text(&w["deploy"]),
                    deploy_env: text(&w["deploy_env"]),
                });
            }
        }
        let mut stmt = c.prepare(
            "SELECT step, task_workspace_id, status, detail_json FROM delivery_step
             WHERE delivery_run_id = ?1 ORDER BY position, rowid",
        )?;
        let rows = stmt.query_map([id.to_string()], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut steps = Vec::new();
        for row in rows {
            let (kind, tw, status, detail) = row?;
            steps.push(Step {
                kind: kind.parse()?,
                tw: tw.map(|t| t.parse()).transpose()?,
                status: status.parse()?,
                detail: serde_json::from_str(&detail)?,
            });
        }
        Ok(Some(Self {
            task,
            places,
            release_tag: text(&pipeline["release_tag"]),
            steps,
        }))
    }

    fn step(&self, kind: DeliveryStepKind, tw: Option<TaskWorkspaceId>) -> Option<&Step> {
        self.steps.iter().find(|s| s.kind == kind && s.tw == tw)
    }

    /// The first step that isn't done.
    fn next(&self) -> Option<DeliveryStepKind> {
        let open = |s: &&Step| {
            !matches!(
                s.status,
                DeliveryStepStatus::Passed | DeliveryStepStatus::Skipped
            )
        };
        self.steps.iter().find(open).map(|s| s.kind)
    }

    /// Whether any workspace's branch has moved.
    fn landed(&self) -> bool {
        self.steps
            .iter()
            .any(|s| s.kind == DeliveryStepKind::Merge && s.status == DeliveryStepStatus::Passed)
    }

    /// Whether the workspace has a health check that hasn't passed since its merge.
    fn unhealthy(&self, p: &Place) -> bool {
        !p.health.is_empty()
            && self
                .step(DeliveryStepKind::Merge, Some(p.target.tw))
                .is_some_and(|s| !s.detail.contains_key("health"))
    }

    fn key(&self) -> String {
        self.task.data.key.to_string()
    }
}

/// Writes a step: running stamps its start, an end its finish. `detail` is laid over what the
/// step holds.
fn write_step(
    c: &Connection,
    run: DeliveryRunId,
    kind: DeliveryStepKind,
    tw: Option<TaskWorkspaceId>,
    status: DeliveryStepStatus,
    detail: Option<&Value>,
    at: UnixMs,
) -> Result<()> {
    let started = matches!(status, DeliveryStepStatus::Running);
    let over = !matches!(
        status,
        DeliveryStepStatus::Running | DeliveryStepStatus::Pending
    );
    c.execute(
        "UPDATE delivery_step SET status = ?3,
             started_at = CASE WHEN ?4 THEN ?5 WHEN ?6 THEN ifnull(started_at, ?5) END,
             finished_at = CASE WHEN ?6 THEN ?5 END,
             detail_json = json_patch(detail_json, ifnull(?7, '{}'))
         WHERE delivery_run_id = ?1 AND step = ?2 AND task_workspace_id IS ?8",
        params![
            run.to_string(),
            kind.as_str(),
            status.as_str(),
            started,
            at.as_millis(),
            over,
            detail.map(Value::to_string),
            tw.map(|t| t.to_string()),
        ],
    )?;
    Ok(())
}

/// Puts a step back to pending with nothing in it but `keep`.
fn reset_step(
    c: &Connection,
    run: DeliveryRunId,
    kind: DeliveryStepKind,
    tw: Option<TaskWorkspaceId>,
    keep: &Value,
) -> Result<()> {
    c.execute(
        "UPDATE delivery_step SET status = 'pending', started_at = NULL, finished_at = NULL,
             detail_json = ?4
         WHERE delivery_run_id = ?1 AND step = ?2 AND task_workspace_id IS ?3",
        params![
            run.to_string(),
            kind.as_str(),
            tw.map(|t| t.to_string()),
            keep.to_string()
        ],
    )?;
    Ok(())
}

/// Puts a failed delivery back to work where it stopped: what is done stays done. Commits you
/// added meanwhile are seen when it is picked up ([`recover`]).
///
/// # Errors
///
/// A database error.
pub(crate) fn retry(c: &Connection, id: DeliveryRunId) -> Result<()> {
    let run = id.to_string();
    // The deploys that went through stay written down in their step.
    c.execute(
        "UPDATE delivery_step SET status = 'pending', started_at = NULL, finished_at = NULL,
             detail_json = CASE step WHEN 'deploy'
               THEN json_remove(detail_json, '$.running', '$.error') ELSE '{}' END
         WHERE delivery_run_id = ?1 AND status IN ('failed', 'running')",
        [&run],
    )?;
    c.execute(
        "UPDATE delivery_run SET status = 'running', finished_at = NULL WHERE id = ?1",
        [&run],
    )?;
    Ok(())
}

/// Where [`deliver`] works and what it calls back.
pub(crate) struct Site<'a> {
    pub(crate) db: &'a Mutex<Connection>,
    pub(crate) events: &'a Bus,
    pub(crate) layout: &'a Layout,
    /// Called with the task's folder before it is removed.
    pub(crate) leaving: &'a dyn Fn(&Path),
    /// Ends a session's process.
    pub(crate) kill: &'a dyn Fn(SessionId),
}

/// Whether [`deliver`] goes on after a step.
type On = bool;

impl Site<'_> {
    fn plan(&self, id: DeliveryRunId) -> Result<Option<Plan>> {
        Plan::read(&command::lock(self.db), id)
    }

    /// Whether the delivery still runs: you may have cancelled the task meanwhile.
    fn live(&self, id: DeliveryRunId) -> bool {
        live(&command::lock(self.db), id).unwrap_or(false)
    }

    /// Writes with `f` if the delivery still runs. Answers whether it does.
    fn write(
        &self,
        id: DeliveryRunId,
        f: impl FnOnce(&Connection, UnixMs) -> Result<Vec<Change>>,
    ) -> Result<On> {
        command::run(self.db, self.events, &DAEMON, |c| {
            if !live(c, id)? {
                return Ok((false, Vec::new()));
            }
            Ok((true, f(c, now())?))
        })
    }

    /// Writes one step and says so.
    fn mark(
        &self,
        id: DeliveryRunId,
        plan: &Plan,
        kind: DeliveryStepKind,
        tw: Option<TaskWorkspaceId>,
        status: DeliveryStepStatus,
        detail: &Value,
    ) -> Result<On> {
        self.write(id, |c, at| {
            write_step(c, id, kind, tw, status, Some(detail), at)?;
            Ok(vec![stepped(plan, id, kind, status)])
        })
    }

    fn folder(&self, plan: &Plan) -> std::path::PathBuf {
        self.layout.task_dir(&plan.key())
    }
}

fn stepped(
    plan: &Plan,
    id: DeliveryRunId,
    kind: DeliveryStepKind,
    status: DeliveryStepStatus,
) -> Change {
    task_change(
        plan.task.data.project_id,
        plan.task.id,
        "delivery.step",
        json!({ "delivery": id.to_string(), "step": kind.as_str(), "status": status.as_str() }),
    )
}

fn live(c: &Connection, id: DeliveryRunId) -> Result<bool> {
    Ok(c.query_row(
        "SELECT status = 'running' FROM delivery_run WHERE id = ?1",
        [id.to_string()],
        |r| r.get(0),
    )
    .optional()?
    .unwrap_or(false))
}

/// Does what the delivery `id` still has to do, until it is done, fails, or waits for you.
///
/// # Errors
///
/// A database error.
pub(crate) fn deliver(site: &Site<'_>, id: DeliveryRunId) -> Result<()> {
    if !recover(site, id)? {
        return Ok(());
    }
    loop {
        let Some(plan) = site.plan(id)? else {
            return Ok(());
        };
        use DeliveryStepKind as K;
        let merged = !matches!(
            plan.next(),
            Some(K::ChangesReady | K::Trial | K::MergeApproval | K::Merge)
        );
        if merged && plan.places.iter().any(|p| plan.unhealthy(p)) {
            if !health(site, id, &plan)? {
                return Ok(());
            }
            continue;
        }
        let on = match plan.next() {
            Some(K::Trial) => trial(site, id, &plan)?,
            Some(K::MergeApproval) => ask(site, id, &plan)?,
            Some(K::Merge) => merge(site, id, &plan)?,
            Some(K::Deploy) => deploy(site, id, &plan)?,
            Some(K::Release) => release(site, id, &plan)?,
            Some(K::Cleanup) => clean_up(site, id, &plan)?,
            Some(K::Complete) => complete(site, id, &plan)?,
            Some(K::ChangesReady) | None => false,
        };
        if !on {
            return Ok(());
        }
    }
}

/// Sorts out a delivery that is picked up: steps a stopped daemon left running, and a task
/// branch that got commits since the trial.
fn recover(site: &Site<'_>, id: DeliveryRunId) -> Result<On> {
    let Some(plan) = site.plan(id)? else {
        return Ok(false);
    };
    use DeliveryStepKind as K;
    for s in &plan.steps {
        if s.status != DeliveryStepStatus::Running {
            continue;
        }
        if s.kind == K::Deploy {
            let place = s.detail.get("running").and_then(Value::as_str);
            let name = plan
                .places
                .iter()
                .find(|p| place == Some(p.target.tw.to_string().as_str()))
                .map_or("a workspace", |p| p.target.name.as_str());
            let why = format!(
                "Tako was stopped while it deployed {name}, so that deploy may or may not have \
                 happened. Look before you go on: trying again deploys {name} once more"
            );
            fail(site, id, &plan, K::Deploy, None, &Fault::Cant(why))?;
            return Ok(false);
        }
        // Moving a branch is one step for git: it happened or it didn't.
        if s.kind == K::Merge
            && let (Some(tw), Some(commit)) =
                (s.tw, s.detail.get("landing").and_then(Value::as_str))
            && let Some(p) = plan.places.iter().find(|p| p.target.tw == tw)
            && tako_git::branch::contains(&p.target.repo, &p.target.into, commit).unwrap_or(false)
        {
            if !landed(site, id, &plan, tw, commit)? {
                return Ok(false);
            }
            continue;
        }
        let ok = site.write(id, |c, _| {
            reset_step(c, id, s.kind, s.tw, &json!({}))?;
            Ok(Vec::new())
        })?;
        if !ok {
            return Ok(false);
        }
    }
    // What was tried is what you approve and what is merged. A branch that moved on since is
    // tried, and asked about, again.
    let Some(plan) = site.plan(id)? else {
        return Ok(false);
    };
    if plan.landed() {
        return Ok(true);
    }
    let moved: Vec<&Place> = plan
        .places
        .iter()
        .filter(|p| {
            let tried = plan
                .step(K::Trial, Some(p.target.tw))
                .filter(|s| s.status == DeliveryStepStatus::Passed)
                .and_then(|s| s.detail.get("commit"))
                .and_then(Value::as_str);
            // A branch that is gone: the commit is known, and it is what gets merged.
            tried.is_some_and(|t| tip(&p.target).is_ok_and(|now| now != t))
        })
        .collect();
    if moved.is_empty() {
        return Ok(true);
    }
    let names: Vec<&str> = moved.iter().map(|p| p.target.name.as_str()).collect();
    let again = json!({ "again": format!("{} got new commits", names.join(" and ")) });
    site.write(id, |c, _| {
        for p in &moved {
            reset_step(c, id, K::Trial, Some(p.target.tw), &json!({}))?;
            // The Git tab reads this branch again.
            c.execute(
                "UPDATE task_workspace SET commits_read_at = NULL WHERE id = ?1",
                [p.target.tw.to_string()],
            )?;
        }
        reset_step(c, id, K::MergeApproval, None, &again)?;
        Ok(Vec::new())
    })
}

/// The commit the task branch is at.
fn tip(t: &Target) -> Result<String, tako_git::GitError> {
    tako_git::branch::resolve(&t.repo, &format!("refs/heads/{}", t.branch))
}

/// Whether an agent ever had a session in the workspace of the task.
fn worked_on(c: &Connection, tw: TaskWorkspaceId) -> Result<bool> {
    Ok(c.query_row(
        "SELECT EXISTS (SELECT 1 FROM agent_session WHERE task_workspace_id = ?1)
           OR EXISTS (SELECT 1 FROM stage_execution s
                      JOIN workspace_execution we ON we.id = s.workspace_execution_id
                      WHERE we.task_workspace_id = ?1 AND s.agent_id IS NOT NULL)",
        [tw.to_string()],
        |r| r.get(0),
    )?)
}

/// What a merge in a short-lived worktree came to.
enum Tried {
    /// It merges, and its check passed (or there is nothing to run).
    Ready(Candidate, Checked),
    /// Nobody has said how merges in this workspace are checked.
    NoCheck,
    Failed(Fault),
}

/// A checked merge.
struct Checked {
    tree: String,
    /// The command that was run; none when the workspace has nothing to run.
    command: Option<String>,
    seconds: u64,
}

/// Merges `commit` of the task branch into a copy of its target branch and checks the result,
/// unless its tree is `verified` already.
fn attempt(
    site: &Site<'_>,
    id: DeliveryRunId,
    plan: &Plan,
    t: &Target,
    commit: &str,
    verified: Option<&str>,
) -> Tried {
    let key = plan.key();
    let task = TaskRepo {
        repo: &t.repo,
        workspace: &t.short,
        key: &key,
        task_branch: &t.branch,
    };
    let candidate = match prepare_delivery(site.layout, task, &t.into, Some(commit)) {
        Ok(Delivery::Ready(c)) => c,
        Ok(Delivery::Conflict { files }) => {
            let why = format!("{} conflicts with {}", t.branch, t.into);
            return Tried::Failed(Fault::Work(
                why,
                format!("Conflicting files: {}", files.join(", ")),
            ));
        }
        Err(e) => {
            return Tried::Failed(Fault::Cant(format!(
                "{} can't be merged into {}: {e}",
                t.branch, t.into
            )));
        }
    };
    let give_up = |fault: Tried| {
        discard(t, &candidate);
        fault
    };
    let tree = match candidate.tree(&t.repo) {
        Ok(tree) => tree,
        Err(e) => {
            return give_up(Tried::Failed(Fault::Cant(format!(
                "reading the merge: {e}"
            ))));
        }
    };
    if verified == Some(tree.as_str()) {
        let checked = Checked {
            tree,
            command: None,
            seconds: 0,
        };
        return Tried::Ready(candidate, checked);
    }
    let command = if t.verify.is_empty() {
        // Your repository says how merges are checked, never the branch: it could bring its own.
        match detect::verify(&t.repo) {
            Some(found) => found.command,
            None => return give_up(Tried::NoCheck),
        }
    } else {
        t.verify.clone()
    };
    if command == detect::NONE {
        let checked = Checked {
            tree,
            command: None,
            seconds: 0,
        };
        return Tried::Ready(candidate, checked);
    }
    let started = Instant::now();
    let ran = delivery::command(
        &site.folder(plan),
        &t.short,
        &command,
        "verify",
        &candidate.dir,
        VERIFY_LIMIT,
        &[],
        &|| !site.live(id),
    );
    match ran {
        Ok(()) => {
            let checked = Checked {
                tree,
                command: Some(command),
                seconds: started.elapsed().as_secs(),
            };
            Tried::Ready(candidate, checked)
        }
        Err(Fault::Work(_, output)) => give_up(Tried::Failed(Fault::Work(
            format!("`{command}` fails on the merge into {}", t.into),
            output,
        ))),
        Err(cant) => give_up(Tried::Failed(cant)),
    }
}

fn discard(t: &Target, c: &Candidate) {
    if let Err(e) = c.discard(&t.repo) {
        warn!(workspace = %t.short, "removing the merge worktree failed: {e}");
    }
}

/// Tries the first workspace's merge that hasn't been tried.
fn trial(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    use DeliveryStepStatus as S;
    let kind = DeliveryStepKind::Trial;
    let Some(t) = plan.places.iter().map(|p| &p.target).find(|t| {
        plan.step(kind, Some(t.tw))
            .is_some_and(|s| s.status != S::Passed)
    }) else {
        // A workspace that is gone from the task: its step has nothing to do.
        return site.write(id, |c, _| {
            c.execute(
                "UPDATE delivery_step SET status = 'skipped'
                 WHERE delivery_run_id = ?1 AND step IN ('trial', 'merge') AND status <> 'passed'",
                [id.to_string()],
            )?;
            Ok(Vec::new())
        });
    };
    if !site.mark(id, plan, kind, Some(t.tw), S::Running, &json!({}))? {
        return Ok(false);
    }
    let commit = match tip(t) {
        Ok(tip) => tip,
        // A workspace whose stages were all yours has no branch, and nothing to merge.
        Err(_) if !worked_on(&command::lock(site.db), t.tw)? => {
            match tako_git::branch::resolve(&t.repo, &format!("refs/heads/{}", t.into)) {
                Ok(base) => base,
                Err(e) => {
                    let why = format!("the branch {} can't be read: {e}", t.into);
                    return fail(site, id, plan, kind, Some(t), &Fault::Cant(why));
                }
            }
        }
        Err(e) => {
            let why = format!("the branch {} can't be read: {e}", t.branch);
            return fail(site, id, plan, kind, Some(t), &Fault::Cant(why));
        }
    };
    match attempt(site, id, plan, t, &commit, None) {
        Tried::Ready(candidate, checked) => {
            let brings = candidate.brings(&t.repo, &commit).unwrap_or_default();
            discard(t, &candidate);
            let sum = |f: fn(&tako_git::changes::Change) -> Option<u32>| {
                brings.files.iter().filter_map(f).sum::<u32>()
            };
            let detail = json!({
                "commit": commit,
                "into": t.into,
                "tree": checked.tree,
                "check": checked.command,
                "seconds": checked.seconds,
                "commits": brings.commits,
                "files": brings.files.len(),
                "added": sum(|f| f.added),
                "removed": sum(|f| f.removed),
            });
            site.mark(id, plan, kind, Some(t.tw), S::Passed, &detail)
        }
        Tried::NoCheck => {
            // Asked once per workspace; the delivery goes on with your answer.
            site.write(id, |c, at| {
                let waits = json!({ "waits": "check command" });
                reset_step(c, id, kind, Some(t.tw), &waits)?;
                checkup::ask(c, t.workspace, at)
            })?;
            Ok(false)
        }
        Tried::Failed(fault) => fail(site, id, plan, kind, Some(t), &fault),
    }
}

/// `3 commits, 7 files, +120 -14`.
fn size(d: &Map<String, Value>) -> String {
    let n = |k: &str| d.get(k).and_then(Value::as_u64).unwrap_or(0);
    let many = |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    format!(
        "{}, {}, +{} -{}",
        many(n("commits"), "commit"),
        many(n("files"), "file"),
        n("added"),
        n("removed")
    )
}

/// What the trial of one workspace found, in one line.
fn finding(name: &str, d: &Map<String, Value>) -> String {
    let text = |k: &str| d.get(k).and_then(Value::as_str);
    let check = match text("check") {
        Some(cmd) => {
            let s = d.get("seconds").and_then(Value::as_u64).unwrap_or(0);
            let took = if s >= 60 {
                format!("{} min {} s", s / 60, s % 60)
            } else {
                format!("{s} s")
            };
            format!("`{cmd}` passed in {took}")
        }
        None => "nothing was run to check it".to_owned(),
    };
    let commit = text("commit").map_or("", |c| c.get(..7).unwrap_or(c));
    format!(
        "{name} at {commit} merges cleanly into {}, and {check}. {}.",
        text("into").unwrap_or("its branch"),
        size(d)
    )
}

/// Asks you to approve the merge, with what the trial found.
fn ask(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    let step = plan.step(DeliveryStepKind::MergeApproval, None);
    let mut lines: Vec<String> = Vec::new();
    if let Some(why) = step
        .and_then(|s| s.detail.get("again"))
        .and_then(Value::as_str)
    {
        lines.push(format!(
            "{why} since you were asked, so nothing is merged yet. This is how it stands now."
        ));
    }
    for p in &plan.places {
        if let Some(s) = plan.step(DeliveryStepKind::Trial, Some(p.target.tw)) {
            lines.push(finding(&p.target.name, &s.detail));
        }
    }
    let task = &plan.task;
    site.write(id, |c, at| {
        let approval = ApprovalId::from_parts(at, random_u128());
        repo::insert(
            c,
            approval,
            &Approval {
                project_id: task.data.project_id,
                task_id: Some(task.id),
                requested_by_agent_id: None,
                approval_type: ApprovalType::Merge,
                title: format!("Merge {}?", task.data.key),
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
        c.execute(
            "UPDATE delivery_run SET status = 'awaiting_approval' WHERE id = ?1",
            [id.to_string()],
        )?;
        let mut changes = vec![Change {
            project_id: Some(task.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: approval.to_string(),
            action: "approval.created",
            data: Some(json!({ "type": "merge", "delivery": id.to_string() })),
        }];
        changes.extend(move_task(
            c,
            task.id,
            LifecycleEvent::RequestApproval,
            SCHEDULER,
            "merge approval",
            at,
        )?);
        Ok(changes)
    })?;
    Ok(false)
}

/// Merges and checks every workspace that hasn't merged, then moves their target branches.
fn merge(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    use DeliveryStepStatus as S;
    let kind = DeliveryStepKind::Merge;
    let open: Vec<&Place> = plan
        .places
        .iter()
        .filter(|p| {
            plan.step(kind, Some(p.target.tw))
                .is_some_and(|s| s.status != S::Passed)
        })
        .collect();
    if open.is_empty() {
        return Ok(false);
    }
    // You may have asked for a say since the delivery began.
    if plan.step(DeliveryStepKind::MergeApproval, None).is_none() {
        let task = plan.task.id;
        let mut asks = false;
        let on = site.write(id, |c, at| {
            asks = autonomy::gates(c, &task.to_string())?.merge;
            if asks {
                add_step(c, id, None, DeliveryStepKind::MergeApproval, 400, at)?;
            }
            Ok(Vec::new())
        })?;
        if asks || !on {
            return Ok(on);
        }
    }
    let mut ready: Vec<(&Target, Candidate)> = Vec::new();
    let mut trouble: Option<(&Target, Fault)> = None;
    for t in open.iter().map(|p| &p.target) {
        if !site.mark(id, plan, kind, Some(t.tw), S::Running, &json!({}))? {
            break;
        }
        let trial = plan
            .step(DeliveryStepKind::Trial, Some(t.tw))
            .map(|s| &s.detail);
        let tried = |k: &str| trial.and_then(|d| d.get(k)).and_then(Value::as_str);
        let Some(commit) = tried("commit") else {
            trouble = Some((t, Fault::Cant("the merge was never tried".into())));
            break;
        };
        match attempt(site, id, plan, t, commit, tried("tree")) {
            Tried::Ready(c, _) => ready.push((t, c)),
            Tried::NoCheck => {
                trouble = Some((t, Fault::Cant(format!("{} has no check command", t.name))));
                break;
            }
            Tried::Failed(fault) => {
                trouble = Some((t, fault));
                break;
            }
        }
    }
    let give_up = |ready: &[(&Target, Candidate)]| {
        for (t, c) in ready {
            discard(t, c);
        }
    };
    if let Some((t, fault)) = trouble {
        give_up(&ready);
        return fail(site, id, plan, kind, Some(t), &fault);
    }
    if ready.len() < open.len() || !site.live(id) {
        give_up(&ready);
        return Ok(false);
    }
    // Every workspace merged and passed: now move the target branches.
    for i in 0..ready.len() {
        let (t, c) = &ready[i];
        let landing = json!({ "landing": c.commit });
        if !site.mark(id, plan, kind, Some(t.tw), S::Running, &landing)? {
            give_up(&ready[i..]);
            return Ok(false);
        }
        if let Err(e) = c.land(&t.repo) {
            give_up(&ready[i..]);
            let moved = tako_git::branch::resolve(&t.repo, &format!("refs/heads/{}", t.into))
                .is_ok_and(|now| now != c.base);
            let tries = plan
                .step(kind, Some(t.tw))
                .and_then(|s| s.detail.get("tries"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            if moved && tries < u64::from(MERGE_TRIES) {
                // Somebody committed there meanwhile: merge onto that, and check it again.
                return site.write(id, |c, _| {
                    reset_step(c, id, kind, Some(t.tw), &json!({ "tries": tries + 1 }))?;
                    Ok(Vec::new())
                });
            }
            let why = format!("{} can't take the merge: {e}", t.into);
            return fail(site, id, plan, kind, Some(t), &Fault::Cant(why));
        }
        if !landed(site, id, plan, t.tw, &c.commit)? {
            give_up(&ready[i..]);
            return Ok(false);
        }
        discard(t, c);
    }
    Ok(true)
}

/// Runs the health checks of the merged workspaces that haven't passed theirs.
fn health(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    let kind = DeliveryStepKind::Merge;
    for p in plan.places.iter().filter(|p| plan.unhealthy(p)) {
        let t = &p.target;
        let ran = delivery::command(
            &site.folder(plan),
            &t.short,
            &p.health,
            "health check",
            &t.repo,
            HEALTH_LIMIT,
            &[],
            &|| !site.live(id),
        );
        if let Err(fault) = ran {
            // The merge stands: whether that is work for the agents is for you to say.
            let why = match fault {
                Fault::Work(why, output) => format!("{why} after the merge: {output}"),
                Fault::Cant(why) => why,
            };
            return fail(site, id, plan, kind, Some(t), &Fault::Cant(why));
        }
        let detail = json!({ "health": "passed" });
        if !site.mark(
            id,
            plan,
            kind,
            Some(t.tw),
            DeliveryStepStatus::Passed,
            &detail,
        )? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Writes down that a workspace's target branch moved to `commit`.
fn landed(
    site: &Site<'_>,
    id: DeliveryRunId,
    plan: &Plan,
    tw: TaskWorkspaceId,
    commit: &str,
) -> Result<On> {
    site.write(id, |c, at| {
        let detail = json!({ "merge_commit": commit, "landing": null });
        let (kind, passed) = (DeliveryStepKind::Merge, DeliveryStepStatus::Passed);
        write_step(c, id, kind, Some(tw), passed, Some(&detail), at)?;
        c.execute(
            "UPDATE task_workspace SET status = 'merged', merged_at = ifnull(merged_at, ?2),
                 merge_commit = CASE status WHEN 'merged' THEN ifnull(merge_commit, ?3) ELSE ?3 END
             WHERE id = ?1",
            params![tw.to_string(), at.as_millis(), commit],
        )?;
        Ok(vec![stepped(plan, id, kind, passed)])
    })
}

/// Deploys every workspace that has a deploy command and isn't deployed yet, each written down
/// before it starts and once it is through.
fn deploy(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    use DeliveryStepStatus as S;
    let kind = DeliveryStepKind::Deploy;
    let mut done: BTreeMap<String, String> = plan
        .step(kind, None)
        .and_then(|s| s.detail.get("done"))
        .and_then(|d| serde_json::from_value(d.clone()).ok())
        .unwrap_or_default();
    for p in plan.places.iter().filter(|p| !p.deploy.is_empty()) {
        let (t, tw) = (&p.target, p.target.tw.to_string());
        if done.contains_key(&tw) {
            continue;
        }
        let running = json!({ "running": tw, "done": done });
        if !site.mark(id, plan, kind, None, S::Running, &running)? {
            return Ok(false);
        }
        let env = [("TAKO_DEPLOY_ENV", p.deploy_env.as_str())];
        let ran = delivery::command(
            &site.folder(plan),
            &t.short,
            &p.deploy,
            "deploy",
            &t.repo,
            DEPLOY_LIMIT,
            if p.deploy_env.is_empty() { &[] } else { &env },
            // Half a deploy is worse than one you no longer want.
            &|| false,
        );
        if let Err(fault) = ran {
            let why = match fault {
                Fault::Work(why, output) => format!("{why} in {}: {output}", t.name),
                Fault::Cant(why) => format!("{} in {}", why, t.name),
            };
            return fail(site, id, plan, kind, None, &Fault::Cant(why));
        }
        let to = if p.deploy_env.is_empty() {
            String::new()
        } else {
            format!(" to {}", p.deploy_env)
        };
        done.insert(tw, format!("{}: deployed{to}", t.short));
    }
    let lines: Vec<&String> = done.values().collect();
    let detail = json!({ "running": null, "done": done, "lines": lines });
    site.mark(id, plan, kind, None, S::Passed, &detail)
}

/// Puts the release tag on each merge.
fn release(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    use DeliveryStepStatus as S;
    let kind = DeliveryStepKind::Release;
    if !site.mark(id, plan, kind, None, S::Running, &json!({}))? {
        return Ok(false);
    }
    let name = plan.release_tag.replace("{key}", &plan.key());
    let mut tags = Vec::new();
    for t in plan.places.iter().map(|p| &p.target) {
        let commit = plan
            .step(DeliveryStepKind::Merge, Some(t.tw))
            .and_then(|s| s.detail.get("merge_commit"))
            .and_then(Value::as_str)
            .map_or_else(|| format!("refs/heads/{}", t.into), str::to_owned);
        if let Err(e) = tako_git::branch::tag(&t.repo, &name, &commit) {
            let why = format!("tagging {name} in {} failed: {e}", t.name);
            return fail(site, id, plan, kind, None, &Fault::Cant(why));
        }
        tags.push(format!("{}: {name}", t.short));
    }
    site.mark(id, plan, kind, None, S::Passed, &json!({ "tags": tags }))
}

/// Removes the task's worktrees and merged branches. What can't be removed is kept and said.
fn clean_up(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    use DeliveryStepStatus as S;
    let kind = DeliveryStepKind::Cleanup;
    if !site.mark(id, plan, kind, None, S::Running, &json!({}))? {
        return Ok(false);
    }
    let key = plan.key();
    (site.leaving)(&site.folder(plan));
    let mut lines = Vec::new();
    for t in plan.places.iter().map(|p| &p.target) {
        let task = TaskRepo {
            repo: &t.repo,
            workspace: &t.short,
            key: &key,
            task_branch: &t.branch,
        };
        match worktree::cleanup(site.layout, task) {
            Ok(c) => lines.push(format!(
                "{}: {} worktrees removed, {} with changes kept",
                t.short,
                c.removed.len(),
                c.dirty.len()
            )),
            Err(e) => {
                warn!(workspace = %t.short, "delivery cleanup failed: {e}");
                lines.push(format!("{}: cleanup failed: {e}", t.short));
            }
        }
        if let Err(e) = tako_git::branch::delete_merged(&t.repo, &t.branch, &t.into) {
            lines.push(format!("{}: {} kept: {e}", t.short, t.branch));
        }
    }
    site.mark(id, plan, kind, None, S::Passed, &json!({ "lines": lines }))
}

/// The task is Done; its sessions end.
fn complete(site: &Site<'_>, id: DeliveryRunId, plan: &Plan) -> Result<On> {
    let mut kill = Vec::new();
    site.write(id, |c, at| {
        let (kind, passed) = (DeliveryStepKind::Complete, DeliveryStepStatus::Passed);
        write_step(c, id, kind, None, passed, None, at)?;
        end_run(c, id, DeliveryRunStatus::Done, at)?;
        let task = plan.task.id;
        c.execute(
            "UPDATE task SET completed_at = ?2 WHERE id = ?1",
            params![task.to_string(), at.as_millis()],
        )?;
        let mut changes: Vec<Change> = move_task(
            c,
            task,
            LifecycleEvent::Complete,
            SCHEDULER,
            "delivered",
            at,
        )?
        .into_iter()
        .collect();
        let (gone, more) = delivery::wind_down(c, &plan.task, true)?;
        kill = gone;
        changes.extend(more);
        changes.push(task_change(
            plan.task.data.project_id,
            task,
            "delivery.done",
            json!({
                "delivery": id.to_string(),
                "key": plan.key(),
                "title": plan.task.data.title,
            }),
        ));
        Ok(changes)
    })?;
    for s in kill {
        (site.kill)(s);
    }
    Ok(false)
}

/// What the developer is told about a merge that didn't work out.
fn rework_note(t: &Target, kind: DeliveryStepKind, why: &str, output: &str) -> String {
    let when = if kind == DeliveryStepKind::Trial {
        "tried"
    } else {
        "made"
    };
    format!(
        "Tako {when} the merge of {} into {} and it didn't work out: {why}.\n\n{output}\n\n\
         Merge {} into your branch, settle what clashes, make the check pass and commit.",
        t.branch, t.into, t.into
    )
}

/// Ends the delivery at a step that went wrong. The work goes back to its developer while it may
/// (see the module docs); otherwise the task blocks, and you are asked how it goes on.
fn fail(
    site: &Site<'_>,
    id: DeliveryRunId,
    plan: &Plan,
    kind: DeliveryStepKind,
    target: Option<&Target>,
    fault: &Fault,
) -> Result<On> {
    let (task, project) = (plan.task.id, plan.task.data.project_id);
    let why = match target {
        Some(t) => format!("{}: {}", t.name, fault.summary()),
        None => fault.summary().to_owned(),
    };
    site.write(id, |c, at| {
        let output = match fault {
            Fault::Work(_, output) => output.as_str(),
            Fault::Cant(_) => "",
        };
        let detail = json!({ "error": why, "output": output });
        let failed = DeliveryStepStatus::Failed;
        write_step(c, id, kind, target.map(|t| t.tw), failed, Some(&detail), at)?;
        // The others that were under way stopped with it.
        c.execute(
            "UPDATE delivery_step SET status = 'pending', started_at = NULL
             WHERE delivery_run_id = ?1 AND status = 'running'",
            [id.to_string()],
        )?;
        end_run(c, id, DeliveryRunStatus::Failed, at)?;
        if let (Some(t), Fault::Work(summary, output)) = (target, fault) {
            let note = rework_note(t, kind, summary, output);
            if let Some(mut changes) = control::send_back_alone(c, id, t.tw, &note, at)? {
                changes.push(task_change(
                    project,
                    task,
                    "delivery.sent_back",
                    json!({ "delivery": id.to_string(), "workspace": t.short, "reason": why }),
                ));
                return Ok(changes);
            }
        }
        let reason = if output.is_empty() {
            why.clone()
        } else {
            format!("{why}\n{output}")
        };
        let mut changes = vec![task_change(
            project,
            task,
            "delivery.failed",
            json!({ "delivery": id.to_string(), "reason": why }),
        )];
        changes.extend(move_task(
            c,
            task,
            LifecycleEvent::Block,
            SCHEDULER,
            &reason,
            at,
        )?);
        Ok(changes)
    })?;
    Ok(false)
}

/// The projects with a delivery thread.
static BUSY: Mutex<Option<HashSet<ProjectId>>> = Mutex::new(None);

/// Takes `project` for one thread, or says that it has one.
fn take(project: ProjectId) -> bool {
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    busy.get_or_insert_default().insert(project)
}

/// The next delivery of `project`; with none left the thread gives the project back, in one step
/// with the look, so a delivery that comes up meanwhile gets a thread of its own.
fn next(
    db: &Mutex<Connection>,
    project: ProjectId,
    seen: &[DeliveryRunId],
) -> Option<DeliveryRunId> {
    let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
    let found = due(&command::lock(db))
        .inspect_err(|e| warn!("pipeline: listing deliveries failed: {e:#}"))
        .unwrap_or_default()
        .into_iter()
        .find(|(p, d)| *p == project && !seen.contains(d))
        .map(|(_, d)| d);
    if found.is_none() {
        busy.get_or_insert_default().remove(&project);
    }
    found
}

/// Gives the project back when its thread panics.
struct Held(ProjectId);

impl Drop for Held {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
            busy.get_or_insert_default().remove(&self.0);
        }
    }
}

/// One pass: starts pending deliveries, applies your decisions, and sees that every project with
/// something to deliver has a thread at it.
pub(crate) fn pass(registry: &Arc<Registry>, layout: &Layout) {
    let (db, events) = (registry.db(), registry.events());
    if let Err(e) = command::run(db, events, &DAEMON, |c| begin(c, now())) {
        warn!("pipeline: starting deliveries failed: {e:#}");
    }
    match command::run(db, events, &DAEMON, |c| gate(c, now())) {
        Ok(kill) => kill.into_iter().for_each(|s| registry.kill(s)),
        Err(e) => warn!("pipeline: approval gate failed: {e:#}"),
    }
    let projects: Vec<ProjectId> = match due(&command::lock(db)) {
        Ok(d) => d.into_iter().map(|(p, _)| p).collect(),
        Err(e) => {
            warn!("pipeline: listing deliveries failed: {e:#}");
            return;
        }
    };
    for project in projects {
        if !take(project) {
            continue;
        }
        let (registry, layout) = (Arc::clone(registry), layout.clone());
        let started = std::thread::Builder::new()
            .name("tako-deliver".into())
            .spawn(move || work(&registry, &layout, project));
        if let Err(e) = started {
            warn!("pipeline: no thread to deliver on: {e}");
            let mut busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner);
            busy.get_or_insert_default().remove(&project);
        }
    }
}

/// Delivers what `project` has, one after the other.
fn work(registry: &Arc<Registry>, layout: &Layout, project: ProjectId) {
    let _held = Held(project);
    let site = Site {
        db: registry.db(),
        events: registry.events(),
        layout,
        leaving: &|dir| registry.shells().stop_in(|cwd| cwd.starts_with(dir)),
        kill: &|s| registry.kill(s),
    };
    // One that errors isn't tried over and over by this thread; the loop's next pass does.
    let mut seen = Vec::new();
    while let Some(id) = next(site.db, project, &seen) {
        info!(delivery = %id, "pipeline: delivering");
        if let Err(e) = deliver(&site, id) {
            warn!("pipeline: delivery {id} failed: {e:#}");
        }
        seen.push(id);
    }
}
