//! What the Usage page shows, worked out from takod's `usage.report`: the filters, the
//! groupings, the sums per bar and per row, and what is worth knowing about them.
//!
//! A report is first cut into [`Fact`]s, each with everything it can be filtered or grouped by,
//! so every number on the page is a sum of the same facts. A session's working time counts for
//! the model that used most of its tokens.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use tako_proto::usage::{Kinds, PriceSource, Report, SessionUsage, Spend, StageRun, Totals};

use super::model::{self, Tab, percent};

/// The task of sessions that have none, such as the planner's.
pub(crate) const PROJECT_WORK: &str = "Project work";
/// The workspace of sessions that work on no single one.
const NO_WORKSPACE: &str = "No workspace";
/// The agent (and CLI) of stage runs that no agent did.
pub(crate) const NO_AGENT: &str = "No agent";
/// The model of tokens stored before Tako kept it.
pub(crate) const NOT_RECORDED: &str = "Not recorded";
/// The model of sessions whose CLI reports no tokens.
pub(crate) const NOT_REPORTED: &str = "Not reported";

const HOUR: i64 = 3_600_000;
const DOLLAR: i64 = 1_000_000;
const CENT: i64 = DOLLAR / 100;

/// What the chart, the rankings and the shares measure: a card each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Measure {
    /// Tokens the CLIs reported.
    #[default]
    Tokens,
    /// Agent working time: running, waiting for you, idle.
    Time,
    /// The estimated cost, in millionths of a dollar.
    Cost,
    /// Workflow stage runs.
    Runs,
}

impl Measure {
    /// Every one, in card order (keys 1 to 4).
    pub(crate) const ALL: [Self; 4] = [Self::Tokens, Self::Time, Self::Cost, Self::Runs];

    /// Its name, in titles.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Tokens => "Tokens",
            Self::Time => "Working time",
            Self::Cost => "Cost",
            Self::Runs => "Stage runs",
        }
    }

    /// How much of it is in `s`.
    pub(crate) fn of(self, s: &Sum) -> i64 {
        match self {
            Self::Tokens => s.spend.tokens,
            Self::Time => model::measure(&s.time, Tab::Time),
            Self::Cost => s.spend.cost.total(),
            Self::Runs => s.runs,
        }
    }

    /// `v` of it, in words.
    pub(crate) fn text(self, v: i64) -> String {
        match self {
            Self::Tokens => model::tokens(v),
            Self::Time => model::duration(v),
            Self::Cost => model::dollars(v),
            Self::Runs => v.to_string(),
        }
    }

    /// A third of the chart's height, for bars up to `max`.
    pub(crate) fn step(self, max: i64) -> i64 {
        match self {
            Self::Tokens => model::axis_step(max, Tab::Tokens),
            Self::Time => model::axis_step(max, Tab::Time),
            Self::Cost => model::axis_step((max + CENT - 1) / CENT, Tab::Tokens) * CENT,
            Self::Runs => model::axis_step(max, Tab::Tokens),
        }
    }

    /// The axis' label at `v`, on an axis of `step`s.
    pub(crate) fn tick(self, v: i64, step: i64) -> String {
        match self {
            _ if v == 0 => "0".into(),
            Self::Tokens => model::tokens(v).replace(".0", ""),
            Self::Time if v % HOUR == 0 => format!("{}h", v / HOUR),
            Self::Cost if step % DOLLAR == 0 => format!("${}", v / DOLLAR),
            _ => self.text(v),
        }
    }
}

/// What the breakdown groups by, and what the filters pick from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Group {
    /// The task (or [`PROJECT_WORK`]).
    #[default]
    Task,
    /// The agent.
    Agent,
    /// The model.
    Model,
    /// The project.
    Project,
    /// The workspace.
    Workspace,
    /// The agent's CLI.
    Cli,
}

impl Group {
    /// Every grouping, in the control's order.
    pub(crate) const ALL: [Self; 6] = [
        Self::Task,
        Self::Agent,
        Self::Model,
        Self::Project,
        Self::Workspace,
        Self::Cli,
    ];

