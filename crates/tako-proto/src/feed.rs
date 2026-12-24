//! What an Activity entry is about in more words than `activity_log` has: a message's text and
//! where its copies got to, a check's summary and output, an approval's options, a stage's place
//! in its workflow, and what agents did with their tools ([`crate::setup::Feed`]).

use serde::{Deserialize, Serialize};

/// More about one entry, by what it is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "about", rename_all = "snake_case")]
pub enum FeedDetail {
    /// A message between agents, or to or from you.
    Message(FeedMessage),
    /// A check run.
    Check(FeedCheck),
    /// Something that waits (or waited) for you.
    Approval(FeedApproval),
    /// An attempt of a workflow stage.
    Stage(FeedStage),
}

/// A message, as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedMessage {
    /// `message`, `prompt` (a job Tako typed) or `nudge`.
    pub kind: String,
    /// The agent who wrote it; `None` when it was you (or Tako, for a prompt or a nudge).
    pub from: Option<String>,
    /// Its text, cut to [`TEXT_MAX`] characters.
    pub body: String,
    /// Unix ms: when it was sent.
    pub sent_at: i64,
    /// Its copies, one per recipient.
    pub copies: Vec<FeedCopy>,
}

/// One recipient's copy of a message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedCopy {
    /// The agent it goes to; `None` is your Inbox.
    pub agent: Option<String>,
    /// That agent's session (`developer@SHOP-7.be`).
    pub handle: Option<String>,
    /// `queued`, `pasting`, `delivered`, `read` or `failed`.
    pub state: String,
    /// Unix ms.
    pub delivered_at: Option<i64>,
    /// Unix ms.
    pub read_at: Option<i64>,
    /// Why it couldn't be delivered.
    pub error: Option<String>,
}

/// A check run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedCheck {
    /// `test`, `review`...
    pub kind: String,
    /// What the agent says it found.
    pub summary: String,
    /// The output it kept, cut to [`TEXT_MAX`] characters.
    pub details: Option<String>,
}

/// An approval, as it is now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedApproval {
    /// `clarification`, `plan`, `merge`...
    pub kind: String,
    /// The question.
    pub title: String,
    /// The answers it offers.
    pub options: Vec<String>,
    /// `pending`, `approved`...
    pub status: String,
    /// What you answered.
    pub answer: Option<String>,
}

/// An attempt of a stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedStage {
    /// The stage's name (`Review`).
    pub name: String,
    /// The attempt, from 1.
    pub attempt: i64,
    /// Where the attempt stands now.
    pub status: String,
    /// Why it failed.
    pub error: Option<String>,
    /// The workspace it ran in, by name.
    pub workspace: String,
    /// The workflow's stages in order, as they stood when this happened.
    pub steps: Vec<FeedStep>,
}

/// One stage of the workflow an entry is about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedStep {
    /// Its name.
    pub name: String,
    /// `not_started`, or its newest attempt's status then.
    pub status: String,
    /// Who ran that attempt.
    pub agent: Option<String>,
    /// Unix ms.
    pub started_at: Option<i64>,
    /// Unix ms; `None` while it ran.
    pub finished_at: Option<i64>,
    /// Whether the entry is about this stage.
    pub here: bool,
}

/// What an agent did with its tools in one stretch of time ([`TOOLS_SPAN_MS`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedTools {
    /// The session.
    pub session: String,
    /// Its handle (`tester@SHOP-6.be`).
    pub handle: String,
    /// The agent.
    pub agent: String,
    /// The task's key.
    pub task_key: Option<String>,
    /// The stretch, a multiple of [`TOOLS_SPAN_MS`]: with the session, it names the row for good.
    pub slot: i64,
    /// Unix ms: its newest call.
    pub at: i64,
    /// Its newest call hasn't answered and the session is running.
    pub running: bool,
    /// The calls, oldest first.
    pub calls: Vec<FeedCall>,
}

/// One tool call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedCall {
    /// The tool, as the CLI names it.
    pub tool: String,
    /// The file it touched.
    pub file: Option<String>,
    /// One line, cut to [`LINE_MAX`] characters.
    pub summary: String,
    /// Unix ms.
    pub at: i64,
    /// How long it took, once it answered.
    pub took_ms: Option<i64>,
    /// It worked or it failed; `None` while no answer is known.
    pub ok: Option<bool>,
}

/// The error of a prompt Tako took back, unread, for a newer one: nothing went wrong.
pub const REPLACED: &str = "replaced by a newer prompt";

/// The most characters of a message's text or a check's output in the feed.
pub const TEXT_MAX: usize = 4000;
/// The most characters of a tool call's line in the feed.
pub const LINE_MAX: usize = 200;
/// The stretch of time one [`FeedTools`] covers.
pub const TOOLS_SPAN_MS: i64 = 10 * 60_000;
