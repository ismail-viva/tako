//! Usage's pure part: the date ranges (in the local calendar), the groupings, and the sums the
//! screen shows from takod's `usage.report`.

use std::collections::BTreeMap;

use jiff::tz::TimeZone;
use jiff::{Timestamp, Zoned};
use tako_proto::usage::{Report, ReportParams, SessionUsage, Totals};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

/// What the chart and the table measure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// Tokens the CLIs reported.
    #[default]
    Tokens,
    /// Agent working time: running, waiting for you, idle.
    Time,
}

/// A date range, as the design's chips.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Range {
    /// Since midnight, by hour.
    Today,
    /// The last hour, by 5 minutes.
    Hour,
    /// The last 12 hours, by hour.
    Hours12,
    /// The last 24 hours, by 2 hours.
    Hours24,
    /// The last 7 days, by day.
    #[default]
    Week,
    /// The last 30 days, by 2 days.
    Month,
}

impl Range {
    /// Every range, in chip order.
    pub(crate) const ALL: [Self; 6] = [
        Self::Today,
        Self::Hour,
        Self::Hours12,
        Self::Hours24,
        Self::Week,
        Self::Month,
    ];

    /// The chip's label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Hour => "1h",
            Self::Hours12 => "12h",
            Self::Hours24 => "24h",
            Self::Week => "1w",
            Self::Month => "1m",
        }
    }

    /// The range in words, for the subtitle and the chart.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Today => "Since midnight",
            Self::Hour => "Last hour",
            Self::Hours12 => "Last 12 hours",
            Self::Hours24 => "Last 24 hours",
            Self::Week => "Last 7 days",
            Self::Month => "Last 30 days",
        }
    }

    /// The next (or previous) range, wrapping.
    pub(crate) fn step(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|r| *r == self).unwrap_or(4);
        let n = Self::ALL.len() as isize;
        Self::ALL[(at as isize + by).rem_euclid(n) as usize]
    }

    /// The params to ask for at `now`, in `tz`, with each bucket's label.
    pub(crate) fn window(self, now: i64, tz: &TimeZone) -> (ReportParams, Vec<String>) {
        let zoned = |ms: i64| Timestamp::from_millisecond(ms).map(|t| t.to_zoned(tz.clone()));
        let midnight = zoned(now)
            .and_then(|z| z.start_of_day())
            .map_or(now - now.rem_euclid(DAY), |z| {
                z.timestamp().as_millisecond()
            });
        let up = |step: i64| now - now.rem_euclid(step) + step;
        let (from, to, bucket_ms) = match self {
            Self::Today => (midnight, up(HOUR).max(midnight + HOUR), HOUR),
            Self::Hour => (up(5 * MIN) - HOUR, up(5 * MIN), 5 * MIN),
            Self::Hours12 => (up(HOUR) - 12 * HOUR, up(HOUR), HOUR),
            Self::Hours24 => (up(HOUR) - 24 * HOUR, up(HOUR), 2 * HOUR),
            Self::Week => (midnight - 6 * DAY, midnight + DAY, DAY),
            Self::Month => (midnight - 29 * DAY, midnight + DAY, 2 * DAY),
        };
        let n = (to - from) / bucket_ms;
        let labels = (0..n)
            .map(|i| {
                let at = from + i * bucket_ms;
                zoned(at).map_or_else(|_| String::new(), |z| self.label_at(&z, i))
            })
            .collect();
        (
            ReportParams {
                from,
                to,
                bucket_ms,
            },
            labels,
        )
    }

    fn label_at(self, z: &Zoned, i: i64) -> String {
        let hour = z.hour().to_string();
        match self {
            Self::Today | Self::Hours12 | Self::Hours24 => hour,
            Self::Hour => format!(":{:02}", z.minute()),
            Self::Week => z.strftime("%a").to_string(),
            Self::Month if i == 0 || z.day() <= 2 => {
                format!("{} {}", z.strftime("%b"), z.day())
            }
            Self::Month => z.day().to_string(),
        }
    }
}

/// What the breakdown groups by.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Group {
    /// The session's task (or "Project work" for planners).
    #[default]
    Task,
    /// The agent.
    Agent,
    /// The project.
    Project,
    /// The agent's CLI.
    Cli,
}

impl Group {
    /// Every grouping, in segment order.
    pub(crate) const ALL: [Self; 4] = [Self::Task, Self::Agent, Self::Project, Self::Cli];

    /// The segment's label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Task => "Task",
            Self::Agent => "Agent",
            Self::Project => "Project",
            Self::Cli => "CLI",
        }
    }

    /// What Enter on a row of this grouping shows next.
    pub(crate) fn drill(self) -> Self {
        match self {
            Self::Task | Self::Cli => Self::Agent,
            Self::Agent | Self::Project => Self::Task,
        }
    }

    /// `s`'s key in this grouping.
    pub(crate) fn key(self, s: &SessionUsage) -> String {
        match self {
            Self::Task => s.task.clone().unwrap_or_else(|| PROJECT_WORK.to_owned()),
            Self::Agent => s.agent.clone(),
            Self::Project => s.project.clone(),
            Self::Cli => s.cli.clone(),
        }
    }
}

/// The task key of sessions that have no task, such as the planner's.
pub(crate) const PROJECT_WORK: &str = "Project work";

/// A drill-in: only sessions whose `group` key is `key`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Filter {
    /// The grouping the row was in.
    pub(crate) group: Group,
    /// The row's key.
    pub(crate) key: String,
}

