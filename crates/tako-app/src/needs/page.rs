//! What the Needs you page shows, worked out without a window: what waits, in what words and with
//! which buttons, what a merge brings, what you decided, and how the page is laid out at each
//! size.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tako_proto::approval::{ApprovalRow, MergeFound};
use tako_proto::detail::{Detail, DetailFile};
use tako_proto::setup::{SummaryApproval, SummaryTask};

use super::model::Act;
use crate::components::icon::{Glyph, path};
use crate::dashboard::model::day;
use crate::detail::model::Checklist;

/// A request that waited this long shows its time in the warning colour, as on the Dashboard.
const LATE: i64 = 3_600_000;

/// The lines of a permission prompt's screen a card shows above and below the question.
const ABOVE: usize = 3;
const BELOW: usize = 2;

/// The most decided requests the page lists.
const DECIDED_SHOWN: usize = 200;

/// A filter of the list: what asks alike is answered alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    /// Stuck tasks and agents.
    Problems,
    /// What agents ask, permissions too.
    Questions,
    /// Finished work to merge.
    Merges,
    /// Plans, and stages of a workflow that you approve.
    Plans,
    /// Written tasks that haven't started.
    Tasks,
}

impl Section {
    /// Every filter, in the order they show.
    pub(crate) const ALL: [Self; 5] = [
        Self::Problems,
        Self::Questions,
        Self::Merges,
        Self::Plans,
        Self::Tasks,
    ];

    /// The filter an approval type goes with.
    #[must_use]
    pub(crate) fn of(kind: &str) -> Self {
        match kind {
            "problem" | "blocker" => Self::Problems,
            "clarification" | "permission" => Self::Questions,
            "merge" => Self::Merges,
            "task" => Self::Tasks,
            _ => Self::Plans,
        }
    }

    /// Its label.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Problems => "Problems",
            Self::Questions => "Questions",
            Self::Merges => "Merges",
            Self::Plans => "Plans",
            Self::Tasks => "Tasks to review",
        }
    }
}

/// A status' colour, taken from the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    /// Success.
    Good,
    /// Waits for you, or needs another look.
    Waits,
    /// Blocked, failed or refused.
    Bad,
    /// Only says how it is.
    Info,
    /// Nothing came of it.
    Quiet,
}

/// Something that waits for you.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// The approval's id.
    pub(crate) id: String,
    /// The filter it goes with.
    pub(crate) section: Section,
    /// The approval.
    pub(crate) row: ApprovalRow,
    /// One line in words.
    pub(crate) title: String,
    /// The agent that asked; none when Tako did.
    pub(crate) who: Option<String>,
    /// The task's key.
    pub(crate) task: Option<String>,
    /// The task's title, when it is known.
    pub(crate) task_title: String,
    /// What the card says after the task's key.
    pub(crate) about: String,
    /// The terminal lines a permission is about.
    pub(crate) screen: Option<String>,
    /// The task's priority is the highest.
    pub(crate) urgent: bool,
    /// Since when it waits, Unix ms.
    pub(crate) at: i64,
}

impl Item {
    /// The approval's type.
    #[must_use]
    pub(crate) fn kind(&self) -> &str {
        &self.row.approval_type
    }

    /// Whether it has waited long.
    #[must_use]
    pub(crate) fn late(&self, now: i64) -> bool {
        now - self.at >= LATE
    }
}

/// `row`'s title with the asking session's handle shortened to the agent's name:
/// `developer@SHOP-5.fe asks: …` is `Developer asks: …`. A merge names its branch and a written
/// task its title.
fn title(row: &ApprovalRow, name: &dyn Fn(&str) -> String) -> String {
    let title = row.task_title.as_deref().unwrap_or_default();
    match (row.approval_type.as_str(), &row.task) {
        ("merge", Some(key)) => {
            if let Some(into) = into(row) {
                return format!("Merge {key} into {into}?");
            }
        }
        ("task", _) if !title.is_empty() => return format!("Start “{title}”?"),
        _ => {}
    }
    row.session
        .as_deref()
        .and_then(|s| Some((s, row.title.strip_prefix(s)?)))
        .filter(|(_, rest)| rest.starts_with(' '))
        .map_or_else(
            || row.title.clone(),
            |(s, rest)| format!("{}{rest}", name(s)),
        )
}

/// The branch a merge goes into, when all its workspaces have the same one.
fn into(row: &ApprovalRow) -> Option<&str> {
    let first = row.merges.first()?.into.as_str();
    let same = !first.is_empty() && row.merges.iter().all(|m| m.into == first);
    same.then_some(first)
}

/// `1 step`, `4 steps`.
pub(crate) fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The numbered steps, or else the list's items, of a written plan.
fn steps(plan: &str) -> usize {
    let numbered = plan.lines().filter(|l| is_choice(l)).count();
    if numbered > 0 {
        return numbered;
    }
    plan.lines()
        .filter(|l| l.starts_with("- ") || l.starts_with("* "))
        .count()
}

