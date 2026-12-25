//! One client connection: frames in, one request at a time, responses and events out.

use std::collections::HashMap;

use interprocess::local_socket::tokio::Stream;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tako_core::status::EntityType;
use tako_proto::agent::{Who, WhoParams, Whoami};
use tako_proto::frame::{self, Decoder};
use tako_proto::methods::{
    ActivityReaders, ActivitySince, ActivitySinceParams, AgentProof, Caller, Hello, HelloParams,
    HelloResult, Method, Ping, Subscribe, SubscribeParams, SubscriptionId, Unsubscribe,
    UnsubscribeParams, topics,
};
use tako_proto::rpc::{ErrorCode, ErrorObject, Id, Request, Response};
use tako_proto::{PROTOCOL_VERSION, token};

use crate::auth::{self, Identity};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::{debug, warn};

use super::Shared;
use crate::bus;

/// Outgoing messages a connection may have queued.
const OUTBOX: usize = 64;

/// What to do after a request.
enum Next {
    Continue,
    Close,
}

struct Conn {
    shared: Shared,
    out: mpsc::Sender<Vec<u8>>,
    caller: Option<Caller>,
    /// An agent's proof, checked again on every request so a closed session stops working.
    proof: Option<AgentProof>,
    subs: HashMap<SubscriptionId, JoinHandle<()>>,
    next_sub: u64,
}

pub(super) async fn handle(stream: Stream, shared: Shared) {
    // `&Stream` reads and writes, so one shared stream serves the reader and the writer.
    let stream = std::sync::Arc::new(stream);
    let mut rx = &*stream;
    let writer_stream = std::sync::Arc::clone(&stream);
    let (out, mut outbox) = mpsc::channel::<Vec<u8>>(OUTBOX);
    let writer = tokio::spawn(async move {
        let mut tx = &*writer_stream;
        while let Some(payload) = outbox.recv().await {
            let Ok(bytes) = frame::encode(&payload) else {
                warn!("dropped an outgoing message over the frame limit");
                continue;
            };
            if tx.write_all(&bytes).await.is_err() || tx.flush().await.is_err() {
                break;
            }
        }
    });
    let mut conn = Conn {
        shared,
        out,
        caller: None,
        proof: None,
        subs: HashMap::new(),
        next_sub: 0,
    };
    let mut decoder = Decoder::new();
    let mut chunk = [0u8; 8192];
    'read: loop {
        loop {
            match decoder.next_frame() {
                Ok(Some(payload)) => {
                    if matches!(conn.on_message(&payload).await, Next::Close) {
                        break 'read;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    debug!("closing a connection after a bad frame: {e}");
                    conn.reply(Response::<Value>::err(
                        None,
                        ErrorObject::new(ErrorCode::ParseError, format!("bad frame: {e}")),
                    ))
                    .await;
                    break 'read;
                }
            }
        }
        match rx.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => decoder.push(&chunk[..n]),
        }
    }
    for (_, task) in conn.subs.drain() {
        task.abort();
    }
    drop(conn);
    let _flushed = writer.await;
}

