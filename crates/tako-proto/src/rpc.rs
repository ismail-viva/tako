//! JSON-RPC 2.0 messages and Tako's error codes.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A request or notification id: a number or a string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Id {
    /// A number.
    Number(i64),
    /// A string.
    String(String),
}

/// The fixed `"jsonrpc": "2.0"` member.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Version {
    /// 2.0, the only version.
    #[default]
    #[serde(rename = "2.0")]
    V2,
}

/// A request (with an id) or a notification (without one).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// Always 2.0.
    pub jsonrpc: Version,
    /// Absent for a notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
    /// The method name.
    pub method: String,
    /// The parameters, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// A response: `result` or `error`, never both. `T` is what a result is written from or read
/// into: a large one goes through no [`Value`] in between.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Response<T = Value> {
    /// Always 2.0.
    pub jsonrpc: Version,
    /// The request's id; null when the request couldn't be read.
    pub id: Option<Id>,
    /// The result on success.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<T>,
    /// The error on failure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorObject>,
}

impl<T> Response<T> {
    /// A success.
    #[must_use]
    pub fn ok(id: Option<Id>, result: T) -> Self {
        Self {
            jsonrpc: Version::V2,
            id,
            result: Some(result),
            error: None,
        }
    }

    /// A failure.
    #[must_use]
    pub fn err(id: Option<Id>, error: ErrorObject) -> Self {
        Self {
            jsonrpc: Version::V2,
            id,
            result: None,
            error: Some(error),
        }
    }
}

/// Any message the daemon sends: a response, or a notification for a subscription.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Incoming {
    /// A response to a request.
    Response(Response),
    /// A notification.
    Notification(Request),
}

/// A JSON-RPC error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{message} (code {code})")]
pub struct ErrorObject {
    /// The code; see [`ErrorCode`].
    pub code: i64,
    /// A sentence for people.
    pub message: String,
    /// Extra detail, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl ErrorObject {
    /// An error with `code` and `message`.
    #[must_use]
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code: code as i64,
            message: message.into(),
            data: None,
        }
    }

    /// The known code, if this is one.
    #[must_use]
    pub fn kind(&self) -> Option<ErrorCode> {
        ErrorCode::ALL
            .iter()
            .copied()
            .find(|c| *c as i64 == self.code)
    }

    /// The `tako` CLI's exit code for this error.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        self.kind().map_or(1, ErrorCode::exit_code)
    }
}

/// The error codes Tako uses: JSON-RPC's own, then Tako's in the server range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum ErrorCode {
    /// Not JSON, or a bad frame.
    ParseError = -32700,
    /// Not a valid request.
    InvalidRequest = -32600,
    /// No such method.
    MethodNotFound = -32601,
    /// Bad parameters.
    InvalidParams = -32602,
    /// The daemon failed.
    Internal = -32603,
    /// A handle that names no live session.
    UnknownHandle = -32002,
    /// An `ask` got no answer in time.
    AskTimeout = -32003,
    /// The agent token doesn't prove the session, or the connection broke the protocol.
    BadToken = -32004,
    /// The agent isn't assigned to what it asked about.
    NotAssigned = -32005,
    /// The caller may not do this: an agent without the permission flag, or a method that is
    /// the user's.
    NotPermitted = -32006,
    /// Client and daemon speak different protocol versions.
    VersionMismatch = -32010,
}

impl ErrorCode {
    /// Every code.
    pub const ALL: &'static [Self] = &[
        Self::ParseError,
        Self::InvalidRequest,
        Self::MethodNotFound,
        Self::InvalidParams,
        Self::Internal,
        Self::UnknownHandle,
        Self::AskTimeout,
        Self::BadToken,
        Self::NotAssigned,
        Self::NotPermitted,
        Self::VersionMismatch,
    ];

    /// The CLI exit code: 2 unknown handle, 3 ask timeout, 4 bad token or a rejected
    /// connection (bad frame, not JSON, not a request, wrong version), 5 not assigned, 1 for
    /// the rest.
    #[must_use]
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::UnknownHandle => 2,
            Self::AskTimeout => 3,
            Self::BadToken | Self::ParseError | Self::InvalidRequest | Self::VersionMismatch => 4,
            Self::NotAssigned => 5,
            Self::MethodNotFound | Self::InvalidParams | Self::Internal | Self::NotPermitted => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn messages_have_the_json_rpc_shape() {
        let req: Request =
            serde_json::from_value(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"})).unwrap();
        assert_eq!(req.id, Some(Id::Number(1)));
        assert!(
            serde_json::from_value::<Request>(json!({"jsonrpc": "1.0", "method": "x"})).is_err()
        );
        let res = Response::<Value>::err(None, ErrorObject::new(ErrorCode::BadToken, "bad token"));
        assert_eq!(
            serde_json::to_value(&res).unwrap(),
            json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32004, "message": "bad token"}})
        );
        let note: Incoming =
            serde_json::from_value(json!({"jsonrpc": "2.0", "method": "event", "params": {}}))
                .unwrap();
        assert!(matches!(note, Incoming::Notification(_)));
        let ok: Incoming =
            serde_json::from_value(json!({"jsonrpc": "2.0", "id": "a", "result": 1})).unwrap();
        assert!(matches!(ok, Incoming::Response(_)));
    }

    #[test]
    fn exit_codes_follow_the_doc() {
        let exit = |c: ErrorCode| ErrorObject::new(c, "").exit_code();
        assert_eq!(exit(ErrorCode::UnknownHandle), 2);
        assert_eq!(exit(ErrorCode::AskTimeout), 3);
        assert_eq!(exit(ErrorCode::BadToken), 4);
        assert_eq!(exit(ErrorCode::ParseError), 4);
        assert_eq!(exit(ErrorCode::NotAssigned), 5);
        assert_eq!(exit(ErrorCode::NotPermitted), 1);
        assert_eq!(
            ErrorObject {
                code: 7,
                message: String::new(),
                data: None
            }
            .exit_code(),
            1
        );
    }
}
