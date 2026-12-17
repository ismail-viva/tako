//! Usage (step 7.14): tokens and working time per session over a date range, cut into equal
//! buckets for the chart.
//!
//! Tokens are the transcript's: `transcript_entry.tokens` summed by the entry's time (the
//! CLI's clock). Working time comes from `session_status_change`: each status holds from its
//! change until the next one (or `now` for the last), and `running` (with `starting`) counts
//! as running, `waiting_approval` as waiting for you and `idle` as idle. Other statuses don't
//! count. Every value is clipped to the range, so a range's buckets add up to its totals.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, params};

use crate::DbError;

/// The range asked for: `[from, to)`, cut into buckets of `bucket_ms` from `from`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// Start, unix ms.
    pub from: i64,
    /// End (not included), unix ms.
    pub to: i64,
    /// Bucket size in ms; at least 1.
    pub bucket_ms: i64,
    /// The time an open status runs until.
    pub now: i64,
}

/// Totals for one bucket, or a whole session.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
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

    fn is_zero(&self) -> bool {
        *self == Self::default()
    }
}

/// One session's usage in the range, with what to group it by.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// By bucket index, only buckets with something in them.
    pub buckets: BTreeMap<u32, Totals>,
}

/// Every session with tokens or working time in `w`, ordered by session id.
///
/// # Errors
///
/// [`DbError::Sqlite`] when a query fails.
pub fn report(conn: &Connection, w: Window) -> Result<Vec<SessionUsage>, DbError> {
    let mut by: HashMap<String, BTreeMap<u32, Totals>> = HashMap::new();
    let step = w.bucket_ms.max(1);
    let mut stmt = conn.prepare(
        "SELECT session_id, (ts - ?1) / ?3, COALESCE(SUM(tokens), 0), COUNT(*)
         FROM transcript_entry WHERE ts >= ?1 AND ts < ?2 GROUP BY 1, 2",
    )?;
    let rows = stmt.query_map(params![w.from, w.to, step], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    for row in rows {
        let (session, bucket, tokens, entries) = row?;
        let t = by
            .entry(session)
            .or_default()
            .entry(index(bucket))
            .or_default();
        t.tokens += tokens;
        t.entries += entries;
    }
    let mut stmt = conn.prepare(
        "SELECT session_id, to_status, created_at FROM session_status_change
         WHERE session_id IN (SELECT session_id FROM session_status_change WHERE created_at < ?1)
         ORDER BY session_id, created_at, id",
    )?;
    let changes = stmt
        .query_map(params![w.to], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    for (i, (session, status, at)) in changes.iter().enumerate() {
        let end = match changes.get(i + 1) {
            Some((next, _, next_at)) if next == session => *next_at,
            _ => w.now,
        };
        let Some(kind) = Kind::of(status) else {
            continue;
        };
        spread(by.entry(session.clone()).or_default(), w, *at, end, kind);
    }
    by.retain(|_, b| {
        b.retain(|_, t| !t.is_zero());
        !b.is_empty()
    });
    let mut stmt = conn.prepare(
        "SELECT s.handle, p.name, t.key, a.name, COALESCE(c.code, '')
         FROM agent_session s JOIN project p ON p.id = s.project_id
         JOIN agent a ON a.id = s.agent_id LEFT JOIN task t ON t.id = s.task_id
         LEFT JOIN cli_adapter c ON c.id = a.cli_adapter_id WHERE s.id = ?1",
    )?;
    let mut out = Vec::with_capacity(by.len());
    for (session, buckets) in by {
        let (handle, project, task, agent, cli) = stmt.query_row(params![session], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })?;
        let mut totals = Totals::default();
        buckets.values().for_each(|b| totals.add(b));
        out.push(SessionUsage {
            session,
            handle,
            project,
            task,
            agent,
            cli,
            totals,
            buckets,
        });
    }
    out.sort_by(|a, b| a.session.cmp(&b.session));
    Ok(out)
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Running,
    Waiting,
    Idle,
}

impl Kind {
    fn of(status: &str) -> Option<Self> {
        match status {
            "starting" | "running" => Some(Self::Running),
            "waiting_approval" => Some(Self::Waiting),
            "idle" => Some(Self::Idle),
            _ => None,
        }
    }
}

fn index(bucket: i64) -> u32 {
    u32::try_from(bucket.max(0)).unwrap_or(u32::MAX)
}

/// Adds `[start, end)`, clipped to the window, to the buckets it covers.
fn spread(buckets: &mut BTreeMap<u32, Totals>, w: Window, start: i64, end: i64, kind: Kind) {
    let step = w.bucket_ms.max(1);
    let mut at = start.max(w.from);
    let end = end.min(w.to);
    while at < end {
        let b = (at - w.from) / step;
        let edge = (w.from + (b + 1) * step).min(end);
        let t = buckets.entry(index(b)).or_default();
        let ms = edge - at;
        match kind {
            Kind::Running => t.running_ms += ms,
            Kind::Waiting => t.waiting_ms += ms,
            Kind::Idle => t.idle_ms += ms,
        }
        at = edge;
    }
}
