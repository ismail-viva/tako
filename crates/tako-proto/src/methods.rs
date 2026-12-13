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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscribeParams {
    /// The topic; see [`topics`].
    pub topic: String,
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
    /// Every topic the daemon serves.
    pub const ALL: &[&str] = &[DAEMON_HEARTBEAT];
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