impl Conn {
    async fn on_message(&mut self, payload: &[u8]) -> Next {
        let request: Request = match serde_json::from_slice::<Value>(payload) {
            Err(e) => {
                return self
                    .refuse(None, ErrorCode::ParseError, format!("not JSON: {e}"))
                    .await;
            }
            Ok(value) => match serde_json::from_value(value) {
                Ok(r) => r,
                Err(e) => {
                    return self
                        .refuse(
                            None,
                            ErrorCode::InvalidRequest,
                            format!("not a JSON-RPC request: {e}"),
                        )
                        .await;
                }
            },
        };
        let Some(id) = request.id.clone() else {
            // Notifications from clients carry nothing the daemon acts on yet.
            return if self.caller.is_some() {
                Next::Continue
            } else {
                Next::Close
            };
        };
        if self.caller.is_none() {
            if request.method != Hello::NAME {
                return self
                    .refuse(
                        Some(id),
                        ErrorCode::InvalidRequest,
                        "say hello first".into(),
                    )
                    .await;
            }
            return self.hello(id, request.params).await;
        }
        // An agent is identified again on every request: a closed session stops working, and
        // a cleared conversation's new tab takes over.
        let me = match &self.proof {
            None => None,
            Some(proof) => match self.identify(proof) {
                Some(me) => {
                    self.caller = Some(Caller::Agent {
                        session_id: me.session_id.clone(),
                    });
                    Some(me)
                }
                None => {
                    return self
                        .refuse(Some(id), ErrorCode::BadToken, "session closed".into())
                        .await;
                }
            },
        };
        if let Err(e) = gate(me.is_some(), &request.method) {
            self.answer(id, Err::<Value, _>(e)).await;
            return Next::Continue;
        }
        let result = match request.method.as_str() {
            Hello::NAME => Err(ErrorObject::new(
                ErrorCode::InvalidRequest,
                "already said hello",
            )),
            Ping::NAME => Ok(json!("pong")),
            Subscribe::NAME => self.subscribe(request.params),
            Unsubscribe::NAME => self.unsubscribe(request.params),
            ActivitySince::NAME => self.since(request.params, me.as_ref()),
            method if tako_proto::agent::ALL.contains(&method) => match me {
                Some(me) => self.agent(method, request.params, me).await,
                None => Err(not_permitted(method)),
            },
            ActivityReaders::NAME => self.readers(),
            tako_proto::usage::UsageReport::NAME => self.usage(request.params).await,
            method if tako_proto::transcript::ALL.contains(&method) => {
                self.transcript(method, request.params).await
            }
            method if tako_proto::approval::USER.contains(&method) => {
                self.approvals(method, request.params).await
            }
            method if tako_proto::session::ALL.contains(&method) => {
                self.session(method, request.params).await
            }
            other => {
                // Off the async thread: commands lock the database and may run git, and one
                // slow command must not stall other clients, heartbeats or shutdown.
                let shared = self.shared.clone();
                let caller = self.caller.clone();
                let method = other.to_owned();
                let params = request.params;
                let result = tokio::task::spawn_blocking(move || {
                    caller.and_then(|c| crate::commands::dispatch(&shared, &c, &method, params))
                })
                .await
                .unwrap_or_else(|e| {
                    Some(Err(ErrorObject::new(
                        ErrorCode::Internal,
                        format!("command failed: {e}"),
                    )))
                })
                .unwrap_or_else(|| {
                    Err(ErrorObject::new(
                        ErrorCode::MethodNotFound,
                        format!("no method {other:?}"),
                    ))
                });
                self.answer(id, result).await;
                return Next::Continue;
            }
        };
        self.answer(id, result).await;
        Next::Continue
    }

    async fn answer<T: Serialize>(&self, id: Id, result: Result<T, ErrorObject>) {
        self.reply(match result {
            Ok(value) => Response::ok(Some(id), value),
            Err(error) => Response::err(Some(id), error),
        })
        .await;
    }

    async fn hello(&mut self, id: Id, params: Option<Value>) -> Next {
        let params: HelloParams = match parse(params) {
            Ok(p) => p,
            Err(e) => {
                return self
                    .refuse(
                        Some(id),
                        e.kind().unwrap_or(ErrorCode::InvalidParams),
                        e.message,
                    )
                    .await;
            }
        };
        if params.protocol_version != PROTOCOL_VERSION {
            return self
                .refuse(
                    Some(id),
                    ErrorCode::VersionMismatch,
                    format!(
                        "takod speaks protocol {PROTOCOL_VERSION}, the client speaks {}",
                        params.protocol_version
                    ),
                )
                .await;
        }
        let caller = match &params.agent {
            // The token stops agents that only have their own env; a process of the same OS
            // user can still read user.token until agents are sandboxed (PROGRESS.md, 4.1).
            None => match &params.user_token {
                Some(t) if token::verify(t, &self.shared.user_token_hash) => Caller::User,
                _ => {
                    warn!(client = ?params.client, "refused a user connection without the user token");
                    return self
                        .refuse(
                            Some(id),
                            ErrorCode::BadToken,
                            "bad token: the user's hello needs the token in user.token".into(),
                        )
                        .await;
                }
            },
            Some(proof) => {
                let Some(me) = self.identify(proof) else {
                    warn!(client = ?params.client, "refused an agent connection with a bad token");
                    return self
                        .refuse(Some(id), ErrorCode::BadToken, "bad token".into())
                        .await;
                };
                Caller::Agent {
                    session_id: me.session_id,
                }
            }
        };
        debug!(client = ?params.client, ?caller, "client connected");
        let result = HelloResult {
            protocol_version: PROTOCOL_VERSION,
            daemon_version: env!("CARGO_PKG_VERSION").into(),
            caller: caller.clone(),
        };
        self.caller = Some(caller);
        self.proof = params.agent;
        match result.serialize(serde_json::value::Serializer) {
            Ok(value) => {
                self.reply(Response::ok(Some(id), value)).await;
                Next::Continue
            }
            Err(e) => {
                self.refuse(Some(id), ErrorCode::Internal, e.to_string())
                    .await
            }
        }
    }

