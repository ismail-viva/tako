//! Session methods (step 3.2): attach to a session's terminal, detach, type into it, resize it
//! and stop it. They are for the user; agents get their own commands in phase 4.
//!
//! An attach answers the screen at once (the live one, or the last saved one when the session
//! has no process) and, for a live session, a subscription whose [`crate::methods::EVENT`]
//! notifications carry [`topics::GRID`] damage updates.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::methods::{Method, SubscriptionId};

/// Notification topics for sessions.
pub mod topics {
    /// A live session's screen changes; data is a damage update (`cols`, `rows`, `cursor`,
    /// `full`, `lines`, `modes`, `scrolled`, `history`, `rewritten`) or
    /// `{"lagged": <updates skipped>}`, after which the client attaches again for a fresh
    /// screen. `{"ended": true}` is the last one of a shell that ended.
    pub const GRID: &str = "session.grid";
}

/// Parameters naming one session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionParams {
    /// The session id.
    pub session: String,
}

/// Shows a session's terminal and, while it is live, streams its changes.
#[derive(Debug, Clone, Copy)]
pub struct SessionAttach;

/// [`SessionAttach`]'s answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AttachResult {
    /// The session's status.
    pub status: String,
    /// The screen now (live) or as last saved; null when nothing was ever saved.
    pub screen: Option<Value>,
    /// The grid subscription, for a live session.
    pub subscription: Option<SubscriptionId>,
    /// The session's worktree is gone: it can't resume, only be watched; a new session can be
    /// opened instead.
    #[serde(default)]
    pub watch_only: bool,
}

impl Method for SessionAttach {
    const NAME: &'static str = "session.attach";
    type Params = SessionParams;
    type Result = AttachResult;
}

/// The session's whole screen now, scrollback included, without subscribing (the attach
/// stream carries visible lines only); null when nothing was ever saved.
#[derive(Debug, Clone, Copy)]
pub struct SessionScreen;

impl Method for SessionScreen {
    const NAME: &'static str = "session.screen";
    type Params = SessionParams;
    type Result = Option<Value>;
}

/// Ends a grid subscription and saves the session's screen; answers whether it was attached.
#[derive(Debug, Clone, Copy)]
pub struct SessionDetach;

/// [`SessionDetach`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DetachParams {
    /// The session id.
    pub session: String,
    /// The subscription [`SessionAttach`] answered.
    pub subscription: SubscriptionId,
}

impl Method for SessionDetach {
    const NAME: &'static str = "session.detach";
    type Params = DetachParams;
    type Result = bool;
}

/// Types into a live session.
#[derive(Debug, Clone, Copy)]
pub struct SessionInput;

/// [`SessionInput`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputParams {
    /// The session id.
    pub session: String,
    /// The text, sent as typed keys, or as one paste (bracketed when the program asked for it).
    pub text: String,
    /// Send it as a paste.
    #[serde(default)]
    pub paste: bool,
    /// It isn't something you typed (a mouse report): the session's status and its waiting
    /// approvals stay as they are.
    #[serde(default)]
    pub quiet: bool,
}

impl Method for SessionInput {
    const NAME: &'static str = "session.input";
    type Params = InputParams;
    type Result = bool;
}

/// Resizes a live session's terminal.
#[derive(Debug, Clone, Copy)]
pub struct SessionResize;

/// [`SessionResize`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResizeParams {
    /// The session id.
    pub session: String,
    /// Columns.
    pub cols: u16,
    /// Visible lines.
    pub rows: u16,
}

impl Method for SessionResize {
    const NAME: &'static str = "session.resize";
    type Params = ResizeParams;
    type Result = bool;
}

/// Stops a session; answers its status after.
#[derive(Debug, Clone, Copy)]
pub struct SessionStop;

impl Method for SessionStop {
    const NAME: &'static str = "session.stop";
    type Params = SessionParams;
    type Result = String;
}

/// Starts a task's agents again: each open session with no program (stopped, completed,
/// failed or interrupted) resumes; live ones are left running. Agents with no session yet
/// are named as waiting (their sessions start with the task).
#[derive(Debug, Clone, Copy)]
pub struct SessionLaunch;

impl Method for SessionLaunch {
    const NAME: &'static str = "session.launch";
    type Params = crate::detail::TaskRef;
    type Result = crate::detail::LaunchResult;
}

/// How the id of one of your own shells starts: `shell:<task key>:<workspace code>`. Attach,
/// input, resize, screen, detach and stop take such an id like a session's.
pub const SHELL_PREFIX: &str = "shell:";

/// A task's workspaces and your shell in each; attaching to a shell starts it.
#[derive(Debug, Clone, Copy)]
pub struct ShellList;

/// One workspace of [`ShellList`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShellInfo {
    /// The shell's id, for the session methods.
    pub session: String,
    /// Its handle (`terminal@SHOP-1.be`).
    pub handle: String,
    /// The workspace's name.
    pub workspace: String,
    /// The folder it runs or would start in.
    pub path: String,
    /// The task has a worktree there; without one the shell opens in the repo.
    pub worktree: bool,
    /// It runs now.
    pub running: bool,
}

impl Method for ShellList {
    const NAME: &'static str = "shell.list";
    type Params = crate::detail::TaskRef;
    type Result = Vec<ShellInfo>;
}

/// Every session method.
pub const ALL: &[&str] = &[
    SessionAttach::NAME,
    SessionScreen::NAME,
    SessionLaunch::NAME,
    SessionDetach::NAME,
    SessionInput::NAME,
    SessionResize::NAME,
    SessionStop::NAME,
    ShellList::NAME,
];
