//! Session methods over RPC: attach (the screen at once, then damage updates as notifications),
//! detach (saves the screen), input, resize and stop. They are the user's; the connection
//! refuses them for agents.

use std::sync::Arc;

use anyhow::{Context as _, Result};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::ids::SessionId;
use tako_proto::methods::{EVENT, EventParams, Method as _, SubscriptionId};
use tako_proto::rpc::{Request, Version};
use tako_proto::session::{
    self as m, AttachResult, DetachParams, InputParams, ResizeParams, SessionParams, topics,
};
use tako_pty::Update;
use tokio::sync::{broadcast, mpsc};

use super::actor::{Attached, Registry};

/// What a session method answers; an attach to a live session also hands back its stream.
pub(crate) struct Answer {
    pub(crate) value: Value,
    pub(crate) updates: Option<broadcast::Receiver<Arc<Update>>>,
}

impl Answer {
    fn plain(value: Value) -> Self {
        Self {
            value,
            updates: None,
        }
    }
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T> {
    serde_json::from_value(params.unwrap_or(Value::Null)).context("bad params")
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
    registry: &Registry,
    method: &str,
    params: Option<Value>,
    subscription: SubscriptionId,
) -> Result<Answer> {
    match method {
        m::SessionAttach::NAME => {
            let p: SessionParams = parse(params)?;
            attach(registry, session(&p.session)?, subscription)
        }
        m::SessionInput::NAME => {
            let p: InputParams = parse(params)?;
            registry.input(session(&p.session)?, &p.text, p.paste)?;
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
        other => anyhow::bail!("no session method {other}"),
    }
}

fn attach(registry: &Registry, id: SessionId, subscription: SubscriptionId) -> Result<Answer> {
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
            })?,
            updates: Some(updates),
        },
        Attached::Stored { status, screen } => Answer::plain(serde_json::to_value(AttachResult {
            status: status.to_string(),
            screen: screen.map(serde_json::to_value).transpose()?,
            subscription: None,
        })?),
    })
}

/// Parses detach's params; the connection ends the subscription, then calls [`detached`].
///
/// # Errors
///
/// Bad params.
pub(crate) fn detach_params(params: Option<Value>) -> Result<(SessionId, SubscriptionId)> {
    let p: DetachParams = parse(params)?;
    Ok((session(&p.session)?, p.subscription))
}

/// After a detach: saves the screen.
///
/// # Errors
///
/// When the snapshot can't be written.
pub(crate) fn detached(registry: &Registry, id: SessionId) -> Result<()> {
    registry.snapshot(id)?;
    Ok(())
}

/// Sends a live session's damage updates to `out` as [`EVENT`] notifications on
/// [`topics::GRID`] until the session ends or the connection closes. A lag is reported as
/// `{"lagged": n}`; the client attaches again for a fresh screen.
pub(crate) async fn forward(
    mut updates: broadcast::Receiver<Arc<Update>>,
    id: SubscriptionId,
    out: mpsc::Sender<Vec<u8>>,
) {
    loop {
        let data = match updates.recv().await {
            Ok(update) => match serde_json::to_value(&*update) {
                Ok(v) => v,
                Err(_) => continue,
            },
            Err(broadcast::error::RecvError::Lagged(n)) => json!({ "lagged": n }),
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
