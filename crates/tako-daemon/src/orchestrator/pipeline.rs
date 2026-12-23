//! Step 10.7, the delivery pipeline of a task.
//!
//! [`begin`] takes a pending `delivery_run` (opened by [`super::parent`] when every track is
//! done), snapshots the pipeline into it and writes its steps: changes ready, the merge approval
//! gate (unless `automation.auto_merge`), a merge per workspace in dependency order (a workspace
//! after the one it depends on), release (when `delivery.release_tag` is set), cleanup and
//! complete. With the gate on, the task goes to Awaiting Approval with a merge approval; [`gate`]
//! reads your decision: approve goes on, request changes opens a new run (In Progress), reject
//! archives the task. The question is about the commits the branches had when it was asked: when
//! one has moved on by the time you approve, you are asked again, and what is merged is always
//! the commit you approved.
//!
//! [`deliver`] does the git work outside the database lock ([`super::delivery`]): each task
//! branch is merged into its default branch in a short-lived worktree and
//! verified with `verify.command`; only when every workspace merged and verified do the default
//! branches move. Then `delivery.health_command` runs in each repo, then
//! `delivery.deploy_command` (step 11.7, with `TAKO_DEPLOY_ENV` from `delivery.deploy_env`),
//! the release tag goes on each
//! merge commit, and only after all of that succeeded are the task's worktrees and merged
//! branches cleaned up and the task Done. Any failure fails the delivery and blocks the task
//! (remembering In Progress), with every worktree left as it was.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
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
use tako_git::worktree::{self, Layout, TaskRepo};
use tracing::{info, warn};

use super::delivery::{self, Outcome, Target};
use super::parent::move_task;
use super::queue::setting;
use super::scheduler;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;

const DAEMON: Actor = Actor::daemon();
const SCHEDULER: TransitionActor = TransitionActor::Scheduler;

/// How long `delivery.health_command` may run in one workspace.
const HEALTH_LIMIT: Duration = Duration::from_secs(10 * 60);
/// How long `delivery.deploy_command` may run in one workspace.
const DEPLOY_LIMIT: Duration = Duration::from_secs(30 * 60);

fn text(c: &Connection, project: ProjectId, key: &str) -> Result<String> {
    Ok(setting(c, project, key)?
        .as_str()
        .unwrap_or_default()
        .to_owned())
}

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

fn step(
    c: &Connection,
    run: DeliveryRunId,
    tw: Option<TaskWorkspaceId>,
    kind: DeliveryStepKind,
    position: u32,
    detail: &Value,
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
            detail_json: detail.to_string(),
            started_at: done.then_some(at),
            finished_at: done.then_some(at),
        },
    )?;
    Ok(())
}

/// The commit each task branch is at, by task workspace; none for a branch that can't be read.
pub(crate) type Tips = HashMap<String, Option<String>>;

/// Reads the task branches of the deliveries that start or that you just approved. Git runs off
/// the database lock.
///
/// # Errors
///
/// A database error.
pub(crate) fn tips(db: &Mutex<Connection>) -> Result<Tips> {
    let rows: Vec<(String, String, String)> = command::lock(db)
        .prepare_cached(
            "SELECT tw.id, w.path, tw.branch FROM delivery_run d
             JOIN task_workspace tw ON tw.task_id = d.task_id AND tw.status <> 'abandoned'
             JOIN workspace w ON w.id = tw.workspace_id
             WHERE d.status = 'pending' OR (d.status = 'awaiting_approval'
               AND (SELECT a.status FROM approval a WHERE a.task_id = d.task_id
                      AND a.type = 'merge' ORDER BY a.rowid DESC LIMIT 1) = 'approved')",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows
        .into_iter()
        .map(|(tw, repo, branch)| {
            let tip = tako_git::branch::resolve(Path::new(&repo), &format!("refs/heads/{branch}"))
                .inspect_err(|e| warn!("pipeline: reading {branch} failed: {e}"))
                .ok();
            (tw, tip)
        })
        .collect())
}

