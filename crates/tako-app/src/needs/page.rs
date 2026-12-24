//! What the Needs you page shows, worked out without a window: the requests and stuck tasks in
//! their sections, the counts, what you decided, and how the page is laid out at each size.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tako_proto::approval::ApprovalRow;
use tako_proto::setup::{SummaryApproval, SummaryTask};

use super::model::Act;
use crate::components::icon::{Glyph, path};
use crate::dashboard::model::day;

/// A request that waited this long shows its time in the warning colour, as on the Dashboard.
const LATE: i64 = 3_600_000;

/// The lines of a permission prompt's screen a card shows above and below the question.
const ABOVE: usize = 3;
const BELOW: usize = 2;

/// The most decided requests the page lists.
const DECIDED_SHOWN: usize = 200;

/// A section of the list, in the order they show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Section {
    /// Blockers (and failures of older versions).
    Blockers,
    /// Permission prompts.
    Permissions,
    /// Agents' questions.
    Questions,
    /// Stages and merges to approve (and plans and deliveries of older versions).
    Approvals,
    /// Tasks that can't go on though no agent asked.
    Stuck,
}

impl Section {
    /// Every section.
    pub(crate) const ALL: [Self; 5] = [
        Self::Blockers,
        Self::Permissions,
        Self::Questions,
        Self::Approvals,
        Self::Stuck,
    ];

    /// The section an approval type goes in.
    #[must_use]
    pub(crate) fn of(kind: &str) -> Self {
        match kind {
            "blocker" | "failure" => Self::Blockers,
            "permission" => Self::Permissions,
            "clarification" => Self::Questions,
            _ => Self::Approvals,
        }
    }

    /// Its heading.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Blockers => "Blockers",
            Self::Permissions => "Permissions",
            Self::Questions => "Questions",
            Self::Approvals => "Approvals",
            Self::Stuck => "Stuck tasks",
        }
    }

    /// Its icon.
    #[must_use]
    pub(crate) fn icon(self) -> Glyph {
        match self {
            Self::Blockers => path::ALERT,
            Self::Permissions => path::SHIELD,
            Self::Questions => path::QUESTION,
            Self::Approvals => path::CHECKS,
            Self::Stuck => path::LOCK,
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
    /// Nothing came of it.
    Quiet,
}

/// Something that waits for you.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// The approval's id, or a stuck task's.
    pub(crate) id: String,
    /// Its section.
    pub(crate) section: Section,
    /// The approval; none for a stuck task.
    pub(crate) row: Option<ApprovalRow>,
    /// One line in words.
    pub(crate) title: String,
    /// The agent that asked; none when Tako did.
    pub(crate) who: Option<String>,
    /// The task's key.
    pub(crate) task: Option<String>,
    /// The task's title, when it is known.
    pub(crate) task_title: String,
    /// The terminal lines a permission is about.
    pub(crate) screen: Option<String>,
    /// Blocked rather than pending.
    pub(crate) blocked: bool,
    /// The task's priority is the highest.
    pub(crate) urgent: bool,
    /// Since when it waits, Unix ms.
    pub(crate) at: i64,
}

impl Item {
    /// What it is, for the details' head (`Merge approval`).
    #[must_use]
    pub(crate) fn kind(&self) -> &'static str {
        match self.row.as_ref().map(|r| r.approval_type.as_str()) {
            Some("work") => "Stage approval",
            Some("merge") => "Merge approval",
            Some("plan") => "Plan approval",
            Some("clarification") => "Question",
            Some("permission") => "Permission",
            Some("blocker") => "Blocker",
            Some("failure") => "Failure",
            Some("delivered") => "Delivered",
            Some(_) => "Approval",
            None => "Stuck task",
        }
    }

    /// Whether it has waited long.
    #[must_use]
    pub(crate) fn late(&self, now: i64) -> bool {
        now - self.at >= LATE
    }
}