/// What the card says after the task's key, by what waits.
fn about(row: &ApprovalRow, task: Option<&SummaryTask>, who: Option<&str>, cli: &str) -> String {
    let title = || {
        row.task_title
            .clone()
            .or_else(|| task.map(|t| t.title.clone()))
            .unwrap_or_default()
    };
    match row.approval_type.as_str() {
        "clarification" => match who {
            Some(who) => format!("{who} waits"),
            None => title(),
        },
        "permission" if !cli.is_empty() => format!("{cli} asks"),
        "permission" => title(),
        "plan" => {
            let by = task.and_then(|t| t.agents.first());
            let steps = steps(row.body.as_deref().unwrap_or_default());
            match (steps, by) {
                (0, _) => title(),
                (n, Some(by)) => format!("{}, by {by}", count(n, "step")),
                (n, None) => count(n, "step"),
            }
        }
        "task" => match task {
            Some(t) if t.needs_answer => "It has questions for you first".to_owned(),
            Some(SummaryTask {
                source: Some(from), ..
            }) => format!("Imported from {from}, so you review it first"),
            _ => "Written, and ready to start".to_owned(),
        },
        _ => title(),
    }
}

/// Whether a line of a prompt is one of its choices (`❯ 1. Yes`) and not what it asks about.
fn is_choice(line: &str) -> bool {
    let line = line.trim_start_matches(['❯', '›', '>', '●', '○', ' ']);
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    digits > 0 && line[digits..].starts_with(['.', ')'])
}

/// The lines around the question of a permission prompt, without its choices: the command or the
/// change it asks about. CLIs put it above the question or right under it.
fn asked_about(row: &ApprovalRow) -> Option<String> {
    let body = row.body.as_deref()?;
    // A CLI may draw a box around it.
    let lines: Vec<&str> = body
        .lines()
        .map(|l| {
            l.trim_end_matches(['│', '┃', ' '])
                .trim_start_matches(['│', '┃'])
        })
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect();
    let question = row.title.split_once(" asks: ").map(|(_, q)| q.trim());
    let at = question
        .filter(|q| !q.is_empty())
        .and_then(|q| lines.iter().rposition(|l| l.contains(q)));
    let shown: Vec<&str> = match at {
        Some(at) => {
            let above = &lines[at.saturating_sub(ABOVE)..at];
            let below = lines[at + 1..]
                .iter()
                .take_while(|l| !is_choice(l))
                .take(BELOW);
            above.iter().chain(below).copied().collect()
        }
        None => {
            let said: Vec<&str> = lines.iter().filter(|l| !is_choice(l)).copied().collect();
            said[said.len().saturating_sub(ABOVE + BELOW)..].to_vec()
        }
    };
    (!shown.is_empty()).then(|| shown.join("\n"))
}

/// Everything that waits for you, the longest wait first.
///
/// `asked` says who asked, `name` is the agent behind a session's handle and `cli` the CLI it
/// runs on.
#[must_use]
pub(crate) fn items(
    rows: &[&ApprovalRow],
    tasks: &[SummaryTask],
    asked: &[SummaryApproval],
    name: &dyn Fn(&str) -> String,
    cli: &dyn Fn(&str) -> String,
) -> Vec<Item> {
    let mut out: Vec<Item> = rows
        .iter()
        .map(|r| {
            let key = r.task.as_deref();
            let task = tasks.iter().find(|t| Some(t.key.as_str()) == key);
            let who = match asked.iter().find(|a| a.id == r.id) {
                Some(a) => a.from.clone(),
                None => r.session.as_deref().map(name),
            };
            let title = title(r, name);
            let runs = r.session.as_deref().map(cli).unwrap_or_default();
            Item {
                id: r.id.clone(),
                section: Section::of(&r.approval_type),
                about: about(r, task, who.as_deref(), &runs),
                who,
                task: r.task.clone(),
                task_title: r
                    .task_title
                    .clone()
                    .or_else(|| task.map(|t| t.title.clone()))
                    .unwrap_or_default(),
                screen: (r.approval_type == "permission")
                    .then(|| asked_about(r))
                    .flatten()
                    .filter(|s| !title.contains(s.trim())),
                title,
                urgent: task.is_some_and(|t| t.priority == 0),
                at: r.created_at,
                row: (*r).clone(),
            }
        })
        .collect();
    out.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    out
}

/// How long `ms` is in words: `48 minutes`, `2 days`.
fn long(ms: i64) -> String {
    let n = |v: i64, what: &str| count(usize::try_from(v).unwrap_or(0), what);
    match ms / 60_000 {
        ..1 => "less than a minute".to_owned(),
        m @ 1..60 => n(m, "minute"),
        m @ 60..1440 => n(m / 60, "hour"),
        m => n(m / 1440, "day"),
    }
}

/// The header's words: how many wait, and how long the oldest has. `now` is 0 until it is read.
#[must_use]
pub(crate) fn summary(items: &[Item], now: i64) -> String {
    let Some(oldest) = items.iter().map(|i| i.at).min() else {
        return "All caught up".to_owned();
    };
    let waiting = format!("{} waiting", items.len());
    match (now, items.len()) {
        (..=0, _) => waiting,
        (_, 1) => format!("{waiting} for {}", long(now - oldest)),
        _ => format!("{waiting}, the oldest for {}", long(now - oldest)),
    }
}