    /// Its label.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Task => "Task",
            Self::Agent => "Agent",
            Self::Model => "Model",
            Self::Project => "Project",
            Self::Workspace => "Workspace",
            Self::Cli => "CLI",
        }
    }

    /// The one after it, going round.
    pub(crate) fn next(self) -> Self {
        let at = Self::ALL.iter().position(|g| *g == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    /// What drilling into one of its rows shows.
    pub(crate) fn drill(self) -> Self {
        match self {
            Self::Task | Self::Cli | Self::Model => Self::Agent,
            Self::Agent | Self::Project | Self::Workspace => Self::Task,
        }
    }
}

/// One value of a [`Group`].
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Key {
    /// Its name.
    pub(crate) name: String,
    /// A workspace's project, since two projects may each have one of that name.
    pub(crate) within: String,
}

/// What a fact can be filtered and grouped by.
#[derive(Debug, Clone, Copy)]
struct Keys<'a> {
    project: &'a str,
    workspace: &'a str,
    task: &'a str,
    agent: &'a str,
    cli: &'a str,
    model: &'a str,
}

impl<'a> Keys<'a> {
    fn of(&self, g: Group) -> (&'a str, &'a str) {
        match g {
            Group::Task => (self.task, ""),
            Group::Agent => (self.agent, ""),
            Group::Model => (self.model, ""),
            Group::Project => (self.project, ""),
            Group::Workspace => (self.workspace, self.project),
            Group::Cli => (self.cli, ""),
        }
    }

    fn is(&self, g: Group, key: &Key) -> bool {
        self.of(g) == (key.name.as_str(), key.within.as_str())
    }
}

/// The filters above the chart, with the command of each.
pub(crate) const PICKS: [(Group, &str); 4] = [
    (Group::Project, "usage.project@usage"),
    (Group::Workspace, "usage.workspace@usage"),
    (Group::Agent, "usage.agent@usage"),
    (Group::Model, "usage.model@usage"),
];

/// What the page is narrowed to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// The chosen value of each of [`PICKS`].
    pub(crate) picks: [Option<Key>; 4],
    /// The row drilled into.
    pub(crate) drill: Option<(Group, Key)>,
}

impl Filters {
    /// Whether they leave anything out.
    pub(crate) fn any(&self) -> bool {
        self.drill.is_some() || self.picks.iter().any(Option::is_some)
    }

    fn keep(&self, k: &Keys<'_>) -> bool {
        PICKS
            .iter()
            .zip(&self.picks)
            .all(|((g, _), p)| p.as_ref().is_none_or(|p| k.is(*g, p)))
            && self.drill.as_ref().is_none_or(|(g, key)| k.is(*g, key))
    }
}

/// Everything the page adds up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Sum {
    /// Tokens, and their cost.
    pub(crate) spend: Spend,
    /// Working time and transcript entries. Its tokens are `spend`'s.
    pub(crate) time: Totals,
    /// Stage runs.
    pub(crate) runs: i64,
    /// Those that passed.
    pub(crate) passed: i64,
    /// Those that failed or timed out.
    pub(crate) failed: i64,
    /// Those that were a second or later try.
    pub(crate) repeats: i64,
    /// What those used.
    pub(crate) repeat_tokens: i64,
}

impl Sum {
    fn add(&mut self, o: &Self) {
        self.spend.add(&o.spend);
        self.time.add(&o.time);
        self.runs += o.runs;
        self.passed += o.passed;
        self.failed += o.failed;
        self.repeats += o.repeats;
        self.repeat_tokens += o.repeat_tokens;
    }

    /// Its tokens, or a dash when nothing reported any.
    pub(crate) fn tokens(&self) -> String {
        tokens_text(&self.spend)
    }

    /// Its cost, as [`cost_text`].
    pub(crate) fn cost(&self) -> String {
        cost_text(&self.spend)
    }
}

/// The tokens of `s`, or a dash when nothing reported any.
pub(crate) fn tokens_text(s: &Spend) -> String {
    if s.tokens == 0 {
        "—".into()
    } else {
        model::tokens(s.tokens)
    }
}

