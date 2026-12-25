//! The Dashboard's view model: what each tile, list and side-panel section shows, built from
//! takod's [`Summary`] for one project. Pure, so every number is tested without a window. The
//! agent time and tokens come from [`super::work`].

use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use tako_proto::setup::{Summary, SummaryTask};

use crate::components::badge::status_label;

/// How many decisions, queued tasks and finished tasks show before "more" says the rest.
pub(crate) const NEEDS_SHOWN: usize = 6;
pub(crate) const LIST_SHOWN: usize = 5;
/// How many sessions of one kind the side panel lists.
pub(crate) const AGENTS_SHOWN: usize = 8;

/// Something that waits for you: an approval, or a task that is stuck without one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NeedRow {
    /// The approval's id, or the task's when no approval asks.
    pub(crate) id: String,
    /// The approval type as stored (`work`, `merge`, `permission`...), for its buttons; empty
    /// when no approval asks.
    pub(crate) approval_type: String,
    /// Its colour, by status name.
    pub(crate) status: &'static str,
    /// `Stage`, `Merge`, `Question`.
    pub(crate) kind_label: &'static str,
    /// The task's key, or empty.
    pub(crate) task: String,
    /// What it asks.
    pub(crate) title: String,
    /// Who asked, or empty.
    pub(crate) from: String,
    /// How long it has waited.
    pub(crate) age: String,
    /// It has waited an hour or more.
    pub(crate) late: bool,
}

/// One workspace's part of a running task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Track {
    /// The workspace's short code; empty for a task without tracks.
    pub(crate) workspace: String,
    /// The stage it is on, in words.
    pub(crate) stage: String,
    /// Percent of its required stages done.
    pub(crate) progress: u32,
    /// Its status, for the bar's colour.
    pub(crate) status: String,
}

/// A task agents are working on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunRow {
    /// Its id.
    pub(crate) id: String,
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Title.
    pub(crate) title: String,
    /// The task type's name and icon name, when it has one.
    pub(crate) kind: Option<(String, String)>,
    /// Agent names, lead first.
    pub(crate) agents: Vec<String>,
    /// How long since it last changed.
    pub(crate) age: String,
    /// Its workspaces' tracks, one at least.
    pub(crate) tracks: Vec<Track>,
}

/// Why a queued task isn't running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wait {
    /// It starts when a slot is free.
    Next,
    /// Others are before it.
    Queued,
    /// It depends on a task that isn't done.
    Task,
}

impl Wait {
    /// In words.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Next => "Starts next",
            Self::Queued => "Queued",
            Self::Task => "Waits for a task",
        }
    }
}

/// A queued task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QueueRow {
    /// Its id.
    pub(crate) id: String,
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Title.
    pub(crate) title: String,
    /// What it waits for.
    pub(crate) wait: Wait,
}

/// A task finished in the last seven days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DoneRow {
    /// Its id.
    pub(crate) id: String,
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Title.
    pub(crate) title: String,
    /// From created to done: `5h 20m`; empty when takod doesn't say when it was made.
    pub(crate) took: String,
    /// How long ago it finished.
    pub(crate) age: String,
}

/// How many tasks are in each part of their life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Stand {
    /// Waiting for you.
    pub(crate) waiting: usize,
    /// Agents are at work.
    pub(crate) running: usize,
    /// Queued.
    pub(crate) queued: usize,
    /// In the inbox or the backlog.
    pub(crate) early: usize,
    /// Done in the last seven days.
    pub(crate) done: usize,
}

impl Stand {
    /// All of them.
    pub(crate) fn total(&self) -> usize {
        self.waiting + self.running + self.queued + self.early + self.done
    }
}

/// What a session is doing, as the side panel groups them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Doing {
    /// Working.
    Running,
    /// Stopped at a question or a permission for you.
    Waiting,
    /// Open with nothing to do.
    Idle,
    /// Interrupted, stopped or failed.
    Stopped,
}

impl Doing {
    /// Every one, in the order they show.
    pub(crate) const ALL: [Self; 4] = [Self::Running, Self::Waiting, Self::Idle, Self::Stopped];