    fn identify(&self, proof: &AgentProof) -> Option<Identity> {
        identify(&self.shared.db, proof)
    }

    /// Agent mode's methods, for an agent identified on this request.
    async fn agent(
        &self,
        method: &str,
        params: Option<Value>,
        me: Identity,
    ) -> Result<Value, ErrorObject> {
        let internal = |e: String| ErrorObject::new(ErrorCode::Internal, e);
        let value = match method {
            Whoami::NAME => serde_json::to_value(auth::whoami(&me)),
            Who::NAME => {
                let params: WhoParams = parse(params)?;
                let db = std::sync::Arc::clone(&self.shared.db);
                let found = tokio::task::spawn_blocking(move || {
                    let conn = crate::command::lock(&db);
                    let mut team = auth::who(&conn, &me, params)?;
                    // Whom the caller's stage may ask, as its task's workflow has it.
                    crate::messaging::rule::mark(&conn, &me.session_id, &mut team)
                        .map_err(|e| internal(e.to_string()))?;
                    Ok::<_, ErrorObject>(team)
                })
                .await
                .map_err(|e| internal(e.to_string()))??;
                serde_json::to_value(found)
            }
            other if crate::messaging::METHODS.contains(&other) => {
                let (db, events) = (
                    std::sync::Arc::clone(&self.shared.db),
                    self.shared.events.clone(),
                );
                let method = other.to_owned();
                return tokio::task::spawn_blocking(move || {
                    crate::messaging::call(&db, &events, &me, &method, params)
                })
                .await
                .map_err(|e| internal(e.to_string()))?;
            }
            other if crate::commands::work::METHODS.contains(&other) => {
                let (db, events) = (
                    std::sync::Arc::clone(&self.shared.db),
                    self.shared.events.clone(),
                );
                let method = other.to_owned();
                return tokio::task::spawn_blocking(move || {
                    crate::commands::work::call(&db, &events, &me, &method, params)
                })
                .await
                .map_err(|e| internal(e.to_string()))?;
            }
            other if crate::approvals::METHODS.contains(&other) => {
                let (db, events) = (
                    std::sync::Arc::clone(&self.shared.db),
                    self.shared.events.clone(),
                );
                let method = other.to_owned();
                return tokio::task::spawn_blocking(move || {
                    crate::approvals::call(&db, &events, &me, &method, params)
                })
                .await
                .map_err(|e| internal(e.to_string()))?;
            }
            other => return Err(not_permitted(other)),
        };
        value.map_err(|e| internal(e.to_string()))
    }

