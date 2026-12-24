//! The Activity screen's view model (pure): the filters, as takod's `activity.feed` params and
//! as what the app itself leaves out, and the rows by outcome and by when they happened. What
//! each row says is [`super::story`]'s.

use jiff::tz::TimeZone;
use tako_proto::setup::FeedParams;

use super::story::Row;
use crate::components::icon::{Glyph, path};
use crate::dashboard::model::{age, day};
use crate::shell::nav::Destination;

/// A kind of activity: what takod calls it, its label and its icon.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Kind {
    /// The `kind` of `activity.feed`; empty for every kind.
    pub(crate) key: &'static str,
    /// The tab's label.
    pub(crate) label: &'static str,
    /// Its icon, on the tab and on its rows.
    pub(crate) icon: Glyph,
}

const fn kind(key: &'static str, label: &'static str, icon: Glyph) -> Kind {
    Kind { key, label, icon }
}

/// The kinds, in the order of the tabs. The first is every kind.
pub(crate) const KINDS: &[Kind] = &[
    kind("", "All", path::LIST),
    kind("task", "Tasks", path::TASKS),
    kind("workflow", "Workflow", path::TREE),
    kind("tool", "Tool calls", path::WRENCH),
    kind("message", "Messages", path::MESSAGE),
    kind("check_run", "Checks", path::TEST),
    kind("approval", "Approvals", path::QUESTION),
    kind("session", "Sessions", path::SESSIONS),
    kind("work_item", "Work items", path::ITEMS),
    kind("setting", "Settings", path::SETTINGS),
    kind("agent", "Agents", path::AGENTS),
    kind("project", "Projects", path::PROJECTS),
];

/// The kinds Minimal leaves out, unless something went wrong.
const QUIET: &[&str] = &[
    "tool",
    "session",
    "work_item",
    "setting",
    "agent",
    "project",
];

/// The icon of the kind `key`.
#[must_use]
pub(crate) fn kind_icon(key: &str) -> Glyph {
    KINDS
        .iter()
        .find(|k| k.key == key)
        .map_or(path::ACTIVITY, |k| k.icon)
}

/// How something came out: the five cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It waits for you.
    Needs,
    /// It failed, was blocked or ran out of time.
    Failed,
    /// It was cut off.
    Interrupted,
    /// It goes on now.
    Running,
    /// It went well.
    Done,
}

impl Outcome {
    /// Every outcome, in the order of the cards.
    pub(crate) const ALL: [Self; 5] = [
        Self::Needs,
        Self::Failed,
        Self::Interrupted,
        Self::Running,
        Self::Done,
    ];

    /// The card's title and the pill's text.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Needs => "Needs you",
            Self::Failed => "Failed",
            Self::Interrupted => "Interrupted",
            Self::Running => "Running",
            Self::Done => "Done",
        }
    }

    /// The status whose colour it takes.
    #[must_use]
    pub(crate) fn status(self) -> &'static str {
        match self {
            Self::Needs => "needs",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Running => "running",
            Self::Done => "done",
        }
    }

    /// The card's icon.
    #[must_use]
    pub(crate) fn icon(self) -> Glyph {
        match self {
            Self::Needs => path::INBOX,
            Self::Failed => path::ALERT,
            Self::Interrupted => path::PAUSE,
            Self::Running => path::PLAY,
            Self::Done => path::CHECK,
        }
    }
}

/// One choice of a filter: an id takod matches and the label the screen shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Choice {
    /// The id sent to takod.
    pub(crate) id: String,
    /// What the screen shows.
    pub(crate) label: String,
}

impl Choice {
    /// A choice from its id and label.
    pub(crate) fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// The screen's filters. `None` means every project, task or agent. takod applies those and the
/// kind; the outcome, the search and Minimal are applied to what it answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// One project (the current one when the screen opens).
    pub(crate) project: Option<Choice>,
    /// One task.
    pub(crate) task: Option<Choice>,
    /// What one agent did.
    pub(crate) agent: Option<Choice>,
    /// The kind, an index into [`KINDS`].
    pub(crate) kind: usize,
    /// Only what came out so.
    pub(crate) outcome: Option<Outcome>,
    /// Only what has this text.
    pub(crate) search: String,
    /// Without the everyday work of agents and Tako. Clearing the filters keeps it.
    pub(crate) minimal: bool,
}

