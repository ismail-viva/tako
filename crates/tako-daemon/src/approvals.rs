//! Approvals (step 4.5): anything that needs you becomes one approval row. Agents ask with
//! `tako approval clarify|blocker`; permission prompts become approvals when the adapter sees
//! them (3.3); a manual workflow stage asks through a `work` approval
//! ([`crate::orchestrator::gates`]) and the delivery pipeline through a `merge` one. You list
//! and decide them over RPC: approve, request changes, reject, answer or acknowledge, through
//! tako-core's approval table. Your feedback is also saved as a feedback note on the task.
//! Allowing or denying a permission types the CLI's answer into the waiting session, which
//! runs again; any other answer goes back to the asking session as a message while it is open.

use std::sync::Mutex;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::ids::{ApprovalId, ProjectId, SessionId, TaskId, TaskNoteId};
use tako_core::machine::approval::{self as machine, ApprovalEvent};
use tako_core::machine::session::SessionEvent;
use tako_core::status::{
    ActivityActor, ApprovalStatus, ApprovalType, EntityType, MessageTarget, SessionStatus,
    StatusChangeActor, TaskNoteKind,
};
use tako_db::repo::{self, Record, approval::Approval, session::AgentSession, task::TaskNote};
use tako_proto::approval::{
    self as p, ApprovalRef, ApprovalRow, CheckParams, DecideParams, ListParams, RequestParams,
};
use tako_proto::methods::Method as _;
use tako_proto::rpc::{ErrorCode, ErrorObject};

use crate::auth::Identity;
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::messaging::send::{Target, post};
use crate::session::actor::Registry;
use crate::session::lifecycle::{self as session, Step};

/// The agent-mode methods here.
pub(crate) const METHODS: &[&str] = p::AGENT;

fn bad(message: impl Into<String>) -> ErrorObject {
    ErrorObject::new(ErrorCode::InvalidParams, message)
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

/// Runs `agent.check` or `agent.approval` for `me`.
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
    match method {
        p::Check::NAME => {
            let params: CheckParams = parse(params)?;
            command::run(db, events, &actor, |c| crate::checks::check(c, me, &params))
                .map_err(unwrap)
        }
        p::Request::NAME => {
            let params: RequestParams = parse(params)?;
            command::run(db, events, &actor, |c| request(c, me, &params)).map_err(unwrap)
        }
        other => Err(ErrorObject::new(
            ErrorCode::MethodNotFound,
            format!("no method {other:?}"),
        )),
    }
}

/// `tako approval clarify|blocker`.
fn request(c: &Connection, me: &Identity, p: &RequestParams) -> Result<(Value, Vec<Change>)> {
    let ty = match p.kind.as_str() {
        "clarify" => ApprovalType::Clarification,
        "blocker" => ApprovalType::Blocker,
        other => {
            return Err(bad(format!(
                "no approval kind {other:?}; kinds are clarify and blocker"
            ))
            .into());
        }
    };
    let title = p.title.trim();
    if title.is_empty() {
        return Err(bad("an approval needs a title").into());
    }
    let options: Vec<String> = p
        .options
        .iter()
        .map(|o| o.trim().to_owned())
        .filter(|o| !o.is_empty())
        .collect();
    if !options.is_empty() && ty != ApprovalType::Clarification {
        return Err(bad("only a clarification has options").into());
    }
    let session_id: SessionId = id(&me.session_id)?;
    let s = repo::get::<AgentSession>(c, session_id)?
        .ok_or_else(|| anyhow!("no session {session_id}"))?
        .data;
    if !matches!(s.status, SessionStatus::Running | SessionStatus::Idle) {
        return Err(bad(format!("{} is {}", me.handle(), s.status)).into());
    }
    let waiting = repo::list_by::<Approval>(c, "session_id", &session_id)?
        .into_iter()
        .any(|a| a.data.status == ApprovalStatus::Pending && a.data.approval_type == ty);
    if waiting {
        return Err(bad(format!(
            "{} already has a pending {ty} approval",
            me.handle()
        ))
        .into());
    }
    let approval = ApprovalId::from_parts(now(), random_u128());
    repo::insert(
        c,
        approval,
        &Approval {
            project_id: s.project_id,
            task_id: s.task_id,
            requested_by_agent_id: Some(s.agent_id),
            approval_type: ty,
            title: title.to_owned(),
            body: p.body.clone().filter(|b| !b.trim().is_empty()),
            options_json: if options.is_empty() {
                None
            } else {
                Some(serde_json::to_string(&options)?)
            },
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: Some(session_id),
        },
    )?;
    let changes = vec![Change {
        project_id: Some(s.project_id),
        entity_type: EntityType::Approval,
        entity_id: approval.to_string(),
        action: "approval.created",
        data: Some(json!({ "type": ty.to_string(), "session": me.session_id })),
    }];
    let answer = ApprovalRef {
        approval: approval.to_string(),
        approval_type: ty.to_string(),
    };
    Ok((serde_json::to_value(answer)?, changes))
}

