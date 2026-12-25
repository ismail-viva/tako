//! Where a task stands and why, in words, for the Dashboard, the board and the task page alike:
//! its place among five ([`Place`]), its stages and delivery steps as strips ([`lines`]) and one
//! line on what happens or what it waits for ([`why`]). Pure, over takod's [`SummaryTask`].

use tako_proto::setup::{SummaryDelivery, SummaryStage, SummaryTask, SummaryTrack};

use crate::components::badge::status_label;
use crate::components::icon::{Glyph, path};

/// Where a task is: the board's columns, in the order tasks move.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Place {
    /// Written down, not to be started yet (the lifecycle states Inbox and Backlog).
    #[default]
    Backlog,
    /// Starts when there is room, or once what it waits for is done.
    Queued,
    /// Agents, or its delivery, work on it.
    Running,
    /// It stands still until you say something.
    NeedsYou,
    /// Finished.
    Done,
    /// Put away.
    Archived,
}

impl Place {
    /// The columns; Archived shows only when asked for.
    pub(crate) const ALL: [Self; 6] = [
        Self::Backlog,
        Self::Queued,
        Self::Running,
        Self::NeedsYou,
        Self::Done,
        Self::Archived,
    ];

    /// Its name.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Backlog => "Backlog",
            Self::Queued => "Queued",
            Self::Running => "Running",
            Self::NeedsYou => "Needs you",
            Self::Done => "Done",
            Self::Archived => "Archived",
        }
    }

    /// Its id, for elements.
    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::NeedsYou => "needs_you",
            Self::Done => "done",
            Self::Archived => "archived",
        }
    }

    /// The lifecycle state whose colour it takes.
    pub(crate) const fn state(self) -> &'static str {
        match self {
            Self::Backlog | Self::Archived => "archived",
            Self::Queued => "backlog",
            Self::Running => "in_progress",
            Self::NeedsYou => "awaiting_approval",
            Self::Done => "done",
        }
    }
}

/// The column a lifecycle state is in, for a task that asks nothing.
pub(crate) fn state_title(state: &str) -> &'static str {
    let t = SummaryTask {
        lifecycle: state.to_owned(),
        ..SummaryTask::default()
    };
    place(&t).label()
}

/// Whether what `kind` asks holds the whole task up: an agent's question or a permission stops
/// only that agent.
fn stops(kind: &str) -> bool {
    matches!(kind, "task" | "plan" | "problem" | "merge" | "work")
}

/// Whether anything goes on by itself: a stage that runs, or the delivery.
fn moving(t: &SummaryTask) -> bool {
    let stage = |s: &SummaryStage| s.state == "running";
    t.tracks
        .iter()
        .any(|k| k.status == "running" || k.stages.iter().any(stage))
        || t.delivery.as_ref().is_some_and(|d| d.status == "running")
}

/// Where `t` is.
pub(crate) fn place(t: &SummaryTask) -> Place {
    let asked = t.asks.as_deref();
    let asks = asked.is_some() || t.pending > 0 || t.needs_answer;
    match t.lifecycle.as_str() {
        "done" => Place::Done,
        "archived" => Place::Archived,
        _ if asked.is_some_and(stops) => Place::NeedsYou,
        "awaiting_approval" | "blocked" if moving(t) && !asks => Place::Running,
        "awaiting_approval" | "blocked" => Place::NeedsYou,
        "in_progress" if asks && !t.tracks.is_empty() && !moving(t) => Place::NeedsYou,
        "in_progress" => Place::Running,
        _ if asks => Place::NeedsYou,
        "ready" => Place::Queued,
        _ => Place::Backlog,
    }
}

/// The colour of a line on a card.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tone {
    /// As the rest.
    #[default]
    Quiet,
    /// Something goes on.
    Work,
    /// It waits for you.
    You,
    /// An agent asks.
    Ask,
    /// Something went wrong.
    Bad,
}

/// Why a task is where it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Why {
    /// Its icon; none with nothing to say.
    pub(crate) icon: Option<Glyph>,
    /// Its colour.
    pub(crate) tone: Tone,
    /// In words; empty when there is nothing to say.
    pub(crate) text: String,
}

impl Why {
    fn new(icon: Glyph, tone: Tone, text: impl Into<String>) -> Self {
        Self {
            icon: Some(icon),
            tone,
            text: text.into(),
        }
    }
}

