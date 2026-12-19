//! The Tasks screen's view model (steps 7.3 and 11.1): the board's eight lifecycle columns and
//! the list's rows, built from takod's [`Board`] with the filters (project, type, workspace,
//! priority, label, source, agent, text, active only) and the list's sort. Pure, so filtering, sorting and the queue moves are tested without a
//! window.

use std::collections::BTreeSet;

use tako_core::machine::lifecycle::{LifecycleState, from_legacy};
use tako_core::status::TaskStatus;
use tako_proto::setup::{Board, SummaryTask};

use crate::components::badge::status_label;
use crate::dashboard::model::age;

/// Board or list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum View {
    /// Columns by status.
    #[default]
    Board,
    /// Rows.
    List,
}

/// How the list is ordered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Sort {
    /// Grouped by stage, queue order inside each (as the board).
    #[default]
    Stage,
    /// Priority first (P0 on top), then queue order.
    Priority,
    /// Last changed first.
    Recent,
    /// By key, newest task first.
    Key,
}

impl Sort {
    /// The next sort (`o`).
    #[must_use]
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Stage => Self::Priority,
            Self::Priority => Self::Recent,
            Self::Recent => Self::Key,
            Self::Key => Self::Stage,
        }
    }

    /// Its words.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Stage => "Stage",
            Self::Priority => "Priority",
            Self::Recent => "Recently changed",
            Self::Key => "Key",
        }
    }
}

/// What the screen shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    /// Every project, not just the one on show.
    pub(crate) all_projects: bool,
    /// Only this priority.
    pub(crate) priority: Option<u32>,
    /// Only tasks with this agent on them.
    pub(crate) agent: Option<String>,
    /// Only tasks of this type (its name).
    pub(crate) task_type: Option<String>,
    /// Only tasks on this workspace (its short code).
    pub(crate) workspace: Option<String>,
    /// Only tasks with this label.
    pub(crate) label: Option<String>,
    /// Only tasks from this source (its name).
    pub(crate) source: Option<String>,
    /// Only tasks whose key, title or line holds this (any case).
    pub(crate) query: String,
    /// Only tasks agents are on or that wait on you.
    pub(crate) active_only: bool,
}

/// The board's columns, one per lifecycle state, in the order tasks move: id and heading.
/// Workflow stages never become columns; they show on the cards.
pub(crate) const COLUMNS: &[(&str, &str)] = &[
    ("inbox", "Inbox"),
    ("backlog", "Backlog"),
    ("ready", "Ready"),
    ("in_progress", "In Progress"),
    ("awaiting_approval", "Awaiting Approval"),
    ("blocked", "Blocked"),
    ("done", "Done"),
    ("archived", "Archived"),
];

/// A task's lifecycle state: takod's, or for an older takod the one its status maps to.
#[must_use]
pub(crate) fn lifecycle_of(t: &SummaryTask) -> String {
    if !t.lifecycle.is_empty() {
        return t.lifecycle.clone();
    }
    t.status
        .parse::<TaskStatus>()
        .map_or(LifecycleState::Inbox, from_legacy)
        .as_str()
        .to_owned()
}

/// Whether a task counts as active (A): agents are on it, or it waits on you.
fn is_active(lifecycle: &str, needs_answer: bool) -> bool {
    needs_answer || matches!(lifecycle, "in_progress" | "awaiting_approval" | "blocked")
}

/// The column a lifecycle state sits in.
#[must_use]
pub(crate) fn column_of(lifecycle: &str) -> usize {
    COLUMNS
        .iter()
        .position(|(id, _)| *id == lifecycle)
        .unwrap_or(0)
}

/// A task type's look on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeLook {
    /// `Feature`.
    pub(crate) name: String,
    /// Its icon name (`sparkles`).
    pub(crate) icon: String,
    /// `#RRGGBB`.
    pub(crate) color: String,
}

/// A workspace track on a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Track {
    /// The workspace's short code.
    pub(crate) workspace: String,
    /// The stage it is on, in words (`Build`), or what it waits for.
    pub(crate) stage: String,
    /// Percent of its required stages done.
    pub(crate) progress: u32,
    /// `pending`, `running`, `waiting`, `blocked`, `done`, `failed`, `cancelled`.
    pub(crate) status: String,
}

