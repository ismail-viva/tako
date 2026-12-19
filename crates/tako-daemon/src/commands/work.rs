//! Agent mode, step 4.3: the planner or a task's lead shapes the task (`task update`, `task
//! workspace add`, `work add`, `assign`, `unassign`), and agents report their work (`work
//! start|done|fail`, `note`, `status`, `done`). Every command is scoped to the caller's project;
//! a work item must belong to the caller's task, and its task workspace to its task. Statuses
//! move only through tako-core's work item and session tables.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::ids::{
    AgentId, AssignmentId, ProjectId, SessionId, TaskId, TaskNoteId, TaskWorkspaceId,
    WorkItemDependencyId, WorkItemId,
};
use tako_core::machine::session::SessionEvent;
use tako_core::machine::work_item::WorkItemEvent;
use tako_core::machine::{self, Guards};
use tako_core::status::{
    ActivityActor, AssignmentRole, EntityType, SessionStatus, StatusChangeActor, TaskNoteKind,
    TaskStatus, TaskWorkspaceStatus, UnassignedReason, WorkItemKind, WorkItemStatus, WorktreeMode,
};
use tako_db::repo::{
    self, Record,
    task::{Assignment, Task, TaskNote, TaskWorkspace},
    work_item::WorkItem,
};
use tako_proto::methods::Method as _;
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::work::{
    self as w, AssignParams, Changed, NoteParams, StageFinishParams, TaskUpdateParams,
    TaskWorkspaceAddParams, TextParams, UnassignParams, WorkAddParams, WorkListParams, WorkParams,
    WorkRef, WorkTextParams,
};

use crate::auth::{Identity, Permission};
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::executor;
use crate::session::lifecycle::{self as session, Step};

/// What a command answers and the activity it records.
type Outcome = Result<(Value, Vec<Change>)>;

/// The planning and work methods of agent mode.
pub(crate) const METHODS: &[&str] = w::ALL;

/// The longest `tako status` line kept.
const STATUS_MAX: usize = 200;

fn bad(message: impl Into<String>) -> ErrorObject {
    ErrorObject::new(ErrorCode::InvalidParams, message)
}

fn denied(message: impl Into<String>) -> ErrorObject {
    ErrorObject::new(ErrorCode::NotPermitted, message)
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ErrorObject> {
    serde_json::from_value(params.unwrap_or(Value::Null))
        .map_err(|e| bad(format!("bad params: {e}")))
}

/// An error from a command: the [`ErrorObject`] it carries, or an internal error.
fn unwrap(e: anyhow::Error) -> ErrorObject {
    e.downcast::<ErrorObject>()
        .unwrap_or_else(|e| ErrorObject::new(ErrorCode::Internal, format!("{e:#}")))
}

fn id<T: std::str::FromStr>(s: &str) -> Result<T>
where
    T::Err: std::fmt::Display,
{
    s.parse().map_err(|e| anyhow!("bad id {s}: {e}"))
}

fn enum_or<T: std::str::FromStr>(value: Option<&str>, default: T, what: &str) -> Result<T> {
    match value {
        None => Ok(default),
        Some(v) => v
            .parse()
            .map_err(|_| bad(format!("no {what} {v:?}")).into()),
    }
}

fn to_value<T: Serialize>(v: &T) -> Result<Value, ErrorObject> {
    serde_json::to_value(v).map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))
}