/// What each answer to `row` does, in Markdown, for the details' foot.
#[must_use]
pub(crate) fn next(row: &ApprovalRow, who: &str) -> String {
    match row.approval_type.as_str() {
        "problem" => "**Try again** starts it where it stopped. **Send back** gives your note to \
                      the developer, who starts again from Build. **Cancel task** ends it; its \
                      branches stay."
            .to_owned(),
        "merge" => format!(
            "**Merge** moves {} and finishes the task. **Ask for changes** sends your note to \
             the developer, who starts again from Build. **Reject** archives the task and \
             merges nothing.",
            into(row).unwrap_or("each branch")
        ),
        "plan" => "**Approve plan** starts the build. **Ask for changes** has the plan written \
                   again with your note."
            .to_owned(),
        "task" => "**Start** queues it, and it runs when an agent is free. **Ask for changes** \
                   has the Writer write it again with your note."
            .to_owned(),
        "clarification" => format!("Your answer is sent to {who}, who carries on."),
        "permission" => {
            "The session is paused. Your answer is typed into it and it runs again.".to_owned()
        }
        "blocker" => format!(
            "**Send guidance** goes to {who}'s session. **Acknowledge** says you saw it, without \
             an answer."
        ),
        "work" => "**Approve** passes the stage and work goes on. **Ask for changes** and \
                   **Reject** fail it, and the workflow decides what follows."
            .to_owned(),
        _ => String::new(),
    }
}

/// The start of why a task is stuck, for its card: three lines, or as much as fits in them.
#[must_use]
pub(crate) fn opening(body: &str) -> &str {
    const LINES: usize = 3;
    const MOST: usize = 280;
    let body = body.trim();
    let end = body
        .match_indices('\n')
        .nth(LINES - 1)
        .map_or(body.len(), |(i, _)| i);
    let end = body
        .char_indices()
        .nth(MOST)
        .map_or(end, |(i, _)| i.min(end));
    body[..end].trim_end()
}

/// Under a merge's title: that it was tried, and why it asks again when it does.
#[must_use]
pub(crate) fn tried(row: &ApprovalRow) -> String {
    let body = row.body.as_deref().unwrap_or_default().trim();
    let mut lines = body.lines();
    match lines.next() {
        // takod's body has a line per workspace, and one before them when it asks again.
        Some(again) if !row.merges.is_empty() && lines.count() >= row.merges.len() => {
            again.to_owned()
        }
        Some(_) if row.merges.is_empty() => body.to_owned(),
        _ => "Tako tried the merge on a copy first. Your branch hasn’t moved.".to_owned(),
    }
}

/// One line of what a merge brings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fact {
    /// How it stands.
    pub(crate) tone: Tone,
    /// Its icon.
    pub(crate) icon: Glyph,
    /// What was found.
    pub(crate) what: String,
    /// More about it, at the right.
    pub(crate) more: String,
    /// Lines added and removed, in place of `more`.
    pub(crate) lines: Option<(u32, u32)>,
}

/// `1m 32s`.
fn took(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s}s"),
        (m, 0) => format!("{m}m"),
        (m, s) => format!("{m}m {s}s"),
    }
}

/// What you approve with the merge of one workspace.
#[must_use]
pub(crate) fn approving(m: &MergeFound) -> Vec<Fact> {
    let fact = |tone, icon, what: String, more: String| Fact {
        tone,
        icon,
        what,
        more,
        lines: None,
    };
    let commit = m.commit.get(..7).unwrap_or(&m.commit);
    let clean = match (commit, m.into.as_str()) {
        ("", into) => format!("into {into}"),
        (commit, "") => commit.to_owned(),
        (commit, into) => format!("{commit} into {into}"),
    };
    vec![
        fact(Tone::Good, path::CHECK, "Merges cleanly".into(), clean),
        match &m.check {
            Some(cmd) => fact(
                Tone::Good,
                path::CHECK,
                format!("{cmd} passed"),
                took(m.seconds),
            ),
            None => fact(
                Tone::Quiet,
                path::MINUS,
                "No check runs".into(),
                "nothing was run to check it".into(),
            ),
        },
        Fact {
            lines: Some((m.added, m.removed)),
            ..fact(
                Tone::Info,
                path::COMMIT,
                format!(
                    "{}, {}",
                    count(m.commits as usize, "commit"),
                    count(m.files as usize, "file")
                ),
                String::new(),
            )
        },
    ]
}

/// How many of the task's acceptance criteria are met; none when it has none.
#[must_use]
pub(crate) fn criteria(list: &Checklist) -> Option<Fact> {
    let (n, met) = (list.ticks.len(), list.met());
    let fact = |tone, icon, what: String, more: &str| {
        Some(Fact {
            tone,
            icon,
            what,
            more: more.to_owned(),
            lines: None,
        })
    };
    let ticked = format!("{met} of {n} criteria met");
    let unticked = "nobody ticked them off";
    match n {
        0 => None,
        1 if !list.marked => fact(Tone::Quiet, path::MINUS, "1 criterion".into(), unticked),
        _ if !list.marked => fact(Tone::Quiet, path::MINUS, format!("{n} criteria"), unticked),
        _ if list.all_met() => fact(Tone::Good, path::CHECK, ticked, ""),
        _ => fact(Tone::Waits, path::ALERT, ticked, ""),
    }
}