    fn of(status: &str) -> Self {
        match status {
            "running" | "starting" => Self::Running,
            "waiting_approval" => Self::Waiting,
            "interrupted" | "stopped" | "failed" => Self::Stopped,
            _ => Self::Idle,
        }
    }

    /// The group's heading.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::Waiting => "Waiting for you",
            Self::Idle => "Idle",
            Self::Stopped => "Stopped",
        }
    }

    /// The status whose colour it takes.
    pub(crate) fn status(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Waiting => "waiting_approval",
            Self::Idle => "idle",
            Self::Stopped => "interrupted",
        }
    }
}

/// An open session in the side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionRow {
    /// `nova@SHOP-42.be`.
    pub(crate) handle: String,
    /// The task it works on.
    pub(crate) note: String,
    /// What it is doing.
    pub(crate) doing: Doing,
    /// How long since that last changed.
    pub(crate) age: String,
}

/// What an activity line is about, for its icon and colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A task or session came to this status.
    Status(String),
    /// Something was asked of you.
    Asked,
    /// You answered.
    Answered,
    /// Something was made.
    Made,
    /// A message.
    Message,
    /// Anything else.
    Other,
}

/// An activity line in the side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityRow {
    /// Its place in the activity log.
    pub(crate) seq: i64,
    /// The task it is about, by key.
    pub(crate) task: Option<String>,
    /// `You`, `Tako` or the agent's name.
    pub(crate) who: String,
    /// What happened.
    pub(crate) text: String,
    /// What it is about.
    pub(crate) mark: Mark,
    /// How long ago.
    pub(crate) age: String,
}

/// Everything the Dashboard shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Model {
    /// What waits for you, longest first (all of it).
    pub(crate) needs: Vec<NeedRow>,
    /// Tasks agents are working on.
    pub(crate) running: Vec<RunRow>,
    /// The first queued tasks, in queue order; none with only active tasks on show.
    pub(crate) queue: Vec<QueueRow>,
    /// The tasks finished last, newest first; none with only active tasks on show.
    pub(crate) done: Vec<DoneRow>,
    /// How many tasks are where.
    pub(crate) stand: Stand,
    /// Task slots in use, and in all.
    pub(crate) slots: (u32, u32),
    /// Tasks done on each of the last seven days, today last.
    pub(crate) done_days: [usize; 7],
    /// The middle time from created to done of those tasks.
    pub(crate) usual: Option<i64>,
    /// Open sessions.
    pub(crate) sessions: Vec<SessionRow>,
    /// Recent activity.
    pub(crate) activity: Vec<ActivityRow>,
    /// The project has no task at all (finished ones older than a week aside).
    pub(crate) empty: bool,
}

/// A row j and k stop at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stop<'a> {
    /// Its id, as the screen remembers it.
    pub(crate) id: &'a str,
    /// The task's key; empty for an approval that isn't about one.
    pub(crate) task: &'a str,
    /// It is one of [`Model::needs`].
    pub(crate) need: bool,
}

impl Model {
    /// The decisions on show.
    pub(crate) fn needs_shown(&self) -> &[NeedRow] {
        &self.needs[..self.needs.len().min(NEEDS_SHOWN)]
    }

    /// Every row, in the order they show (for j and k).
    pub(crate) fn stops(&self) -> impl Iterator<Item = Stop<'_>> {
        let task = |id, task| Stop {
            id,
            task,
            need: false,
        };
        self.needs_shown()
            .iter()
            .map(|n| Stop {
                id: &n.id,
                task: &n.task,
                need: true,
            })
            .chain(self.running.iter().map(move |r| task(&*r.id, &*r.key)))
            .chain(self.queue.iter().map(move |r| task(&*r.id, &*r.key)))
            .chain(self.done.iter().map(move |r| task(&*r.id, &*r.key)))
    }

    /// The open sessions doing `what`.
    pub(crate) fn doing(&self, what: Doing) -> impl Iterator<Item = &SessionRow> {
        self.sessions.iter().filter(move |s| s.doing == what)
    }
}

/// The parts of a task's life the Dashboard tells apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Waiting,
    Running,
    Queued,
    Early,
    Done,
}