/// The cost of `s`; a dash when there is nothing to price, `No price` when a price is missing.
pub(crate) fn cost_text(s: &Spend) -> String {
    if s.priced > 0 {
        model::dollars(s.cost.total())
    } else if s.kinds.total() > 0 {
        "No price".into()
    } else {
        "—".into()
    }
}

/// A piece of a report: what one session used of one model in one bucket, its time there, or a
/// stage run.
#[derive(Debug)]
struct Fact<'a> {
    keys: Keys<'a>,
    session: Option<&'a str>,
    at: usize,
    sum: Sum,
}

/// The model that used most of the session's tokens.
fn main_model(s: &SessionUsage) -> &str {
    s.models
        .iter()
        .map(|m| (m, m.buckets.iter().map(|(_, b)| b.tokens).sum::<i64>()))
        .filter(|(_, n)| *n > 0)
        .max_by(|(a, n), (b, m)| n.cmp(m).then_with(|| b.model.cmp(&a.model)))
        .map_or(NOT_REPORTED, |(m, _)| {
            m.model.as_deref().unwrap_or(NOT_RECORDED)
        })
}

fn failed(status: &str) -> bool {
    matches!(status, "failed" | "timed_out")
}

/// The facts of `sessions` and `runs`; `slot` is the bucket of a time.
fn facts<'a>(
    sessions: &'a [SessionUsage],
    runs: impl Iterator<Item = &'a StageRun>,
    slot: impl Fn(i64) -> usize,
) -> Vec<Fact<'a>> {
    let mut out = Vec::new();
    let mut main = HashMap::new();
    for s in sessions {
        let most = main_model(s);
        main.insert(s.session.as_str(), most);
        let keys = Keys {
            project: &s.project,
            workspace: s.workspace.as_deref().unwrap_or(NO_WORKSPACE),
            task: s.task.as_deref().unwrap_or(PROJECT_WORK),
            agent: &s.agent,
            cli: &s.cli,
            model: most,
        };
        for b in &s.buckets {
            out.push(Fact {
                keys,
                session: Some(&s.session),
                at: b.at as usize,
                sum: Sum {
                    time: Totals {
                        tokens: 0,
                        ..b.totals
                    },
                    ..Sum::default()
                },
            });
        }
        for m in &s.models {
            let model = m.model.as_deref().unwrap_or(NOT_RECORDED);
            for (at, spend) in m.buckets.iter().filter(|(_, b)| b.tokens > 0) {
                out.push(Fact {
                    keys: Keys { model, ..keys },
                    session: Some(&s.session),
                    at: *at as usize,
                    sum: Sum {
                        spend: *spend,
                        ..Sum::default()
                    },
                });
            }
        }
    }
    for r in runs {
        let theirs = r.session.as_deref().and_then(|s| main.get(s).copied());
        let again = r.attempt > 1;
        out.push(Fact {
            keys: Keys {
                project: &r.project,
                workspace: &r.workspace,
                task: &r.task,
                agent: r.agent.as_deref().unwrap_or(NO_AGENT),
                cli: r.cli.as_deref().unwrap_or(NO_AGENT),
                model: r.model.as_deref().or(theirs).unwrap_or(NOT_REPORTED),
            },
            session: None,
            at: slot(r.started_at),
            sum: Sum {
                runs: 1,
                passed: i64::from(r.status == "passed"),
                failed: i64::from(failed(&r.status)),
                repeats: i64::from(again),
                repeat_tokens: if again { r.spend.tokens } else { 0 },
                ..Sum::default()
            },
        });
    }
    out
}

/// One row of a ranking or of the breakdown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Row {
    /// What it is.
    pub(crate) key: Key,
    /// A dim note after it: the task's or workspace's project, the agent's CLI.
    pub(crate) sub: String,
    /// Its sums.
    pub(crate) sum: Sum,
    /// Sessions in it.
    pub(crate) sessions: usize,
}