impl Filter {
    /// The chip's label, e.g. `Task SHOP-1`.
    pub(crate) fn label(&self) -> String {
        format!("{} {}", self.group.label(), self.key)
    }
}

/// One row of the breakdown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    /// Its key (task key, agent, project or CLI).
    pub(crate) key: String,
    /// A dim note after it: the task's project, the agent's CLI.
    pub(crate) sub: String,
    /// Its sums.
    pub(crate) totals: Totals,
    /// Sessions in it.
    pub(crate) sessions: usize,
}

impl Row {
    /// What the tab measures, for sorting and shares.
    pub(crate) fn measure(&self, tab: Tab) -> i64 {
        measure(&self.totals, tab)
    }
}

/// What `tab` measures of `t`: tokens, or all agent time.
pub(crate) fn measure(t: &Totals, tab: Tab) -> i64 {
    match tab {
        Tab::Tokens => t.tokens,
        Tab::Time => t.running_ms + t.waiting_ms + t.idle_ms,
    }
}

/// The sessions the filter keeps.
pub(crate) fn kept<'a>(
    report: &'a Report,
    filter: Option<&'a Filter>,
) -> impl Iterator<Item = &'a SessionUsage> + 'a {
    report
        .sessions
        .iter()
        .filter(move |s| filter.is_none_or(|f| f.group.key(s) == f.key))
}

/// The sums of everything the filter keeps.
pub(crate) fn total(report: &Report, filter: Option<&Filter>) -> (Totals, usize) {
    let mut t = Totals::default();
    let mut n = 0;
    for s in kept(report, filter) {
        t.add(&s.totals);
        n += 1;
    }
    (t, n)
}

/// The breakdown by `group`, biggest first by what `tab` measures (then by key).
pub(crate) fn rows(report: &Report, filter: Option<&Filter>, group: Group, tab: Tab) -> Vec<Row> {
    let mut by: BTreeMap<String, Row> = BTreeMap::new();
    for s in kept(report, filter) {
        let key = group.key(s);
        let row = by.entry(key.clone()).or_insert_with(|| Row {
            key,
            sub: match group {
                Group::Task if s.task.is_some() => s.project.clone(),
                Group::Agent => s.cli.clone(),
                _ => String::new(),
            },
            ..Row::default()
        });
        row.totals.add(&s.totals);
        row.sessions += 1;
    }
    let mut out: Vec<Row> = by.into_values().collect();
    out.sort_by(|a, b| b.measure(tab).cmp(&a.measure(tab)).then(a.key.cmp(&b.key)));
    out
}

/// The chart: each bucket's sums, for `n` buckets.
pub(crate) fn series(report: &Report, filter: Option<&Filter>, n: usize) -> Vec<Totals> {
    let mut out = vec![Totals::default(); n];
    for s in kept(report, filter) {
        for b in &s.buckets {
            if let Some(t) = out.get_mut(b.at as usize) {
                t.add(&b.totals);
            }
        }
    }
    out
}

/// A round number at least `max`: 1, 2, 2.5 or 5 times a power of ten (2.5 from 25 up).
pub(crate) fn nice_max(max: i64) -> i64 {
    let mut step = 1_i64;
    loop {
        for tenths in [10, 20, 25, 50] {
            if tenths == 25 && step < 10 {
                continue;
            }
            let v = step.saturating_mul(tenths) / 10;
            if v >= max {
                return v.max(1);
            }
        }
        step = step.saturating_mul(10);
    }
}

/// A third of the chart's height, for bars up to `max`: thirds that read as round numbers.
pub(crate) fn axis_step(max: i64, tab: Tab) -> i64 {
    let unit = match tab {
        Tab::Tokens => 1,
        Tab::Time if max > 3 * HOUR => HOUR,
        Tab::Time => MIN,
    };
    nice_max((max + 3 * unit - 1) / (3 * unit)).max(1) * unit
}

/// Tokens in a few characters: `950`, `12.4k`, `3.1M`.
pub(crate) fn tokens(n: i64) -> String {
    let f = n as f64;
    if n < 1_000 {
        n.to_string()
    } else if n < 100_000 {
        format!("{:.1}k", f / 1e3)
    } else if n < 1_000_000 {
        format!("{:.0}k", f / 1e3)
    } else {
        format!("{:.1}M", f / 1e6)
    }
}

/// A duration in a few characters: `0m`, `45m`, `3h 05m`.
pub(crate) fn duration(ms: i64) -> String {
    let mins = ms / MIN;
    if ms > 0 && mins == 0 {
        return "<1m".into();
    }
    if mins < 60 {
        format!("{mins}m")
    } else {
        format!("{}h {:02}m", mins / 60, mins % 60)
    }
}

/// `part` of `whole` as a whole percentage.
pub(crate) fn percent(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        0
    } else {
        ((part as f64) * 100.0 / (whole as f64)).round() as i64
    }
}

/// The breakdown as CSV, with a header row; minutes for time.
pub(crate) fn csv(group: Group, rows: &[Row]) -> String {
    let mut out =
        String::from("group,name,tokens,entries,sessions,running_min,waiting_min,idle_min\n");
    for r in rows {
        let name = if r.key.contains([',', '"', '\n']) {
            format!("\"{}\"", r.key.replace('"', "\"\""))
        } else {
            r.key.clone()
        };
        let t = &r.totals;
        out.push_str(&format!(
            "{},{name},{},{},{},{},{},{}\n",
            group.label().to_lowercase(),
            t.tokens,
            t.entries,
            r.sessions,
            t.running_ms / MIN,
            t.waiting_ms / MIN,
            t.idle_ms / MIN
        ));
    }
    out
}