/// The names of the agents whose stage is stuck, in the task's newest run.
#[must_use]
pub(crate) fn stuck_agents(d: &Detail) -> Vec<&str> {
    let tracks = d.runs.first().map_or(&[][..], |r| &r.tracks);
    tracks
        .iter()
        .filter(|k| k.status == "blocked")
        .filter_map(|k| {
            k.attempts
                .iter()
                .filter(|a| Some(&a.stage_key) == k.current_stage_key.as_ref())
                .max_by_key(|a| (a.started_at, a.attempt))
        })
        .filter_map(|a| a.agent.as_deref())
        .collect()
}

/// The files the task's commits change, each once with its lines added up, by workspace.
#[must_use]
pub(crate) fn files(d: &Detail) -> Vec<DetailFile> {
    let mut out: Vec<DetailFile> = Vec::new();
    for w in &d.workspaces {
        let from = out.len();
        // Oldest first, so that a file made and then changed is a new one.
        for c in w.commits.iter().rev().filter(|c| c.dropped_at.is_none()) {
            for f in &c.files {
                let add = |a: Option<u32>, b: Option<u32>| match (a, b) {
                    (None, None) => None,
                    (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
                };
                match out[from..].iter_mut().find(|o| o.path == f.path) {
                    Some(o) => {
                        o.added = add(o.added, f.added);
                        o.removed = add(o.removed, f.removed);
                        if o.kind != "added" || f.kind == "deleted" {
                            o.kind.clone_from(&f.kind);
                        }
                    }
                    None => out.push(f.clone()),
                }
            }
        }
    }
    out
}

/// The status, colour and icon of a decision (`Approved`, `Denied`).
#[must_use]
pub(crate) fn outcome(row: &ApprovalRow) -> (&'static str, Tone, Glyph) {
    let permission = row.approval_type == "permission";
    match row.status.as_str() {
        "approved" if permission => ("Allowed once", Tone::Good, path::CHECK),
        "approved" if row.approval_type == "problem" => ("Tried again", Tone::Good, path::REFRESH),
        "approved" if row.approval_type == "task" => ("Started", Tone::Good, path::CHECK),
        "changes_requested" if row.approval_type == "problem" => {
            ("Sent back", Tone::Waits, path::PENCIL)
        }
        "rejected" if row.approval_type == "problem" => ("Cancelled", Tone::Bad, path::CLOSE),
        "approved" => ("Approved", Tone::Good, path::CHECK),
        "changes_requested" => ("Changes requested", Tone::Waits, path::PENCIL),
        "rejected" if permission => ("Denied", Tone::Bad, path::CLOSE),
        "rejected" => ("Rejected", Tone::Bad, path::CLOSE),
        // You typed it into the session itself.
        "answered" if permission => ("Answered in the terminal", Tone::Good, path::SESSIONS),
        "answered" => ("Answer sent", Tone::Good, path::CHECK),
        "acknowledged" => ("Acknowledged", Tone::Good, path::CHECK),
        "cancelled" => ("Withdrawn", Tone::Quiet, path::CLOSE),
        "stale" => ("Expired", Tone::Quiet, path::TIMER),
        _ => ("Decided", Tone::Quiet, path::CHECK),
    }
}

/// A decided request as one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Done {
    /// The approval.
    pub(crate) row: ApprovalRow,
    /// Its title, and what you wrote.
    pub(crate) title: String,
    /// The time of day it was decided.
    pub(crate) when: String,
}

/// `row` as a line of the decided list.
#[must_use]
pub(crate) fn done(row: &ApprovalRow, name: &dyn Fn(&str) -> String, tz: &TimeZone) -> Done {
    let wrote = match row.approval_type.as_str() {
        // Its answer is Tako's own words.
        "permission" => row.decision_note.as_deref(),
        _ => row.answer.as_deref().or(row.decision_note.as_deref()),
    };
    let mut title = title(row, name);
    if let Some(text) = wrote.map(str::trim).filter(|t| !t.is_empty()) {
        title.push_str(&format!("  ·  “{text}”"));
    }
    let when = row
        .decided_at
        .and_then(|at| Timestamp::from_millisecond(at).ok())
        .map(|at| at.to_zoned(tz.clone()).strftime("%H:%M").to_string())
        .unwrap_or_default();
    Done {
        row: row.clone(),
        title,
        when,
    }
}