/// The rows of `facts` by `group`, biggest first by `measure` (then by name).
fn rows(facts: &[Fact<'_>], group: Group, measure: Measure) -> Vec<Row> {
    let mut by: BTreeMap<(&str, &str), (Row, HashSet<&str>)> = BTreeMap::new();
    for f in facts {
        let (name, within) = f.keys.of(group);
        let (row, sessions) = by.entry((name, within)).or_insert_with(|| {
            let sub = match group {
                Group::Task if name != PROJECT_WORK => f.keys.project,
                Group::Agent if name != NO_AGENT => f.keys.cli,
                Group::Workspace => f.keys.project,
                _ => "",
            };
            let row = Row {
                key: Key {
                    name: name.to_owned(),
                    within: within.to_owned(),
                },
                sub: sub.to_owned(),
                ..Row::default()
            };
            (row, HashSet::new())
        });
        row.sum.add(&f.sum);
        sessions.extend(f.session);
    }
    let mut out: Vec<Row> = by
        .into_values()
        .map(|(row, sessions)| Row {
            sessions: sessions.len(),
            ..row
        })
        .collect();
    // Stable, so rows that measure the same stay in the map's order: by name.
    out.sort_by_key(|r| std::cmp::Reverse(measure.of(&r.sum)));
    out
}

/// What an insight is about, which sets its icon and colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum About {
    /// The model that costs most.
    Cost,
    /// Time agents waited for you.
    Wait,
    /// Stages that ran again.
    Repeats,
    /// Nothing to say.
    Nothing,
}

/// One thing worth knowing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Insight {
    /// What about.
    pub(crate) about: About,
    /// It.
    pub(crate) head: String,
    /// And a detail.
    pub(crate) sub: String,
}

fn insights(facts: &[Fact<'_>], t: &Sum) -> Vec<Insight> {
    let mut out = Vec::new();
    let cost = t.spend.cost.total();
    if let Some(top) = rows(facts, Group::Model, Measure::Cost)
        .first()
        .filter(|r| Measure::Cost.of(&r.sum) > 0)
    {
        out.push(Insight {
            about: About::Cost,
            head: format!(
                "{} is {}% of the cost",
                top.key.name,
                percent(Measure::Cost.of(&top.sum), cost)
            ),
            sub: format!(
                "It used {}% of the tokens.",
                percent(top.sum.spend.tokens, t.spend.tokens)
            ),
        });
    }
    let tasks = rows(facts, Group::Task, Measure::Time);
    let longest = tasks.iter().max_by(|a, b| {
        let (x, y) = (a.sum.time.waiting_ms, b.sum.time.waiting_ms);
        x.cmp(&y).then_with(|| b.key.cmp(&a.key))
    });
    if let Some(task) = longest.filter(|r| r.sum.time.waiting_ms > 0) {
        out.push(Insight {
            about: About::Wait,
            head: format!(
                "Agents waited {} for you",
                model::duration(t.time.waiting_ms)
            ),
            sub: format!(
                "Longest on {}: {}.",
                task.key.name,
                model::duration(task.sum.time.waiting_ms)
            ),
        });
    }
    if t.repeats > 0 {
        out.push(Insight {
            about: About::Repeats,
            head: format!(
                "{} used {} tokens",
                count(t.repeats, "repeat run", "repeat runs"),
                model::tokens(t.repeat_tokens)
            ),
            sub: format!(
                "Stages run again, {}% of all tokens.",
                percent(t.repeat_tokens, t.spend.tokens)
            ),
        });
    }
    if out.is_empty() {
        out.push(Insight {
            about: About::Nothing,
            head: "Nothing stands out".into(),
            sub: "In this range, with these filters.".into(),
        });
    }
    out
}

/// `n` with the word for one or for many.
pub(crate) fn count(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// All the page shows of a report, but for the rows' order of drawing.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Page {
    /// The report holds nothing at all, filters or not.
    pub(crate) blank: bool,
    /// Nothing passes the filters.
    pub(crate) empty: bool,
    /// All that passes the filters.
    pub(crate) total: Sum,
    /// Sessions that do.
    pub(crate) sessions: usize,
    /// As much of the range before as has passed of this one.
    pub(crate) before: Sum,
    /// Each bar.
    pub(crate) bars: Vec<Sum>,
    /// What each bar measured in the range before.
    pub(crate) was: Vec<i64>,
    /// How much of each bar is the pointed-at model's or agent's.
    pub(crate) hot: Option<Vec<i64>>,
    /// The models, biggest first.
    pub(crate) models: Vec<Row>,
    /// The agents, biggest first.
    pub(crate) agents: Vec<Row>,
    /// The breakdown.
    pub(crate) rows: Vec<Row>,
    /// The stage runs, newest first, by place in the report.
    pub(crate) history: Vec<usize>,
    /// What is worth knowing, three things at most.
    pub(crate) insights: Vec<Insight>,
    /// Models used here that have no price.
    pub(crate) unpriced: Vec<String>,
    /// The values each of [`PICKS`] can take.
    pub(crate) choices: [Vec<Key>; 4],
}

/// How the page is set.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask<'a> {
    /// What it measures.
    pub(crate) measure: Measure,
    /// What the breakdown groups by.
    pub(crate) group: Group,
    /// What it is narrowed to.
    pub(crate) filters: &'a Filters,
    /// The model or agent pointed at.
    pub(crate) hot: Option<&'a (Group, Key)>,
}