/// Asks you to approve the merge of `task`.
fn ask(c: &Connection, task: &Record<Task>, body: String, at: UnixMs) -> Result<ApprovalId> {
    let id = ApprovalId::from_parts(at, random_u128());
    repo::insert(
        c,
        id,
        &Approval {
            project_id: task.data.project_id,
            task_id: Some(task.id),
            requested_by_agent_id: None,
            approval_type: ApprovalType::Merge,
            title: format!("Merge {}?", task.data.key),
            body: Some(body),
            options_json: None,
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: None,
        },
    )?;
    Ok(id)
}

/// The activity entry of a merge question.
fn asked(project: ProjectId, approval: ApprovalId, delivery: DeliveryRunId) -> Change {
    Change {
        project_id: Some(project),
        entity_type: EntityType::Approval,
        entity_id: approval.to_string(),
        action: "approval.created",
        data: Some(json!({ "type": "merge", "delivery": delivery.to_string() })),
    }
}

/// `be at 1a2b3c4 and fe at 5d6e7f8`: the commits a merge question is about.
fn commits_text(c: &Connection, workspaces: &[Value]) -> Result<String> {
    let mut parts = Vec::new();
    for w in workspaces {
        if let (Some(tw), Some(commit)) = (w["task_workspace"].as_str(), w["commit"].as_str()) {
            let name = workspace_name(c, tw)?;
            parts.push(format!("{name} at {}", commit.get(..7).unwrap_or(commit)));
        }
    }
    Ok(parts.join(" and "))
}

fn workspace_name(c: &Connection, tw: &str) -> Result<String> {
    Ok(c.query_row(
        "SELECT w.name FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         WHERE tw.id = ?1",
        [tw],
        |r| r.get(0),
    )?)
}

/// What your yes to a merge comes to, held against the branches as they are now.
enum Held {
    /// The branches are as the question said.
    Same,
    /// One moved on, or wasn't read when you were asked: you are asked again.
    Asked(Change),
    /// The branches weren't read since your yes: the next pass looks.
    Unread,
}

/// Holds your yes to the merge of `task` against its branches, and asks again about what they
/// hold now when one isn't at the commit the question was about.
fn hold(
    c: &Connection,
    delivery: DeliveryRunId,
    task: TaskId,
    tips: &Tips,
    at: UnixMs,
) -> Result<Held> {
    let text: String = c.query_row(
        "SELECT pipeline_json FROM delivery_run WHERE id = ?1",
        [delivery.to_string()],
        |r| r.get(0),
    )?;
    let mut pipeline: Value = serde_json::from_str(&text)?;
    let mut names: Vec<String> = Vec::new();
    for w in pipeline["workspaces"].as_array_mut().into_iter().flatten() {
        let Some(tw) = w["task_workspace"].as_str() else {
            continue;
        };
        let Some(tip) = tips.get(tw) else {
            return Ok(Held::Unread);
        };
        // A branch that is gone: the merge fails and says so.
        let Some(tip) = tip.as_deref().filter(|t| Some(*t) != w["commit"].as_str()) else {
            continue;
        };
        names.push(workspace_name(c, tw)?);
        // The Git tab reads this branch again.
        c.execute(
            "UPDATE task_workspace SET commits_read_at = NULL WHERE id = ?1",
            [tw],
        )?;
        w["commit"] = json!(tip);
    }
    if names.is_empty() {
        return Ok(Held::Same);
    }
    c.execute(
        "UPDATE delivery_run SET pipeline_json = ?2 WHERE id = ?1",
        params![delivery.to_string(), pipeline.to_string()],
    )?;
    let row = repo::get::<Task>(c, task)?.ok_or_else(|| anyhow!("no task {task}"))?;
    let all = pipeline["workspaces"].as_array().map_or(&[][..], |w| w);
    let body = format!(
        "The commit you were asked about isn't the newest any more in {}, so nothing is merged yet. \
         Look at the task's Git tab, then approve again to merge {}.",
        names.join(" and "),
        commits_text(c, all)?
    );
    let id = ask(c, &row, body, at)?;
    Ok(Held::Asked(asked(row.data.project_id, id, delivery)))
}