/// The newest decided requests under the day they were decided on.
#[must_use]
pub(crate) fn decided(
    rows: &[ApprovalRow],
    project: Option<&str>,
    now: i64,
    name: &dyn Fn(&str) -> String,
    tz: &TimeZone,
) -> Vec<(String, Vec<Done>)> {
    let mut rows: Vec<&ApprovalRow> = rows
        .iter()
        .filter(|r| r.status != "pending" && project.is_none_or(|p| r.project_id == p))
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse((r.decided_at, r.created_at)));
    let mut out: Vec<(String, Vec<Done>)> = Vec::new();
    for r in rows.into_iter().take(DECIDED_SHOWN) {
        let on = r.decided_at.and_then(|at| day(at, tz));
        let ago = on
            .zip(day(now, tz))
            .map(|(on, today)| (today - on).get_days());
        let head = match (ago, on) {
            (Some(..=0), _) => "Decided today".to_owned(),
            (Some(1), _) => "Yesterday".to_owned(),
            (_, Some(on)) => on.strftime("%B %-d, %Y").to_string(),
            _ => "Earlier".to_owned(),
        };
        let line = done(r, name, tz);
        match out.last_mut() {
            Some((last, lines)) if *last == head => lines.push(line),
            _ => out.push((head, vec![line])),
        }
    }
    out
}

/// What a button on a card does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Press {
    /// Decides it.
    Decide(Act),
    /// Sends this suggested answer.
    Option(String),
    /// Opens its note to write in.
    Write,
    /// Picks another agent for a stuck task.
    Agent,
    /// Opens the written task's setup.
    Edit,
}

/// A button on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CardButton {
    /// Its label.
    pub(crate) label: String,
    /// What it does.
    pub(crate) press: Press,
    /// The command whose keys do the same.
    pub(crate) command: String,
    /// It ends or throws away the task's work.
    pub(crate) danger: bool,
}

/// The command that `act` is on this screen.
#[must_use]
pub(crate) fn command(act: Act) -> &'static str {
    match act {
        Act::Approve => "approval.approve@approval",
        Act::Changes => "approval.request_changes@approval",
        Act::Reject => "approval.deny@approval",
    }
}

/// The buttons on `item`'s card, the first being what it most likely needs.
#[must_use]
pub(crate) fn presses(item: &Item) -> Vec<CardButton> {
    let kind = item.kind();
    let b = super::model::buttons(kind);
    let button = |label: &str, press: Press, command: &str| CardButton {
        label: label.to_owned(),
        press,
        command: command.to_owned(),
        danger: false,
    };
    let act = |label: &str, act: Act| CardButton {
        danger: act == Act::Reject && !matches!(kind, "permission" | "task"),
        ..button(label, Press::Decide(act), command(act))
    };
    let write = |label: &str| button(label, Press::Write, "approval.note@approval");
    let approve = act(b.primary, Act::Approve);
    let changes = b.secondary.map(|l| act(l, Act::Changes));
    let reject = b.reject.map(|l| act(l, Act::Reject));
    match kind {
        "clarification" => item
            .row
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let command = format!("approval.pick_option:{}@approval", i + 1);
                button(o, Press::Option(o.clone()), &command)
            })
            .chain([write("Write an answer")])
            .collect(),
        "blocker" => std::iter::once(write("Reply")).chain(changes).collect(),
        "problem" => {
            let other = button("Other agent", Press::Agent, "approval.other_agent@approval");
            [Some(approve), changes, Some(other), reject]
                .into_iter()
                .flatten()
                .collect()
        }
        "task" => {
            let edit = button("Edit", Press::Edit, "approval.edit@approval");
            [Some(approve), Some(edit), reject]
                .into_iter()
                .flatten()
                .collect()
        }
        _ => [Some(approve), changes, reject]
            .into_iter()
            .flatten()
            .collect(),
    }
}

/// How the page is laid out in a window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Layout {
    /// A phone's width: the sidebar opens over the page and the controls are taller.
    pub(crate) phone: bool,
    /// The list or the details, one at a time.
    pub(crate) one: bool,
    /// Too low for a list between a fixed head and foot: all of it scrolls.
    pub(crate) short: bool,
    /// Two columns of cards.
    pub(crate) two: bool,
    /// A card puts its status under its title.
    pub(crate) tight: bool,
    /// The filters stand beside the title; else under it.
    pub(crate) wide: bool,
    /// The details' width beside the list.
    pub(crate) panel: f32,
    /// The room left and right.
    pub(crate) gutter: f32,
}

/// Under this the sidebar opens over the page.
pub(crate) const PHONE: f32 = 600.0;
/// Under this the list and the details take turns.
const ONE_PANE: f32 = 860.0;
/// Under this a full sidebar shows its icons only.
pub(crate) const FULL_SIDEBAR: f32 = 1180.0;
/// From this on there is room for two columns of cards.
const TWO_COLUMNS: f32 = 1900.0;

impl Layout {
    /// The layout of a `width` by `height` window whose sidebar takes `side`.
    #[must_use]
    pub(crate) fn of(width: f32, height: f32, side: f32) -> Self {
        let phone = width < PHONE;
        let one = width < ONE_PANE;
        let two = width >= TWO_COLUMNS;
        let panel = if two {
            620.0
        } else if width >= FULL_SIDEBAR {
            (width * 0.34).round().clamp(380.0, 480.0)
        } else {
            360.0
        };
        let page = width - if phone { 0.0 } else { side };
        let list = (page - if one { 0.0 } else { panel }) / if two { 2.0 } else { 1.0 };
        Self {
            phone,
            one,
            short: one && height < 560.0,
            two,
            tight: list < 580.0,
            wide: page >= 1060.0,
            panel,
            gutter: if phone {
                14.0
            } else if one {
                18.0
            } else {
                24.0
            },
        }
    }