/// A stage key in words: `generate_tests` is `Generate tests`.
#[must_use]
pub(crate) fn stage_words(key: &str) -> String {
    let mut out = key.replace(['_', '-'], " ");
    if let Some(first) = out.get(..1) {
        let up = first.to_uppercase();
        out.replace_range(..1, &up);
    }
    out
}

fn track(t: &tako_proto::setup::SummaryTrack) -> Track {
    let stage = if t.stage.is_empty() {
        match t.status.as_str() {
            "done" => "Done".to_owned(),
            "failed" => "Failed".to_owned(),
            "cancelled" => "Cancelled".to_owned(),
            _ => "Waiting".to_owned(),
        }
    } else {
        stage_words(&t.stage)
    };
    Track {
        workspace: t.workspace.clone(),
        stage,
        progress: t.progress.min(100),
        status: t.status.clone(),
    }
}

/// A task card or list row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Card {
    /// Its id.
    pub(crate) id: String,
    /// Its project.
    pub(crate) project_id: String,
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Title.
    pub(crate) title: String,
    /// Status (dot and pill colour).
    pub(crate) status: String,
    /// The pill's words.
    pub(crate) status_label: String,
    /// Its lifecycle state, which picks its column.
    pub(crate) lifecycle: String,
    /// Its type, when it has one.
    pub(crate) task_type: Option<TypeLook>,
    /// Its workspace tracks (workflow tasks), else none.
    pub(crate) tracks: Vec<Track>,
    /// Intake (an agent) decided some of it: the AI badge.
    pub(crate) ai: bool,
    /// It waits for a task that isn't done: the lock.
    pub(crate) waiting: bool,
    /// The Backlog "Needs answer" badge.
    pub(crate) needs_answer: bool,
    /// Its labels.
    pub(crate) labels: Vec<String>,
    /// The source it came from.
    pub(crate) source: Option<String>,
    /// 0 (urgent) to 4.
    pub(crate) priority: u32,
    /// Workspace short codes.
    pub(crate) workspaces: Vec<String>,
    /// Agent names, lead first.
    pub(crate) agents: Vec<String>,
    /// Work mode name.
    pub(crate) mode: String,
    /// One line on where it stands.
    pub(crate) meta: String,
    /// Since the last change: `4m`.
    pub(crate) age: String,
    /// Overall progress in percent: the workflow's, or work items done while some but not all
    /// are.
    pub(crate) progress: Option<u32>,
    /// In its project's queue (todo with a queue time), so it can be moved there.
    pub(crate) queued: bool,
    updated_at: i64,
}

/// A board column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    /// The lifecycle state it is named for (`ready`).
    pub(crate) id: &'static str,
    /// `Ready`.
    pub(crate) label: &'static str,
    /// Its cards, in queue order.
    pub(crate) cards: Vec<Card>,
}

/// A list line: a stage heading or a row (an index into [`Model::rows`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    /// A stage heading: the column's index and its row count.
    Heading(usize, usize),
    /// A row.
    Row(usize),
}

/// Everything the screen shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Model {
    /// Board columns, all of them, empty ones too.
    pub(crate) columns: Vec<Column>,
    /// The list's rows, sorted.
    pub(crate) rows: Vec<Card>,
    /// The list's lines (headings only when sorted by stage).
    pub(crate) items: Vec<Item>,
    /// Tasks shown.
    pub(crate) shown: usize,
    /// Active tasks among those in scope (before the other filters).
    pub(crate) active: usize,
    /// Agent names on tasks in scope, for the agent filter.
    pub(crate) agents: Vec<String>,
    /// Task type names in scope, for the type filter.
    pub(crate) types: Vec<String>,
    /// Workspace codes in scope, for the workspace filter.
    pub(crate) workspaces: Vec<String>,
    /// Labels in scope, for the label filter.
    pub(crate) labels: Vec<String>,
    /// Source names in scope, for the source filter.
    pub(crate) sources: Vec<String>,
}

impl Model {
    /// The row a list line shows, if it is one.
    #[must_use]
    pub(crate) fn row_at(&self, line: usize) -> Option<&Card> {
        match self.items.get(line)? {
            Item::Row(i) => self.rows.get(*i),
            Item::Heading(..) => None,
        }
    }
}