/// Runs `approval.list` or `approval.decide` for you.
///
/// # Errors
///
/// As each method says; database failures are internal errors.
pub(crate) fn user_call(
    registry: &std::sync::Arc<Registry>,
    method: &str,
    params: Option<Value>,
) -> Result<Value, ErrorObject> {
    let internal = |e: serde_json::Error| ErrorObject::new(ErrorCode::Internal, e.to_string());
    match method {
        p::List::NAME => {
            let params: ListParams = match params {
                None | Some(Value::Null) => ListParams::default(),
                some => parse(some)?,
            };
            let rows = list(&command::lock(registry.db()), params.all).map_err(unwrap)?;
            serde_json::to_value(rows).map_err(internal)
        }
        p::Decide::NAME => {
            let params: DecideParams = parse(params)?;
            let row = decide(registry, &params).map_err(unwrap)?;
            serde_json::to_value(row).map_err(internal)
        }
        other => Err(ErrorObject::new(
            ErrorCode::MethodNotFound,
            format!("no method {other:?}"),
        )),
    }
}

/// The approvals, newest first; unless `all`, only pending ones of projects that aren't archived
/// (what `Counts::pending_approvals` counts).
pub(crate) fn list(c: &Connection, all: bool) -> Result<Vec<ApprovalRow>> {
    let mut stmt = c.prepare("SELECT id FROM project WHERE archived_at IS NOT NULL")?;
    let archived: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut rows = repo::list::<Approval>(c)?;
    rows.retain(|r| {
        all || (r.data.status == ApprovalStatus::Pending
            && !archived.contains(&r.data.project_id.to_string()))
    });
    rows.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
    rows.iter().map(|r| row(c, r)).collect()
}

