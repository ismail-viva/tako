//! Tako core types: ids, enums, handles and state machines (pure, no IO).
//!
//! This crate is the one source of truth for ids ([`ids`]), time ([`time`]), every status and
//! kind value in the data model ([`status`]), session handles and task keys ([`handle`]), the
//! state machines that every status change goes through ([`machine`]), task types
//! ([`task_type`]), workflow graphs ([`workflow`]) and token costs ([`tokens`]).
//! It never reads the clock, the disk or the network; callers pass those in.

pub mod handle;
pub mod ids;
pub mod machine;
pub mod placeholder;
pub mod role;
pub mod status;
pub mod task_type;
pub mod time;
pub mod tokens;
pub mod workflow;

pub use handle::{CodeName, Handle, KeyPrefix, ParseHandleError, RoleCode, ShortCode, TaskKey};
pub use ids::ParseIdError;
pub use machine::{Guard, Guards, TransitionError};
pub use status::{EnumInfo, ParseEnumError, StringEnum};
pub use time::UnixMs;