fn line(t: &SummaryTask, queued: bool) -> String {
    if t.needs_answer {
        return "needs your answer".to_owned();
    }
    if t.pending > 0 {
        return if t.pending == 1 {
            "1 waiting on you".to_owned()
        } else {
            format!("{} waiting on you", t.pending)
        };
    }
    if t.items_total > 0 {
        return format!("{} of {} items done", t.items_done, t.items_total);
    }
    let kind = t
        .task_type
        .as_ref()
        .map_or(t.mode.as_str(), |ty| ty.name.as_str());
    if queued {
        return format!("queued · {kind}");
    }
    if let Some(source) = &t.source {
        return format!("{kind} · {source}");
    }
    kind.to_owned()
}

fn card(t: &SummaryTask, now: i64, meta: String) -> Card {
    let queued = is_queued(t);
    let lifecycle = lifecycle_of(t);
    let progress = if t.engine == "workflow" {
        (lifecycle == "in_progress" || !t.tracks.is_empty()).then_some(t.progress.min(100))
    } else {
        (t.items_total > 0 && t.items_done > 0 && t.items_done < t.items_total)
            .then(|| t.items_done.saturating_mul(100) / t.items_total)
    };
    let status_label = if t.engine == "workflow" {
        COLUMNS
            .get(column_of(&lifecycle))
            .map_or_else(String::new, |(_, l)| (*l).to_owned())
    } else {
        status_label(&t.status)
    };
    Card {
        id: t.id.clone(),
        project_id: t.project_id.clone(),
        key: t.key.clone(),
        title: t.title.clone(),
        status: t.status.clone(),
        status_label,
        lifecycle,
        task_type: t.task_type.as_ref().map(|ty| TypeLook {
            name: ty.name.clone(),
            icon: ty.icon.clone(),
            color: ty.color.clone(),
        }),
        tracks: t.tracks.iter().map(track).collect(),
        ai: t.ai,
        waiting: t.waiting,
        needs_answer: t.needs_answer,
        labels: t.labels.clone(),
        source: t.source.clone(),
        priority: t.priority,
        workspaces: t.workspaces.clone(),
        agents: t.agents.clone(),
        mode: t.mode.clone(),
        meta,
        age: age(now, t.updated_at),
        progress,
        queued,
        updated_at: t.updated_at,
    }
}

fn in_scope(t: &SummaryTask, project: Option<&str>, f: &Filters) -> bool {
    f.all_projects || project.is_none_or(|p| t.project_id == p)
}

fn is_queued(t: &SummaryTask) -> bool {
    t.status == "todo" && t.queued_at.is_some()
}

/// Whether `t` passes the filters other than the query. Checked before a card is built, so a
/// narrow filter builds few.
fn passes(t: &SummaryTask, f: &Filters) -> bool {
    if f.active_only && !is_active(&lifecycle_of(t), t.needs_answer) {
        return false;
    }
    if f.priority.is_some_and(|p| t.priority != p) {
        return false;
    }
    if f.agent.as_ref().is_some_and(|a| !t.agents.contains(a)) {
        return false;
    }
    if f.task_type
        .as_ref()
        .is_some_and(|ty| t.task_type.as_ref().is_none_or(|x| &x.name != ty))
    {
        return false;
    }
    if f.workspace
        .as_ref()
        .is_some_and(|w| !t.workspaces.contains(w))
    {
        return false;
    }
    if f.label.as_ref().is_some_and(|l| !t.labels.contains(l)) {
        return false;
    }
    if f.source
        .as_ref()
        .is_some_and(|s| t.source.as_ref() != Some(s))
    {
        return false;
    }
    true
}

/// Whether `text` holds `q` (already lower case), ignoring case; allocates only for non-ASCII.
fn holds(text: &str, q: &str) -> bool {
    if text.is_ascii() && q.is_ascii() {
        let (t, q) = (text.as_bytes(), q.as_bytes());
        q.len() <= t.len() && t.windows(q.len()).any(|w| w.eq_ignore_ascii_case(q))
    } else {
        text.to_lowercase().contains(q)
    }
}

/// The number in a key (`SHOP-42` is 42).
fn key_number(key: &str) -> u64 {
    key.rsplit('-')
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}

