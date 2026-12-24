//! Usage (step 7.14): tokens and working time per session over a date range, for the Usage
//! screen. The app picks the range and the bucket size (it knows the local calendar); takod
//! sums `transcript_entry.tokens` and `session_status_change` time into those buckets. With
//! [`ReportParams::detail`] it adds what the Usage screen shows beyond that: tokens by model and
//! kind with their estimated cost, the workflow stage runs, and the same for the range before.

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
    /// Also answer the models, the stage runs, the prices and the range before.
    #[serde(default)]
    pub detail: bool,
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

/// Tokens by kind, or millionths of a dollar by kind. The kinds don't overlap: `input` is what
/// wasn't written to or read from the prompt cache.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kinds {
    /// Input.
    pub input: i64,
    /// Prompt cache writes.
    pub cache_write: i64,
    /// Prompt cache reads.
    pub cache_read: i64,
    /// Output, thinking included.
    pub output: i64,
}

impl Kinds {
    /// All kinds together.
    #[must_use]
    pub fn total(&self) -> i64 {
        self.input + self.cache_write + self.cache_read + self.output
    }

    /// Adds `other` in.
    pub fn add(&mut self, other: &Self) {
        self.input += other.input;
        self.cache_write += other.cache_write;
        self.cache_read += other.cache_read;
        self.output += other.output;
    }
}

/// Tokens and what they cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spend {
    /// Tokens the CLI reported.
    pub tokens: i64,
    /// `tokens` by kind; less than all of them when the CLI didn't always say.
    pub kinds: Kinds,
    /// Tokens the cost covers: their model has a price and their kinds are known.
    pub priced: i64,
    /// The estimate for `priced`, in millionths of a US dollar.
    pub cost: Kinds,
}

impl Spend {
    /// Adds `other` in.
    pub fn add(&mut self, other: &Self) {
        self.tokens += other.tokens;
        self.kinds.add(&other.kinds);
        self.priced += other.priced;
        self.cost.add(&other.cost);
    }
}

/// What one model used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUsage {
    /// The model as its CLI names it; none for entries stored before Tako kept it, and for CLIs
    /// that report tokens but no model.
    pub model: Option<String>,
    /// What it used, by bucket index, in order.
    pub buckets: Vec<(u32, Spend)>,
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
    /// Its workspace's name; none for sessions that work on no single workspace.
    pub workspace: Option<String>,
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
    /// Its tokens by model, with [`ReportParams::detail`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelUsage>,
}

/// One attempt at a workflow stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRun {
    /// Its session's id, while there is one.
    pub session: Option<String>,
    /// Its project's name.
    pub project: String,
    /// Its workspace's name.
    pub workspace: String,
    /// Its task's key.
    pub task: String,
    /// Its agent's name, unless the agent is gone or none ran it.
    pub agent: Option<String>,
    /// Its agent's CLI adapter code.
    pub cli: Option<String>,
    /// The stage's name.
    pub stage: String,
    /// Which try it was, from 1.
    pub attempt: i64,
    /// Its status, as `stage_execution.status` has it.
    pub status: String,
    /// When it started (or was skipped), unix ms.
    pub started_at: i64,
    /// When it finished, unix ms.
    pub finished_at: Option<i64>,
    /// The model that used most of its tokens.
    pub model: Option<String>,
    /// What its session used while it ran.
    pub spend: Spend,
}

/// Where a model's price comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PriceSource {
    /// Tako's own.
    BuiltIn,
    /// The `usage.model_prices` setting.
    Yours,
    /// It has none.
    Missing,
}

/// A model and its prices, in millionths of a US dollar per million tokens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPrice {
    /// The model.
    pub model: String,
    /// Where its price comes from.
    pub source: PriceSource,
    /// The price in use.
    pub price: Option<Kinds>,
    /// The built-in price, yours or not.
    pub built_in: Option<Kinds>,
    /// The prompt length above which the price in use is a higher one.
    pub more_above: Option<i64>,
}

/// Sessions and stage runs of the range right before the one asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Before {
    /// All of it, in the same buckets.
    pub sessions: Vec<SessionUsage>,
    /// Only as much of it as has passed of the range asked for, in one bucket, to compare with.
    pub so_far: Vec<SessionUsage>,
    /// How far `so_far` reaches, unix ms.
    pub until: i64,
    /// Its stage runs, newest first.
    pub runs: Vec<StageRun>,
}

/// [`UsageReport`]'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// The params it answers.
    pub params: ReportParams,
    /// Every session with tokens or working time in the range.
    pub sessions: Vec<SessionUsage>,
    /// The stage runs that started in the range, newest first.
    #[serde(default)]
    pub runs: Vec<StageRun>,
    /// The price of every model in the report, and of every one you priced, by name.
    #[serde(default)]
    pub prices: Vec<ModelPrice>,
    /// The range before.
    #[serde(default)]
    pub before: Before,
}

method!(
    /// Tokens and working time per session over a range. The user's.
    UsageReport = "usage.report", ReportParams => Report
);
