//! The typed methods. Each is a type naming its method, its parameters and its result, so the
//! daemon and every client agree on them at compile time.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A method a client can call.
pub trait Method {
    /// The JSON-RPC method name.
    const NAME: &'static str;
    /// Its parameters.
    type Params: Serialize + DeserializeOwned;
    /// Its result.
    type Result: Serialize + DeserializeOwned;
}

/// The first call on every connection: versions and who is calling.
#[derive(Debug, Clone, Copy)]
pub struct Hello;

/// [`Hello`]'s parameters.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloParams {
    /// The client's [`crate::PROTOCOL_VERSION`].
    pub protocol_version: u32,
    /// e.g. `tako-cli 0.1.0`, for logs.
    pub client: String,
    /// For an agent: its session id (`TAKO_SESSION_ID`) and token (`TAKO_TOKEN`). Absent for
    /// the user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentProof>,
    /// For the user: the token takod writes to `user.token` in its private data directory at
    /// each start. A hello with neither this nor an agent proof is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_token: Option<String>,
}

impl std::fmt::Debug for HelloParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HelloParams")
            .field("protocol_version", &self.protocol_version)
            .field("client", &self.client)
            .field("agent", &self.agent)
            .field(
                "user_token",
                &self.user_token.as_ref().map(|_| "<redacted>"),
            )
            .finish()
    }
}

/// What an agent sends to prove its session.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProof {
    /// The session id.
    pub session_id: String,
    /// The token.
    pub token: String,
}

impl std::fmt::Debug for AgentProof {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentProof")
            .field("session_id", &self.session_id)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// [`Hello`]'s result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelloResult {
    /// The daemon's protocol version.
    pub protocol_version: u32,
    /// The daemon's version.
    pub daemon_version: String,
    /// Who the daemon takes the caller to be.
    pub caller: Caller,
}

/// Who is calling.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Caller {
    /// The user (the app, or the CLI without a token).
    User,
    /// An agent, proven by its session's token.
    Agent {
        /// Its session.
        session_id: String,
    },
}

impl Method for Hello {
    const NAME: &'static str = "hello";
    type Params = HelloParams;
    type Result = HelloResult;
}

/// A liveness check; answers `"pong"`.
#[derive(Debug, Clone, Copy)]
pub struct Ping;

impl Method for Ping {
    const NAME: &'static str = "ping";
    type Params = ();
    type Result = String;
}

/// Starts a subscription to a topic; its events arrive as [`EVENT`] notifications.
#[derive(Debug, Clone, Copy)]
pub struct Subscribe;

/// [`Subscribe`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscribeParams {
    /// The topic; see [`topics`].
    pub topic: String,
    /// Which activity entries to send; only for [`topics::ACTIVITY`].
    #[serde(default)]
    pub filter: ActivityFilter,
}

/// Picks activity entries: every field that is set must match. Empty matches everything.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityFilter {
    /// Only this project's entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Only entries about this kind of entity, e.g. `task`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_type: Option<String>,
    /// Only entries about this entity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
}

impl ActivityFilter {
    /// Whether `entry` passes.
    #[must_use]
    pub fn matches(&self, entry: &ActivityEntry) -> bool {
        let ok = |want: &Option<String>, have: Option<&str>| {
            want.as_deref().is_none_or(|w| Some(w) == have)
        };
        ok(&self.project_id, entry.project_id.as_deref())
            && ok(&self.entity_type, Some(&entry.entity_type))
            && ok(&self.entity_id, Some(&entry.entity_id))
    }
}

/// One `activity_log` row, as clients see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityEntry {
    /// Event order, unique and always increasing.
    pub seq: i64,
    /// The row id.
    pub id: String,
    /// The project; absent for global events.
    pub project_id: Option<String>,
    /// e.g. `task`.
    pub entity_type: String,
    /// The entity's id.
    pub entity_id: String,
    /// `user`, `agent`, `daemon` or `cli`.
    pub actor_type: String,
    /// The actor's id, when there is one.
    pub actor_id: Option<String>,
    /// e.g. `task.status_changed`.
    pub action: String,
    /// JSON text: before and after values.
    pub data_json: Option<String>,
    /// Unix milliseconds.
    pub created_at: i64,
}