/// Runs one planning or work method for `me`.
///
/// # Errors
///
/// As each method says; database failures are internal errors.
pub(crate) fn call(
    db: &Mutex<Connection>,
    events: &Bus,
    me: &Identity,
    method: &str,
    params: Option<Value>,
) -> Result<Value, ErrorObject> {
    let actor = Actor {
        kind: ActivityActor::Agent,
        id: Some(me.agent_id.clone()),
    };
    let run =
        |f: &dyn Fn(&Connection) -> Outcome| command::run(db, events, &actor, f).map_err(unwrap);
    match method {
        w::TaskUpdate::NAME => {
            let p: TaskUpdateParams = parse(params)?;
            run(&|c| task_update(c, me, &p))
        }
        w::TaskWorkspaceAdd::NAME => {
            let p: TaskWorkspaceAddParams = parse(params)?;
            // Git runs off the lock: read the workspace, resolve its head, then write.
            let (path, branch) = {
                let c = command::lock(db);
                shaped_task(&c, me, p.task.as_deref()).map_err(unwrap)?;
                let ws = workspace(&c, me, &p.workspace).map_err(unwrap)?;
                (ws.path, ws.default_branch)
            };
            let base = tako_git::branch::resolve(Path::new(&path), &branch)
                .map_err(|e| bad(format!("{}: {e}", p.workspace)))?;
            run(&|c| task_workspace_add(c, me, &p, &base))
        }
        w::WorkAdd::NAME => {
            let p: WorkAddParams = parse(params)?;
            if p.assign.is_some() {
                me.require(Permission::Assign)?;
            }
            run(&|c| work_add(c, me, &p))
        }
        w::WorkList::NAME => {
            let p: WorkListParams = parse(params)?;
            let c = command::lock(db);
            let t = task_of(&c, me, p.task.as_deref()).map_err(unwrap)?;
            let items = work_list(&c, me, &t, p.mine).map_err(unwrap)?;
            to_value(&items)
        }
        w::WorkStart::NAME => {
            let p: WorkParams = parse(params)?;
            run(&|c| work_start(c, me, &p.work))
        }
        w::WorkDone::NAME | w::WorkFail::NAME => {
            let p: WorkTextParams = parse(params)?;
            let event = if method == w::WorkDone::NAME {
                WorkItemEvent::Done
            } else {
                WorkItemEvent::Fail
            };
            run(&|c| work_finish(c, me, &p, event))
        }
        w::Assign::NAME => {
            me.require(Permission::Assign)?;
            let p: AssignParams = parse(params)?;
            run(&|c| assign(c, me, &p))
        }
        w::Unassign::NAME => {
            me.require(Permission::Assign)?;
            let p: UnassignParams = parse(params)?;
            run(&|c| unassign(c, me, &p))
        }
        w::Note::NAME => {
            let p: NoteParams = parse(params)?;
            run(&|c| note(c, me, &p))
        }
        w::Status::NAME => {
            let p: TextParams = parse(params)?;
            run(&|_| status(me, &p.text))
        }
        w::Done::NAME => {
            let p: TextParams = parse(params)?;
            run(&|c| done(c, me, &p.text))
        }
        w::StageDone::NAME | w::StageFail::NAME => {
            let p: StageFinishParams = parse(params)?;
            let session: SessionId = me
                .session_id
                .parse()
                .map_err(|_| bad("your session id is not valid"))?;
            let finish = executor::Finish {
                passed: method == w::StageDone::NAME,
                text: p.text,
                result: p.result,
                artifacts: p.artifacts,
            };
            run(&|c| executor::finish(c, session, &finish, now()))
        }
        w::IntakeSubmit::NAME => {
            let p: tako_proto::work::IntakeProposal = parse(params)?;
            let session: SessionId = me
                .session_id
                .parse()
                .map_err(|_| bad("your session id is not valid"))?;
            // Git runs off the lock: the heads of the workspaces the proposal adds.
            let new = {
                let c = command::lock(db);
                crate::orchestrator::triage::new_workspaces(&c, session, &p).map_err(unwrap)?
            };
            let mut bases = std::collections::HashMap::new();
            for (short, path, branch) in new {
                let head = tako_git::branch::resolve(Path::new(&path), &branch)
                    .map_err(|e| bad(format!("{short}: {e}")))?;
                bases.insert(short, head);
            }
            run(&|c| crate::orchestrator::triage::submit(c, session, &p, &bases, now()))
        }
        other => Err(ErrorObject::new(
            ErrorCode::MethodNotFound,
            format!("no method {other:?}"),
        )),
    }
}

/// A task the caller may name.
struct TaskCtx {
    id: TaskId,
    key: String,
    project: ProjectId,
    status: TaskStatus,
}

