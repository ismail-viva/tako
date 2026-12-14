//! Transcript methods (step 3.4): Watch mode's queries over `transcript_entry` and token totals
//! for Usage. They are for the user; agents get `tako log` in agent mode in phase 4.
//!
//! To follow a session, subscribe to [`crate::methods::topics::TRANSCRIPT`] and query again
//! with `after` set to the last entry seen.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// New entries for one session, as [`crate::methods::topics::TRANSCRIPT`] reports them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stored {
    /// The session.
    pub session: String,
    /// How many were stored.
    pub entries: u32,
    /// The last one's id.
    pub last: String,
}

/// Which entries: the sessions are named directly, or by task (key or id) and agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueryParams {
    /// One session's entries.
    #[serde(default)]
    pub session: Option<String>,
    /// Every session of a task (its key, e.g. `SHOP-42`, or id).
    #[serde(default)]
    pub task: Option<String>,
    /// With `task`: only this agent's sessions (its code name).
    #[serde(default)]
    pub agent: Option<String>,
    /// Only these kinds, e.g. `tool_call`.
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Only this tool.
    #[serde(default)]
    pub tool: Option<String>,
    /// Only files under this path (a prefix).
    #[serde(default)]
    pub path: Option<String>,
    /// Full-text search over summary and body (FTS5 syntax).
    #[serde(default)]
    pub search: Option<String>,
    /// Only entries stored after this one, to follow.
    #[serde(default)]
    pub after: Option<String>,
    /// At most this many; the newest when `after` is not set (default and most 1000).
    #[serde(default)]
    pub limit: Option<u32>,
    /// Include each entry's full body.
    #[serde(default)]
    pub bodies: bool,
}

/// One entry as clients see it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// Its id.
    pub id: String,
    /// The session.
    pub session: String,
    /// Order within the session.
    pub seq: u32,
    /// Time in the CLI, unix ms.
    pub ts: i64,
    /// Kind, e.g. `assistant_text`.
    pub kind: String,
    /// One line.
    pub summary: String,
    /// The full content, when asked for.
    pub body: Option<String>,
    /// The tool.
    pub tool_name: Option<String>,
    /// The file.
    pub file_path: Option<String>,
    /// Tokens the CLI reported.
    pub tokens: Option<i64>,
}

/// Entries that match, oldest first.
#[derive(Debug, Clone, Copy)]
pub struct TranscriptQuery;

/// [`TranscriptQuery`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryResult {
    /// The entries.
    pub entries: Vec<Item>,
    /// Each session the query covered, with its handle and number, oldest first.
    pub sessions: Vec<SessionInfo>,
}

/// A session a query covered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Its id.
    pub id: String,
    /// Its handle, e.g. `nova@SHOP-42.be`.
    pub handle: String,
    /// Its number within the assignment (#1, #2).
    pub seq: u32,
    /// Its status.
    pub status: String,
}

impl Method for TranscriptQuery {
    const NAME: &'static str = "transcript.query";
    type Params = QueryParams;
    type Result = QueryResult;
}

/// Entry and token totals per session, for Usage.
#[derive(Debug, Clone, Copy)]
pub struct TranscriptUsage;

/// One session's totals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageItem {
    /// The session.
    pub session: String,
    /// Its handle.
    pub handle: String,
    /// Entries stored.
    pub entries: i64,
    /// Tokens the CLI reported, summed.
    pub tokens: i64,
}

impl Method for TranscriptUsage {
    const NAME: &'static str = "transcript.usage";
    type Params = QueryParams;
    type Result = Vec<UsageItem>;
}

/// Every transcript method.
pub const ALL: &[&str] = &[TranscriptQuery::NAME, TranscriptUsage::NAME];
