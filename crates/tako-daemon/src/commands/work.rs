//! Agent mode: agents report on their task (`note`, `status`, `done`), finish workflow
//! stages (`stage done|fail`) and submit intake (`intake submit`). Every command is scoped to
//! the caller's session; session statuses move only through tako-core's session table.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, anyhow};
use rusqlite::Connection;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::ids::{ProjectId, SessionId, TaskId, TaskNoteId};
use tako_core::machine::session::SessionEvent;
use tako_core::status::{
    ActivityActor, EntityType, SessionStatus, StatusChangeActor, TaskNoteKind,
};
use tako_db::repo::{self, task::TaskNote};
use tako_proto::methods::Method as _;
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::work::{self as w, Changed, NoteParams, StageFinishParams, TextParams};

use crate::auth::Identity;
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::{executor, files};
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
            let session: SessionId = me
                .session_id
                .parse()
                .map_err(|_| bad("your session id is not valid"))?;
            let work = files::work(db, session);
            run(&|c| done(c, me, &p.text, &work))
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
                fields: p.fields,
                work: files::work(db, session),
                yours: false,
            };
            run(&|c| {
                executor::told(c, session)?;
                executor::finish(c, session, &finish, now())
            })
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

/// The caller's own task.
struct TaskCtx {
    id: TaskId,
    key: String,
    project: ProjectId,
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

/// The caller's own task.
fn own_task(c: &Connection, me: &Identity) -> Result<TaskCtx> {
    let t = me.task()?;
    let key: String = c.query_row("SELECT key FROM task WHERE id = ?1", [t], |r| r.get(0))?;
    Ok(TaskCtx {
        id: id(t)?,
        key,
        project: id(&me.project_id)?,
    })
}

fn changed(summary: String) -> Result<Value> {
    Ok(serde_json::to_value(Changed { summary })?)
}

fn note(c: &Connection, me: &Identity, p: &NoteParams) -> Result<(Value, Vec<Change>)> {
    if p.text.trim().is_empty() {
        return Err(bad("a note needs text").into());
    }
    let t = own_task(c, me)?;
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

fn done(
    c: &Connection,
    me: &Identity,
    summary: &str,
    work: &files::Work,
) -> Result<(Value, Vec<Change>)> {
    let session_id: SessionId = id(&me.session_id)?;
    // Mid-stage, "done" means the stage: ending the session instead would leave it hanging.
    if executor::running_for(c, session_id)?.is_some() {
        executor::told(c, session_id)?;
        let finish = executor::Finish {
            passed: true,
            text: summary.trim_end().to_owned(),
            work: work.clone(),
            ..executor::Finish::default()
        };
        let (answer, changes) = executor::finish(c, session_id, &finish, now())?;
        let next = answer["next"].as_str().unwrap_or_default().to_owned();
        let stage = answer["stage"].as_str().unwrap_or_default();
        return Ok((
            changed(format!("{}: {stage} done, next: {next}", me.handle()))?,
            changes,
        ));
    }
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
    changes.push(session_change(
        me,
        "session.done",
        json!({ "summary": summary.trim_end() }),
    )?);
    Ok((changed(format!("{}: {to}", me.handle()))?, changes))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn status_lines() {
        assert_eq!(status_line("\n  writing tests  \nmore"), "writing tests");
        assert_eq!(status_line(&"x".repeat(300)).len(), STATUS_MAX);
        assert_eq!(status_line(" \n "), "");
    }
}