/// `row`'s title with the asking session's handle shortened to the agent's name:
/// `developer@SHOP-5.fe asks: …` is `Developer asks: …`.
fn title(row: &ApprovalRow, name: &dyn Fn(&str) -> String) -> String {
    row.session
        .as_deref()
        .and_then(|s| Some((s, row.title.strip_prefix(s)?)))
        .filter(|(_, rest)| rest.starts_with(' '))
        .map_or_else(
            || row.title.clone(),
            |(s, rest)| format!("{}{rest}", name(s)),
        )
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

/// Whether a task can't go on without you though nothing asks you about it. One that awaits
/// approval with no request is being delivered.
fn is_stuck(t: &SummaryTask) -> bool {
    t.pending == 0
        && !matches!(t.lifecycle.as_str(), "done" | "archived")
        && (t.needs_answer || t.lifecycle == "blocked")
}

/// Everything that waits for you, by section, urgent first and then the longest wait.
///
/// `asked` says who asked, `name` is the agent behind a session's handle.
#[must_use]
pub(crate) fn items(
    rows: &[&ApprovalRow],
    tasks: &[SummaryTask],
    asked: &[SummaryApproval],
    name: &dyn Fn(&str) -> String,
) -> Vec<Item> {
    let task = |key: &str| tasks.iter().find(|t| t.key == key);
    let mut out: Vec<Item> = rows
        .iter()
        .map(|r| {
            let about = r.task.as_deref().and_then(task);
            let who = match asked.iter().find(|a| a.id == r.id) {
                Some(a) => a.from.clone(),
                None => r.session.as_deref().map(name),
            };
            let section = Section::of(&r.approval_type);
            Item {
                id: r.id.clone(),
                section,
                title: title(r, name),
                who,
                task: r.task.clone(),
                task_title: about.map(|t| t.title.clone()).unwrap_or_default(),
                screen: (section == Section::Permissions)
                    .then(|| asked_about(r))
                    .flatten(),
                blocked: section == Section::Blockers,
                urgent: about.is_some_and(|t| t.priority == 0),
                at: r.created_at,
                row: Some((*r).clone()),
            }
        })
        .collect();
    out.extend(
        tasks
            .iter()
            .filter(|t| is_stuck(t))
            .filter(|t| !rows.iter().any(|r| r.task.as_deref() == Some(&t.key)))
            .map(|t| {
                let blocked = t.lifecycle == "blocked" && !t.needs_answer;
                let what = if t.needs_answer {
                    "has open questions"
                } else {
                    "is blocked"
                };
                Item {
                    id: t.id.clone(),
                    section: Section::Stuck,
                    row: None,
                    title: format!("{} {what}", t.title),
                    who: t.agents.first().cloned(),
                    task: Some(t.key.clone()),
                    task_title: t.title.clone(),
                    screen: None,
                    blocked,
                    urgent: t.priority == 0,
                    at: t.updated_at,
                }
            }),
    );
    out.sort_by(|a, b| {
        (a.section, !a.urgent, a.at, &a.id).cmp(&(b.section, !b.urgent, b.at, &b.id))
    });
    out
}

/// The header's count in words. Requests are what the sidebar counts too; stuck tasks are not.
#[must_use]
pub(crate) fn summary(items: &[Item]) -> String {
    let stuck = items.iter().filter(|i| i.section == Section::Stuck).count();
    let urgent = items.iter().filter(|i| i.urgent).count();
    if items.is_empty() {
        return "All caught up".to_owned();
    }
    let mut out = format!("{} waiting", items.len() - stuck);
    for (n, what) in [(stuck, "stuck"), (urgent, "urgent")] {
        if n > 0 {
            out.push_str(&format!(" · {n} {what}"));
        }
    }
    out
}

/// What becomes of `row` once decided, in the details' foot.
#[must_use]
pub(crate) fn next(row: &ApprovalRow, who: &str) -> String {
    match row.approval_type.as_str() {
        "blocker" => match row.session.as_deref().and_then(|s| s.split('@').next()) {
            Some(code) => format!(
                "Your guidance is sent to {code}'s session. Acknowledge says you saw it, without \
                 an answer."
            ),
            None => "Acknowledge says you saw it, without an answer.".to_owned(),
        },
        "permission" => {
            "The session is paused. Your answer is typed into it and it runs again.".to_owned()
        }
        "clarification" => format!("Your answer is sent to {who}, who carries on."),
        "merge" => "Approve starts delivery. Asking for changes starts a new run. Reject archives \
                    the task."
            .to_owned(),
        "work" => "Approve passes the stage and work goes on. Changes or Reject fail it, and the \
                   workflow decides what follows."
            .to_owned(),
        _ => String::new(),
    }
}

/// The status, colour and icon of a decision (`Approved`, `Denied`).
#[must_use]
pub(crate) fn outcome(row: &ApprovalRow) -> (&'static str, Tone, Glyph) {
    let permission = row.approval_type == "permission";
    match row.status.as_str() {
        "approved" if permission => ("Allowed once", Tone::Good, path::CHECK),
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

/// A button on a request's card. The details have the rest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Press {
    /// Decides it.
    Decide(Act),
    /// Sends this suggested answer.
    Option(String),
    /// Opens its note to write in.
    Write,
    /// Opens the task.
    Open,
}

/// The buttons on `item`'s card, the first being what it most likely needs.
#[must_use]
pub(crate) fn presses(item: &Item) -> Vec<(String, Press)> {
    let Some(row) = &item.row else {
        return vec![("Open task".into(), Press::Open)];
    };
    let b = super::model::buttons(&row.approval_type);
    match row.approval_type.as_str() {
        "clarification" if row.options.is_empty() => {
            vec![("Write an answer".into(), Press::Write)]
        }
        "clarification" => row
            .options
            .iter()
            .map(|o| (o.clone(), Press::Option(o.clone())))
            .chain([("Other answer…".to_owned(), Press::Write)])
            .collect(),
        "blocker" => vec![
            ("Reply".into(), Press::Write),
            ("Acknowledge".into(), Press::Decide(Act::Changes)),
        ],
        // Rejecting a merge archives its task, so it is only in the details.
        kind => [
            Some((b.primary, Act::Approve)),
            b.secondary.map(|l| (l, Act::Changes)),
            b.reject
                .filter(|_| kind != "merge")
                .map(|l| (l, Act::Reject)),
        ]
        .into_iter()
        .flatten()
        .map(|(l, act)| (l.to_owned(), Press::Decide(act)))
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
    /// The filters share the page's width; else they scroll sideways.
    pub(crate) spread: bool,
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
            spread: !one && page >= 880.0,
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
        r
    }

    #[test]
    fn requests_and_stuck_tasks_by_section_urgent_then_oldest() {
        let rows = [
            on(row("m", "merge", 1), "SHOP-1"),
            on(row("q", "clarification", 2), "SHOP-2"),
            on(row("b1", "blocker", 3), "SHOP-3"),
            on(row("b2", "blocker", 4), "SHOP-4"),
            on(row("p", "permission", 5), "SHOP-5"),
        ];
        let mut asks = task("SHOP-7", "backlog", 2);
        asks.needs_answer = true;
        let mut pending = task("SHOP-9", "blocked", 2);
        pending.pending = 1;
        let tasks = [
            // It has a request already, so it isn't listed twice.
            task("SHOP-1", "awaiting_approval", 2),
            task("SHOP-4", "in_progress", 0),
            task("SHOP-6", "blocked", 3),
            asks,
            task("SHOP-8", "in_progress", 1),
            // Its merge is approved: it is being delivered.
            task("SHOP-10", "awaiting_approval", 2),
            pending,
        ];
        let refs: Vec<&ApprovalRow> = rows.iter().collect();
        let list = items(&refs, &tasks, &[], &name);
        let ids: Vec<_> = list.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["b2", "b1", "p", "q", "m", "t-SHOP-6", "t-SHOP-7"]);
        assert!(list[0].urgent && list[0].blocked && !list[1].urgent);
        assert_eq!(list[0].task_title, "Title of SHOP-4");
        assert_eq!(list[5].title, "Title of SHOP-6 is blocked");
        assert_eq!(list[6].title, "Title of SHOP-7 has open questions");
        assert!(list[5].blocked && !list[6].blocked);
        assert_eq!(summary(&list), "5 waiting · 2 stuck · 1 urgent");
        assert_eq!(summary(&[]), "All caught up");
        assert_eq!(summary(&list[1..4]), "3 waiting");
        assert!(list[1].late(3 + LATE) && !list[1].late(LATE));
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
        let one = |a: &[SummaryApproval]| items(&[&r], &[], a, &name).remove(0);
        assert_eq!(one(&[asked(None)]).who, None, "Tako's own");
        assert_eq!(one(&[asked(Some("Nova"))]).who.as_deref(), Some("Nova"));
        assert_eq!(one(&[]).who.as_deref(), Some("Nova"), "not read yet");
        assert_eq!(one(&[]).title, "Nova hasn't started Build on SHOP-1");
        r.title = "nova@SHOP-12 is elsewhere".into();
        assert_eq!(title(&r, &name), "nova@SHOP-12 is elsewhere");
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
        let labels = |kind: &str, options: &[&str]| -> Vec<String> {
            let mut r = row("1", kind, 1);
            r.options = options.iter().map(|o| (*o).to_owned()).collect();
            let item = items(&[&r], &[], &[], &name).remove(0);
            presses(&item).into_iter().map(|(l, _)| l).collect()
        };
        assert_eq!(labels("permission", &[]), ["Allow once", "Deny"]);
        assert_eq!(
            labels("work", &[]),
            ["Approve", "Ask for changes", "Reject"]
        );
        assert_eq!(labels("merge", &[]), ["Approve merge", "Ask for changes"]);
        assert_eq!(labels("blocker", &[]), ["Reply", "Acknowledge"]);
        assert_eq!(labels("failure", &[]), ["Acknowledge"]);
        assert_eq!(labels("clarification", &[]), ["Write an answer"]);
        assert_eq!(
            labels("clarification", &["CSV", "JSON"]),
            ["CSV", "JSON", "Other answer…"]
        );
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
        assert!(phone.phone && phone.one && phone.tight && !phone.spread && !phone.short);
        assert_eq!(phone.control(), Some(44.0));
        let tablet = at(768.0, 1000.0, 60.0);
        assert!(!tablet.phone && tablet.one && !tablet.tight);
        let half = at(1024.0, 1000.0, 60.0);
        assert!(!half.one && half.spread && !half.two);
        assert!((half.panel - 360.0).abs() < 0.1);
        let full = at(1440.0, 900.0, 232.0);
        assert!(!full.one && !full.tight && full.spread && full.control().is_none());
        assert!((full.panel - 480.0).abs() < 0.1);
        let wide = at(2560.0, 1000.0, 232.0);
        assert!(wide.two && (wide.panel - 620.0).abs() < 0.1);
        assert!(at(844.0, 390.0, 60.0).short);
        assert!(!at(1440.0, 390.0, 232.0).short, "only where it is one pane");
    }
}