impl Filters {
    /// The `activity.feed` params these filters ask for.
    #[must_use]
    pub(crate) fn params(&self) -> FeedParams {
        let kind = KINDS.get(self.kind).map_or("", |k| k.key);
        FeedParams {
            project_id: self.project.as_ref().map(|c| c.id.clone()),
            task_id: self.task.as_ref().map(|c| c.id.clone()),
            agent_id: self.agent.as_ref().map(|c| c.id.clone()),
            kind: (!kind.is_empty()).then(|| kind.to_owned()),
            before: None,
            limit: None,
            tools: matches!(kind, "" | "tool"),
        }
    }

    /// The kind after this one, back to All after the last.
    pub(crate) fn next_kind(&mut self) {
        self.kind = (self.kind + 1) % KINDS.len();
    }

    /// The outcome after this one: each card, then all.
    pub(crate) fn next_outcome(&mut self) {
        self.outcome = match self.outcome {
            None => Outcome::ALL.first().copied(),
            Some(on) => {
                let at = Outcome::ALL.iter().position(|o| *o == on).unwrap_or(0);
                Outcome::ALL.get(at + 1).copied()
            }
        };
    }

    /// Whether any filter is set; Minimal is a way to look, not a filter.
    #[must_use]
    pub(crate) fn any(&self) -> bool {
        self.project.is_some()
            || self.task.is_some()
            || self.agent.is_some()
            || self.kind > 0
            || self.outcome.is_some()
            || !self.search.is_empty()
    }

    /// Shows everything again, in the same way.
    pub(crate) fn clear(&mut self) {
        *self = Self {
            minimal: self.minimal,
            ..Self::default()
        };
    }

    /// Whether `r` passes Minimal and the search (`find`, in lower case).
    fn takes(&self, r: &Row, find: &str) -> bool {
        let bad = matches!(r.outcome, Some(Outcome::Failed | Outcome::Interrupted));
        (!self.minimal || bad || !QUIET.contains(&r.kind)) && r.found.contains(find)
    }
}

/// The choice after `current` in `all`: the first after none, none after the last.
#[must_use]
pub(crate) fn cycle(current: Option<&Choice>, all: &[Choice]) -> Option<Choice> {
    let next = match current {
        None => 0,
        Some(c) => match all.iter().position(|x| x.id == c.id) {
            Some(i) => i + 1,
            None => 0,
        },
    };
    all.get(next).cloned()
}

/// What opening a row goes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// The task's detail, by key.
    Task(String),
    /// The session's pane, by id and handle.
    Session {
        /// Its id.
        id: String,
        /// Its handle.
        handle: String,
    },
    /// The approval on Needs you, by id.
    Approval(String),
    /// The screen where such things are set up.
    Screen(Destination),
    /// Nothing to open.
    Nothing,
}

/// Who made an entry, as the avatar shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Actor {
    /// You, from the app or the CLI.
    You,
    /// An agent.
    Agent,
    /// takod itself.
    Tako,
}

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// The stretch of time `at` falls in, `now` in `tz`.
#[must_use]
pub(crate) fn bucket(now: i64, at: i64, tz: &TimeZone) -> &'static str {
    match now - at {
        ago if ago < 15 * MINUTE => return "Last 15 minutes",
        ago if ago < HOUR => return "Last hour",
        _ => {}
    }
    match days_ago(now, at, tz) {
        ..=0 => "Earlier today",
        1 => "Yesterday",
        2..=6 => "This week",
        _ => "Older",
    }
}

/// How many local days before today `at` was.
fn days_ago(now: i64, at: i64, tz: &TimeZone) -> i32 {
    match (day(now, tz), day(at, tz)) {
        (Some(today), Some(then)) => (today - then).get_days(),
        _ => i32::MAX,
    }
}

/// `at` as text in `tz`, by a `strftime` format.
fn written(at: i64, tz: &TimeZone, format: &str) -> String {
    jiff::Timestamp::from_millisecond(at).map_or_else(
        |_| String::new(),
        |t| t.to_zoned(tz.clone()).strftime(format).to_string(),
    )
}

/// The clock time of `at`.
#[must_use]
pub(crate) fn clock(at: i64, tz: &TimeZone) -> String {
    written(at, tz, "%H:%M")
}

/// When `at` was, short enough for the time column: `14:27`, `Wed`, `3 Dec`.
#[must_use]
pub(crate) fn when(now: i64, at: i64, tz: &TimeZone) -> String {
    match days_ago(now, at, tz) {
        ..=1 => clock(at, tz),
        2..=6 => written(at, tz, "%a"),
        _ => written(at, tz, "%-d %b"),
    }
}