fn row(c: &Connection, r: &Record<Approval>) -> Result<ApprovalRow> {
    let a = &r.data;
    let task: Option<(String, String, Option<String>)> = match a.task_id {
        Some(t) => c
            .query_row(
                "SELECT key, title, acceptance_criteria FROM task WHERE id = ?1",
                [t.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?,
        None => None,
    };
    let merge = a.approval_type == ApprovalType::Merge;
    let merges = match a.task_id {
        Some(t) if merge => merges(c, t)?,
        _ => Vec::new(),
    };
    let session = match a.session_id {
        Some(s) => repo::get::<AgentSession>(c, s)?.map(|s| s.data.handle),
        None => None,
    };
    let options = match &a.options_json {
        Some(json) => serde_json::from_str(json)?,
        None => Vec::new(),
    };
    Ok(ApprovalRow {
        id: r.id.to_string(),
        project_id: a.project_id.to_string(),
        task: task.as_ref().map(|t| t.0.clone()),
        task_title: task.as_ref().map(|t| t.1.clone()),
        merges,
        criteria: task
            .and_then(|t| t.2)
            .filter(|t| merge && !t.trim().is_empty()),
        approval_type: a.approval_type.to_string(),
        status: a.status.to_string(),
        title: a.title.clone(),
        body: a.body.clone(),
        options,
        session,
        answer: a.answer.clone(),
        decision_note: a.decision_note.clone(),
        created_at: r.created_at.as_millis(),
        notified_at: a.notified_at.map(tako_core::UnixMs::as_millis),
        decided_at: a.decided_at.map(tako_core::UnixMs::as_millis),
    })
}

/// What the trial merges of the task's newest delivery found.
fn merges(c: &Connection, task: TaskId) -> Result<Vec<p::MergeFound>> {
    let rows: Vec<(String, String)> = c
        .prepare_cached(
            "SELECT w.name, s.detail_json FROM delivery_step s
             JOIN task_workspace tw ON tw.id = s.task_workspace_id
             JOIN workspace w ON w.id = tw.workspace_id
             WHERE s.step = 'trial' AND s.status = 'passed' AND s.delivery_run_id = (
               SELECT id FROM delivery_run WHERE task_id = ?1 ORDER BY rowid DESC LIMIT 1)
             ORDER BY s.position",
        )?
        .query_map([task.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    rows.into_iter()
        .map(|(workspace, detail)| {
            let mut found: p::MergeFound = serde_json::from_str(&detail)?;
            found.workspace = workspace;
            Ok(found)
        })
        .collect()
}

fn decision(s: &str) -> Result<ApprovalEvent, ErrorObject> {
    match s {
        "approve" => Ok(ApprovalEvent::Approve),
        "request_changes" => Ok(ApprovalEvent::RequestChanges),
        "reject" => Ok(ApprovalEvent::Reject),
        "answer" => Ok(ApprovalEvent::Answer),
        "acknowledge" => Ok(ApprovalEvent::Acknowledge),
        other => Err(bad(format!(
            "no decision {other:?}; decisions are approve, request_changes, reject, answer, \
             acknowledge"
        ))),
    }
}

fn text(s: Option<&String>) -> Option<String> {
    s.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// Decides a pending approval, in one transaction with its effects.
fn decide(registry: &std::sync::Arc<Registry>, p: &DecideParams) -> Result<ApprovalRow> {
    let approval: ApprovalId = p
        .approval
        .parse()
        .map_err(|_| bad(format!("no approval {:?}", p.approval)))?;
    let event = decision(&p.decision)?;
    let answer = text(p.answer.as_ref());
    let note = text(p.note.as_ref());
    if event == ApprovalEvent::Answer && answer.is_none() {
        return Err(bad("an answer needs text").into());
    }
    if event == ApprovalEvent::RequestChanges && note.is_none() {
        return Err(bad("requesting changes needs a note with your feedback").into());
    }
    let actor = Actor {
        kind: ActivityActor::User,
        id: None,
    };
    let (row, after) = command::run(registry.db(), registry.events(), &actor, |c| {
        let mut r = repo::get::<Approval>(c, approval)?
            .ok_or_else(|| bad(format!("no approval {approval}")))?;
        let ty = r.data.approval_type;
        if ty == ApprovalType::Permission && event == ApprovalEvent::Answer {
            return Err(bad("allow a permission with approve or deny it with reject").into());
        }
        let to = machine::transition(ty, r.data.status, event).map_err(|_| {
            bad(format!(
                "a {} {ty} approval can't take {}",
                r.data.status, p.decision
            ))
        })?;
        let at = now();
        r.data.status = to;
        r.data.answer.clone_from(&answer);
        r.data.decision_note.clone_from(&note);
        r.data.decided_at = Some(at);
        repo::update(c, approval, &r.data)?;
        let mut changes = vec![Change {
            project_id: Some(r.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: approval.to_string(),
            action: "approval.decided",
            data: Some(json!({ "type": ty.to_string(), "status": to.to_string() })),
        }];
        // A manual workflow stage's approval ends its waiting attempt.
        changes.extend(crate::orchestrator::gates::decided(
            c,
            approval,
            to,
            note.as_deref(),
            at,
        )?);
        // A blocked task, a plan or a written task goes on as you said.
        let (after, more) = crate::orchestrator::asks::decided(c, approval, &r.data, at)?;
        changes.extend(more);
        if let Some(answer) = &answer {
            changes.extend(crate::orchestrator::checkup::answered(c, approval, answer)?);
        }
        if let (Some(task), Some(note)) = (r.data.task_id, &note) {
            feedback(c, task, note, reaches_agents(ty))?;
            changes.push(Change {
                project_id: Some(r.data.project_id),
                entity_type: EntityType::Task,
                entity_id: task.to_string(),
                action: "task.note_added",
                data: Some(json!({ "kind": "feedback" })),
            });
        }
        if let Some(session) = r.data.session_id {
            waited(c, session, r.created_at, at)?;
            if ty == ApprovalType::Permission {
                changes.extend(permission(c, registry, session, to)?);
            } else {
                changes.extend(answer_back(c, &r.data, session)?);
            }
        }
        let row = row(c, &Record { data: r.data, ..r })?;
        Ok(((row, after), changes))
    })?;
    for s in after.kill {
        registry.kill(s);
    }
    if let Some(asked) = after.rewrite
        && let Err(e) = crate::orchestrator::intake::open_writer(registry, &asked)
    {
        // Your decision stands; the watch asks you about a writer that doesn't start.
        tracing::warn!("opening the writer again failed: {e:#}");
    }
    Ok(row)
}

/// Whether your note on such an approval is for every agent that works on the task from now on.
const fn reaches_agents(ty: ApprovalType) -> bool {
    matches!(
        ty,
        ApprovalType::Work | ApprovalType::Merge | ApprovalType::Plan | ApprovalType::Problem
    )
}

/// The time a stage waited for your answer doesn't count against its limit.
fn waited(
    c: &Connection,
    session: SessionId,
    asked: tako_core::UnixMs,
    at: tako_core::UnixMs,
) -> Result<()> {
    c.execute(
        "UPDATE stage_execution SET deadline_at = deadline_at + ?2
         WHERE session_id = ?1 AND status = 'running' AND deadline_at IS NOT NULL",
        rusqlite::params![
            session.to_string(),
            (at.as_millis() - asked.as_millis()).max(0)
        ],
    )?;
    Ok(())
}

/// Saves your note as a feedback note on the task (you wrote it, so it has no author). A pinned
/// one is part of what every agent on the task is told.
fn feedback(c: &Connection, task: TaskId, note: &str, pinned: bool) -> Result<()> {
    repo::insert(
        c,
        TaskNoteId::from_parts(now(), random_u128()),
        &TaskNote {
            task_id: task,
            kind: TaskNoteKind::Feedback,
            author_agent_id: None,
            body: note.to_owned(),
            pinned,
            session_id: None,
        },
    )?;
    Ok(())
}

/// Allows or denies the waiting session's permission prompt: it runs again, and the CLI's
/// answer is typed into it. A failed write rolls the decision back.
fn permission(
    c: &Connection,
    registry: &Registry,
    session: SessionId,
    to: ApprovalStatus,
) -> Result<Vec<Change>> {
    let s = repo::get::<AgentSession>(c, session)?
        .ok_or_else(|| anyhow!("no session {session}"))?
        .data;
    if s.status != SessionStatus::WaitingApproval || !registry.has_process(session) {
        return Err(bad(format!("{} isn't waiting at its prompt any more", s.handle)).into());
    }
    let code: String = c.query_row(
        "SELECT ca.code FROM agent a JOIN cli_adapter ca ON ca.id = a.cli_adapter_id
         WHERE a.id = ?1",
        [s.agent_id.to_string()],
        |r| r.get(0),
    )?;
    let allow = to == ApprovalStatus::Approved;
    let step = Step::new(
        SessionEvent::ApprovalAnswered,
        StatusChangeActor::User,
        if allow { "you allow it" } else { "you deny it" },
    );
    let (_, changes) = session::transition(c, session, &step, now())?;
    registry.type_keys(session, tako_adapters::permission_reply(&code, allow))?;
    Ok(changes)
}

/// Sends your decision to the session that asked, while it is open.
fn answer_back(c: &Connection, a: &Approval, session: SessionId) -> Result<Vec<Change>> {
    let Some(s) = repo::get::<AgentSession>(c, session)? else {
        return Ok(Vec::new());
    };
    let s = s.data;
    if matches!(
        s.status,
        SessionStatus::Completed
            | SessionStatus::Closed
            | SessionStatus::Failed
            | SessionStatus::Stopped
    ) {
        return Ok(Vec::new());
    }
    let mut body = match (&a.answer, a.status) {
        (Some(answer), _) => format!(
            "Your {} \"{}\" was answered: {answer}",
            a.approval_type, a.title
        ),
        (None, status) => format!("Your {} \"{}\" was {status}", a.approval_type, a.title),
    };
    if let Some(note) = &a.decision_note {
        body.push_str(&format!("\nFeedback: {note}"));
    }
    let code: String = c.query_row(
        "SELECT code_name FROM agent WHERE id = ?1",
        [s.agent_id.to_string()],
        |r| r.get(0),
    )?;
    let target = Target {
        kind: MessageTarget::Agent,
        to_ref: Some(code),
        sessions: vec![(session, s.handle)],
    };
    let project: ProjectId = a.project_id;
    let (_, changes) = post(c, project, a.task_id, None, &target, &body, false, None)?;
    Ok(changes)
}