fn sum<'a>(facts: impl IntoIterator<Item = &'a Fact<'a>>) -> Sum {
    facts.into_iter().fold(Sum::default(), |mut t, f| {
        t.add(&f.sum);
        t
    })
}

fn bars<'a>(facts: impl IntoIterator<Item = &'a Fact<'a>>, n: usize) -> Vec<Sum> {
    let mut out = vec![Sum::default(); n];
    for f in facts {
        if let Some(b) = out.get_mut(f.at) {
            b.add(&f.sum);
        }
    }
    out
}

fn keep<'a>(mut facts: Vec<Fact<'a>>, filters: &Filters) -> Vec<Fact<'a>> {
    facts.retain(|f| filters.keep(&f.keys));
    facts
}

/// The page of `report`, set as `ask`.
pub(crate) fn page(report: &Report, ask: Ask<'_>) -> Page {
    let p = report.params;
    let len = p.to - p.from;
    let step = p.bucket_ms.max(1);
    let n = usize::try_from((len + step - 1) / step).unwrap_or(0);
    let slot = |from: i64| {
        move |at: i64| {
            usize::try_from((at - from) / step)
                .unwrap_or(0)
                .min(n.saturating_sub(1))
        }
    };
    let all = facts(&report.sessions, report.runs.iter(), slot(p.from));
    let choices = PICKS.map(|(g, _)| {
        let set: BTreeSet<_> = all.iter().map(|f| f.keys.of(g)).collect();
        set.into_iter()
            .map(|(name, within)| Key {
                name: name.to_owned(),
                within: within.to_owned(),
            })
            .collect()
    });
    let blank = all.is_empty();
    // Runs are the last facts, in the report's order.
    let first_run = all.len() - report.runs.len();
    let history = all[first_run..]
        .iter()
        .enumerate()
        .filter(|(_, f)| ask.filters.keep(&f.keys))
        .map(|(i, _)| i)
        .collect();
    let now = keep(all, ask.filters);
    let b = &report.before;
    let so_far = keep(
        facts(
            &b.so_far,
            b.runs.iter().filter(|r| r.started_at < b.until),
            |_| 0,
        ),
        ask.filters,
    );
    let was = keep(
        facts(&b.sessions, b.runs.iter(), slot(p.from - len)),
        ask.filters,
    );
    let measured = |v: Vec<Sum>| v.iter().map(|s| ask.measure.of(s)).collect::<Vec<_>>();
    let total = sum(&now);
    let models = rows(&now, Group::Model, ask.measure);
    let unpriced = report
        .prices
        .iter()
        .filter(|m| m.source == PriceSource::Missing)
        .filter(|m| {
            models
                .iter()
                .any(|r| r.key.name == m.model && r.sum.spend.tokens > 0)
        })
        .map(|m| m.model.clone())
        .collect();
    Page {
        blank,
        empty: now.is_empty(),
        total,
        sessions: now
            .iter()
            .filter_map(|f| f.session)
            .collect::<HashSet<_>>()
            .len(),
        before: sum(&so_far),
        bars: bars(&now, n),
        was: measured(bars(&was, n)),
        hot: ask
            .hot
            .map(|(g, key)| measured(bars(now.iter().filter(|f| f.keys.is(*g, key)), n))),
        models,
        agents: rows(&now, Group::Agent, ask.measure),
        rows: rows(&now, ask.group, ask.measure),
        history,
        insights: insights(&now, &total),
        unpriced,
        choices,
    }
}