/// The agent at work on `t`, or `An agent`.
fn someone(t: &SummaryTask) -> String {
    t.tracks
        .iter()
        .map(|k| k.agent.as_str())
        .find(|a| !a.is_empty())
        .unwrap_or("An agent")
        .to_owned()
}

/// `text` with its first letter large.
pub(crate) fn sentence(text: &str) -> String {
    let mut c = text.trim().chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

/// What a problem is, without the task's key: `SHOP-12 is stuck: build failed` is
/// `Build failed`.
pub(crate) fn problem(key: &str, title: &str) -> String {
    let rest = title.trim().strip_prefix(key).map(str::trim_start);
    let said = rest
        .and_then(|r| r.strip_prefix("is stuck"))
        .map(|r| r.trim_start_matches([':', ' ']));
    match said {
        Some("") => "It is stuck".to_owned(),
        Some(what) => sentence(what),
        None => sentence(title),
    }
}

/// What `t` asks you, in a few words.
pub(crate) fn asked(t: &SummaryTask) -> Why {
    let why = t.why.as_deref().unwrap_or_default();
    match t.asks.as_deref() {
        Some("task") => Why::new(path::EDIT, Tone::Work, "Review before it starts"),
        Some("plan") => Why::new(path::DOC, Tone::You, "Its plan waits for you"),
        Some("problem") => Why::new(path::ALERT, Tone::Bad, problem(&t.key, why)),
        Some("merge") => Why::new(path::MERGE, Tone::You, "Merge waits for you"),
        Some("work") => Why::new(path::INBOX, Tone::You, "Its work waits for you"),
        Some("clarification") => Why::new(
            path::QUESTION,
            Tone::Ask,
            format!("{} asks a question", someone(t)),
        ),
        Some("permission") => Why::new(
            path::SHIELD,
            Tone::Ask,
            format!("{} asks for permission", someone(t)),
        ),
        Some("blocker") => Why::new(path::ALERT, Tone::Bad, format!("{} is stuck", someone(t))),
        _ if t.lifecycle == "blocked" => Why::new(
            path::ALERT,
            Tone::Bad,
            if why.is_empty() {
                "It is stuck".to_owned()
            } else {
                sentence(why)
            },
        ),
        _ if t.needs_answer => Why::new(path::QUESTION, Tone::Ask, "Asks a question"),
        _ => Why::new(path::INBOX, Tone::You, "Waits for you"),
    }
}

/// How long ago, for a sentence: `just now`, `3h ago`.
fn ago(now: i64, at: i64) -> String {
    match crate::dashboard::model::age(now, at).as_str() {
        "now" => "just now".to_owned(),
        age => format!("{age} ago"),
    }
}

/// Why `t` is in its place; `next` when it is the first in its queue.
pub(crate) fn why(t: &SummaryTask, now: i64, next: bool) -> Why {
    let said = t.why.clone().unwrap_or_default();
    match place(t) {
        Place::NeedsYou => asked(t),
        Place::Queued if t.waiting => Why::new(
            path::LOCK,
            Tone::Quiet,
            if said.is_empty() {
                "Waits for a task".to_owned()
            } else {
                said
            },
        ),
        Place::Queued if next => Why::new(path::PLAY, Tone::Work, "Starts next"),
        Place::Queued => Why::new(path::CLOCK, Tone::Quiet, "Starts when there is room"),
        Place::Backlog if said.is_empty() => Why::default(),
        // A task it depends on says nothing before it is queued; its writer does.
        Place::Backlog if t.waiting => Why::new(path::LOCK, Tone::Quiet, said),
        Place::Backlog => Why::new(path::EDIT, Tone::Work, said),
        Place::Running if t.asks.is_some() || t.needs_answer => asked(t),
        Place::Running => {
            let text = match (&t.delivery, lines(t).iter().find(|l| !l.agent.is_empty())) {
                (Some(d), _) if !d.doing.is_empty() => d.doing.clone(),
                (Some(_), _) => "Delivering it".to_owned(),
                (None, Some(l)) => format!("{}, {}", l.at(), l.agent),
                (None, None) => "Starting".to_owned(),
            };
            Why::new(path::PLAY, Tone::Work, text)
        }
        Place::Done => {
            let when = ago(now, t.completed_at.unwrap_or(t.updated_at));
            let what = if t.delivery.is_some() {
                "Merged"
            } else {
                "Finished"
            };
            Why::new(path::CHECK, Tone::Quiet, format!("{what} {when}"))
        }
        Place::Archived => Why::new(
            path::ARCHIVE,
            Tone::Quiet,
            format!("Archived {}", ago(now, t.updated_at)),
        ),
    }
}

/// One strip: a workspace's stages, or the delivery's steps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Line {
    /// The workspace's short code; empty for the delivery of several.
    pub(crate) workspace: String,
    /// Its stages, and the delivery steps after them.
    pub(crate) steps: Vec<SummaryStage>,
    /// Who is at it now; empty when nobody is.
    pub(crate) agent: String,
    /// The agent's session.
    pub(crate) session: Option<String>,
    /// Since when it is where it is.
    pub(crate) since: Option<i64>,
    /// What happens, in words.
    pub(crate) doing: String,
}