impl TaskCtx {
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

/// The task `key` names in the caller's project, or the caller's own task. Only the planner
/// may name a task other than its own.
fn task_of(c: &Connection, me: &Identity, key: Option<&str>) -> Result<TaskCtx> {
    let row = match key {
        Some(k) => c
            .query_row(
                "SELECT id, key, status FROM task WHERE key = ?1 AND project_id = ?2",
                params![k, me.project_id],
                |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?)),
            )
            .optional()?
            .ok_or_else(|| bad(format!("no task {k} in your project")))?,
        None => {
            let t = me.task()?;
            c.query_row("SELECT id, key, status FROM task WHERE id = ?1", [t], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?))
            })?
        }
    };
    let (task_id, key, status) = row;
    if me.task_id.as_deref().is_some_and(|t| t != task_id) && !me.is_planner() {
        return Err(denied(format!("not permitted: {key} isn't {}'s task", me.handle())).into());
    }
    Ok(TaskCtx {
        id: id(&task_id)?,
        key,
        project: id(&me.project_id)?,
        status: id(&status)?,
    })
}

/// [`task_of`] for a shaping command: the task is open and the caller is the planner or one
/// of its leads.
fn shaped_task(c: &Connection, me: &Identity, key: Option<&str>) -> Result<TaskCtx> {
    let t = task_of(c, me, key)?;
    if matches!(
        t.status,
        TaskStatus::Done | TaskStatus::Cancelled | TaskStatus::Archived
    ) {
        return Err(bad(format!("{} is {}", t.key, t.status)).into());
    }
    let lead: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM task_workspace_agent twa
                        JOIN task_workspace tw ON tw.id = twa.task_workspace_id
                        WHERE tw.task_id = ?1 AND twa.agent_id = ?2 AND twa.is_lead = 1
                          AND twa.unassigned_at IS NULL)",
        params![t.id.to_string(), me.agent_id],
        |r| r.get(0),
    )?;
    if !me.is_planner() && !lead {
        return Err(denied(format!(
            "not permitted: {} isn't the planner or a lead of {}",
            me.handle(),
            t.key
        ))
        .into());
    }
    Ok(t)
}

struct Ws {
    id: String,
    name: String,
    path: String,
    default_branch: String,
}