/// Builds the screen for `project` (none: every project). takod sends tasks in queue order,
/// which the board and the stage sort keep.
#[must_use]
pub(crate) fn build(board: &Board, project: Option<&str>, f: &Filters, sort: Sort) -> Model {
    let scoped: Vec<&SummaryTask> = board
        .tasks
        .iter()
        .filter(|t| in_scope(t, project, f))
        .collect();
    let choices = |of: &dyn Fn(&SummaryTask) -> Vec<&str>| -> Vec<String> {
        scoped
            .iter()
            .flat_map(|t| of(t))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let agents = choices(&|t| t.agents.iter().map(String::as_str).collect());
    let types = choices(&|t| t.task_type.iter().map(|ty| ty.name.as_str()).collect());
    let workspaces = choices(&|t| t.workspaces.iter().map(String::as_str).collect());
    let labels = choices(&|t| t.labels.iter().map(String::as_str).collect());
    let sources = choices(&|t| t.source.iter().map(String::as_str).collect());
    let active = scoped
        .iter()
        .filter(|t| is_active(&lifecycle_of(t), t.needs_answer))
        .count();
    let q = f.query.trim().to_lowercase();
    let cards: Vec<Card> = scoped
        .iter()
        .filter(|t| passes(t, f))
        .filter_map(|t| {
            // The query matches the key, the title or the card line (lower-cased once above).
            let meta = line(t, is_queued(t));
            let found = q.is_empty() || holds(&t.key, &q) || holds(&t.title, &q);
            (found || holds(&meta, &q)).then(|| card(t, board.now, meta))
        })
        .collect();
    let mut columns: Vec<Column> = COLUMNS
        .iter()
        .map(|(id, label)| Column {
            id,
            label,
            cards: Vec::new(),
        })
        .collect();
    let all = (sort != Sort::Stage).then(|| cards.clone());
    for c in cards {
        if let Some(col) = columns.get_mut(column_of(&c.lifecycle)) {
            col.cards.push(c);
        }
    }
    let (rows, items) = match sort {
        Sort::Stage => {
            let mut rows = Vec::new();
            let mut items = Vec::new();
            for (ci, col) in columns.iter().enumerate() {
                if col.cards.is_empty() {
                    continue;
                }
                items.push(Item::Heading(ci, col.cards.len()));
                for c in &col.cards {
                    items.push(Item::Row(rows.len()));
                    rows.push(c.clone());
                }
            }
            (rows, items)
        }
        other => {
            let mut rows = all.unwrap_or_default();
            // Stable, so ties keep queue order.
            match other {
                Sort::Priority => rows.sort_by_key(|c| c.priority),
                Sort::Recent => rows.sort_by_key(|c| std::cmp::Reverse(c.updated_at)),
                _ => rows.sort_by(|a, b| {
                    key_number(&b.key)
                        .cmp(&key_number(&a.key))
                        .then_with(|| a.key.cmp(&b.key))
                }),
            }
            let items = (0..rows.len()).map(Item::Row).collect();
            (rows, items)
        }
    };
    Model {
        shown: rows.len(),
        columns,
        rows,
        items,
        active,
        agents,
        types,
        workspaces,
        labels,
        sources,
    }
}

/// The next value of a filter that cycles through `options` and back to none.
#[must_use]
pub(crate) fn cycle(current: Option<&String>, options: &[String]) -> Option<String> {
    match current {
        None => options.first().cloned(),
        Some(c) => options
            .iter()
            .position(|o| o == c)
            .and_then(|i| options.get(i + 1))
            .cloned(),
    }
}

/// How many of the Filters menu's settings (project, type, workspace, priority, label, source,
/// agent, sort) differ from
/// the defaults, for the toolbar's `Filters · 2`.
#[must_use]
pub(crate) fn filters_set(f: &Filters, sort: Sort) -> usize {
    [
        f.all_projects,
        f.priority.is_some(),
        f.agent.is_some(),
        f.task_type.is_some(),
        f.workspace.is_some(),
        f.label.is_some(),
        f.source.is_some(),
        sort != Sort::Stage,
    ]
    .into_iter()
    .filter(|on| *on)
    .count()
}

/// The next priority filter: none, P0 to P4, none.
#[must_use]
pub(crate) fn cycle_priority(current: Option<u32>) -> Option<u32> {
    match current {
        None => Some(0),
        Some(p) if p < 4 => Some(p + 1),
        Some(_) => None,
    }
}

/// The task's project queue, in order: ids of `todo` tasks with a queue time (takod's order).
fn queue_of<'a>(board: &'a Board, task: &SummaryTask) -> Vec<&'a str> {
    board
        .tasks
        .iter()
        .filter(|t| t.project_id == task.project_id && t.status == "todo" && t.queued_at.is_some())
        .map(|t| t.id.as_str())
        .collect()
}

