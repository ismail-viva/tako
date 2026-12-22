//! Session methods over RPC: attach (the screen at once, then damage updates as notifications),
//! detach (saves the screen), input, resize and stop. They are the user's; the connection
//! refuses them for agents. Attaching to a stopped, completed or failed session resumes it
//! (step 3.5); one whose worktree is gone is shown watch only.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::ids::SessionId;
use tako_core::status::SessionStatus;
use tako_proto::detail::{LaunchResult, Launched};
use tako_proto::methods::{EVENT, EventParams, Method as _, SubscriptionId};
use tako_proto::rpc::{Request, Version};
use tako_proto::session::{
    self as m, AttachResult, DetachParams, InputParams, ResizeParams, SessionParams, topics,
};
use tako_pty::{Pty, Update};
use tokio::sync::{broadcast, mpsc};

use super::actor::{Attached, Registry};
use super::{recovery, shell};

/// What a session method answers; an attach to a live session also hands back its stream.
pub(crate) struct Answer {
    pub(crate) value: Value,
    pub(crate) updates: Option<broadcast::Receiver<Arc<Update>>>,
    /// The shell the stream is of, for its end; none for an agent's session, whose row says.
    pub(crate) shell: Option<Arc<Pty>>,
}

impl Answer {
    fn plain(value: Value) -> Self {
        Self {
            value,
            updates: None,
            shell: None,
        }
    }
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T> {
    serde_json::from_value(params.unwrap_or(Value::Null)).context("bad params")
}

/// The shell a method's params name, when they do.
fn shell_id(params: Option<&Value>) -> Option<String> {
    let id = params?.get("session")?.as_str()?;
    shell::is_shell(id).then(|| id.to_owned())
}

fn session(id: &str) -> Result<SessionId> {
    id.parse().context("bad session id")
}

/// Runs a session method other than detach. `subscription` is the id an attach's stream will
/// get.
///
/// # Errors
///
/// Bad params, an unknown session, or what the registry refused.
pub(crate) fn call(
    registry: &Arc<Registry>,
    method: &str,
    params: Option<Value>,
    subscription: SubscriptionId,
) -> Result<Answer> {
    if let Some(id) = shell_id(params.as_ref()) {
        return shell_call(registry, &id, method, params, subscription);
    }
    match method {
        m::SessionAttach::NAME => {
            let p: SessionParams = parse(params)?;
            attach(registry, session(&p.session)?, subscription)
        }
        m::SessionScreen::NAME => {
            let p: SessionParams = parse(params)?;
            let screen = registry.screen(session(&p.session)?)?;
            Ok(Answer::plain(match screen {
                Some(s) => serde_json::to_value(s)?,
                None => Value::Null,
            }))
        }
        m::SessionInput::NAME => {
            let p: InputParams = parse(params)?;
            let id = session(&p.session)?;
            if p.quiet {
                registry.type_keys(id, &p.text)?;
            } else {
                registry.input(id, &p.text, p.paste)?;
            }
            Ok(Answer::plain(json!(true)))
        }
        m::SessionResize::NAME => {
            let p: ResizeParams = parse(params)?;
            anyhow::ensure!(p.cols > 0 && p.rows > 0, "the size must not be zero");
            registry.resize(session(&p.session)?, p.cols, p.rows)?;
            Ok(Answer::plain(json!(true)))
        }
        m::SessionStop::NAME => {
            let p: SessionParams = parse(params)?;
            let to = registry.stop(session(&p.session)?)?;
            Ok(Answer::plain(json!(to.to_string())))
        }
        m::SessionLaunch::NAME => {
            let p: tako_proto::detail::TaskRef = parse(params)?;
            Ok(Answer::plain(serde_json::to_value(launch(
                registry, &p.task,
            )?)?))
        }
        m::ShellList::NAME => {
            let p: tako_proto::detail::TaskRef = parse(params)?;
            let shells = registry.shells().list(registry.db(), &p.task)?;
            Ok(Answer::plain(serde_json::to_value(shells)?))
        }
        other => anyhow::bail!("no session method {other}"),
    }
}

/// A session method on one of your shells: the same answers as a live session's.
fn shell_call(
    registry: &Arc<Registry>,
    id: &str,
    method: &str,
    params: Option<Value>,
    subscription: SubscriptionId,
) -> Result<Answer> {
    let shells = registry.shells();
    match method {
        m::SessionAttach::NAME => {
            let _: SessionParams = parse(params)?;
            let pty = shells.open(registry.db(), registry.socket(), id)?;
            let (screen, updates) = pty.attach();
            Ok(Answer {
                value: serde_json::to_value(AttachResult {
                    status: SessionStatus::Running.to_string(),
                    screen: Some(serde_json::to_value(screen)?),
                    subscription: Some(subscription),
                    watch_only: false,
                })?,
                updates: Some(updates),
                shell: Some(pty),
            })
        }
        m::SessionScreen::NAME => {
            let _: SessionParams = parse(params)?;
            let screen = shells.require(id)?.screen();
            Ok(Answer::plain(serde_json::to_value(screen)?))
        }
        m::SessionInput::NAME => {
            let p: InputParams = parse(params)?;
            let pty = shells.require(id)?;
            if p.paste {
                pty.paste(&p.text)?;
            } else {
                pty.write_input(p.text.as_bytes())?;
            }
            Ok(Answer::plain(json!(true)))
        }
        m::SessionResize::NAME => {
            let p: ResizeParams = parse(params)?;
            anyhow::ensure!(p.cols > 0 && p.rows > 0, "the size must not be zero");
            shells.require(id)?.resize(p.cols, p.rows)?;
            Ok(Answer::plain(json!(true)))
        }
        m::SessionStop::NAME => {
            let _: SessionParams = parse(params)?;
            shells.stop(id);
            Ok(Answer::plain(json!(SessionStatus::Stopped.to_string())))
        }
        other => anyhow::bail!("no terminal method {other}"),
    }
}

/// The task detail's launch agents action (step 7.4): every open session of the task (named
/// by id or key) is left running, or resumed the way an attach resumes it. Assignments with
/// no open session are listed as waiting: the orchestrator opens theirs once the task starts.
fn launch(registry: &Arc<Registry>, task: &str) -> Result<LaunchResult> {
    let (key, open, waiting) = {
        let c = crate::command::lock(registry.db());
        let (id, key): (String, String) = c
            .query_row(
                "SELECT id, key FROM task WHERE id = ?1 OR key = ?1",
                [task],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .with_context(|| format!("no task {task}"))?;
        let mut stmt = c.prepare(
            "SELECT id, handle FROM agent_session
             WHERE task_id = ?1 AND closed_at IS NULL ORDER BY rowid",
        )?;
        let open = stmt
            .query_map([&id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut stmt = c.prepare(
            "SELECT ag.name || '@' || w.short_code FROM task_workspace_agent a
             JOIN task_workspace tw ON tw.id = a.task_workspace_id
             JOIN workspace w ON w.id = tw.workspace_id JOIN agent ag ON ag.id = a.agent_id
             WHERE tw.task_id = ?1 AND a.unassigned_at IS NULL
               AND NOT EXISTS (SELECT 1 FROM agent_session s
                               WHERE s.assignment_id = a.id AND s.closed_at IS NULL)
             ORDER BY a.is_lead DESC, a.rowid",
        )?;
        let waiting = stmt
            .query_map([&id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        (key, open, waiting)
    };
    let recap = recovery::Policy::read(&crate::command::lock(registry.db())).recap;
    let mut sessions = Vec::new();
    for (sid, handle) in open {
        let id = session(&sid)?;
        let status = registry.status(id)?;
        let outcome = if registry.has_process(id) {
            "running".to_owned()
        } else if recovery::event_for(status).is_some() {
            match recovery::resume(registry, id, recap) {
                Ok(recovery::Resumed::WatchOnly) => "watch_only".to_owned(),
                Ok(_) => "resumed".to_owned(),
                // Auto-resume got there first.
                Err(_) if registry.has_process(id) => "running".to_owned(),
                Err(e) => return Err(e),
            }
        } else {
            status.to_string()
        };
        sessions.push(Launched {
            session: sid,
            handle,
            outcome,
        });
    }
    Ok(LaunchResult {
        key,
        sessions,
        waiting,
    })
}

fn attach(registry: &Arc<Registry>, id: SessionId, subscription: SubscriptionId) -> Result<Answer> {
    let mut watch_only = false;
    if let Attached::Stored { status, .. } = registry.attach(id)?
        && recovery::event_for(status).is_some()
    {
        let recap = recovery::Policy::read(&crate::command::lock(registry.db())).recap;
        match recovery::resume(registry, id, recap) {
            Ok(resumed) => watch_only = resumed == recovery::Resumed::WatchOnly,
            // Auto-resume got there first.
            Err(_) if registry.has_process(id) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(match registry.attach(id)? {
        Attached::Live {
            status,
            screen,
            updates,
        } => Answer {
            value: serde_json::to_value(AttachResult {
                status: status.to_string(),
                screen: Some(serde_json::to_value(screen)?),
                subscription: Some(subscription),
                watch_only: false,
            })?,
            updates: Some(updates),
            shell: None,
        },
        Attached::Stored { status, screen } => Answer::plain(serde_json::to_value(AttachResult {
            status: status.to_string(),
            screen: screen.map(serde_json::to_value).transpose()?,
            subscription: None,
            watch_only,
        })?),
    })
}

/// Parses detach's params; the connection ends the subscription, then calls [`detached`].
///
/// # Errors
///
/// Bad params.
pub(crate) fn detach_params(params: Option<Value>) -> Result<(String, SubscriptionId)> {
    let p: DetachParams = parse(params)?;
    Ok((p.session, p.subscription))
}

/// After a detach: saves the screen (a shell just goes on).
///
/// # Errors
///
/// A bad id, or when the snapshot can't be written.
pub(crate) fn detached(registry: &Registry, id: &str) -> Result<()> {
    if !shell::is_shell(id) {
        registry.snapshot(session(id)?)?;
    }
    Ok(())
}

/// Sends a live session's damage updates to `out` as [`EVENT`] notifications on
/// [`topics::GRID`] until the session ends or the connection closes. A lag is reported as
/// `{"lagged": n}`; the client attaches again for a fresh screen. A `shell` that ends says so
/// last, as `{"ended": true}`.
pub(crate) async fn forward(
    mut updates: broadcast::Receiver<Arc<Update>>,
    id: SubscriptionId,
    out: mpsc::Sender<Vec<u8>>,
    shell: Option<Arc<Pty>>,
) {
    let over = async {
        match &shell {
            Some(pty) => shell::gone(pty).await,
            None => std::future::pending().await,
        }
    };
    tokio::pin!(over);
    let mut ended = false;
    while !ended {
        let next = tokio::select! {
            biased;
            next = updates.recv() => Some(next),
            () = &mut over => None,
        };
        let data = match next.unwrap_or(Err(broadcast::error::RecvError::Closed)) {
            Ok(first) => {
                // Coalesce what is already queued, so a burst of output reaches the client as
                // one update (the latest version of each line) instead of one per read.
                let mut merged: Option<Update> = None;
                let mut lagged = None;
                loop {
                    match updates.try_recv() {
                        Ok(next) => merged.get_or_insert_with(|| (*first).clone()).merge(&next),
                        Err(broadcast::error::TryRecvError::Lagged(n)) => {
                            lagged = Some(n);
                            break;
                        }
                        Err(_) => break,
                    }
                }
                let value = match (lagged, &merged) {
                    (Some(n), _) => Ok(json!({ "lagged": n })),
                    (None, Some(m)) => serde_json::to_value(m),
                    (None, None) => serde_json::to_value(&*first),
                };
                match value {
                    Ok(v) => v,
                    Err(_) => continue,
                }
            }
            Err(broadcast::error::RecvError::Lagged(n)) => json!({ "lagged": n }),
            Err(broadcast::error::RecvError::Closed) if shell.is_some() => {
                ended = true;
                json!({ "ended": true })
            }
            Err(broadcast::error::RecvError::Closed) => break,
        };
        let note = Request {
            jsonrpc: Version::V2,
            id: None,
            method: EVENT.to_owned(),
            params: serde_json::to_value(EventParams {
                subscription: id,
                topic: topics::GRID.to_owned(),
                data,
            })
            .ok(),
        };
        let Ok(bytes) = serde_json::to_vec(&note) else {
            continue;
        };
        if out.send(bytes).await.is_err() {
            break;
        }
    }
}
