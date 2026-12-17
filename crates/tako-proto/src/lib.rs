//! Tako's JSON-RPC protocol, shared by the daemon, the CLI and the app.
//!
//! - [`frame`]: length-delimited framing (a 4-byte big-endian length, then a JSON-RPC message).
//! - [`rpc`]: JSON-RPC 2.0 messages and Tako's error codes, with the CLI exit code for each.
//! - [`methods`]: the typed methods; every client and the daemon use these, never raw names.
//! - [`agent`]: agent mode's methods (`whoami`, `who`), for callers proven by a token.
//! - [`token`]: agent tokens (`TAKO_TOKEN`) and their stored sha-256 hash.
//!
//! A connection starts with [`methods::Hello`]: the client says its protocol version and, for
//! an agent, its session id and token. Anything else first, a version mismatch or a bad token
//! ends the connection.

/// Declares a method: its type, wire name, params and result.
macro_rules! method {
    ($(#[$doc:meta])* $name:ident = $wire:literal, $params:ty => $result:ty) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy)]
        pub struct $name;

        impl Method for $name {
            const NAME: &'static str = $wire;
            type Params = $params;
            type Result = $result;
        }
    };
}

pub mod agent;
pub mod approval;
pub mod claim;
pub mod detail;
pub mod frame;
pub mod methods;
pub mod rpc;
pub mod session;
pub mod setup;
pub mod token;
pub mod transcript;
pub mod usage;
pub mod work;

/// The protocol version this build speaks. Bumped on any incompatible change.
pub const PROTOCOL_VERSION: u32 = 1;