fn part_of(t: &SummaryTask) -> Option<Part> {
    if t.pending > 0 || t.needs_answer {
        return Some(Part::Waiting);
    }
    match t.lifecycle.as_str() {
        "awaiting_approval" | "blocked" => Some(Part::Waiting),
        "in_progress" => Some(Part::Running),
        "ready" => Some(Part::Queued),
        "inbox" | "backlog" => Some(Part::Early),
        "done" => Some(Part::Done),
        _ => None,
    }
}

const HOUR: i64 = 3_600_000;

/// A length of time, at most two units: `45m`, `5h 20m`, `3h`, `2d 4h`.
#[must_use]
pub(crate) fn span(ms: i64) -> String {
    let mins = ms.max(0) / 60_000;
    let two = |a: i64, x: char, b: i64, y: char| {
        if b == 0 {
            format!("{a}{x}")
        } else {
            format!("{a}{x} {b:02}{y}")
        }
    };
    match mins {
        0..60 => format!("{mins}m"),
        60..1_440 => two(mins / 60, 'h', mins % 60, 'm'),
        _ => {
            let hours = mins / 60;
            match hours % 24 {
                0 => format!("{}d", hours / 24),
                h => format!("{}d {h}h", hours / 24),
            }
        }
    }
}

/// The local day `at` (Unix ms) falls on.
pub(crate) fn day(at: i64, tz: &TimeZone) -> Option<Date> {
    Timestamp::from_millisecond(at)
        .ok()
        .map(|t| t.to_zoned(tz.clone()).date())
}

/// Which of the last seven local days `at` falls on, 6 for today; none when it is on another.
pub(crate) fn day_index(now: i64, at: i64, tz: &TimeZone) -> Option<usize> {
    let ago = (day(now, tz)? - day(at, tz)?).get_days();
    usize::try_from(6 - ago).ok().filter(|i| *i < 7)
}

/// A stage's key in words: `code_review` as `Code review`.
fn stage_words(key: &str) -> String {
    if key.is_empty() {
        return "Starting".into();
    }
    status_label(&key.replace('-', "_"))
}

fn tracks(t: &SummaryTask) -> Vec<Track> {
    if t.tracks.is_empty() {
        return vec![Track {
            workspace: String::new(),
            stage: "In progress".into(),
            progress: t.progress.min(100),
            status: "running".into(),
        }];
    }
    t.tracks
        .iter()
        .map(|k| Track {
            workspace: k.workspace.clone(),
            stage: if k.status == "done" {
                "Done".into()
            } else {
                stage_words(&k.stage)
            },
            progress: k.progress.min(100),
            status: match k.status.as_str() {
                "waiting" => "awaiting_approval".into(),
                other => other.to_owned(),
            },
        })
        .collect()
}

/// How long ago `at` was, from `now`, both Unix ms.
#[must_use]
pub(crate) fn age(now: i64, at: i64) -> String {
    let s = (now - at).max(0) / 1000;
    match s {
        0..60 => "now".into(),
        60..3_600 => format!("{}m", s / 60),
        3_600..86_400 => format!("{}h", s / 3_600),
        _ => format!("{}d", s / 86_400),
    }
}

/// An approval type as the pills and counts say it.
#[must_use]
pub(crate) fn approval_label(kind: &str) -> &'static str {
    match kind {
        "work" => "Stage",
        "clarification" => "Question",
        "blocker" => "Blocker",
        "permission" => "Permission",
        "merge" => "Merge",
        _ => "Approval",
    }
}

/// A pill colour for an approval type.
pub(crate) fn approval_status(kind: &str) -> &'static str {
    match kind {
        "blocker" => "blocked",
        _ => "awaiting_approval",
    }
}