/// Snapshots and starts every pending delivery (see the module docs).
///
/// # Errors
///
/// A database error.
pub(crate) fn begin(
    c: &Connection,
    tips: &Tips,
    at: UnixMs,
) -> Result<(Vec<DeliveryRunId>, Vec<Change>)> {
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
        let approval = !setting(c, project, "automation.auto_merge")?
            .as_bool()
            .unwrap_or(false);
        let release_tag = text(c, project, "delivery.release_tag")?;
        let order = in_order(c, task)?;
        let source: Option<String> = c.query_row(
            "SELECT source_id FROM task WHERE id = ?1",
            [task.to_string()],
            |r| r.get(0),
        )?;
        let source = source.map(|s| s.parse()).transpose()?;
        let mut workspaces = Vec::new();
        for tw in &order {
            let ws: String = c.query_row(
                "SELECT workspace_id FROM task_workspace WHERE id = ?1",
                [tw.to_string()],
                |r| r.get(0),
            )?;
            let ctx = tako_config::lookup::Context {
                project: Some(project),
                workspace: Some(ws.parse()?),
                source,
                task: Some(task),
                ..Default::default()
            };
            let read = |key: &str| -> Result<String> {
                Ok(tako_config::lookup::get(c, key, ctx)?
                    .value
                    .as_str()
                    .unwrap_or_default()
                    .to_owned())
            };
            workspaces.push(json!({
                "task_workspace": tw.to_string(),
                "commit": approval.then(|| tips.get(&tw.to_string())).flatten().cloned().flatten(),
                "health": read("delivery.health_command")?,
                "deploy": read("delivery.deploy_command")?,
                "deploy_env": read("delivery.deploy_env")?,
            }));
        }
        let pipeline = json!({
            "merge_approval": approval,
            "workspaces": workspaces,
            "release_tag": release_tag,
            "cleanup": "after success",
        });
        step(
            c,
            id,
            None,
            DeliveryStepKind::ChangesReady,
            0,
            &json!({}),
            at,
        )?;
        if approval {
            step(
                c,
                id,
                None,
                DeliveryStepKind::MergeApproval,
                1,
                &json!({}),
                at,
            )?;
        }
        for (i, (tw, w)) in order.iter().zip(&workspaces).enumerate() {
            let pos = 10 + u32::try_from(i).unwrap_or(u32::MAX - 10);
            step(c, id, Some(*tw), DeliveryStepKind::Merge, pos, w, at)?;
        }
        if workspaces
            .iter()
            .any(|w| !w["deploy"].as_str().unwrap_or_default().trim().is_empty())
        {
            step(c, id, None, DeliveryStepKind::Deploy, 800, &json!({}), at)?;
        }
        if !release_tag.is_empty() {
            step(c, id, None, DeliveryStepKind::Release, 900, &json!({}), at)?;
        }
        step(c, id, None, DeliveryStepKind::Cleanup, 910, &json!({}), at)?;
        step(c, id, None, DeliveryStepKind::Complete, 920, &json!({}), at)?;
        let status = if approval {
            DeliveryRunStatus::AwaitingApproval
        } else {
            DeliveryRunStatus::Running
        };
        c.execute(
            "UPDATE delivery_run SET status = ?2, pipeline_json = ?3, started_at = ?4 WHERE id = ?1",
            params![id.to_string(), status.as_str(), pipeline.to_string(), at.as_millis()],
        )?;
        if approval {
            let commits = commits_text(c, &workspaces)?;
            let body = format!(
                "Every workspace of {} finished its workflow. Approve to merge{}{commits}.",
                row.data.key,
                if commits.is_empty() { "" } else { " " }
            );
            changes.push(asked(project, ask(c, &row, body, at)?, id));
            changes.extend(move_task(
                c,
                task,
                LifecycleEvent::RequestApproval,
                SCHEDULER,
                "merge approval",
                at,
            )?);
        }
        changes.push(Change {
            project_id: Some(project),
            entity_type: EntityType::Task,
            entity_id: task.to_string(),
            action: "delivery.started",
            data: Some(json!({ "delivery": id.to_string(), "status": status.as_str() })),
        });
        started.push(id);
    }
    Ok((started, changes))
}