    fn subscribe(&mut self, params: Option<Value>) -> Result<Value, ErrorObject> {
        let params: SubscribeParams = parse(params)?;
        let Some(topic) = topics::ALL.iter().copied().find(|t| *t == params.topic) else {
            return Err(ErrorObject::new(
                ErrorCode::InvalidParams,
                format!(
                    "no topic {:?}; topics are {}",
                    params.topic,
                    topics::ALL.join(", ")
                ),
            ));
        };
        if topic == topics::TRANSCRIPT && !matches!(self.caller, Some(Caller::User)) {
            return Err(ErrorObject::new(
                ErrorCode::NotPermitted,
                "not permitted: transcript notifications are the user's",
            ));
        }
        if let Some(t) = &params.filter.entity_type
            && t.parse::<EntityType>().is_err()
        {
            return Err(ErrorObject::new(
                ErrorCode::InvalidParams,
                format!("no entity type {t:?}"),
            ));
        }
        let mut params = params;
        if let Some(proof) = &self.proof {
            // An agent sees only its own project's activity.
            let me = self
                .identify(proof)
                .ok_or_else(|| ErrorObject::new(ErrorCode::BadToken, "session closed"))?;
            params.filter.project_id = Some(me.project_id);
        }
        self.next_sub += 1;
        let id = SubscriptionId(self.next_sub);
        let (db, proof) = (self.shared.db.clone(), self.proof.clone());
        let task = tokio::spawn(bus::forward(
            self.shared.events.subscribe(),
            id,
            topic,
            params.filter,
            self.out.clone(),
            move || proof.as_ref().is_none_or(|p| identify(&db, p).is_some()),
        ));
        self.subs.insert(id, task);
        Ok(json!(id))
    }

    fn since(&self, params: Option<Value>, me: Option<&Identity>) -> Result<Value, ErrorObject> {
        let mut params: ActivitySinceParams = parse(params)?;
        if let Some(me) = me {
            // An agent sees only its own project's activity.
            params.filter.project_id = Some(me.project_id.clone());
        }
        let internal = |e: String| ErrorObject::new(ErrorCode::Internal, e);
        let result = {
            bus::since(&crate::command::lock(&self.shared.db), &params)
                .map_err(|e| internal(e.to_string()))?
        };
        serde_json::to_value(result).map_err(|e| internal(e.to_string()))
    }

    fn readers(&self) -> Result<Value, ErrorObject> {
        let internal = |e: String| ErrorObject::new(ErrorCode::Internal, e);
        let lag = {
            crate::reactor::readers(&crate::command::lock(&self.shared.db))
                .map_err(|e| internal(e.to_string()))?
        };
        serde_json::to_value(lag).map_err(|e| internal(e.to_string()))
    }