/// What an activity entry says happened.
#[must_use]
pub(crate) fn describe(action: &str, task: Option<&str>, data: Option<&str>) -> String {
    let data: serde_json::Value = data
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or_default();
    let to = data
        .get("to")
        .and_then(serde_json::Value::as_str)
        .map(status_label);
    let on = task.map(|k| format!(" {k}")).unwrap_or_default();
    match (action, to) {
        ("task.status_changed" | "task.lifecycle_changed", Some(to)) => {
            format!("moved{on} to {to}")
        }
        ("task.progress_changed", _) if data.get("progress").is_some_and(|p| p.is_u64()) => {
            format!("brought{on} to {}%", data["progress"])
        }
        ("task.priority_changed", _) => format!("changed the priority of{on}"),
        ("task.committed", _) if data["subject"].is_string() => format!(
            "committed “{}”{}",
            data["subject"].as_str().unwrap_or_default(),
            task.map(|k| format!(" to {k}")).unwrap_or_default()
        ),
        ("setting.changed", _) => "changed a setting".into(),
        (stage, _) if stage.starts_with("stage.") && data["stage"].is_string() => {
            let name = stage_words(data["stage"].as_str().unwrap_or_default());
            let on = if on.is_empty() {
                on
            } else {
                format!(" of{on}")
            };
            match stage {
                "stage.passed" => format!("finished {name}{on}"),
                "stage.waiting" => format!("waits for you in {name}{on}"),
                _ => format!("{} {name}{on}", stage.trim_start_matches("stage.")),
            }
        }
        ("session.status_changed", Some(to)) => {
            format!("session{} is {}", on, to.to_lowercase())
        }
        ("task.created", _) => format!("created{on}"),
        ("task.sent_back", _) => format!("sent{on} back to be changed"),
        ("delivery.sent_back", _) => format!("sent{on} back: it couldn't be merged"),
        ("task.retried", _) => format!("tried{on} again"),
        ("task.cancelled", _) => format!("cancelled{on}"),
        ("task.done_notified", _) => format!("told you that{on} is done"),
        ("delivery.started", _) => format!("started delivering{on}"),
        ("delivery.done", _) => format!("delivered{on}"),
        ("delivery.failed", _) => format!("couldn't deliver{on}"),
        ("approval.created", _) => format!(
            "asked you about{}",
            if on.is_empty() {
                " something".into()
            } else {
                on
            }
        ),
        ("approval.decided" | "approval.answered", _) => format!(
            "answered an approval{}",
            if on.is_empty() {
                String::new()
            } else {
                format!(" on{on}")
            }
        ),
        ("message.sent", _) => "sent a message".into(),
        // A message's way into an agent's terminal, in words that need no glossary.
        ("message.pasting", _) => "is typing a message to an agent".into(),
        ("message.delivered", _) => "delivered a message".into(),
        ("message.read", _) => "marked a message read".into(),
        ("message.failed", _) => "couldn't deliver a message".into(),
        ("message.retry", _) => "is sending a message again".into(),
        ("message.escalated", _) => "passed a message on to you".into(),
        _ => {
            let words = action.replace(['.', '_'], " ");
            if on.is_empty() {
                words
            } else {
                format!("{words} ·{on}")
            }
        }
    }
}

/// What an activity entry is about.
fn mark(action: &str, data: Option<&str>) -> Mark {
    let to = data
        .and_then(|d| serde_json::from_str::<serde_json::Value>(d).ok())
        .and_then(|d| Some(d.get("to")?.as_str()?.to_owned()));
    match (action, to) {
        (_, Some(to)) if action.ends_with("status_changed") => Mark::Status(to),
        ("task.lifecycle_changed", Some(to)) => Mark::Status(to),
        ("stage.started" | "stage.retried", _) => Mark::Status("running".into()),
        ("stage.passed", _) => Mark::Status("done".into()),
        ("stage.failed", _) => Mark::Status("failed".into()),
        ("stage.waiting", _) => Mark::Asked,
        ("approval.created", _) => Mark::Asked,
        ("approval.decided" | "approval.answered", _) => Mark::Answered,
        _ if action.starts_with("message.") => Mark::Message,
        _ if action.ends_with(".created") => Mark::Made,
        _ => Mark::Other,
    }
}