fn set_steps(
    c: &Connection,
    run: DeliveryRunId,
    kind: DeliveryStepKind,
    tw: Option<TaskWorkspaceId>,
    status: DeliveryStepStatus,
    detail: Option<&Value>,
    at: UnixMs,
) -> Result<()> {
    c.execute(
        "UPDATE delivery_step SET status = ?3, started_at = ifnull(started_at, ?4),
             finished_at = ?4, detail_json = ifnull(?5, detail_json)
         WHERE delivery_run_id = ?1 AND step = ?2
           AND (?6 IS NULL OR task_workspace_id = ?6)",
        params![
            run.to_string(),
            kind.as_str(),
            status.as_str(),
            at.as_millis(),
            detail.map(Value::to_string),
            tw.map(|t| t.to_string()),
        ],
    )?;
    Ok(())
}

fn end_run(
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

/// Applies your decision on each delivery waiting at the merge approval gate.
///
/// # Errors
///
/// A database error, or a run that can't be opened again.
pub(crate) fn gate(c: &Connection, tips: &Tips, at: UnixMs) -> Result<((), Vec<Change>)> {
    let rows: Vec<(String, String, String)> = {
        let mut stmt = c.prepare(
            "SELECT d.id, d.task_id, t.project_id FROM delivery_run d JOIN task t ON t.id = d.task_id
             WHERE d.status = 'awaiting_approval' ORDER BY d.rowid",
        )?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let mut changes = Vec::new();
    for (id, task, project) in rows {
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
        let note = json!({ "note": note });
        match status.parse::<ApprovalStatus>()? {
            ApprovalStatus::Approved => {
                match hold(c, id, task, tips, at)? {
                    Held::Same => {}
                    Held::Asked(again) => {
                        changes.push(again);
                        continue;
                    }
                    Held::Unread => continue,
                }
                set_steps(
                    c,
                    id,
                    DeliveryStepKind::MergeApproval,
                    None,
                    DeliveryStepStatus::Passed,
                    Some(&note),
                    at,
                )?;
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
                set_steps(
                    c,
                    id,
                    DeliveryStepKind::MergeApproval,
                    None,
                    DeliveryStepStatus::Failed,
                    Some(&note),
                    at,
                )?;
                end_run(c, id, DeliveryRunStatus::Cancelled, at)?;
                changes.extend(move_task(
                    c,
                    task,
                    LifecycleEvent::RequestChanges,
                    TransitionActor::Human,
                    "changes requested at merge approval",
                    at,
                )?);
                changes.push(scheduler::open_run(
                    c,
                    task,
                    project.parse()?,
                    Some("changes requested"),
                    at,
                )?);
            }
            ApprovalStatus::Rejected => {
                set_steps(
                    c,
                    id,
                    DeliveryStepKind::MergeApproval,
                    None,
                    DeliveryStepStatus::Failed,
                    Some(&note),
                    at,
                )?;
                end_run(c, id, DeliveryRunStatus::Cancelled, at)?;
                changes.extend(move_task(
                    c,
                    task,
                    LifecycleEvent::Reject,
                    TransitionActor::Human,
                    "rejected at merge approval",
                    at,
                )?);
            }
            _ => {}
        }
    }
    Ok(((), changes))
}

/// What a delivery's git work needs, read under the lock.
pub(crate) struct Plan {
    pub(crate) delivery: DeliveryRunId,
    pub(crate) task: Record<Task>,
    /// In dependency order.
    pub(crate) targets: Vec<Target>,
    /// Per target, its health command (may be empty).
    pub(crate) health: Vec<String>,
    /// Per target, its deploy command (may be empty) and environment.
    pub(crate) deploy: Vec<(String, String)>,
    pub(crate) release_tag: String,
}

/// The running deliveries with merges still to do.
///
/// # Errors
///
/// A database error.
pub(crate) fn due(c: &Connection) -> Result<Vec<DeliveryRunId>> {
    let mut stmt = c.prepare(
        "SELECT d.id FROM delivery_run d
         WHERE d.status = 'running'
           AND EXISTS (SELECT 1 FROM delivery_step s WHERE s.delivery_run_id = d.id
                       AND s.step = 'merge' AND s.status = 'pending')
         ORDER BY d.rowid",
    )?;
    let ids = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ids.iter().map(|s| Ok(s.parse()?)).collect()
}

/// Reads the plan for `delivery`.
///
/// # Errors
///
/// A database error, or a delivery whose snapshot is unreadable.
pub(crate) fn plan(c: &Connection, delivery: DeliveryRunId) -> Result<Plan> {
    let (task, pipeline): (String, String) = c.query_row(
        "SELECT task_id, pipeline_json FROM delivery_run WHERE id = ?1",
        [delivery.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let task: TaskId = task.parse()?;
    let task = repo::get::<Task>(c, task)?.ok_or_else(|| anyhow!("no task {task}"))?;
    let pipeline: Value = serde_json::from_str(&pipeline)?;
    let mut all = delivery::targets(c, &task)?;
    let mut targets = Vec::new();
    let mut health = Vec::new();
    let mut deploy = Vec::new();
    for w in pipeline["workspaces"].as_array().into_iter().flatten() {
        let tw = w["task_workspace"].as_str().unwrap_or_default();
        if let Some(i) = all.iter().position(|t| t.tw.to_string() == tw) {
            let mut target = all.remove(i);
            target.commit = w["commit"].as_str().map(str::to_owned);
            target.approved = pipeline["merge_approval"].as_bool() == Some(true);
            targets.push(target);
            health.push(w["health"].as_str().unwrap_or_default().to_owned());
            deploy.push((
                w["deploy"].as_str().unwrap_or_default().to_owned(),
                w["deploy_env"].as_str().unwrap_or_default().to_owned(),
            ));
        }
    }
    Ok(Plan {
        delivery,
        task,
        targets,
        health,
        deploy,
        release_tag: pipeline["release_tag"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    })
}

/// What [`execute`] came to.
pub(crate) struct Done {
    pub(crate) merge: Outcome,
    /// Health checks per landed workspace, and the first failure.
    pub(crate) health: Vec<(TaskWorkspaceId, String)>,
    pub(crate) failure: Option<(Option<TaskWorkspaceId>, DeliveryStepKind, String)>,
    pub(crate) tags: Vec<String>,
    pub(crate) deploys: Vec<String>,
    pub(crate) cleanup: Vec<String>,
}

/// The git work and checks, outside the database lock.
pub(crate) fn execute(layout: &Layout, plan: &Plan, leaving: &dyn Fn(&Path)) -> Done {
    let key = plan.task.data.key.to_string();
    let merge = delivery::merge_and_verify(layout, &key, &plan.targets);
    let mut done = Done {
        failure: merge
            .failure
            .clone()
            .map(|f| (merge.failed, DeliveryStepKind::Merge, f)),
        merge,
        health: Vec::new(),
        tags: Vec::new(),
        deploys: Vec::new(),
        cleanup: Vec::new(),
    };
    if done.failure.is_some() {
        return done;
    }
    for (t, cmd) in plan.targets.iter().zip(&plan.health) {
        if cmd.trim().is_empty() {
            continue;
        }
        let ok = health(layout, &key, t, cmd);
        done.health
            .push((t.tw, ok.clone().err().unwrap_or_else(|| "passed".into())));
        if let Err(e) = ok {
            done.failure = Some((Some(t.tw), DeliveryStepKind::Merge, e));
            return done;
        }
    }
    for (t, (cmd, env)) in plan.targets.iter().zip(&plan.deploy) {
        if cmd.trim().is_empty() {
            continue;
        }
        match run_in_repo(layout, &key, t, cmd, "deploy", env, DEPLOY_LIMIT) {
            Ok(()) => done.deploys.push(format!(
                "{}: deployed{}",
                t.short,
                if env.is_empty() {
                    String::new()
                } else {
                    format!(" to {env}")
                }
            )),
            Err(e) => {
                done.failure = Some((None, DeliveryStepKind::Deploy, e));
                return done;
            }
        }
    }
    if !plan.release_tag.is_empty() {
        let name = plan.release_tag.replace("{key}", &key);
        for t in &plan.targets {
            let commit = done
                .merge
                .landed
                .iter()
                .find(|(tw, _)| *tw == t.tw)
                .and_then(|(_, c)| c.clone())
                .unwrap_or_else(|| format!("refs/heads/{}", t.into));
            if let Err(e) = tako_git::branch::tag(&t.repo, &name, &commit) {
                done.failure = Some((
                    None,
                    DeliveryStepKind::Release,
                    format!("tagging {name} in {} failed: {e}", t.short),
                ));
                return done;
            }
            done.tags.push(format!("{}: {name}", t.short));
        }
    }
    leaving(&layout.task_dir(&key));
    for t in &plan.targets {
        let task = TaskRepo {
            repo: &t.repo,
            workspace: &t.short,
            key: &key,
            task_branch: &t.branch,
        };
        match worktree::cleanup(layout, task) {
            Ok(c) => done.cleanup.push(format!(
                "{}: {} worktrees removed, {} with changes kept",
                t.short,
                c.removed.len(),
                c.dirty.len()
            )),
            Err(e) => {
                warn!(workspace = %t.short, "delivery cleanup failed: {e}");
                done.cleanup
                    .push(format!("{}: cleanup failed: {e}", t.short));
            }
        }
        if let Err(e) = tako_git::branch::delete_merged(&t.repo, &t.branch, &t.into) {
            done.cleanup
                .push(format!("{}: {} kept: {e}", t.short, t.branch));
        }
    }
    done
}

/// Runs the health check `cmd` in the workspace repo.
fn health(layout: &Layout, key: &str, t: &Target, cmd: &str) -> Result<(), String> {
    run_in_repo(layout, key, t, cmd, "health check", "", HEALTH_LIMIT)
}

/// Runs `cmd` (argv, no shell) in the workspace repo with a time limit; a deploy gets its
/// environment as `TAKO_DEPLOY_ENV`.
fn run_in_repo(
    layout: &Layout,
    key: &str,
    t: &Target,
    cmd: &str,
    what: &str,
    env: &str,
    limit: Duration,
) -> Result<(), String> {
    let words = delivery::argv(cmd).map_err(|e| format!("{e:#}"))?;
    let Some((program, args)) = words.split_first() else {
        return Ok(());
    };
    let log = layout.task_dir(key).join(format!(
        ".{}-{}.log",
        what.split(' ').next().unwrap_or("run"),
        tako_git::branch::slug(&t.short, 60)
    ));
    let vars: Vec<(&str, &str)> = if env.is_empty() {
        Vec::new()
    } else {
        vec![("TAKO_DEPLOY_ENV", env)]
    };
    let result = delivery::run_logged_env(program, args, &t.repo, &log, limit, &vars);
    let output = delivery::tail(&std::fs::read(&log).unwrap_or_default());
    let _ = std::fs::remove_file(&log);
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("{what} `{cmd}` failed in {}: {output}", t.short)),
        Err(e) => Err(format!("{what} `{cmd}` in {}: {e:#}", t.short)),
    }
}

/// Records what [`execute`] did: steps, the delivery, the task (Done or Blocked), and on success
/// winds the task's sessions down. Answers the sessions to stop.
///
/// # Errors
///
/// A database error.
pub(crate) fn record(
    c: &Connection,
    plan: &Plan,
    done: &Done,
    at: UnixMs,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let id = plan.delivery;
    let task = plan.task.id;
    let mut changes = Vec::new();
    for (tw, commit) in &done.merge.landed {
        let health = done.health.iter().find(|(h, _)| h == tw).map(|(_, r)| r);
        let failed_health = done
            .failure
            .as_ref()
            .is_some_and(|(f, _, _)| f.as_ref() == Some(tw));
        set_steps(
            c,
            id,
            DeliveryStepKind::Merge,
            Some(*tw),
            if failed_health {
                DeliveryStepStatus::Failed
            } else {
                DeliveryStepStatus::Passed
            },
            Some(&json!({ "merge_commit": commit, "health": health })),
            at,
        )?;
    }
    if let Some((tw, kind, why)) = &done.failure {
        if *kind != DeliveryStepKind::Merge
            || !done.merge.landed.iter().any(|(l, _)| Some(*l) == *tw)
        {
            set_steps(
                c,
                id,
                *kind,
                *tw,
                DeliveryStepStatus::Failed,
                Some(
                    &json!({ "error": why, "lines": done.merge.lines, "details": done.merge.details }),
                ),
                at,
            )?;
        }
        end_run(c, id, DeliveryRunStatus::Failed, at)?;
        changes.extend(move_task(
            c,
            task,
            LifecycleEvent::Block,
            SCHEDULER,
            why,
            at,
        )?);
        changes.push(Change {
            project_id: Some(plan.task.data.project_id),
            entity_type: EntityType::Task,
            entity_id: task.to_string(),
            action: "delivery.failed",
            data: Some(json!({ "delivery": id.to_string(), "reason": why })),
        });
        return Ok((Vec::new(), changes));
    }
    for (tw, commit) in &done.merge.landed {
        c.execute(
            "UPDATE task_workspace SET status = 'merged', merged_at = ?2,
                 merge_commit = ifnull(?3, merge_commit) WHERE id = ?1",
            params![tw.to_string(), at.as_millis(), commit],
        )?;
    }
    if plan.deploy.iter().any(|(cmd, _)| !cmd.trim().is_empty()) {
        set_steps(
            c,
            id,
            DeliveryStepKind::Deploy,
            None,
            DeliveryStepStatus::Passed,
            Some(&json!({ "lines": done.deploys })),
            at,
        )?;
    }
    if !plan.release_tag.is_empty() {
        set_steps(
            c,
            id,
            DeliveryStepKind::Release,
            None,
            DeliveryStepStatus::Passed,
            Some(&json!({ "tags": done.tags })),
            at,
        )?;
    }
    set_steps(
        c,
        id,
        DeliveryStepKind::Cleanup,
        None,
        DeliveryStepStatus::Passed,
        Some(&json!({ "lines": done.cleanup })),
        at,
    )?;
    set_steps(
        c,
        id,
        DeliveryStepKind::Complete,
        None,
        DeliveryStepStatus::Passed,
        None,
        at,
    )?;
    end_run(c, id, DeliveryRunStatus::Done, at)?;
    c.execute(
        "UPDATE task SET completed_at = ?2 WHERE id = ?1",
        params![task.to_string(), at.as_millis()],
    )?;
    changes.extend(move_task(
        c,
        task,
        LifecycleEvent::Complete,
        SCHEDULER,
        "delivered",
        at,
    )?);
    let (kill, more) = delivery::wind_down(c, &plan.task, true)?;
    changes.extend(more);
    changes.push(Change {
        project_id: Some(plan.task.data.project_id),
        entity_type: EntityType::Task,
        entity_id: task.to_string(),
        action: "delivery.done",
        data: Some(json!({ "delivery": id.to_string() })),
    });
    Ok((kill, changes))
}

/// One pipeline pass: start pending deliveries, apply approval decisions, deliver.
pub(crate) fn pass(registry: &Arc<Registry>, layout: &Layout) {
    let tips = tips(registry.db()).unwrap_or_else(|e| {
        warn!("pipeline: reading the task branches failed: {e:#}");
        Tips::new()
    });
    if let Err(e) = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        begin(c, &tips, now())
    }) {
        warn!("pipeline: starting deliveries failed: {e:#}");
    }
    if let Err(e) = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        gate(c, &tips, now())
    }) {
        warn!("pipeline: approval gate failed: {e:#}");
    }
    let due = match due(&command::lock(registry.db())) {
        Ok(d) => d,
        Err(e) => {
            warn!("pipeline: listing deliveries failed: {e:#}");
            return;
        }
    };
    for d in due {
        let plan = match plan(&command::lock(registry.db()), d) {
            Ok(p) => p,
            Err(e) => {
                warn!("pipeline: reading delivery {d} failed: {e:#}");
                continue;
            }
        };
        info!(task = %plan.task.data.key, workspaces = plan.targets.len(), "pipeline: merging");
        let done = execute(layout, &plan, &|dir| {
            registry.shells().stop_in(|cwd| cwd.starts_with(dir));
        });
        match command::run(registry.db(), registry.events(), &DAEMON, |c| {
            record(c, &plan, &done, now())
        }) {
            Ok(kill) => {
                for s in kill {
                    registry.kill(s);
                }
            }
            Err(e) => warn!("pipeline: recording delivery {d} failed: {e:#}"),
        }
    }
}