/// Under the cost: which tokens it leaves out.
pub(crate) fn price_note(p: &Page) -> String {
    let left = p.total.spend.tokens - p.total.spend.priced;
    match p.unpriced.as_slice() {
        [] if p.total.spend.tokens == 0 => "No tokens to price.".into(),
        [] if left > 0 => format!(
            "{} tokens were stored without their model or kind, so they aren't in the cost.",
            model::tokens(left)
        ),
        [] => "Every model used here has a price.".into(),
        [one] => format!("{one} has no price, so its tokens aren't in the cost."),
        many => format!(
            "{} have no price, so their tokens aren't in the cost.",
            many.join(", ")
        ),
    }
}

/// The kinds of tokens in the order they are shown, with the tokens and the cost of each.
pub(crate) fn kinds(s: &Spend) -> [(&'static str, i64, i64); 4] {
    let (t, c): (&Kinds, &Kinds) = (&s.kinds, &s.cost);
    [
        ("Output", t.output, c.output),
        ("Cache write", t.cache_write, c.cache_write),
        ("Input", t.input, c.input),
        ("Cache read", t.cache_read, c.cache_read),
    ]
}

/// A change against `before`, as a rise (or not) and its size; none with nothing to compare.
pub(crate) fn change(now: i64, before: i64) -> Option<(bool, i64)> {
    (before > 0).then(|| (now >= before, percent((now - before).abs(), before)))
}

/// A name as a CSV field. Model names come from transcripts, so one that a spreadsheet would run
/// as a formula gets a quote in front.
pub(super) fn field(s: &str) -> String {
    let s = if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{s}")
    } else {
        s.to_owned()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

#[allow(clippy::cast_precision_loss)]
fn usd(s: &Spend) -> String {
    if s.priced > 0 {
        format!("{:.4}", s.cost.total() as f64 / DOLLAR as f64)
    } else {
        String::new()
    }
}

/// The breakdown as CSV, with a header row; time in minutes, cost in dollars (empty with no
/// price).
pub(crate) fn breakdown_csv(group: Group, rows: &[Row]) -> String {
    const MIN: i64 = 60_000;
    let mut out = String::from(
        "group,name,project,tokens,input,cache_write,cache_read,output,cost_usd,sessions,\
         running_min,waiting_min,idle_min,stage_runs,failed_runs\n",
    );
    for r in rows {
        let (s, k, t) = (&r.sum.spend, &r.sum.spend.kinds, &r.sum.time);
        let project = match group {
            Group::Task | Group::Workspace => r.sub.as_str(),
            _ => "",
        };
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            group.label().to_lowercase(),
            field(&r.key.name),
            field(project),
            s.tokens,
            k.input,
            k.cache_write,
            k.cache_read,
            k.output,
            usd(s),
            r.sessions,
            t.running_ms / MIN,
            t.waiting_ms / MIN,
            t.idle_ms / MIN,
            r.sum.runs,
            r.sum.failed,
        ));
    }
    out
}

/// The stage runs at `history` as CSV, with a header row; times in UTC.
pub(crate) fn history_csv(report: &Report, history: &[usize]) -> String {
    let mut out = String::from(
        "started,finished,stage,attempt,task,project,workspace,agent,cli,model,tokens,cost_usd,\
         status\n",
    );
    let at = |ms: Option<i64>| {
        ms.and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map(|t| t.to_string())
            .unwrap_or_default()
    };
    for r in history.iter().filter_map(|i| report.runs.get(*i)) {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
            at(Some(r.started_at)),
            at(r.finished_at),
            field(&r.stage),
            r.attempt,
            field(&r.task),
            field(&r.project),
            field(&r.workspace),
            field(r.agent.as_deref().unwrap_or_default()),
            field(r.cli.as_deref().unwrap_or_default()),
            field(r.model.as_deref().unwrap_or_default()),
            r.spend.tokens,
            usd(&r.spend),
            r.status,
        ));
    }
    out
}