/// What waits for you, longest first: every approval, then the stuck tasks no approval asks
/// about.
fn needs(s: &Summary, tasks: &[&SummaryTask], mine: &dyn Fn(&str) -> bool) -> Vec<NeedRow> {
    let mut rows: Vec<(i64, NeedRow)> = s
        .approvals
        .iter()
        .filter(|a| mine(&a.project_id))
        .map(|a| {
            let row = NeedRow {
                id: a.id.clone(),
                approval_type: a.approval_type.clone(),
                status: approval_status(&a.approval_type),
                kind_label: approval_label(&a.approval_type),
                task: a.task_key.clone().unwrap_or_default(),
                title: a.title.clone(),
                from: a.from.clone().unwrap_or_default(),
                age: String::new(),
                late: false,
            };
            (a.created_at, row)
        })
        .collect();
    let asked: Vec<String> = rows.iter().map(|(_, r)| r.task.clone()).collect();
    for t in tasks {
        if part_of(t) != Some(Part::Waiting) || asked.contains(&t.key) {
            continue;
        }
        let (status, kind_label) = match t.lifecycle.as_str() {
            _ if t.needs_answer => ("awaiting_approval", "Question"),
            "blocked" => ("blocked", "Blocked"),
            _ => ("awaiting_approval", "Review"),
        };
        let row = NeedRow {
            id: t.id.clone(),
            approval_type: String::new(),
            status,
            kind_label,
            task: t.key.clone(),
            title: t.title.clone(),
            from: t.agents.first().cloned().unwrap_or_default(),
            age: String::new(),
            late: false,
        };
        rows.push((t.updated_at, row));
    }
    rows.sort_by_key(|(at, _)| *at);
    rows.into_iter()
        .map(|(at, row)| NeedRow {
            age: age(s.now, at),
            late: s.now - at >= HOUR,
            ..row
        })
        .collect()
}