    /// The height of buttons and other controls; none for their usual one.
    #[must_use]
    pub(crate) fn control(self) -> Option<f32> {
        self.phone.then_some(44.0)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_proto::detail::DetailCommit;

    use super::super::model::tests::row;
    use super::*;

    fn name(handle: &str) -> String {
        match handle.split('@').next() {
            Some("nova") => "Nova".into(),
            other => other.unwrap_or_default().to_owned(),
        }
    }

    fn task(key: &str, lifecycle: &str, priority: u32) -> SummaryTask {
        SummaryTask {
            id: format!("t-{key}"),
            project_id: "p1".into(),
            key: key.into(),
            title: format!("Title of {key}"),
            lifecycle: lifecycle.into(),
            priority,
            agents: vec!["Nova".into()],
            ..SummaryTask::default()
        }
    }

    fn on(mut r: ApprovalRow, key: &str) -> ApprovalRow {
        r.task = Some(key.into());
        r.task_title = Some(format!("Title of {key}"));
        r
    }

    fn list(rows: &[ApprovalRow], tasks: &[SummaryTask], asked: &[SummaryApproval]) -> Vec<Item> {
        let refs: Vec<&ApprovalRow> = rows.iter().collect();
        items(&refs, tasks, asked, &name, &|_| "Claude Code".to_owned())
    }

    #[test]
    fn the_longest_wait_comes_first_whatever_it_asks() {
        const M: i64 = 60_000;
        let mut rows = vec![
            on(row("t", "task", 5 * M), "SHOP-5"),
            on(row("m", "merge", 2 * M), "SHOP-1"),
            on(row("p", "problem", M), "SHOP-2"),
            on(row("q", "clarification", 4 * M), "SHOP-4"),
            on(row("l", "plan", 3 * M), "SHOP-3"),
            on(row("a", "permission", 6 * M), "SHOP-4"),
        ];
        rows[1].merges = vec![MergeFound {
            into: "main".into(),
            ..MergeFound::default()
        }];
        rows[4].body = Some("1. Add a cookie\n2. Read it\n\nThen done.".into());
        let mut outside = task("SHOP-5", "inbox", 2);
        outside.source = Some("GitHub".into());
        let tasks = [
            // A blocked task has its problem; the task itself is no row.
            task("SHOP-2", "blocked", 0),
            task("SHOP-3", "in_progress", 2),
            outside,
            task("SHOP-9", "blocked", 1),
        ];
        let list = list(&rows, &tasks, &[]);
        let shown: Vec<_> = list
            .iter()
            .map(|i| (i.id.as_str(), i.title.as_str(), i.about.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("p", "problem p", "Title of SHOP-2"),
                ("m", "Merge SHOP-1 into main?", "Title of SHOP-1"),
                ("l", "plan l", "2 steps, by Nova"),
                ("q", "clarification q", "Nova waits"),
                (
                    "t",
                    "Start “Title of SHOP-5”?",
                    "Imported from GitHub, so you review it first"
                ),
                ("a", "permission a", "Claude Code asks"),
            ]
        );
        assert!(list[0].urgent && !list[1].urgent);
        let of: Vec<_> = Section::ALL
            .map(|s| list.iter().filter(|i| i.section == s).count())
            .into();
        assert_eq!(of, [1, 2, 1, 1, 1]);
        assert_eq!(
            summary(&list, 49 * M),
            "6 waiting, the oldest for 48 minutes"
        );
        assert_eq!(summary(&list, 0), "6 waiting", "the clock isn't read yet");
        assert_eq!(summary(&list[..1], 121 * M), "1 waiting for 2 hours");
        assert_eq!(summary(&[], 5), "All caught up");
        assert!(list[0].late(M + LATE) && !list[0].late(LATE));
    }

    #[test]
    fn tako_asks_where_no_agent_did() {
        let mut r = row("b", "blocker", 1);
        r.title = "nova@SHOP-1 hasn't started Build on SHOP-1".into();
        let asked = |from: Option<&str>| SummaryApproval {
            id: "b".into(),
            from: from.map(Into::into),
            ..SummaryApproval::default()
        };
        let one = |a: &[SummaryApproval]| list(std::slice::from_ref(&r), &[], a).remove(0);
        assert_eq!(one(&[asked(None)]).who, None, "Tako's own");
        assert_eq!(one(&[asked(Some("Nova"))]).who.as_deref(), Some("Nova"));
        assert_eq!(one(&[]).who.as_deref(), Some("Nova"), "not read yet");
        assert_eq!(one(&[]).title, "Nova hasn't started Build on SHOP-1");
        r.title = "nova@SHOP-12 is elsewhere".into();
        assert_eq!(title(&r, &name), "nova@SHOP-12 is elsewhere");
    }

    #[test]
    fn a_merge_says_what_it_brings() {
        let mut m = MergeFound {
            workspace: "Shop API".into(),
            into: "main".into(),
            commit: "7e19c04aaaaaaaa".into(),
            check: Some("cargo test".into()),
            seconds: 92,
            commits: 3,
            files: 1,
            added: 182,
            removed: 24,
        };
        let said = |m: &MergeFound| -> Vec<String> {
            approving(m)
                .iter()
                .map(|f| format!("{}|{}", f.what, f.more))
                .collect()
        };
        assert_eq!(
            said(&m),
            [
                "Merges cleanly|7e19c04 into main",
                "cargo test passed|1m 32s",
                "3 commits, 1 file|"
            ]
        );
        assert_eq!(approving(&m)[2].lines, Some((182, 24)));
        m.check = None;
        assert_eq!(said(&m)[1], "No check runs|nothing was run to check it");
        assert_eq!(approving(&m)[1].tone, Tone::Quiet, "not a tick");

        let of = |text: &str| criteria(&Checklist::parse(Some(text)));
        let met = of("- [x] a\n- [x] b").unwrap();
        assert_eq!(
            (met.what.as_str(), met.tone),
            ("2 of 2 criteria met", Tone::Good)
        );
        let some = of("- [x] a\n- [ ] b").unwrap();
        assert_eq!(
            (some.what.as_str(), some.tone),
            ("1 of 2 criteria met", Tone::Waits)
        );
        assert_eq!(of("- a\n- b").unwrap().what, "2 criteria", "nobody ticked");
        assert_eq!(of(""), None);

        let mut r = row("m", "merge", 1);
        r.merges = vec![m.clone()];
        r.body = Some("Shop API at 7e19c04 merges cleanly".into());
        assert!(tried(&r).starts_with("Tako tried the merge"));
        r.body = Some("Shop API got new commits since\nShop API merges cleanly".into());
        assert_eq!(tried(&r), "Shop API got new commits since");
    }

    #[test]
    fn a_file_shows_once_with_all_its_lines() {
        let file = |path: &str, kind: &str, added: u32, removed: u32| DetailFile {
            path: path.into(),
            kind: kind.into(),
            added: Some(added),
            removed: Some(removed),
        };
        let mut d = crate::detail::model::tests::full();
        let mut w = d.workspaces.remove(0);
        d.workspaces.clear();
        // Newest first, as takod answers.
        let commit = |files: Vec<DetailFile>, dropped: Option<i64>| DetailCommit {
            files,
            dropped_at: dropped,
            ..DetailCommit::default()
        };
        w.commits = vec![
            commit(vec![file("a.rs", "modified", 5, 2)], None),
            commit(
                vec![file("a.rs", "added", 10, 0), file("b.rs", "modified", 1, 1)],
                None,
            ),
            commit(vec![file("gone.rs", "added", 9, 0)], Some(1)),
        ];
        d.workspaces.push(w);
        assert_eq!(
            files(&d),
            [file("a.rs", "added", 15, 2), file("b.rs", "modified", 1, 1)]
        );
    }

    #[test]
    fn a_card_shows_the_start_of_why() {
        assert_eq!(opening("one\ntwo\nthree\nfour"), "one\ntwo\nthree");
        assert_eq!(opening("  short \n"), "short");
        assert_eq!(opening(&"é".repeat(400)).chars().count(), 280);
    }

    #[test]
    fn a_permission_shows_what_it_is_about() {
        let mut r = row("p", "permission", 1);
        let mut about = |question: &str, body: &str| {
            r.title = format!("nova@SHOP-1 asks: {question}");
            r.body = Some(body.into());
            asked_about(&r)
        };
        // Claude Code: above the question.
        assert_eq!(
            about(
                "Do you want to proceed?",
                "● Installing\n│ Bash command │\n│   npm install x │\n│   Install x │\n\
                 │ Do you want to proceed? │\n│ ❯ 1. Yes │\n│   2. No │\n╰────╯",
            )
            .as_deref(),
            Some(" Bash command\n   npm install x\n   Install x")
        );
        // Codex: under it.
        assert_eq!(
            about(
                "Would you like to run the following command?",
                "Would you like to run the following command?\n  $ rm -rf dist\n› 1. Yes\n  2. No",
            )
            .as_deref(),
            Some("  $ rm -rf dist")
        );
        // The question isn't there as it was read: the last lines that aren't choices.
        assert_eq!(
            about("Allow?", "a\nb\nc\nd\ne\nf\n1. Yes").as_deref(),
            Some("b\nc\nd\ne\nf")
        );
        assert_eq!(about("Allow?", "────"), None);
    }

    #[test]
    fn the_card_has_the_types_buttons() {
        let buttons = |kind: &str, options: &[&str]| {
            let mut r = row("1", kind, 1);
            r.options = options.iter().map(|o| (*o).to_owned()).collect();
            presses(&list(&[r], &[], &[]).remove(0))
        };
        let labels = |kind: &str, options: &[&str]| -> Vec<String> {
            buttons(kind, options)
                .into_iter()
                .map(|b| b.label)
                .collect()
        };
        assert_eq!(
            labels("problem", &[]),
            [
                "Try again",
                "Send back with a note",
                "Other agent",
                "Cancel task"
            ]
        );
        assert_eq!(labels("merge", &[]), ["Merge", "Ask for changes", "Reject"]);
        assert_eq!(labels("plan", &[]), ["Approve plan", "Ask for changes"]);
        assert_eq!(labels("task", &[]), ["Start", "Edit", "Reject"]);
        assert_eq!(labels("permission", &[]), ["Allow once", "Deny"]);
        assert_eq!(
            labels("work", &[]),
            ["Approve", "Ask for changes", "Reject"]
        );
        assert_eq!(labels("blocker", &[]), ["Reply", "Acknowledge"]);
        assert_eq!(labels("clarification", &[]), ["Write an answer"]);
        assert_eq!(
            labels("clarification", &["CSV", "JSON"]),
            ["CSV", "JSON", "Write an answer"]
        );
        // Each shows the key of a command there is.
        for kind in [
            "problem",
            "merge",
            "plan",
            "task",
            "permission",
            "work",
            "blocker",
            "clarification",
        ] {
            for b in buttons(kind, &["CSV"]) {
                assert!(
                    crate::keys::registry::by_id(&b.command).is_some(),
                    "{kind}: {}",
                    b.command
                );
            }
        }
    }

    #[test]
    fn decided_requests_by_day_newest_first() {
        const DAY: i64 = 86_400_000;
        let now = 40 * DAY + 3_600_000;
        let done = |id: &str, kind: &str, status: &str, at: i64| {
            let mut r = row(id, kind, 1);
            r.status = status.into();
            r.decided_at = Some(at);
            r
        };
        let mut answer = done("a", "clarification", "answered", now);
        answer.answer = Some("CSV".into());
        let mut typed = done("t", "permission", "answered", now - 60_000);
        typed.answer = Some("answered in the terminal".into());
        let mut other = done("o", "work", "approved", now);
        other.project_id = "p2".into();
        let rows = [
            row("still", "work", 1),
            done("old", "merge", "approved", now - 3 * DAY),
            done("y", "work", "rejected", now - DAY),
            typed,
            answer,
            other,
        ];
        let days = decided(&rows, Some("p1"), now, &name, &TimeZone::UTC);
        let heads: Vec<_> = days.iter().map(|(h, l)| (h.as_str(), l.len())).collect();
        assert_eq!(
            heads,
            [
                ("Decided today", 2),
                ("Yesterday", 1),
                ("February 7, 1970", 1)
            ]
        );
        assert_eq!(days[0].1[0].title, "clarification a  ·  “CSV”");
        assert_eq!(days[0].1[0].when, "01:00");
        assert_eq!(days[0].1[1].title, "permission t", "not Tako's own words");
        let all = decided(&rows, None, now, &name, &TimeZone::UTC);
        assert_eq!(all[0].1.len(), 3);
    }

    #[test]
    fn every_status_has_its_words_and_colour() {
        let of = |kind: &str, status: &str| {
            let mut r = row("1", kind, 1);
            r.status = status.into();
            let (words, tone, _) = outcome(&r);
            (words, tone)
        };
        assert_eq!(of("work", "approved"), ("Approved", Tone::Good));
        assert_eq!(of("permission", "approved"), ("Allowed once", Tone::Good));
        assert_eq!(of("permission", "rejected"), ("Denied", Tone::Bad));
        assert_eq!(
            of("permission", "answered"),
            ("Answered in the terminal", Tone::Good)
        );
        assert_eq!(
            of("merge", "changes_requested"),
            ("Changes requested", Tone::Waits)
        );
        assert_eq!(of("blocker", "cancelled"), ("Withdrawn", Tone::Quiet));
        assert_eq!(of("permission", "stale"), ("Expired", Tone::Quiet));
    }

    #[test]
    fn the_layout_follows_the_window() {
        let at = |w: f32, h: f32, side: f32| Layout::of(w, h, side);
        let phone = at(390.0, 844.0, 0.0);
        assert!(phone.phone && phone.one && phone.tight && !phone.wide && !phone.short);
        assert_eq!(phone.control(), Some(44.0));
        let tablet = at(768.0, 1000.0, 60.0);
        assert!(!tablet.phone && tablet.one && !tablet.tight);
        let half = at(1024.0, 1000.0, 60.0);
        assert!(!half.one && !half.wide && !half.two);
        assert!((half.panel - 360.0).abs() < 0.1);
        let full = at(1440.0, 900.0, 232.0);
        assert!(!full.one && !full.tight && full.wide && full.control().is_none());
        assert!((full.panel - 480.0).abs() < 0.1);
        let wide = at(2560.0, 1000.0, 232.0);
        assert!(wide.two && (wide.panel - 620.0).abs() < 0.1);
        assert!(at(844.0, 390.0, 60.0).short);
        assert!(!at(1440.0, 390.0, 232.0).short, "only where it is one pane");
    }
}
