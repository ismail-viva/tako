//! Agent mode: the methods an agent calls from inside its session, proven by `TAKO_TOKEN`.
//! The daemon finds the caller's open session by the token's hash, so a cleared conversation
//! (a new tab sharing the token) keeps working. The user's connection gets
//! [`crate::rpc::ErrorCode::NotPermitted`] for these.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// Every agent-mode method.
pub const ALL: &[&str] = &[
    Whoami::NAME,
    Who::NAME,
    Send::NAME,
    Reply::NAME,
    Inbox::NAME,
    Ack::NAME,
    Answers::NAME,
    crate::work::TaskUpdate::NAME,
    crate::work::TaskWorkspaceAdd::NAME,
    crate::work::WorkAdd::NAME,
    crate::work::WorkList::NAME,
    crate::work::WorkStart::NAME,
    crate::work::WorkDone::NAME,
    crate::work::WorkFail::NAME,
    crate::work::Assign::NAME,
    crate::work::Unassign::NAME,
    crate::work::Note::NAME,
    crate::work::Status::NAME,
    crate::work::Done::NAME,
    crate::work::StageDone::NAME,
    crate::work::StageFail::NAME,
    crate::work::IntakeSubmit::NAME,
    crate::claim::Claim::NAME,
    crate::claim::Claims::NAME,
    crate::claim::Release::NAME,
    crate::approval::Check::NAME,
    crate::approval::Request::NAME,
];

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

/// Sends a message: to a handle (`vega@SHOP-42.fe`), `@code`, `@task`, `@workspace:be`,
/// `@lead` or `@user`, resolved at send time. Unknown recipients exit 2.
#[derive(Debug, Clone, Copy)]
pub struct Send;

impl Method for Send {
    const NAME: &'static str = "agent.send";
    type Params = SendParams;
    type Result = Sent;
}

/// [`Send`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SendParams {
    /// Who to send to.
    pub to: String,
    /// The text.
    pub body: String,
    /// The urgent lane: interrupts the recipient instead of waiting for it to be idle.
    #[serde(default)]
    pub urgent: bool,
}

/// A sent message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// Its short id, like `m81`.
    pub message: String,
    /// Each recipient's handle (`user` for your Inbox).
    pub to: Vec<String>,
}

/// Answers a message: to its sender (the new session after a clear), and marks it read.
#[derive(Debug, Clone, Copy)]
pub struct Reply;

impl Method for Reply {
    const NAME: &'static str = "agent.reply";
    type Params = ReplyParams;
    type Result = Sent;
}

/// [`Reply`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplyParams {
    /// The message answered, like `m81`.
    pub message: String,
    /// The text.
    pub body: String,
    /// The urgent lane.
    #[serde(default)]
    pub urgent: bool,
}

/// The caller's messages: unread ones, every one, or one in full.
#[derive(Debug, Clone, Copy)]
pub struct Inbox;

impl Method for Inbox {
    const NAME: &'static str = "agent.inbox";
    type Params = InboxParams;
    type Result = Vec<InboxItem>;
}

/// [`Inbox`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InboxParams {
    /// Read ones too.
    #[serde(default)]
    pub all: bool,
    /// Just this message (one the caller sent or got).
    #[serde(default)]
    pub message: Option<String>,
}

/// One message as agent mode shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    /// Its short id, like `m81`.
    pub message: String,
    /// The sender's handle, or `user`.
    pub from: String,
    /// `urgent` or `normal`.
    pub priority: String,
    /// When it was sent, in Unix milliseconds.
    pub sent_at: i64,
    /// The caller's delivery state (`sent` for the caller's own messages).
    pub state: String,
    /// The message it answers, if any.
    pub reply_to: Option<String>,
    /// The text.
    pub body: String,
}

/// Marks messages read.
#[derive(Debug, Clone, Copy)]
pub struct Ack;

impl Method for Ack {
    const NAME: &'static str = "agent.ack";
    type Params = AckParams;
    type Result = u32;
}

/// [`Ack`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AckParams {
    /// Short ids, like `m81`.
    pub messages: Vec<String>,
}

/// The replies to one of the caller's messages, oldest first (`tako ask --wait` polls this).
#[derive(Debug, Clone, Copy)]
pub struct Answers;

impl Method for Answers {
    const NAME: &'static str = "agent.answers";
    type Params = AnswersParams;
    type Result = Vec<InboxItem>;
}

/// [`Answers`]'s parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnswersParams {
    /// The caller's message, like `m81`.
    pub message: String,
}

#[cfg(test)]
mod tests {
    /// Every work and claim method is callable in agent mode (step 13.1 found `tako stage
    /// done|fail` and `tako intake submit` refused because they were missing here).
    #[test]
    fn agent_mode_has_every_work_and_claim_method() {
        for method in crate::work::ALL.iter().chain(crate::claim::ALL) {
            assert!(super::ALL.contains(method), "{method} is not in agent mode");
        }
    }
}