/// Builds the model for `project` (every project when `None`), with days in `tz`. With
/// `active_only`, the queued and finished tasks are left out (their counts stay).
#[must_use]
pub(crate) fn build(s: &Summary, project: Option<&str>, active_only: bool, tz: &TimeZone) -> Model {
    let mine = |p: &str| project.is_none_or(|want| want == p);
    let tasks: Vec<&SummaryTask> = s.tasks.iter().filter(|t| mine(&t.project_id)).collect();
    let needs = needs(s, &tasks, &mine);
    let (mut running, mut queued) = (Vec::new(), Vec::new());
    let mut done: Vec<(i64, &SummaryTask)> = Vec::new();
    let mut stand = Stand::default();
    let mut done_days = [0; 7];
    for t in &tasks {
        match part_of(t) {
            Some(Part::Waiting) => stand.waiting += 1,
            Some(Part::Running) => running.push(RunRow {
                id: t.id.clone(),
                key: t.key.clone(),
                title: t.title.clone(),
                kind: t
                    .task_type
                    .as_ref()
                    .map(|k| (k.name.clone(), k.icon.clone())),
                agents: t.agents.clone(),
                age: age(s.now, t.updated_at),
                tracks: tracks(t),
            }),
            Some(Part::Queued) => queued.push(*t),
            Some(Part::Early) => stand.early += 1,
            Some(Part::Done) => {
                let at = t.completed_at.unwrap_or(t.updated_at);
                if let Some(d) = day_index(s.now, at, tz) {
                    done_days[d] += 1;
                    done.push((at, t));
                }
            }
            None => {}
        }
    }
    stand.running = running.len();
    stand.queued = queued.len();
    stand.done = done.len();
    done.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    let mut lengths: Vec<i64> = done
        .iter()
        .filter(|(at, t)| t.created_at > 0 && *at >= t.created_at)
        .map(|(at, t)| at - t.created_at)
        .collect();
    lengths.sort_unstable();
    let usual = lengths.get(lengths.len() / 2).copied();

    let next = queued.iter().position(|t| !t.waiting);
    let shown = if active_only { 0 } else { LIST_SHOWN };
    let queue = queued
        .iter()
        .enumerate()
        .take(shown)
        .map(|(i, t)| QueueRow {
            id: t.id.clone(),
            key: t.key.clone(),
            title: t.title.clone(),
            wait: match () {
                () if t.waiting => Wait::Task,
                () if next == Some(i) => Wait::Next,
                () => Wait::Queued,
            },
        })
        .collect();
    let done = done
        .iter()
        .take(shown)
        .map(|(at, t)| DoneRow {
            id: t.id.clone(),
            key: t.key.clone(),
            title: t.title.clone(),
            took: if t.created_at > 0 {
                span(at - t.created_at)
            } else {
                String::new()
            },
            age: age(s.now, *at),
        })
        .collect();

    let slots = s
        .slots
        .iter()
        .filter(|x| mine(&x.project_id))
        .fold((0, 0), |(u, m), x| (u + x.used, m + x.max));
    let sessions = s
        .sessions
        .iter()
        .filter(|x| mine(&x.project_id))
        .map(|x| SessionRow {
            handle: x.handle.clone(),
            note: x
                .task_title
                .clone()
                .unwrap_or_else(|| "Not on a task".into()),
            doing: Doing::of(&x.status),
            age: age(s.now, x.updated_at),
        })
        .collect();
    let activity = s
        .activity
        .iter()
        .filter(|a| a.project_id.as_deref().is_none_or(mine))
        .map(|a| ActivityRow {
            seq: a.seq,
            task: a.task_key.clone(),
            who: match (a.actor_type.as_str(), &a.actor) {
                ("agent", Some(name)) => name.clone(),
                ("agent", None) => "An agent".into(),
                ("daemon", _) => "Tako".into(),
                _ => "You".into(),
            },
            text: describe(&a.action, a.task_key.as_deref(), a.data_json.as_deref()),
            mark: mark(&a.action, a.data_json.as_deref()),
            age: age(s.now, a.created_at),
        })
        .collect();
    Model {
        empty: tasks.is_empty() && needs.is_empty(),
        needs,
        running,
        queue,
        done,
        stand,
        slots,
        done_days,
        usual,
        sessions,
        activity,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use tako_proto::setup::{
        SummaryActivity, SummaryApproval, SummarySession, SummarySlots, SummaryTask, SummaryTrack,
    };

    use super::*;

    const MIN: i64 = 60_000;

    fn task(key: &str, lifecycle: &str, pending: u32) -> SummaryTask {
        SummaryTask {
            id: format!("t-{key}"),
            project_id: "p1".into(),
            key: key.into(),
            title: format!("{key} title"),
            lifecycle: lifecycle.into(),
            iteration: 1,
            pending,
            updated_at: 100 * MIN - 5 * MIN,
            ..SummaryTask::default()
        }
    }

    /// Two projects: Shop with a task in each group, Blog with one queued task.
    pub(crate) fn summary() -> Summary {
        let mut queued = task("SHOP-4", "ready", 0);
        queued.queued_at = Some(1);
        let mut later = task("SHOP-5", "ready", 0);
        later.queued_at = Some(2);
        let mut done = task("SHOP-6", "done", 0);
        done.completed_at = Some(100 * MIN - 3 * 60 * MIN);
        let mut older = task("SHOP-7", "done", 0);
        older.completed_at = Some(100 * MIN - 2 * 86_400_000);
        let mut working = task("SHOP-2", "in_progress", 0);
        working.workspaces = vec!["be".into(), "fe".into()];
        working.agents = vec!["Nova".into(), "Orion".into()];
        working.progress = 33;
        let mut asks = task("SHOP-3", "backlog", 0);
        asks.needs_answer = true;
        let mut blog = task("BLOG-1", "backlog", 0);
        blog.project_id = "p2".into();
        Summary {
            seq: 9,
            now: 100 * MIN,
            tasks: vec![
                task("SHOP-1", "awaiting_approval", 1),
                working,
                asks,
                queued,
                later,
                older,
                done,
                blog,
            ],
            approvals: vec![SummaryApproval {
                id: "a1".into(),
                project_id: "p1".into(),
                approval_type: "merge".into(),
                title: "Merge SHOP-1".into(),
                task_key: Some("SHOP-1".into()),
                from: Some("Nova".into()),
                created_at: 100 * MIN - 2 * MIN,
            }],
            sessions: vec![
                SummarySession {
                    id: "s1".into(),
                    project_id: "p1".into(),
                    handle: "nova@SHOP-2.be".into(),
                    status: "running".into(),
                    agent: "Nova".into(),
                    task_title: Some("SHOP-2 title".into()),
                    updated_at: 0,
                },
                SummarySession {
                    id: "s2".into(),
                    project_id: "p1".into(),
                    handle: "orion".into(),
                    status: "idle".into(),
                    agent: "Orion".into(),
                    task_title: None,
                    updated_at: 0,
                },
            ],
            activity: vec![
                SummaryActivity {
                    seq: 2,
                    project_id: Some("p1".into()),
                    actor_type: "agent".into(),
                    actor: Some("Nova".into()),
                    action: "task.status_changed".into(),
                    entity_type: "task".into(),
                    task_key: Some("SHOP-2".into()),
                    data_json: Some(r#"{"from":"planned","to":"in_progress"}"#.into()),
                    created_at: 100 * MIN - 90 * MIN,
                },
                SummaryActivity {
                    seq: 1,
                    project_id: Some("p2".into()),
                    actor_type: "user".into(),
                    action: "task.created".into(),
                    entity_type: "task".into(),
                    task_key: Some("BLOG-1".into()),
                    created_at: 0,
                    ..SummaryActivity::default()
                },
            ],
            slots: vec![
                SummarySlots {
                    project_id: "p1".into(),
                    used: 3,
                    max: 2,
                },
                SummarySlots {
                    project_id: "p2".into(),
                    used: 0,
                    max: 1,
                },
            ],
        }
    }

    fn model(project: &str, active_only: bool) -> Model {
        build(&summary(), Some(project), active_only, &TimeZone::UTC)
    }

    fn keys(m: &Model) -> Vec<&str> {
        m.stops().map(|r| r.task).collect()
    }

    #[test]
    fn rows_go_from_what_waits_for_you_to_what_is_done() {
        let m = model("p1", false);
        assert_eq!(
            keys(&m),
            [
                "SHOP-3", "SHOP-1", "SHOP-2", "SHOP-4", "SHOP-5", "SHOP-6", "SHOP-7"
            ]
        );
        assert_eq!(m.stops().filter(|s| s.need).count(), 2);
        assert_eq!(m.queue[0].wait, Wait::Next);
        assert_eq!(m.queue[1].wait, Wait::Queued);
        assert_eq!(
            (m.done[0].age.as_str(), m.done[1].age.as_str()),
            ("3h", "2d")
        );
        assert_eq!(m.done[0].took, "", "takod didn't say when it was made");
        assert!(!m.empty);

        let active = model("p1", true);
        assert_eq!(keys(&active), ["SHOP-3", "SHOP-1", "SHOP-2"]);
        assert_eq!(active.stand, m.stand, "the counts stay");
    }

    #[test]
    fn the_counts_are_one_projects() {
        let m = model("p1", false);
        let stand = Stand {
            waiting: 2,
            running: 1,
            queued: 2,
            early: 0,
            done: 2,
        };
        assert_eq!((m.stand, m.stand.total()), (stand, 7));
        assert_eq!(m.slots, (3, 2));
        assert_eq!(m.done_days, [0, 0, 0, 0, 1, 1, 0]);
        assert_eq!(m.usual, None);

        let blog = model("p2", false);
        assert_eq!(blog.stand.early, 1);
        assert_eq!(blog.slots, (0, 1));
        assert!(blog.needs.is_empty() && blog.sessions.is_empty() && !blog.empty);
        assert_eq!(blog.activity.len(), 1);
        assert!(model("p3", false).empty);
    }

    #[test]
    fn what_waits_longest_comes_first() {
        let mut s = summary();
        s.approvals.push(SummaryApproval {
            id: "a2".into(),
            project_id: "p1".into(),
            approval_type: "permission".into(),
            title: "Run the migration?".into(),
            created_at: 10 * MIN,
            ..SummaryApproval::default()
        });
        let m = build(&s, Some("p1"), false, &TimeZone::UTC);
        let ids: Vec<_> = m.needs.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a2", "t-SHOP-3", "a1"]);
        let n = &m.needs[0];
        assert_eq!((n.age.as_str(), n.late, n.task.as_str()), ("1h", true, ""));
        let n = &m.needs[1];
        assert_eq!((n.kind_label, n.approval_type.as_str()), ("Question", ""));
        let n = &m.needs[2];
        assert_eq!(
            (
                n.kind_label,
                n.task.as_str(),
                n.from.as_str(),
                n.age.as_str(),
                n.late
            ),
            ("Merge", "SHOP-1", "Nova", "2m", false)
        );
    }

    #[test]
    fn a_running_task_shows_each_workspace() {
        let m = model("p1", false);
        assert_eq!(
            m.running[0].tracks.len(),
            1,
            "no tracks: the task's own progress"
        );
        assert_eq!(m.running[0].tracks[0].progress, 33);
        let mut s = summary();
        let track = |ws: &str, stage: &str, status: &str| SummaryTrack {
            workspace: ws.into(),
            stage: stage.into(),
            progress: 60,
            status: status.into(),
            ..SummaryTrack::default()
        };
        s.tasks[1].tracks = vec![
            track("be", "code_review", "running"),
            track("fe", "test", "done"),
            track("ops", "", "pending"),
            track("db", "code_review", "waiting"),
        ];
        let m = build(&s, Some("p1"), false, &TimeZone::UTC);
        let words: Vec<_> = m.running[0]
            .tracks
            .iter()
            .map(|t| (t.stage.as_str(), t.status.as_str()))
            .collect();
        assert_eq!(
            words,
            [
                ("Code review", "running"),
                ("Done", "done"),
                ("Starting", "pending"),
                ("Code review", "awaiting_approval")
            ]
        );
    }

    #[test]
    fn the_usual_time_is_the_middle_one() {
        let mut s = summary();
        for (i, hours) in [(5, 30), (6, 2)] {
            let done = s.tasks[i].completed_at.unwrap();
            s.tasks[i].created_at = done - hours * HOUR;
        }
        s.now += 100 * 24 * HOUR;
        for t in &mut s.tasks {
            t.created_at = if t.created_at == 0 {
                0
            } else {
                t.created_at + 100 * 24 * HOUR
            };
            t.completed_at = t.completed_at.map(|c| c + 100 * 24 * HOUR);
        }
        let m = build(&s, Some("p1"), false, &TimeZone::UTC);
        assert_eq!(m.usual, Some(30 * HOUR));
        assert_eq!(m.done[0].took, "2h");
        assert_eq!(m.done[1].took, "1d 6h");
        assert_eq!(span(5 * HOUR + 20 * MIN), "5h 20m");
        assert_eq!(span(3 * HOUR + 5 * MIN), "3h 05m");
        assert_eq!(span(48 * HOUR), "2d");
        assert_eq!(span(-5), "0m");
    }

    #[test]
    fn the_side_panel_groups_sessions_and_marks_activity() {
        let m = model("p1", false);
        assert_eq!(m.doing(Doing::Running).count(), 1);
        assert_eq!(m.doing(Doing::Waiting).count(), 0);
        let idle: Vec<_> = m.doing(Doing::Idle).map(|s| s.note.as_str()).collect();
        assert_eq!(idle, ["Not on a task"]);
        assert_eq!(m.activity.len(), 1, "Blog's entry is left out");
        let a = &m.activity[0];
        assert_eq!((a.who.as_str(), a.age.as_str()), ("Nova", "1h"));
        assert_eq!(a.text, "moved SHOP-2 to In progress");
        assert_eq!(a.mark, Mark::Status("in_progress".into()));
        assert_eq!(mark("approval.created", None), Mark::Asked);
        assert_eq!(mark("task.created", Some("{")), Mark::Made);
        assert_eq!(mark("message.sent", None), Mark::Message);
        let to = Some(r#"{"from": "ready", "to": "blocked", "reason": "no agent"}"#);
        let moved = "task.lifecycle_changed";
        assert_eq!(mark(moved, to), Mark::Status("blocked".into()));
        assert_eq!(
            describe(moved, Some("SHOP-2"), to),
            "moved SHOP-2 to Blocked"
        );
    }

    #[test]
    fn activity_reads_as_a_sentence() {
        assert_eq!(
            describe(
                "task.progress_changed",
                Some("SHOP-1"),
                Some(r#"{"progress":40}"#)
            ),
            "brought SHOP-1 to 40%"
        );
        assert_eq!(
            describe("task.created", Some("SHOP-1"), None),
            "created SHOP-1"
        );
        assert_eq!(
            describe("approval.created", None, None),
            "asked you about something"
        );
        assert_eq!(
            describe("worktree.removed", Some("SHOP-1"), Some("{")),
            "worktree removed · SHOP-1"
        );
        assert_eq!(
            describe("message.pasting", None, None),
            "is typing a message to an agent"
        );
        assert_eq!(age(10_000, 20_000), "now");
    }
}