/// Activity entries after a seq, for catching up after a lag or a reconnect.
#[derive(Debug, Clone, Copy)]
pub struct ActivitySince;

/// [`ActivitySince`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivitySinceParams {
    /// The last seq the client has; entries after it come back.
    pub after: i64,
    /// How many rows to scan at most (default and maximum [`ActivitySince::MAX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Which entries to return.
    #[serde(default)]
    pub filter: ActivityFilter,
}

/// [`ActivitySince`]'s result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivitySinceResult {
    /// The matching entries, in seq order.
    pub entries: Vec<ActivityEntry>,
    /// The last seq scanned (the filter may skip rows): call again with `after: until` until it
    /// stops moving.
    pub until: i64,
}

impl ActivitySince {
    /// The most rows one call scans.
    pub const MAX: u32 = 1000;
}

impl Method for ActivitySince {
    const NAME: &'static str = "activity.since";
    type Params = ActivitySinceParams;
    type Result = ActivitySinceResult;
}

/// A subscription's id, unique on its connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SubscriptionId(pub u64);

impl Method for Subscribe {
    const NAME: &'static str = "subscribe";
    type Params = SubscribeParams;
    type Result = SubscriptionId;
}

/// Ends a subscription; answers whether it existed.
#[derive(Debug, Clone, Copy)]
pub struct Unsubscribe;

/// [`Unsubscribe`]'s parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsubscribeParams {
    /// The subscription.
    pub subscription: SubscriptionId,
}

impl Method for Unsubscribe {
    const NAME: &'static str = "unsubscribe";
    type Params = UnsubscribeParams;
    type Result = bool;
}

/// Every event reader (reactors, the notifier) and how far behind it is, for the Data and
/// daemon screen.
#[derive(Debug, Clone, Copy)]
pub struct ActivityReaders;

/// One reader in [`ActivityReaders`]' result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReaderLag {
    /// Its `event_consumer` name, e.g. `notifier`.
    pub name: String,
    /// The last seq it handled.
    pub last_seq: i64,
    /// Events between it and the newest.
    pub lag: i64,
}

impl Method for ActivityReaders {
    const NAME: &'static str = "activity.readers";
    type Params = ();
    type Result = Vec<ReaderLag>;
}

/// The notification method that carries subscription events.
pub const EVENT: &str = "event";

/// An [`EVENT`] notification's parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventParams {
    /// The subscription it is for.
    pub subscription: SubscriptionId,
    /// Its topic.
    pub topic: String,
    /// The event.
    pub data: Value,
}

/// Subscription topics.
pub mod topics {
    /// The daemon's heartbeat; data is `{"at": <unix ms>}`.
    pub const DAEMON_HEARTBEAT: &str = "daemon.heartbeat";
    /// New `activity_log` entries in seq order, filtered by the subscription's
    /// [`super::ActivityFilter`]; data is an [`super::ActivityEntry`]. When the client falls
    /// behind, data is `{"lagged": <bus events skipped, other topics included>}` instead: catch
    /// up with [`super::ActivitySince`] from the last seq seen, skipping live entries at or
    /// below it.
    pub const ACTIVITY: &str = "activity";
    /// Transcript entries were stored (user only); data is a [`crate::transcript::Stored`].
    pub const TRANSCRIPT: &str = "transcript";
    /// Every topic the daemon serves.
    pub const ALL: &[&str] = &[DAEMON_HEARTBEAT, ACTIVITY, TRANSCRIPT];
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_never_in_debug_output() {
        let proof = AgentProof {
            session_id: "s".into(),
            token: "secret".into(),
        };
        assert!(!format!("{proof:?}").contains("secret"));
    }

    #[test]
    fn callers_serialize_with_a_kind() {
        assert_eq!(
            serde_json::to_value(Caller::Agent {
                session_id: "s".into()
            })
            .unwrap(),
            serde_json::json!({"kind": "agent", "session_id": "s"})
        );
    }
}