    /// Attach, detach, input, resize and stop: the user's, run off the async thread (they lock
    /// the database), with an attach's grid stream kept as one of this connection's
    /// subscriptions.
    async fn session(&mut self, method: &str, params: Option<Value>) -> Result<Value, ErrorObject> {
        if !matches!(self.caller, Some(Caller::User)) {
            return Err(not_permitted(method));
        }
        let bad = |e: anyhow::Error| ErrorObject::new(ErrorCode::InvalidParams, format!("{e:#}"));
        let registry = std::sync::Arc::clone(&self.shared.sessions);
        if method == tako_proto::session::SessionDetach::NAME {
            let (session, sub) = crate::session::attach::detach_params(params).map_err(bad)?;
            let existed = self.subs.remove(&sub).map(|t| t.abort()).is_some();
            tokio::task::spawn_blocking(move || {
                crate::session::attach::detached(&registry, &session)
            })
            .await
            .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))?
            .map_err(bad)?;
            return Ok(json!(existed));
        }
        let id = SubscriptionId(self.next_sub + 1);
        let method = method.to_owned();
        let answer = tokio::task::spawn_blocking(move || {
            crate::session::attach::call(&registry, &method, params, id)
        })
        .await
        .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))?
        .map_err(bad)?;
        if let Some(updates) = answer.updates {
            self.next_sub = id.0;
            let task = tokio::spawn(crate::session::attach::forward(
                updates,
                id,
                self.out.clone(),
                answer.shell,
            ));
            self.subs.insert(id, task);
        }
        Ok(answer.value)
    }

    /// Listing and deciding approvals: the user's, run off the async thread (a permission's
    /// answer is typed into its session).
    async fn approvals(&self, method: &str, params: Option<Value>) -> Result<Value, ErrorObject> {
        if !matches!(self.caller, Some(Caller::User)) {
            return Err(not_permitted(method));
        }
        let registry = std::sync::Arc::clone(&self.shared.sessions);
        let method = method.to_owned();
        tokio::task::spawn_blocking(move || crate::approvals::user_call(&registry, &method, params))
            .await
            .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))?
    }

    /// Watch mode's queries and Usage's totals: the user's, run off the async thread.
    async fn transcript(&self, method: &str, params: Option<Value>) -> Result<Value, ErrorObject> {
        if !matches!(self.caller, Some(Caller::User)) {
            return Err(not_permitted(method));
        }
        let params: tako_proto::transcript::QueryParams = parse(params)?;
        let db = std::sync::Arc::clone(&self.shared.db);
        let method = method.to_owned();
        tokio::task::spawn_blocking(move || crate::session::transcript::call(&db, &method, &params))
            .await
            .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))?
    }

    /// Usage's report: the user's, run off the async thread.
    async fn usage(&self, params: Option<Value>) -> Result<Value, ErrorObject> {
        if !matches!(self.caller, Some(Caller::User)) {
            return Err(not_permitted(tako_proto::usage::UsageReport::NAME));
        }
        let params: tako_proto::usage::ReportParams = parse(params)?;
        let db = std::sync::Arc::clone(&self.shared.db);
        tokio::task::spawn_blocking(move || crate::session::usage::report(&db, params))
            .await
            .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))?
    }

    fn unsubscribe(&mut self, params: Option<Value>) -> Result<Value, ErrorObject> {
        let params: UnsubscribeParams = parse(params)?;
        let existed = self
            .subs
            .remove(&params.subscription)
            .map(|t| t.abort())
            .is_some();
        Ok(json!(existed))
    }

    async fn reply<T: Serialize>(&self, response: Response<T>) {
        let Ok(mut bytes) = serde_json::to_vec(&response) else {
            return;
        };
        // An answer too big for one frame becomes an error, so the caller isn't left waiting.
        if bytes.len() > frame::MAX_FRAME {
            warn!(bytes = bytes.len(), "an answer is over the frame limit");
            let error = Response::<Value>::err(
                response.id,
                ErrorObject::new(ErrorCode::Internal, "the answer is too large to send"),
            );
            let Ok(small) = serde_json::to_vec(&error) else {
                return;
            };
            bytes = small;
        }
        let _queued = self.out.send(bytes).await;
    }

    async fn refuse(&self, id: Option<Id>, code: ErrorCode, message: String) -> Next {
        self.reply(Response::<Value>::err(id, ErrorObject::new(code, message)))
            .await;
        if self.caller.is_some()
            && !matches!(code, ErrorCode::BadToken | ErrorCode::VersionMismatch)
        {
            Next::Continue
        } else {
            Next::Close
        }
    }
}

fn parse<T: DeserializeOwned>(params: Option<Value>) -> Result<T, ErrorObject> {
    serde_json::from_value(params.unwrap_or(Value::Null))
        .map_err(|e| ErrorObject::new(ErrorCode::InvalidParams, format!("bad params: {e}")))
}

/// The open session the proof's token proves. The proof's session id is not used: after a
/// clear it names the closed tab, and the token alone proves the session.
fn identify(db: &std::sync::Mutex<rusqlite::Connection>, proof: &AgentProof) -> Option<Identity> {
    match auth::identify(&crate::command::lock(db), &proof.token) {
        Ok(me) => me,
        Err(e) => {
            warn!("identifying an agent failed: {e}");
            None
        }
    }
}

fn not_permitted(method: &str) -> ErrorObject {
    ErrorObject::new(
        ErrorCode::NotPermitted,
        format!("not permitted: {method} is not for this caller"),
    )
}

/// What each kind of caller may call. Agents get the connection's own methods, activity (for
/// their project) and agent mode; everything else (setup, sessions, transcripts, the daemon)
/// is the user's. The user gets everything but agent mode.
fn gate(agent: bool, method: &str) -> Result<(), ErrorObject> {
    let agent_mode = tako_proto::agent::ALL.contains(&method);
    let shared = [
        Hello::NAME,
        Ping::NAME,
        Subscribe::NAME,
        Unsubscribe::NAME,
        ActivitySince::NAME,
    ]
    .contains(&method);
    if agent_mode != agent && !shared {
        return Err(not_permitted(method));
    }
    Ok(())
}
