//! Usage (step 7.14): tokens and working time per session over a date range, for the Usage
//! screen. The app picks the range and the bucket size (it knows the local calendar); takod
//! sums `transcript_entry.tokens` and `session_status_change` time into those buckets.

use serde::{Deserialize, Serialize};

use crate::methods::Method;

/// The range: `[from, to)` in unix ms, cut into buckets of `bucket_ms` from `from`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportParams {
    /// Start, unix ms.
    pub from: i64,
    /// End (not included), unix ms.
    pub to: i64,
    /// Bucket size in ms; the range holds at most [`MAX_BUCKETS`] of them.
    pub bucket_ms: i64,
}

/// The most buckets a report may ask for.
pub const MAX_BUCKETS: i64 = 400;

/// Totals for one bucket, or a whole session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Totals {
    /// Tokens the CLI reported.
    pub tokens: i64,
    /// Transcript entries.
    pub entries: i64,
    /// Time running, ms.
    pub running_ms: i64,
    /// Time waiting for an approval, ms.
    pub waiting_ms: i64,
    /// Time idle, ms.
    pub idle_ms: i64,
}

impl Totals {
    /// Adds `other` in.
    pub fn add(&mut self, other: &Self) {
        self.tokens += other.tokens;
        self.entries += other.entries;
        self.running_ms += other.running_ms;
        self.waiting_ms += other.waiting_ms;
        self.idle_ms += other.idle_ms;
    }
}

/// One bucket with something in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bucket {
    /// Its index from `from`.
    pub at: u32,
    /// Its totals.
    #[serde(flatten)]
    pub totals: Totals,
}

/// One session's usage in the range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionUsage {
    /// The session's id.
    pub session: String,
    /// Its handle, e.g. `nova@SHOP-42.be`.
    pub handle: String,
    /// Its project's name.
    pub project: String,
    /// Its task's key; none for project-level sessions such as the planner.
    pub task: Option<String>,
    /// Its agent's name.
    pub agent: String,
    /// Its agent's CLI adapter code.
    pub cli: String,
    /// The whole range.
    pub totals: Totals,
    /// Buckets with something in them, in order.
    pub buckets: Vec<Bucket>,
}

/// [`UsageReport`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// The params it answers.
    pub params: ReportParams,
    /// Every session with tokens or working time in the range.
    pub sessions: Vec<SessionUsage>,
}

method!(
    /// Tokens and working time per session over a range. The user's.
    UsageReport = "usage.report", ReportParams => Report
);