impl Line {
    /// The step it is at: the one that failed, waits or runs, else the last one done.
    pub(crate) fn now(&self) -> Option<usize> {
        let find = |want: &str| self.steps.iter().position(|s| s.state == want);
        find("failed")
            .or_else(|| find("waiting"))
            .or_else(|| find("running"))
            .or_else(|| {
                self.steps
                    .iter()
                    .rposition(|s| matches!(s.state.as_str(), "done" | "skipped"))
            })
    }

    /// That step's name, or `Starting`.
    pub(crate) fn at(&self) -> String {
        self.now()
            .and_then(|i| self.steps.get(i))
            .map_or_else(|| "Starting".to_owned(), |s| s.name.clone())
    }
}

/// A track without its stages (a workflow that can't be read) shows the one it is on.
fn stages(k: &SummaryTrack) -> Vec<SummaryStage> {
    if !k.stages.is_empty() || k.stage.is_empty() {
        return k.stages.clone();
    }
    vec![SummaryStage {
        key: k.stage.clone(),
        name: status_label(&k.stage.replace('-', "_")),
        state: match k.status.as_str() {
            "blocked" | "failed" => "failed",
            "waiting" => "waiting",
            "done" => "done",
            _ => "running",
        }
        .to_owned(),
    }]
}

/// `t`'s strips: one for each workspace, with the delivery's steps after its stages. The
/// delivery of several workspaces is a line of its own.
pub(crate) fn lines(t: &SummaryTask) -> Vec<Line> {
    let mut out: Vec<Line> = t
        .tracks
        .iter()
        .map(|k| Line {
            workspace: k.workspace.clone(),
            steps: stages(k),
            agent: k.agent.clone(),
            session: k.session.clone(),
            since: k.since,
            doing: k.doing.clone(),
        })
        .collect();
    let Some(d) = t.delivery.as_ref().filter(|d| !d.steps.is_empty()) else {
        return out;
    };
    let SummaryDelivery {
        steps,
        since,
        doing,
        ..
    } = d.clone();
    match &mut out[..] {
        [one] => {
            one.steps.extend(steps);
            one.since = since;
            one.doing = doing;
        }
        _ => out.push(Line {
            steps,
            since,
            doing,
            ..Line::default()
        }),
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn stage(name: &str, state: &str) -> SummaryStage {
        SummaryStage {
            key: name.to_lowercase(),
            name: name.into(),
            state: state.into(),
        }
    }

    fn task(lifecycle: &str, asks: Option<&str>) -> SummaryTask {
        SummaryTask {
            key: "SHOP-12".into(),
            lifecycle: lifecycle.into(),
            asks: asks.map(str::to_owned),
            pending: u32::from(asks.is_some()),
            ..SummaryTask::default()
        }
    }

    /// Developer at Build in `be`.
    fn building() -> SummaryTrack {
        SummaryTrack {
            workspace: "be".into(),
            status: "running".into(),
            stage: "build".into(),
            stages: vec![stage("Analyze", "done"), stage("Build", "running")],
            agent: "Developer".into(),
            session: Some("s1".into()),
            since: Some(1),
            doing: "Editing a.rs".into(),
            ..SummaryTrack::default()
        }
    }

    #[test]
    fn a_task_is_in_one_of_five_places() {
        for (lifecycle, asks, want) in [
            ("inbox", None, Place::Backlog),
            ("backlog", None, Place::Backlog),
            ("inbox", Some("task"), Place::NeedsYou),
            ("ready", None, Place::Queued),
            ("in_progress", None, Place::Running),
            ("in_progress", Some("plan"), Place::NeedsYou),
            ("in_progress", Some("clarification"), Place::Running),
            ("awaiting_approval", Some("merge"), Place::NeedsYou),
            ("awaiting_approval", None, Place::NeedsYou),
            ("blocked", Some("problem"), Place::NeedsYou),
            ("blocked", None, Place::NeedsYou),
            ("done", None, Place::Done),
            ("archived", None, Place::Archived),
        ] {
            assert_eq!(place(&task(lifecycle, asks)), want, "{lifecycle} {asks:?}");
        }
        // A question stops the task once nobody works on it.
        let mut t = task("in_progress", Some("clarification"));
        t.tracks = vec![building()];
        assert_eq!(place(&t), Place::Running);
        t.tracks[0].status = "waiting".into();
        t.tracks[0].stages[1].state = "waiting".into();
        assert_eq!(place(&t), Place::NeedsYou);
        // The merge goes on once you said yes.
        let mut t = task("awaiting_approval", None);
        t.delivery = Some(SummaryDelivery {
            status: "running".into(),
            ..SummaryDelivery::default()
        });
        assert_eq!(place(&t), Place::Running);
        let mut t = task("backlog", None);
        t.needs_answer = true;
        assert_eq!(place(&t), Place::NeedsYou);
    }

    #[test]
    fn every_place_says_why() {
        let said = |t: &SummaryTask, next| why(t, 4 * 3_600_000, next).text;
        let mut t = task("blocked", Some("problem"));
        t.why = Some("SHOP-12 is stuck: build failed".into());
        assert_eq!(said(&t, false), "Build failed");
        assert_eq!(why(&t, 0, false).tone, Tone::Bad);
        t.asks = None;
        t.why = Some("no agent is free".into());
        assert_eq!(said(&t, false), "No agent is free");
        assert_eq!(
            said(&task("inbox", Some("task")), false),
            "Review before it starts"
        );
        assert_eq!(said(&task("ready", None), true), "Starts next");
        assert_eq!(
            said(&task("ready", None), false),
            "Starts when there is room"
        );
        let mut t = task("ready", None);
        (t.waiting, t.why) = (true, Some("Waits for SHOP-16".into()));
        assert_eq!(said(&t, true), "Waits for SHOP-16");
        let mut t = task("backlog", None);
        assert_eq!(said(&t, false), "");
        t.why = Some("Lead is writing it".into());
        assert_eq!(said(&t, false), "Lead is writing it");
        let mut t = task("in_progress", None);
        assert_eq!(said(&t, false), "Starting");
        t.tracks = vec![building()];
        assert_eq!(said(&t, false), "Build, Developer");
        t.asks = Some("permission".into());
        assert_eq!(said(&t, false), "Developer asks for permission");
        let mut t = task("done", None);
        t.completed_at = Some(3_600_000);
        assert_eq!(said(&t, false), "Finished 3h ago");
        t.delivery = Some(SummaryDelivery::default());
        assert_eq!(said(&t, false), "Merged 3h ago");
    }

    #[test]
    fn the_delivery_follows_the_stages() {
        let mut t = task("awaiting_approval", Some("merge"));
        let mut done = building();
        done.stages[1].state = "done".into();
        t.tracks = vec![done.clone()];
        assert_eq!(lines(&t)[0].at(), "Build");
        t.delivery = Some(SummaryDelivery {
            status: "awaiting_approval".into(),
            since: Some(9),
            steps: vec![stage("Trial merge", "done"), stage("Your OK", "waiting")],
            doing: "Waiting for your OK".into(),
        });
        let one = lines(&t);
        assert_eq!(one.len(), 1);
        assert_eq!((one[0].steps.len(), one[0].now()), (4, Some(3)));
        assert_eq!((one[0].since, one[0].at()), (Some(9), "Your OK".into()));
        // Several workspaces are delivered together, on a line of its own.
        t.tracks.push(done);
        let all = lines(&t);
        assert_eq!(all.len(), 3);
        assert!(all[2].workspace.is_empty() && all[2].steps.len() == 2);
        // A track takod sent no stages for shows the one it is on.
        t.tracks[0].stages.clear();
        assert_eq!(lines(&t)[0].at(), "Build");
    }
}