/// Why a task can't move in the queue.
pub(crate) const NOT_QUEUED: &str = "only queued tasks move in the queue";

/// The `before` of a one-step queue move (`K` up, `J` down): `Ok(None)` when it can't move
/// that way, `Ok(Some(before))` otherwise, where `before` is the task it goes before (none:
/// last).
///
/// # Errors
///
/// When the task isn't queued.
pub(crate) fn step(
    board: &Board,
    id: &str,
    up: bool,
) -> Result<Option<Option<String>>, &'static str> {
    let task = board.tasks.iter().find(|t| t.id == id).ok_or(NOT_QUEUED)?;
    let q = queue_of(board, task);
    let i = q.iter().position(|x| *x == id).ok_or(NOT_QUEUED)?;
    Ok(if up {
        i.checked_sub(1).map(|p| q.get(p).map(|s| (*s).to_owned()))
    } else if i + 1 < q.len() {
        Some(q.get(i + 2).map(|s| (*s).to_owned()))
    } else {
        None
    })
}

/// The `before` of dropping `dragged` on `target` (a card), or on a column's empty space
/// (none: last). Dropping a task on itself is no move.
///
/// # Errors
///
/// When either task isn't queued, or they're in different projects.
pub(crate) fn drop_before(
    board: &Board,
    dragged: &str,
    target: Option<&str>,
) -> Result<Option<Option<String>>, &'static str> {
    let task = board
        .tasks
        .iter()
        .find(|t| t.id == dragged)
        .ok_or(NOT_QUEUED)?;
    let q = queue_of(board, task);
    if !q.contains(&dragged) {
        return Err(NOT_QUEUED);
    }
    match target {
        Some(t) if t == dragged => Ok(None),
        Some(t) if q.contains(&t) => Ok(Some(Some(t.to_owned()))),
        Some(_) => Err("drop it on a queued task of the same project"),
        None => Ok(Some(None)),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    pub(crate) fn task(key: &str, status: &str, priority: u32) -> SummaryTask {
        SummaryTask {
            id: format!("id-{key}"),
            project_id: "P1".into(),
            key: key.into(),
            title: format!("Task {key}"),
            status: status.into(),
            priority,
            iteration: 1,
            mode: "Standard".into(),
            queued_at: (status == "todo").then_some(10),
            updated_at: 1_000,
            ..SummaryTask::default()
        }
    }

    /// `n` tasks spread over every column and two projects, in queue order.
    pub(crate) fn seeded(n: usize) -> Board {
        let statuses = [
            "backlog",
            "clarifying",
            "todo",
            "planned",
            "in_progress",
            "testing",
            "awaiting_approval",
            "blocked",
            "done",
        ];
        let mut tasks: Vec<SummaryTask> = (0..n)
            .map(|i| {
                let mut t = task(
                    &format!("SHOP-{}", i + 1),
                    statuses[i % statuses.len()],
                    u32::try_from(i % 5).unwrap(),
                );
                t.project_id = if i % 10 == 0 {
                    "P2".into()
                } else {
                    "P1".into()
                };
                t.agents = vec![["Nova", "Orion", "Vega"][i % 3].to_owned()];
                t.mode = if i % 4 == 0 { "Careful" } else { "Standard" }.into();
                t.task_type = Some(tako_proto::setup::SummaryType {
                    code: if i % 4 == 0 { "bug" } else { "feature" }.into(),
                    name: if i % 4 == 0 { "Bug Fix" } else { "Feature" }.into(),
                    icon: if i % 4 == 0 { "bug" } else { "sparkles" }.into(),
                    color: "#3fcad8".into(),
                });
                t.workspaces = vec![["BE", "FE"][i % 2].to_owned()];
                t.labels = if i % 3 == 0 {
                    vec!["auth".into()]
                } else {
                    Vec::new()
                };
                t.source = (i % 5 == 0).then(|| "GitHub".to_owned());
                t.updated_at = i64::try_from(i).unwrap();
                t.queued_at = t.queued_at.map(|_| i64::try_from(i).unwrap());
                t
            })
            .collect();
        tasks.sort_by_key(|t| (t.priority, t.queued_at.unwrap_or(t.created_at)));
        Board {
            seq: 1,
            now: 60_000,
            tasks,
        }
    }

    fn keys(cards: &[Card]) -> Vec<&str> {
        cards.iter().map(|c| c.key.as_str()).collect()
    }

    #[test]
    fn columns_hold_their_statuses_in_queue_order() {
        let b = Board {
            seq: 1,
            now: 0,
            tasks: vec![
                task("S-1", "todo", 1),
                task("S-2", "testing", 1),
                task("S-3", "todo", 2),
                task("S-4", "merging", 3),
                task("S-5", "done", 3),
            ],
        };
        let m = build(&b, Some("P1"), &Filters::default(), Sort::Stage);
        assert_eq!(m.columns.len(), COLUMNS.len());
        let col = |id: &str| keys(&m.columns.iter().find(|c| c.id == id).unwrap().cards).join(",");
        assert_eq!(col("ready"), "S-1,S-3");
        assert_eq!(
            col("in_progress"),
            "S-2,S-4",
            "testing and merging sit in progress"
        );
        assert_eq!(col("done"), "S-5");
        assert!(m.columns[0].cards.is_empty());
        assert!(m.columns[2].cards.iter().all(|c| c.queued));
        // The list sorted by stage has a heading per column with tasks, then its rows.
        assert_eq!(
            m.items,
            [
                Item::Heading(2, 2),
                Item::Row(0),
                Item::Row(1),
                Item::Heading(3, 2),
                Item::Row(2),
                Item::Row(3),
                Item::Heading(6, 1),
                Item::Row(4),
            ]
        );
        assert_eq!(m.row_at(1).map(|c| c.key.as_str()), Some("S-1"));
        assert!(m.row_at(0).is_none());
    }

    #[test]
    fn filters_narrow_by_project_type_workspace_priority_label_source_agent_text_and_activity() {
        let b = seeded(100);
        let all = |f: &Filters| build(&b, Some("P1"), f, Sort::Stage);
        let base = all(&Filters::default());
        assert_eq!(base.shown, 90, "P2 tasks are another project's");
        assert!(base.rows.iter().all(|c| c.project_id == "P1"));
        let every = build(
            &b,
            Some("P1"),
            &Filters {
                all_projects: true,
                ..Filters::default()
            },
            Sort::Stage,
        );
        assert_eq!(every.shown, 100);
        assert_eq!(build(&b, None, &Filters::default(), Sort::Stage).shown, 100);

        let p = all(&Filters {
            priority: Some(0),
            ..Filters::default()
        });
        assert!(p.shown > 0 && p.rows.iter().all(|c| c.priority == 0));
        let a = all(&Filters {
            agent: Some("Vega".into()),
            ..Filters::default()
        });
        assert!(a.shown > 0 && a.rows.iter().all(|c| c.agents == ["Vega"]));
        let ty = all(&Filters {
            task_type: Some("Bug Fix".into()),
            ..Filters::default()
        });
        assert!(
            ty.shown > 0
                && ty
                    .rows
                    .iter()
                    .all(|c| c.task_type.as_ref().unwrap().name == "Bug Fix")
        );
        let ws = all(&Filters {
            workspace: Some("FE".into()),
            ..Filters::default()
        });
        assert!(ws.shown > 0 && ws.rows.iter().all(|c| c.workspaces == ["FE"]));
        let l = all(&Filters {
            label: Some("auth".into()),
            ..Filters::default()
        });
        assert!(l.shown > 0 && l.rows.iter().all(|c| c.labels == ["auth"]));
        let src = all(&Filters {
            source: Some("GitHub".into()),
            ..Filters::default()
        });
        assert!(
            src.shown > 0
                && src
                    .rows
                    .iter()
                    .all(|c| c.source.as_deref() == Some("GitHub"))
        );
        let q = all(&Filters {
            query: "shop-55".into(),
            ..Filters::default()
        });
        assert_eq!(keys(&q.rows), ["SHOP-55"]);
        let act = all(&Filters {
            active_only: true,
            ..Filters::default()
        });
        assert_eq!(act.shown, base.active);
        assert!(
            act.rows
                .iter()
                .all(|c| is_active(&c.lifecycle, c.needs_answer))
        );
        // Filters stack.
        let both = all(&Filters {
            priority: Some(1),
            agent: Some("Nova".into()),
            ..Filters::default()
        });
        assert!(
            both.rows
                .iter()
                .all(|c| c.priority == 1 && c.agents == ["Nova"])
        );
        // The choices come from the tasks in scope.
        assert_eq!(base.agents, ["Nova", "Orion", "Vega"]);
        assert_eq!(base.types, ["Bug Fix", "Feature"]);
        assert_eq!(base.workspaces, ["BE", "FE"]);
        assert_eq!(base.labels, ["auth"]);
        assert_eq!(base.sources, ["GitHub"]);
    }

    #[test]
    fn sorts_order_the_list() {
        let b = seeded(30);
        let f = Filters::default();
        let by = |s| build(&b, Some("P1"), &f, s);
        let p = by(Sort::Priority);
        assert!(p.rows.windows(2).all(|w| w[0].priority <= w[1].priority));
        assert!(p.items.iter().all(|i| matches!(i, Item::Row(_))));
        let r = by(Sort::Recent);
        assert!(
            r.rows
                .windows(2)
                .all(|w| w[0].updated_at >= w[1].updated_at)
        );
        let k = by(Sort::Key);
        assert!(
            k.rows
                .windows(2)
                .all(|w| key_number(&w[0].key) > key_number(&w[1].key))
        );
        let s = by(Sort::Stage);
        assert!(
            s.rows
                .windows(2)
                .all(|w| column_of(&w[0].lifecycle) <= column_of(&w[1].lifecycle))
        );
        assert_eq!(Sort::Stage.next().next().next().next(), Sort::Stage);
    }

    #[test]
    fn filter_choices_cycle_back_to_none() {
        let o = vec!["Nova".to_owned(), "Vega".to_owned()];
        assert_eq!(cycle(None, &o).as_deref(), Some("Nova"));
        assert_eq!(cycle(Some(&o[0]), &o).as_deref(), Some("Vega"));
        assert_eq!(cycle(Some(&o[1]), &o), None);
        assert_eq!(cycle(None, &[]), None);
        assert_eq!(cycle_priority(None), Some(0));
        assert_eq!(cycle_priority(Some(3)), Some(4));
        assert_eq!(cycle_priority(Some(4)), None);
    }

    #[test]
    fn queue_moves_name_the_task_they_go_before() {
        let mut b = Board {
            seq: 1,
            now: 0,
            tasks: vec![
                task("S-1", "todo", 1),
                task("S-2", "todo", 1),
                task("S-3", "todo", 2),
                task("S-4", "backlog", 2),
            ],
        };
        let mut other = task("O-1", "todo", 0);
        other.project_id = "P2".into();
        b.tasks.push(other);
        let id = |k: &str| format!("id-{k}");
        // Up: before the one above; the top can't go up.
        assert_eq!(step(&b, &id("S-2"), true), Ok(Some(Some(id("S-1")))));
        assert_eq!(step(&b, &id("S-1"), true), Ok(None));
        // Down: before the one two below, or last; the bottom can't go down.
        assert_eq!(step(&b, &id("S-1"), false), Ok(Some(Some(id("S-3")))));
        assert_eq!(step(&b, &id("S-2"), false), Ok(Some(None)));
        assert_eq!(step(&b, &id("S-3"), false), Ok(None));
        assert_eq!(step(&b, &id("S-4"), true), Err(NOT_QUEUED));
        // Drops.
        assert_eq!(
            drop_before(&b, &id("S-3"), Some(&id("S-1"))),
            Ok(Some(Some(id("S-1"))))
        );
        assert_eq!(drop_before(&b, &id("S-1"), None), Ok(Some(None)));
        assert_eq!(drop_before(&b, &id("S-1"), Some(&id("S-1"))), Ok(None));
        assert!(drop_before(&b, &id("S-1"), Some(&id("O-1"))).is_err());
        assert!(drop_before(&b, &id("S-1"), Some(&id("S-4"))).is_err());
        assert_eq!(drop_before(&b, &id("S-4"), None), Err(NOT_QUEUED));
    }

    /// The performance check: 500 seeded tasks (and 5,000) filter, sort and lay out in well
    /// under a frame, so the screen can rebuild on every event.
    #[test]
    fn five_hundred_tasks_build_within_a_frame() {
        for (n, budget_ms) in [(500, 16), (5_000, 160)] {
            let b = seeded(n);
            let f = Filters {
                query: "shop".into(),
                ..Filters::default()
            };
            // Warm up, then take the best of five (CI machines are noisy).
            let _ = build(&b, None, &f, Sort::Priority);
            let best = (0..5)
                .map(|i| {
                    let sort = [
                        Sort::Stage,
                        Sort::Priority,
                        Sort::Recent,
                        Sort::Key,
                        Sort::Stage,
                    ][i];
                    let t = std::time::Instant::now();
                    let m = build(&b, None, &f, sort);
                    assert_eq!(m.shown, n);
                    t.elapsed()
                })
                .min()
                .unwrap();
            assert!(
                best.as_millis() < budget_ms,
                "{n} tasks took {best:?} (budget {budget_ms} ms)"
            );
        }
    }

    #[test]
    fn filters_menu_counts_what_differs_from_the_defaults() {
        let mut f = Filters::default();
        assert_eq!(filters_set(&f, Sort::Stage), 0);
        f.query = "shop".to_owned();
        f.active_only = true;
        assert_eq!(
            filters_set(&f, Sort::Stage),
            0,
            "the toolbar shows these itself"
        );
        f.all_projects = true;
        f.agent = Some("Nova".to_owned());
        assert_eq!(filters_set(&f, Sort::Recent), 3);
    }

    #[test]
    fn workflow_cards_show_type_tracks_progress_and_flags() {
        use tako_proto::setup::{SummaryTrack, SummaryType};
        let mut w = task("S-1", "backlog", 1);
        w.engine = "workflow".into();
        w.lifecycle = "in_progress".into();
        w.progress = 55;
        w.ai = true;
        w.waiting = true;
        w.task_type = Some(SummaryType {
            code: "feature".into(),
            name: "Feature".into(),
            icon: "sparkles".into(),
            color: "#3fcad8".into(),
        });
        w.tracks = vec![
            SummaryTrack {
                workspace: "BE".into(),
                stage: "generate_tests".into(),
                progress: 60,
                status: "running".into(),
            },
            SummaryTrack {
                workspace: "FE".into(),
                stage: String::new(),
                progress: 0,
                status: "waiting".into(),
            },
        ];
        let mut q = task("S-2", "clarifying", 2);
        q.needs_answer = true;
        let b = Board {
            seq: 1,
            now: 0,
            tasks: vec![w, q, task("S-3", "cancelled", 2), task("S-4", "planned", 2)],
        };
        let m = build(&b, Some("P1"), &Filters::default(), Sort::Stage);
        let col = |id: &str| m.columns.iter().find(|c| c.id == id).unwrap().cards.clone();
        // The engine's lifecycle wins over the old status; legacy tasks map through it.
        let c = &col("in_progress")[0];
        assert_eq!(c.key, "S-1");
        assert_eq!(c.status_label, "In Progress");
        assert_eq!(c.progress, Some(55));
        assert!(c.ai && c.waiting && !c.needs_answer);
        assert_eq!(c.task_type.as_ref().unwrap().icon, "sparkles");
        let tracks: Vec<_> = c
            .tracks
            .iter()
            .map(|t| (t.workspace.as_str(), t.stage.as_str(), t.progress))
            .collect();
        assert_eq!(tracks, [("BE", "Generate tests", 60), ("FE", "Waiting", 0)]);
        let q = &col("backlog")[0];
        assert!(q.needs_answer);
        assert_eq!(q.meta, "needs your answer");
        assert_eq!(col("archived")[0].key, "S-3");
        assert_eq!(col("ready")[0].key, "S-4");
        assert_eq!(m.columns.len(), 8);
        // Active: in progress, and the question waiting on you.
        assert_eq!(m.active, 2);
    }
}