/// One item of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Item {
    /// The page's head, on a small window, where it scrolls away with the rest.
    Head,
    /// `Last 15 minutes`, `Earlier today`...
    Heading(&'static str),
    /// A row, by its place in the rows.
    Row {
        /// Its place.
        ix: usize,
        /// It is the first under its heading.
        first: bool,
        /// It is the last before the next one.
        last: bool,
    },
}

/// A card: how many came out so, and a line under it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// How many rows.
    pub(crate) n: usize,
    /// `Waiting 6m`, `Latest 14:27`, `None`.
    pub(crate) note: String,
}

/// What shows of the rows under `f`: the list's items, newest first under headings, and the
/// cards in [`Outcome::ALL`]'s order. The cards count what the other filters leave, so that each
/// says how many rows a press on it shows.
#[must_use]
pub(crate) fn arrange(
    rows: &[Row],
    f: &Filters,
    now: i64,
    tz: &TimeZone,
) -> (Vec<Item>, [Tally; 5]) {
    let find = f.search.trim().to_lowercase();
    let mut items: Vec<Item> = Vec::with_capacity(rows.len() + 6);
    // Of each outcome: how many, the newest and the oldest.
    let mut seen = [(0usize, 0i64, 0i64); 5];
    let mut under = "";
    for (ix, r) in rows.iter().enumerate() {
        if !f.takes(r, &find) {
            continue;
        }
        if let Some(o) = r.outcome {
            let s = &mut seen[o as usize];
            *s = (s.0 + 1, if s.0 == 0 { r.at } else { s.1 }, r.at);
        }
        if f.outcome.is_some() && f.outcome != r.outcome {
            continue;
        }
        let label = bucket(now, r.at, tz);
        let first = label != under;
        if first {
            under = label;
            items.push(Item::Heading(label));
        } else if let Some(Item::Row { last, .. }) = items.last_mut() {
            *last = false;
        }
        items.push(Item::Row {
            ix,
            first,
            last: true,
        });
    }
    let tallies = Outcome::ALL.map(|o| {
        let (n, newest, oldest) = seen[o as usize];
        let note = match (n, o) {
            (0, _) => "None".to_owned(),
            (_, Outcome::Needs) => match age(now, oldest).as_str() {
                "now" => "Just asked".to_owned(),
                for_ => format!("Waiting {for_}"),
            },
            _ => format!("Latest {}", when(now, newest, tz)),
        };
        Tally { n, note }
    });
    (items, tallies)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::story::RowId;

    const DAY: i64 = 24 * HOUR;
    /// A Friday, 08:00 UTC.
    const NOW: i64 = 1_800_000_000_000;

    fn c(id: &str) -> Choice {
        Choice::new(id, id.to_uppercase())
    }

    fn row(seq: i64, kind: &'static str, outcome: Option<Outcome>, at: i64) -> Row {
        Row {
            id: RowId::Event(seq),
            kind,
            outcome,
            at,
            found: format!("row {seq}"),
            ..Row::default()
        }
    }

    /// Each filter reaches its own param; All sends no kind, and only All and Tool calls ask
    /// for tool calls.
    #[test]
    fn filters_become_feed_params() {
        let mut f = Filters::default();
        assert_eq!(
            f.params(),
            FeedParams {
                tools: true,
                ..FeedParams::default()
            }
        );
        assert!(!f.any());
        f.project = Some(c("p1"));
        f.task = Some(c("t1"));
        f.agent = Some(c("a1"));
        f.kind = 2;
        let p = f.params();
        assert_eq!(p.project_id.as_deref(), Some("p1"));
        assert_eq!(p.task_id.as_deref(), Some("t1"));
        assert_eq!(p.agent_id.as_deref(), Some("a1"));
        assert_eq!(p.kind.as_deref(), Some("workflow"));
        assert!(!p.tools);
        assert!(f.any());
        f.minimal = true;
        f.clear();
        assert!(!f.any() && f.minimal, "clearing keeps the way to look");
    }

    /// The kind goes round every kind and back to All, the outcome through every card; a choice
    /// cycles through its list and back to none, and starts again when its choice is gone.
    #[test]
    fn filters_cycle() {
        let mut f = Filters::default();
        let mut seen = Vec::new();
        for _ in 0..KINDS.len() {
            f.next_kind();
            seen.push(f.params().kind);
        }
        assert_eq!(seen.last(), Some(&None), "back to All");
        assert_eq!(seen.iter().filter(|k| k.is_some()).count(), KINDS.len() - 1);
        for o in Outcome::ALL {
            f.next_outcome();
            assert_eq!(f.outcome, Some(o));
        }
        f.next_outcome();
        assert_eq!(f.outcome, None);

        let all = [c("a"), c("b")];
        let one = cycle(None, &all);
        assert_eq!(one.as_ref().map(|x| x.id.as_str()), Some("a"));
        let two = cycle(one.as_ref(), &all);
        assert_eq!(two.as_ref().map(|x| x.id.as_str()), Some("b"));
        assert_eq!(cycle(two.as_ref(), &all), None, "none after the last");
        assert_eq!(cycle(Some(&c("gone")), &all), Some(c("a")));
        assert_eq!(cycle(None, &[]), None);
    }

    /// Rows fall under headings in order, by the local day once they are over an hour old.
    #[test]
    fn rows_fall_under_headings() {
        let utc = TimeZone::UTC;
        let ages = [
            (-5, "Last 15 minutes", "08:00"),
            (14 * MINUTE, "Last 15 minutes", "07:46"),
            (20 * MINUTE, "Last hour", "07:40"),
            (3 * HOUR, "Earlier today", "05:00"),
            (9 * HOUR, "Yesterday", "23:00"),
            (3 * DAY, "This week", "Tue"),
            (9 * DAY, "Older", "6 Jan"),
        ];
        let rows: Vec<Row> = (0..)
            .zip(ages)
            .map(|(i, (ago, label, time))| {
                assert_eq!(bucket(NOW, NOW - ago, &utc), label);
                assert_eq!(when(NOW, NOW - ago, &utc), time);
                row(i, "task", None, NOW - ago)
            })
            .collect();
        let (items, _) = arrange(&rows, &Filters::default(), NOW, &utc);
        assert_eq!(
            items[..5],
            [
                Item::Heading("Last 15 minutes"),
                Item::Row {
                    ix: 0,
                    first: true,
                    last: false
                },
                Item::Row {
                    ix: 1,
                    first: false,
                    last: true
                },
                Item::Heading("Last hour"),
                Item::Row {
                    ix: 2,
                    first: true,
                    last: true
                },
            ]
        );
        assert_eq!(items.len(), 7 + 6);
        // Eight in the evening in UTC is two at night in Dhaka, the next day.
        let dhaka = TimeZone::fixed(jiff::tz::offset(6));
        assert_eq!(bucket(NOW, NOW - 12 * HOUR, &dhaka), "Earlier today");
        assert_eq!(bucket(NOW, NOW - 12 * HOUR, &utc), "Yesterday");
    }

    /// The cards count what the other filters leave and say when; Minimal keeps failures.
    #[test]
    fn cards_count_what_a_press_shows() {
        use Outcome::{Done, Failed, Interrupted, Needs, Running};
        let at = |m: i64| NOW - m * MINUTE;
        let rows = [
            row(7, "tool", Some(Running), at(0)),
            row(6, "approval", Some(Needs), at(2)),
            row(5, "check_run", Some(Failed), at(3)),
            row(4, "approval", Some(Needs), at(6)),
            row(3, "session", Some(Interrupted), at(20)),
            row(2, "session", None, at(21)),
            row(1, "check_run", Some(Failed), at(30)),
        ];
        let utc = TimeZone::UTC;
        let shown = |f: &Filters| {
            let (items, cards) = arrange(&rows, f, NOW, &utc);
            let ids: Vec<i64> = items
                .iter()
                .filter_map(|i| match i {
                    Item::Row { ix, .. } => match rows[*ix].id {
                        RowId::Event(seq) => Some(seq),
                        _ => None,
                    },
                    _ => None,
                })
                .collect();
            (ids, cards.map(|c| (c.n, c.note)))
        };
        let mut f = Filters::default();
        let (ids, cards) = shown(&f);
        assert_eq!(ids, [7, 6, 5, 4, 3, 2, 1]);
        let note = |n: usize, s: &str| (n, s.to_owned());
        assert_eq!(
            cards,
            [
                note(2, "Waiting 6m"),
                note(2, "Latest 07:57"),
                note(1, "Latest 07:40"),
                note(1, "Latest 08:00"),
                note(0, "None"),
            ]
        );
        f.outcome = Some(Failed);
        let (ids, same) = shown(&f);
        assert_eq!(ids, [5, 1]);
        assert_eq!(same, cards, "the cards don't count their own filter");
        f.outcome = None;
        f.minimal = true;
        assert_eq!(shown(&f).0, [6, 5, 4, 3, 1]);
        f.search = " Row 5 ".into();
        let (ids, cards) = shown(&f);
        assert_eq!(ids, [5]);
        assert_eq!(cards.map(|c| c.0), [0, 1, 0, 0, 0]);
        f.outcome = Some(Done);
        assert!(shown(&f).0.is_empty());
    }
}
