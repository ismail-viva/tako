//! Agent mode: the methods an agent calls from inside its session, proven by `TAKO_TOKEN`.
//! The daemon finds the caller's open session by the token's hash, so a cleared conversation
//! (a new tab sharing the token) keeps working. The user's connection gets
//! [`crate::rpc::ErrorCode::NotPermitted`] for these.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// Every agent-mode method.
pub const ALL: &[&str] = &[Whoami::NAME, Who::NAME];

/// Who the calling agent is.
#[derive(Debug, Clone, Copy)]
pub struct Whoami;

impl Method for Whoami {
    const NAME: &'static str = "agent.whoami";
    type Params = ();
    type Result = WhoamiResult;
}

/// [`Whoami`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhoamiResult {
    /// The session's handle, like `nova@SHOP-42.be`.
    pub handle: String,
    /// The session's id (the current tab; it changes after a clear).
    pub session_id: String,
    /// The agent's name, like `Nova`.
    pub agent: String,
    /// The agent's code name, like `nova`.
    pub code_name: String,
    /// The agent's roster role.
    pub agent_role: String,
    /// The project's key prefix.
    pub project: String,
    /// The task, when the session has one.
    pub task: Option<TaskRef>,
    /// The workspace's name, when the session is in one.
    pub workspace: Option<String>,
    /// `own`, `shared` or `shared_aware`.
    pub worktree_mode: String,
    /// The role on the task (developer, reviewer...), when assigned.
    pub role: Option<String>,
    /// Whether this agent leads the task.
    pub lead: bool,
    /// The permission flags that are on, like `may_assign`.
    pub permissions: Vec<String>,
}

/// A task as agent mode shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRef {
    /// Its key, like `SHOP-42`.
    pub key: String,
    /// Its title.
    pub title: String,
    /// Its status.
    pub status: String,
}

/// The agents on the caller's task.
#[derive(Debug, Clone, Copy)]
pub struct Who;

impl Method for Who {
    const NAME: &'static str = "agent.who";
    type Params = WhoParams;
    type Result = Vec<Teammate>;
}

/// [`Who`]'s parameters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WhoParams {
    /// Include agents whose assignment on the task has ended.
    #[serde(default)]
    pub all: bool,
}

/// One assignment on the caller's task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Teammate {
    /// The agent's code name.
    pub code_name: String,
    /// The agent's name.
    pub agent: String,
    /// The latest session's handle, when one was opened.
    pub handle: Option<String>,
    /// The workspace's name.
    pub workspace: String,
    /// The role on the task.
    pub role: String,
    /// Whether it leads the task.
    pub lead: bool,
    /// The latest session's status, when one was opened.
    pub status: Option<String>,
    /// Whether the assignment is still open.
    pub assigned: bool,
    /// Whether this is the caller.
    pub me: bool,
}
