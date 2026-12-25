//! Usage (step 7.14): tokens and working time per session over a date range, cut into equal
//! buckets for the chart.
//!
//! Tokens are the transcript's: `transcript_entry.tokens` summed by the entry's time (the
//! CLI's clock). Working time comes from `session_status_change`: each status holds from its
//! change until the next one (or `now` for the last), and `running` (with `starting`) counts
//! as running, `waiting_approval` as waiting for you and `idle` as idle. Other statuses don't
//! count. Every value is clipped to the range, so a range's buckets add up to its totals.
//!
//! [`used`] sums the same tokens by model and kind, and [`stage_runs`] lists the workflow stage
//! attempts that started in the range with what their session used while they ran.

use std::collections::{BTreeMap, HashMap};

use rusqlite::{Connection, Row, params};
use tako_core::tokens::{PROMPT_STEPS, Split};
use tako_core::workflow::{Profile, WorkflowDoc};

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
        "SELECT s.handle, p.name, w.name, t.key, a.name, COALESCE(c.code, '')
         FROM agent_session s JOIN project p ON p.id = s.project_id
         LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
         LEFT JOIN workspace w ON w.id = tw.workspace_id
         JOIN agent a ON a.id = s.agent_id LEFT JOIN task t ON t.id = s.task_id
         LEFT JOIN cli_adapter c ON c.id = a.cli_adapter_id WHERE s.id = ?1",
    )?;
    let mut out = Vec::with_capacity(by.len());
    for (session, buckets) in by {
        let (handle, project, workspace, task, agent, cli) =
            stmt.query_row(params![session], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?;
        let mut totals = Totals::default();
        buckets.values().for_each(|b| totals.add(b));
        out.push(SessionUsage {
            session,
            handle,
            project,
            workspace,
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

/// Tokens of one model that have one price: from requests in the same band of
/// [`PROMPT_STEPS`], and all with their kinds or all without.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Used {
    /// The model, when the CLI said.
    pub model: Option<String>,
    /// How many of [`PROMPT_STEPS`] the requests' prompts were over.
    pub band: usize,
    /// The tokens.
    pub tokens: i64,
    /// `tokens` by kind, when the CLI said.
    pub split: Option<Split>,
}

/// What a [`Used`] is read from, after its key columns.
fn used_columns() -> String {
    let over: Vec<String> = PROMPT_STEPS
        .iter()
        .map(|s| format!("(e.input_tokens + e.cache_write_tokens + e.cache_read_tokens > {s})"))
        .collect();
    format!(
        "e.model, COALESCE({}, 0) AS band, e.input_tokens IS NOT NULL AS split, SUM(e.tokens),
         SUM(e.input_tokens), SUM(e.cache_write_tokens), SUM(e.cache_write_long_tokens),
         SUM(e.cache_read_tokens), SUM(e.output_tokens)",
        over.join(" + ")
    )
}

fn read_used(r: &Row<'_>, at: usize) -> rusqlite::Result<Used> {
    let split = if r.get(at + 2)? {
        Some(Split {
            input: r.get(at + 4)?,
            cache_write: r.get(at + 5)?,
            cache_write_long: r.get(at + 6)?,
            cache_read: r.get(at + 7)?,
            output: r.get(at + 8)?,
        })
    } else {
        None
    };
    Ok(Used {
        model: r.get(at)?,
        band: usize::try_from(r.get::<_, i64>(at + 1)?).unwrap_or(0),
        tokens: r.get(at + 3)?,
        split,
    })
}

/// The tokens in `w` as `(session, bucket, tokens)`, ordered by session, model and bucket.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn used(conn: &Connection, w: Window) -> Result<Vec<(String, u32, Used)>, DbError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT e.session_id, (e.ts - ?1) / ?3 AS bucket, {}
         FROM transcript_entry e WHERE e.ts >= ?1 AND e.ts < ?2 AND e.tokens IS NOT NULL
         GROUP BY 1, bucket, e.model, band, split ORDER BY 1, e.model, bucket, band",
        used_columns()
    ))?;
    let rows = stmt.query_map(params![w.from, w.to, w.bucket_ms.max(1)], |r| {
        Ok((r.get(0)?, index(r.get(1)?), read_used(r, 2)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// One attempt at a workflow stage.
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// The stage's name in the workflow version it ran.
    pub stage: String,
    /// Which try it was, from 1.
    pub attempt: i64,
    /// Its status.
    pub status: String,
    /// When it started (or was skipped), unix ms.
    pub started_at: i64,
    /// When it finished, unix ms.
    pub finished_at: Option<i64>,
    /// What its session used while it ran.
    pub used: Vec<Used>,
}

/// The most stage runs answered; the newest are kept.
pub const RUN_LIMIT: i64 = 5_000;

/// The stage attempts that started (or were skipped) in `w`, newest first, at most
/// [`RUN_LIMIT`].
///
/// # Errors
///
/// [`DbError::Sqlite`] when a query fails.
pub fn stage_runs(conn: &Connection, w: Window) -> Result<Vec<StageRun>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT x.session_id, p.name, w.name, t.key, a.name, c.code, x.stage_key, we.workflow_version_id,
           x.attempt, x.status, COALESCE(x.started_at, x.created_at) AS at, x.finished_at,
           er.profile
         FROM stage_execution x
         JOIN workspace_execution we ON we.id = x.workspace_execution_id
         JOIN execution_run er ON er.id = we.run_id
         JOIN task_workspace tw ON tw.id = we.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id
         JOIN task t ON t.id = tw.task_id
         JOIN project p ON p.id = t.project_id
         LEFT JOIN agent a ON a.id = x.agent_id
         LEFT JOIN cli_adapter c ON c.id = a.cli_adapter_id
         WHERE (x.started_at IS NOT NULL OR x.status = 'skipped') AND at >= ?1 AND at < ?2
         ORDER BY at DESC, x.rowid DESC LIMIT ?3",
    )?;
    let mut runs = stmt
        .query_map(params![w.from, w.to, RUN_LIMIT], |r| {
            let run = StageRun {
                session: r.get(0)?,
                project: r.get(1)?,
                workspace: r.get(2)?,
                task: r.get(3)?,
                agent: r.get(4)?,
                cli: r.get(5)?,
                stage: r.get(6)?,
                attempt: r.get(8)?,
                status: r.get(9)?,
                started_at: r.get(10)?,
                finished_at: r.get(11)?,
                used: Vec::new(),
            };
            Ok((run, (r.get::<_, String>(7)?, r.get::<_, String>(12)?)))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // The stage names of each version's graph for each profile a run used.
    let mut names: HashMap<(String, String), HashMap<String, String>> = HashMap::new();
    let mut graph = conn.prepare("SELECT graph_json FROM workflow_version WHERE id = ?1")?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {} FROM transcript_entry e
         WHERE e.session_id = ?1 AND e.ts >= ?2 AND e.ts < ?3 AND e.tokens IS NOT NULL
         GROUP BY e.model, band, split ORDER BY e.model, band",
        used_columns()
    ))?;
    for (run, ran) in &mut runs {
        let ran = &*ran;
        if !names.contains_key(ran) {
            let (version, profile) = ran;
            let json: String = graph.query_row(params![version], |r| r.get(0))?;
            let profile: Profile = profile.parse().unwrap_or_default();
            // A graph this version can't read only leaves its stages with their keys.
            let stages = WorkflowDoc::from_json(&json)
                .map(|d| {
                    let stages = d.graph_for(profile).stages.iter();
                    stages.map(|s| (s.key.clone(), s.name.clone())).collect()
                })
                .unwrap_or_default();
            names.insert(ran.clone(), stages);
        }
        if let Some(name) = names.get(ran).and_then(|n| n.get(&run.stage)) {
            run.stage.clone_from(name);
        }
        let Some(session) = &run.session else {
            continue;
        };
        let end = run.finished_at.unwrap_or(w.now);
        run.used = stmt
            .query_map(params![session, run.started_at, end], |r| read_used(r, 0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(runs.into_iter().map(|(run, _)| run).collect())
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