/// An active workspace of the caller's project, by name or short code.
fn workspace(c: &Connection, me: &Identity, name: &str) -> Result<Ws> {
    c.query_row(
        "SELECT id, name, path, default_branch FROM workspace
         WHERE project_id = ?1 AND (name = ?2 OR short_code = ?2) AND status = 'active'",
        params![me.project_id, name],
        |r| {
            Ok(Ws {
                id: r.get(0)?,
                name: r.get(1)?,
                path: r.get(2)?,
                default_branch: r.get(3)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| bad(format!("no active workspace {name} in your project")).into())
}

/// The task's workspace by name or short code: its task workspace id and name.
fn task_workspace(c: &Connection, t: &TaskCtx, name: &str) -> Result<(TaskWorkspaceId, String)> {
    let row = c
        .query_row(
            "SELECT tw.id, w.name FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.task_id = ?1 AND (w.name = ?2 OR w.short_code = ?2)",
            params![t.id.to_string(), name],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        .ok_or_else(|| {
            bad(format!(
                "{name} isn't a workspace of {}; add it with `tako task workspace add {name}`",
                t.key
            ))
        })?;
    Ok((id(&row.0)?, row.1))
}

/// `w12` as a number.
fn number(short: &str) -> Result<i64, ErrorObject> {
    short
        .strip_prefix('w')
        .and_then(|n| n.parse().ok())
        .ok_or_else(|| bad(format!("bad work item {short:?}: expected an id like w12")))
}

/// A work item of the task, by short id.
fn work_item(c: &Connection, t: &TaskCtx, short: &str) -> Result<Record<WorkItem>> {
    let n = number(short)?;
    let missing = || bad(format!("no work item {short} on {}", t.key));
    let row: String = c
        .query_row("SELECT id FROM work_item WHERE rowid = ?1", [n], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or_else(missing)?;
    let item = repo::get::<WorkItem>(c, id(&row)?)?.ok_or_else(missing)?;
    // An item of another task is as good as missing.
    if item.data.task_id != t.id {
        return Err(missing().into());
    }
    Ok(item)
}

fn short(c: &Connection, item: WorkItemId) -> Result<String> {
    let n: i64 = c.query_row(
        "SELECT rowid FROM work_item WHERE id = ?1",
        [item.to_string()],
        |r| r.get(0),
    )?;
    Ok(format!("w{n}"))
}

fn changed(summary: String) -> Result<Value> {
    Ok(serde_json::to_value(Changed { summary })?)
}

fn task_update(
    c: &Connection,
    me: &Identity,
    p: &TaskUpdateParams,
) -> Result<(Value, Vec<Change>)> {
    let fields: Vec<(&str, &String)> = [
        ("title", &p.title),
        ("goal", &p.goal),
        ("scope", &p.scope),
        ("acceptance_criteria", &p.criteria),
        ("definition_of_done", &p.dod),
        ("risks", &p.risks),
    ]
    .into_iter()
    .filter_map(|(k, v)| v.as_ref().map(|v| (k, v)))
    .collect();
    if fields.is_empty() && p.priority.is_none() {
        return Err(bad(
            "nothing to update: give a title, goal, priority, scope, criteria, DoD or risks",
        )
        .into());
    }
    if p.title.as_deref().is_some_and(|t| t.trim().is_empty()) {
        return Err(bad("the title can't be empty").into());
    }
    if p.priority.is_some_and(|n| n > 4) {
        return Err(bad("priority runs from 0 (highest) to 4").into());
    }
    let t = shaped_task(c, me, p.task.as_deref())?;
    let mut task = repo::get::<Task>(c, t.id)?.ok_or_else(|| anyhow!("no task {}", t.key))?;
    for (field, value) in &fields {
        let text = value.trim_end().to_owned();
        let value = Some(text.clone());
        match *field {
            "title" => task.data.title = text.trim().to_owned(),
            "goal" => task.data.goal = value,
            "scope" => task.data.scope = value,
            "acceptance_criteria" => task.data.acceptance_criteria = value,
            "definition_of_done" => task.data.definition_of_done = value,
            _ => task.data.risks = value,
        }
    }
    if let Some(n) = p.priority {
        task.data.priority = u32::from(n);
    }
    repo::update(c, t.id, &task.data)?;
    let mut names: Vec<&str> = fields.iter().map(|(k, _)| *k).collect();
    if p.priority.is_some() {
        names.push("priority");
    }
    let change = t.change("task.updated", json!({ "fields": names }));
    Ok((
        changed(format!("{}: {}", t.key, names.join(", ")))?,
        vec![change],
    ))
}

fn task_workspace_add(
    c: &Connection,
    me: &Identity,
    p: &TaskWorkspaceAddParams,
    base: &str,
) -> Result<(Value, Vec<Change>)> {
    let t = shaped_task(c, me, p.task.as_deref())?;
    let ws = workspace(c, me, &p.workspace)?;
    let mode = enum_or(p.mode.as_deref(), WorktreeMode::Own, "worktree mode")?;
    if task_workspace(c, &t, &ws.name).is_ok() {
        return Err(bad(format!("{} is already a workspace of {}", ws.name, t.key)).into());
    }
    let branch = repo::get::<Task>(c, t.id)?
        .ok_or_else(|| anyhow!("no task {}", t.key))?
        .data
        .branch_name;
    repo::insert(
        c,
        TaskWorkspaceId::from_parts(now(), random_u128()),
        &TaskWorkspace {
            task_id: t.id,
            workspace_id: id(&ws.id)?,
            branch: branch.clone(),
            base_commit: base.to_owned(),
            worktree_mode: mode,
            shared_worktree_path: None,
            status: TaskWorkspaceStatus::Pending,
            merged_at: None,
            merge_commit: None,
        },
    )?;
    let change = t.change(
        "task.workspace_added",
        json!({ "workspace": ws.name, "mode": mode.to_string() }),
    );
    Ok((
        changed(format!("{}: workspace {} on {branch}", t.key, ws.name))?,
        vec![change],
    ))
}

fn work_add(c: &Connection, me: &Identity, p: &WorkAddParams) -> Result<(Value, Vec<Change>)> {
    if p.title.trim().is_empty() {
        return Err(bad("a work item needs a title").into());
    }
    let t = shaped_task(c, me, p.task.as_deref())?;
    let kind = enum_or(p.kind.as_deref(), WorkItemKind::Implement, "work item kind")?;
    let tw = p
        .workspace
        .as_deref()
        .map(|ws| task_workspace(c, &t, ws))
        .transpose()?;
    let assignment = match (&p.assign, &tw) {
        (None, _) => None,
        (Some(_), None) => return Err(bad("--assign needs --workspace").into()),
        (Some(code), Some((tw, ws))) => {
            let a: String = c
                .query_row(
                    "SELECT twa.id FROM task_workspace_agent twa JOIN agent a ON a.id = twa.agent_id
                     WHERE twa.task_workspace_id = ?1 AND a.code_name = ?2
                       AND twa.unassigned_at IS NULL",
                    params![tw.to_string(), code],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| {
                    bad(format!("{code} isn't assigned in {ws}; run `tako assign` first"))
                })?;
            Some(id::<AssignmentId>(&a)?)
        }
    };
    let after = p
        .after
        .iter()
        .map(|s| work_item(c, &t, s).map(|i| i.id))
        .collect::<Result<Vec<_>>>()?;
    let item = repo::insert(
        c,
        WorkItemId::from_parts(now(), random_u128()),
        &WorkItem {
            task_id: t.id,
            task_workspace_id: tw.as_ref().map(|(id, _)| *id),
            assignment_id: assignment,
            kind,
            title: p.title.trim().to_owned(),
            description: p.description.clone(),
            status: WorkItemStatus::Todo,
            attempt: 1,
            source_check_run_id: None,
            created_by_agent_id: Some(id::<AgentId>(&me.agent_id)?),
            result: None,
            started_at: None,
            finished_at: None,
        },
    )?;
    for dep in &after {
        repo::work_item::add_dependency(
            c,
            WorkItemDependencyId::from_parts(now(), random_u128()),
            item.id,
            *dep,
        )?;
    }
    let work = short(c, item.id)?;
    let change = work_change(
        &t,
        item.id,
        "work_item.created",
        json!({
            "work": work, "kind": kind.to_string(), "after": p.after,
        }),
    );
    Ok((
        serde_json::to_value(WorkRef {
            work,
            status: WorkItemStatus::Todo.to_string(),
        })?,
        vec![change],
    ))
}

fn work_change(t: &TaskCtx, item: WorkItemId, action: &'static str, data: Value) -> Change {
    Change {
        project_id: Some(t.project),
        entity_type: EntityType::WorkItem,
        entity_id: item.to_string(),
        action,
        data: Some(data),
    }
}

fn work_list(c: &Connection, me: &Identity, t: &TaskCtx, mine: bool) -> Result<Vec<w::WorkItem>> {
    let mut stmt = c.prepare(
        "SELECT wi.rowid, wi.title, wi.kind, wi.status, w.name, a.code_name, wi.result,
                (SELECT group_concat(d.rowid) FROM work_item_dependency x
                 JOIN work_item d ON d.id = x.depends_on_work_item_id
                 WHERE x.work_item_id = wi.id)
         FROM work_item wi
         LEFT JOIN task_workspace tw ON tw.id = wi.task_workspace_id
         LEFT JOIN workspace w ON w.id = tw.workspace_id
         LEFT JOIN task_workspace_agent twa ON twa.id = wi.assignment_id
         LEFT JOIN agent a ON a.id = twa.agent_id
         WHERE wi.task_id = ?1 AND (NOT ?2 OR twa.agent_id = ?3)
         ORDER BY wi.rowid",
    )?;
    let rows = stmt.query_map(params![t.id.to_string(), mine, me.agent_id], |r| {
        let deps: Option<String> = r.get(7)?;
        let mut after: Vec<i64> = deps
            .unwrap_or_default()
            .split(',')
            .filter_map(|n| n.parse().ok())
            .collect();
        after.sort_unstable();
        Ok(w::WorkItem {
            work: format!("w{}", r.get::<_, i64>(0)?),
            title: r.get(1)?,
            kind: r.get(2)?,
            status: r.get(3)?,
            workspace: r.get(4)?,
            assignee: r.get(5)?,
            result: r.get(6)?,
            after: after.into_iter().map(|n| format!("w{n}")).collect(),
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The code name of the agent holding `assignment`, and whether it's the caller.
fn holder(c: &Connection, me: &Identity, assignment: AssignmentId) -> Result<(String, bool)> {
    Ok(c.query_row(
        "SELECT a.code_name, a.id FROM task_workspace_agent twa JOIN agent a ON a.id = twa.agent_id
         WHERE twa.id = ?1",
        [assignment.to_string()],
        |r| Ok((r.get(0)?, r.get::<_, String>(1)? == me.agent_id)),
    )?)
}

/// Moves a work item through its table and saves it.
fn move_work(
    c: &Connection,
    t: &TaskCtx,
    item: &mut Record<WorkItem>,
    work: &str,
    event: WorkItemEvent,
    guards: &Guards,
) -> Result<Change> {
    let from = item.data.status;
    let to = machine::work_item::transition(from, event, guards)
        .map_err(|e| bad(format!("{work}: {e}")))?;
    item.data.status = to;
    match event {
        WorkItemEvent::Start => item.data.started_at = Some(now()),
        WorkItemEvent::Done | WorkItemEvent::Fail => item.data.finished_at = Some(now()),
        _ => {}
    }
    repo::update(c, item.id, &item.data)?;
    Ok(work_change(
        t,
        item.id,
        "work_item.status_changed",
        json!({
            "work": work, "event": event.as_str(), "from": from.to_string(), "to": to.to_string(),
        }),
    ))
}

fn work_start(c: &Connection, me: &Identity, work: &str) -> Result<(Value, Vec<Change>)> {
    let t = task_of(c, me, None)?;
    let mut item = work_item(c, &t, work)?;
    match item.data.assignment_id {
        Some(a) => {
            let (code, mine) = holder(c, me, a)?;
            if !mine {
                return Err(denied(format!("not permitted: {work} is assigned to {code}")).into());
            }
        }
        None => {
            // An unassigned item becomes the caller's, in its workspace if it has one.
            let a: Option<String> = c
                .query_row(
                    "SELECT twa.id FROM task_workspace_agent twa
                     JOIN task_workspace tw ON tw.id = twa.task_workspace_id
                     WHERE tw.task_id = ?1 AND twa.agent_id = ?2 AND twa.unassigned_at IS NULL
                       AND (?3 IS NULL OR tw.id = ?3)
                     ORDER BY twa.id = ?4 DESC LIMIT 1",
                    params![
                        t.id.to_string(),
                        me.agent_id,
                        item.data.task_workspace_id.map(|i| i.to_string()),
                        me.assignment_id
                    ],
                    |r| r.get(0),
                )
                .optional()?;
            let a = a.ok_or_else(|| {
                ErrorObject::new(
                    ErrorCode::NotAssigned,
                    format!("not assigned: {} has no assignment for {work}", me.handle()),
                )
            })?;
            item.data.assignment_id = Some(id(&a)?);
        }
    }
    let mut stmt = c.prepare(
        "SELECT d.rowid FROM work_item_dependency x JOIN work_item d ON d.id = x.depends_on_work_item_id
         WHERE x.work_item_id = ?1 AND d.status <> 'done' ORDER BY d.rowid",
    )?;
    let waiting: Vec<String> = stmt
        .query_map([item.id.to_string()], |r| r.get::<_, i64>(0))?
        .map(|n| n.map(|n| format!("w{n}")))
        .collect::<Result<_, _>>()?;
    if item.data.status == WorkItemStatus::Todo && !waiting.is_empty() {
        return Err(bad(format!("{work} waits for {}", waiting.join(", "))).into());
    }
    let guards = Guards {
        dependencies_done: waiting.is_empty(),
        ..Guards::default()
    };
    let change = move_work(c, &t, &mut item, work, WorkItemEvent::Start, &guards)?;
    Ok((
        serde_json::to_value(WorkRef {
            work: work.to_owned(),
            status: item.data.status.to_string(),
        })?,
        vec![change],
    ))
}

fn work_finish(
    c: &Connection,
    me: &Identity,
    p: &WorkTextParams,
    event: WorkItemEvent,
) -> Result<(Value, Vec<Change>)> {
    let t = task_of(c, me, None)?;
    let mut item = work_item(c, &t, &p.work)?;
    let mine = match item.data.assignment_id {
        Some(a) => holder(c, me, a)?.1,
        None => false,
    };
    if !mine {
        return Err(denied(format!("not permitted: {} isn't {}'s", p.work, me.handle())).into());
    }
    item.data.result = Some(p.text.trim_end().to_owned());
    let change = move_work(c, &t, &mut item, &p.work, event, &Guards::default())?;
    Ok((
        serde_json::to_value(WorkRef {
            work: p.work.clone(),
            status: item.data.status.to_string(),
        })?,
        vec![change],
    ))
}

/// The agent with `code`, which must be active: its id.
fn agent(c: &Connection, code: &str) -> Result<String> {
    let (agent, status): (String, String) = c
        .query_row(
            "SELECT id, status FROM agent WHERE code_name = ?1",
            [code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| ErrorObject::new(ErrorCode::UnknownHandle, format!("no agent {code}")))?;
    if status != "active" {
        return Err(bad(format!("{code} is {status}")).into());
    }
    Ok(agent)
}

fn set_lead(c: &Connection, t: &TaskCtx, lead: Option<AgentId>) -> Result<()> {
    let mut task = repo::get::<Task>(c, t.id)?.ok_or_else(|| anyhow!("no task {}", t.key))?;
    task.data.lead_agent_id = lead;
    repo::update(c, t.id, &task.data)?;
    Ok(())
}

fn assign(c: &Connection, me: &Identity, p: &AssignParams) -> Result<(Value, Vec<Change>)> {
    let t = task_of(c, me, p.task.as_deref())?;
    if matches!(
        t.status,
        TaskStatus::Done | TaskStatus::Cancelled | TaskStatus::Archived
    ) {
        return Err(bad(format!("{} is {}", t.key, t.status)).into());
    }
    let (tw, ws) = task_workspace(c, &t, &p.workspace)?;
    let agent_id = agent(c, &p.agent)?;
    let role = enum_or(p.role.as_deref(), AssignmentRole::Developer, "role")?;
    if p.lead {
        // One lead per task workspace.
        let other: Option<String> = c
            .query_row(
                "SELECT a.code_name FROM task_workspace_agent twa JOIN agent a ON a.id = twa.agent_id
                 WHERE twa.task_workspace_id = ?1 AND twa.is_lead = 1
                   AND twa.unassigned_at IS NULL AND twa.agent_id <> ?2",
                params![tw.to_string(), agent_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(other) = other {
            return Err(bad(format!("{ws} on {} already has a lead: {other}", t.key)).into());
        }
    }
    let existing: Option<String> = c
        .query_row(
            "SELECT id FROM task_workspace_agent WHERE task_workspace_id = ?1 AND agent_id = ?2",
            params![tw.to_string(), agent_id],
            |r| r.get(0),
        )
        .optional()?;
    let by = Some(id::<AgentId>(&me.agent_id)?);
    match existing {
        Some(a) => {
            let a: AssignmentId = id(&a)?;
            let mut row = repo::get::<Assignment>(c, a)?.ok_or_else(|| anyhow!("no assignment"))?;
            if row.data.unassigned_at.is_none() {
                return Err(bad(format!("{} is already assigned in {ws}", p.agent)).into());
            }
            row.data.role = role;
            row.data.is_lead = p.lead;
            row.data.assigned_by_agent_id = by;
            row.data.unassigned_at = None;
            row.data.unassigned_reason = None;
            repo::update(c, a, &row.data)?;
        }
        None => {
            repo::insert(
                c,
                AssignmentId::from_parts(now(), random_u128()),
                &Assignment {
                    task_workspace_id: tw,
                    agent_id: id(&agent_id)?,
                    role,
                    is_lead: p.lead,
                    worktree_mode: None,
                    assigned_by_agent_id: by,
                    unassigned_at: None,
                    unassigned_reason: None,
                },
            )?;
        }
    }
    if p.lead {
        set_lead(c, &t, Some(id(&agent_id)?))?;
    }
    let change = t.change(
        "task.agent_assigned",
        json!({ "agent": p.agent, "workspace": ws, "role": role.to_string(), "lead": p.lead }),
    );
    let lead = if p.lead { ", lead" } else { "" };
    Ok((
        changed(format!("{}: {} in {ws} as {role}{lead}", t.key, p.agent))?,
        vec![change],
    ))
}

fn unassign(c: &Connection, me: &Identity, p: &UnassignParams) -> Result<(Value, Vec<Change>)> {
    let t = task_of(c, me, p.task.as_deref())?;
    let (tw, ws) = task_workspace(c, &t, &p.workspace)?;
    let reason = enum_or(p.reason.as_deref(), UnassignedReason::Removed, "reason")?;
    let a: String = c
        .query_row(
            "SELECT twa.id FROM task_workspace_agent twa JOIN agent a ON a.id = twa.agent_id
             WHERE twa.task_workspace_id = ?1 AND a.code_name = ?2 AND twa.unassigned_at IS NULL",
            params![tw.to_string(), p.agent],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| bad(format!("{} isn't assigned in {ws}", p.agent)))?;
    let a: AssignmentId = id(&a)?;
    let mut row = repo::get::<Assignment>(c, a)?.ok_or_else(|| anyhow!("no assignment"))?;
    row.data.unassigned_at = Some(now());
    row.data.unassigned_reason = Some(reason);
    repo::update(c, a, &row.data)?;
    let task = repo::get::<Task>(c, t.id)?.ok_or_else(|| anyhow!("no task {}", t.key))?;
    if row.data.is_lead && task.data.lead_agent_id == Some(row.data.agent_id) {
        set_lead(c, &t, None)?;
    }
    let change = t.change(
        "task.agent_unassigned",
        json!({ "agent": p.agent, "workspace": ws, "reason": reason.to_string() }),
    );
    Ok((
        changed(format!("{}: {} left {ws} ({reason})", t.key, p.agent))?,
        vec![change],
    ))
}

fn note(c: &Connection, me: &Identity, p: &NoteParams) -> Result<(Value, Vec<Change>)> {
    if p.text.trim().is_empty() {
        return Err(bad("a note needs text").into());
    }
    let t = task_of(c, me, None)?;
    let kind = enum_or(p.kind.as_deref(), TaskNoteKind::Note, "note kind")?;
    repo::insert(
        c,
        TaskNoteId::from_parts(now(), random_u128()),
        &TaskNote {
            task_id: t.id,
            kind,
            author_agent_id: Some(id(&me.agent_id)?),
            body: p.text.trim_end().to_owned(),
            pinned: false,
            session_id: Some(id::<SessionId>(&me.session_id)?),
        },
    )?;
    let change = t.change("task.note_added", json!({ "kind": kind.to_string() }));
    Ok((changed(format!("{}: {kind} added", t.key))?, vec![change]))
}

/// The first non-blank line, trimmed and cut at [`STATUS_MAX`] characters.
fn status_line(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    line.chars().take(STATUS_MAX).collect()
}

fn session_change(me: &Identity, action: &'static str, data: Value) -> Result<Change> {
    Ok(Change {
        project_id: Some(id(&me.project_id)?),
        entity_type: EntityType::Session,
        entity_id: me.session_id.clone(),
        action,
        data: Some(data),
    })
}

/// `tako status`: one line of progress, kept as an activity entry.
fn status(me: &Identity, text: &str) -> Result<(Value, Vec<Change>)> {
    let line = status_line(text);
    if line.is_empty() {
        return Err(bad("a status needs text").into());
    }
    let change = session_change(me, "session.status_note", json!({ "note": line }))?;
    Ok((changed(format!("{}: {line}", me.handle()))?, vec![change]))
}

fn done(c: &Connection, me: &Identity, summary: &str) -> Result<(Value, Vec<Change>)> {
    let session_id: SessionId = id(&me.session_id)?;
    let row = repo::get::<tako_db::repo::session::AgentSession>(c, session_id)?
        .ok_or_else(|| anyhow!("no session {session_id}"))?;
    if !matches!(
        row.data.status,
        SessionStatus::Running | SessionStatus::Idle
    ) {
        return Err(bad(format!("{} is {}", me.handle(), row.data.status)).into());
    }
    let step = Step::new(
        SessionEvent::Submitted,
        StatusChangeActor::Agent,
        "tako done",
    );
    let (to, mut changes) = session::transition(c, session_id, &step, now())?;
    let released = crate::claims::release_all(c, session_id)?;
    changes.push(session_change(
        me,
        "session.done",
        json!({ "summary": summary.trim_end(), "claims_released": released }),
    )?);
    Ok((changed(format!("{}: {to}", me.handle()))?, changes))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn short_ids_and_status_lines() {
        assert_eq!(number("w12").unwrap(), 12);
        for bad_id in ["12", "w", "wx", "m3", ""] {
            assert_eq!(
                number(bad_id).unwrap_err().kind(),
                Some(ErrorCode::InvalidParams)
            );
        }
        assert_eq!(status_line("\n  writing tests  \nmore"), "writing tests");
        assert_eq!(status_line(&"x".repeat(300)).len(), STATUS_MAX);
        assert_eq!(status_line(" \n "), "");
    }
}
