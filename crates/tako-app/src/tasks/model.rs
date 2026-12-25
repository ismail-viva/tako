//! The Tasks screen's view model: the board's five columns (and Archived) and the list's rows,
//! built from takod's [`Board`] with the filters (project, type, workspace, priority, label,
//! source, agent, text, active only) and the list's sort; and what a card dropped on a column
//! does. Pure, so filtering, sorting and the moves are tested without a window.

use std::collections::BTreeSet;
use std::rc::Rc;

use tako_proto::setup::{Board, SummaryTask};

use crate::dashboard::model::age;
use crate::live::{self, Line, Place, Why};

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
    /// Grouped by column, queue order inside each (as the board).
    #[default]
    Column,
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
            Self::Column => Self::Priority,
            Self::Priority => Self::Recent,
            Self::Recent => Self::Key,
            Self::Key => Self::Column,
        }
    }

    /// Its words.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Column => "Column",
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
    /// Archived tasks and their column too.
    pub(crate) archived: bool,
}

/// Whether a task counts as active (A): agents are on it, or it waits for you.
fn is_active(t: &SummaryTask) -> bool {
    matches!(live::place(t), Place::Running | Place::NeedsYou)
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
    /// Its column.
    pub(crate) place: Place,
    /// Its lifecycle state.
    pub(crate) lifecycle: String,
    /// Its type, when it has one.
    pub(crate) task_type: Option<TypeLook>,
    /// Its stages by workspace, while it runs or waits for you.
    pub(crate) lines: Vec<Line>,
    /// Intake (an agent) decided some of it: the AI badge.
    pub(crate) ai: bool,
    /// It waits for a task that isn't done: the lock.
    pub(crate) waiting: bool,
    /// An agent asks you something while the rest goes on.
    pub(crate) asks: bool,
    /// Its labels.
    pub(crate) labels: Vec<String>,
    /// The source it came from.
    pub(crate) source: Option<String>,
    /// 0 (urgent) to 4.
    pub(crate) priority: u32,
    /// The profile set on the task itself; none means its project's.
    pub(crate) profile: Option<String>,
    /// Workspace short codes.
    pub(crate) workspaces: Vec<String>,
    /// Agent names, lead first.
    pub(crate) agents: Vec<String>,
    /// Why it is where it is.
    pub(crate) why: Why,
    /// Since the last change: `4m`.
    pub(crate) age: String,
    /// In its project's queue (Ready), so it can be moved there.
    pub(crate) queued: bool,
    updated_at: i64,
}

/// A board column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    /// Which one.
    pub(crate) place: Place,
    /// Its cards, in queue order.
    pub(crate) cards: Vec<Rc<Card>>,
}

/// A list line: a heading or a row (an index into [`Model::rows`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Item {
    /// A column's heading: which one and its row count.
    Heading(Place, usize),
    /// A row.
    Row(usize),
}

/// Everything the screen shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Model {
    /// Board columns, empty ones too; Archived only when it is shown.
    pub(crate) columns: Vec<Column>,
    /// The list's rows, sorted.
    pub(crate) rows: Vec<Rc<Card>>,
    /// The list's lines (headings only when sorted by column).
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
    pub(crate) fn row_at(&self, line: usize) -> Option<&Rc<Card>> {
        match self.items.get(line)? {
            Item::Row(i) => self.rows.get(*i),
            Item::Heading(..) => None,
        }
    }

    /// The list line that is selected when the list is at `line`: that line when it is a row,
    /// else the next row down (a heading selects its first task), else the last row.
    #[must_use]
    pub(crate) fn row_line(&self, line: usize) -> Option<usize> {
        let is_row = |i: &usize| matches!(self.items.get(*i), Some(Item::Row(_)));
        (line..self.items.len())
            .find(is_row)
            .or_else(|| (0..line.min(self.items.len())).rev().find(is_row))
    }
}

fn card(t: &SummaryTask, now: i64, why: Why) -> Card {
    let place = live::place(t);
    Card {
        id: t.id.clone(),
        project_id: t.project_id.clone(),
        key: t.key.clone(),
        title: t.title.clone(),
        place,
        lifecycle: t.lifecycle.clone(),
        task_type: t.task_type.as_ref().map(|ty| TypeLook {
            name: ty.name.clone(),
            icon: ty.icon.clone(),
            color: ty.color.clone(),
        }),
        lines: if matches!(place, Place::Running | Place::NeedsYou) {
            live::lines(t)
        } else {
            Vec::new()
        },
        ai: t.ai,
        waiting: t.waiting,
        asks: place == Place::Running && (t.asks.is_some() || t.needs_answer),
        labels: t.labels.clone(),
        source: t.source.clone(),
        priority: t.priority,
        profile: t.profile.clone(),
        workspaces: t.workspaces.clone(),
        agents: t.agents.clone(),
        why,
        age: age(now, t.updated_at),
        queued: is_queued(t),
        updated_at: t.updated_at,
    }
}

fn in_scope(t: &SummaryTask, project: Option<&str>, f: &Filters) -> bool {
    (f.archived || t.lifecycle != "archived")
        && (f.all_projects || project.is_none_or(|p| t.project_id == p))
}

fn is_queued(t: &SummaryTask) -> bool {
    t.lifecycle == "ready"
}

/// Whether `t` passes the filters other than the query. Checked before a card is built, so a
/// narrow filter builds few.
fn passes(t: &SummaryTask, f: &Filters) -> bool {
    if f.active_only && !is_active(t) {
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
/// which the board and the sort by column keep.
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
    let active = scoped.iter().filter(|t| is_active(t)).count();
    // The first of each project's queue that waits for nothing.
    let mut next: Vec<(&str, &str)> = Vec::new();
    for t in &board.tasks {
        if is_queued(t) && !t.waiting && !next.iter().any(|(p, _)| *p == t.project_id) {
            next.push((&t.project_id, &t.id));
        }
    }
    let q = f.query.trim().to_lowercase();
    let cards: Vec<Rc<Card>> = scoped
        .iter()
        .filter(|t| passes(t, f))
        .filter_map(|t| {
            // The query matches the key, the title or the card line (lower-cased once above).
            let first = next.iter().any(|(_, id)| *id == t.id);
            let why = live::why(t, board.now, first);
            let found = q.is_empty() || holds(&t.key, &q) || holds(&t.title, &q);
            (found || holds(&why.text, &q)).then(|| Rc::new(card(t, board.now, why)))
        })
        .collect();
    let mut columns: Vec<Column> = Place::ALL
        .iter()
        .filter(|p| f.archived || **p != Place::Archived)
        .map(|p| Column {
            place: *p,
            cards: Vec::new(),
        })
        .collect();
    let all = (sort != Sort::Column).then(|| cards.clone());
    for c in cards {
        if let Some(col) = columns.iter_mut().find(|x| x.place == c.place) {
            col.cards.push(c);
        }
    }
    // What was finished or put away last comes first.
    for col in &mut columns {
        if matches!(col.place, Place::Done | Place::Archived) {
            col.cards.sort_by_key(|c| std::cmp::Reverse(c.updated_at));
        }
    }
    let (rows, items) = match sort {
        Sort::Column => {
            let mut rows = Vec::new();
            let mut items = Vec::new();
            for col in &columns {
                if col.cards.is_empty() {
                    continue;
                }
                items.push(Item::Heading(col.place, col.cards.len()));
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
        sort != Sort::Column,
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

/// The task's project queue, in order: ids of its Ready tasks (takod's order).
fn queue_of<'a>(board: &'a Board, task: &SummaryTask) -> Vec<&'a str> {
    board
        .tasks
        .iter()
        .filter(|t| t.project_id == task.project_id && is_queued(t))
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

/// What a drop does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Drop {
    /// Nothing: it is there already.
    Stay,
    /// Into the queue: it starts when there is room.
    Start,
    /// Back to the backlog.
    Defer,
    /// To another place in the queue: before this task, or last.
    Queue(Option<String>),
}

/// What dropping `dragged` on the column `to` does, on its card `target` or on its empty space.
/// Tako moves tasks itself as the work goes on; you start them and take them back.
///
/// # Errors
///
/// Why it can't go there.
pub(crate) fn drop_on(
    board: &Board,
    dragged: &str,
    to: Place,
    target: Option<&str>,
) -> Result<Drop, String> {
    let find = |id: &str| board.tasks.iter().find(|t| t.id == id);
    let task = find(dragged).ok_or("it isn't on the board any more")?;
    let from = live::place(task);
    let written = matches!(task.lifecycle.as_str(), "inbox" | "backlog");
    if from == Place::Queued && to == Place::Queued {
        return Ok(match drop_before(board, dragged, target)? {
            Some(before) => Drop::Queue(before),
            None => Drop::Stay,
        });
    }
    if from == to {
        return Ok(Drop::Stay);
    }
    Err(match (from, to) {
        (_, Place::Queued) if written => return Ok(Drop::Start),
        (Place::Queued, Place::Backlog) => return Ok(Drop::Defer),
        (Place::NeedsYou, Place::Backlog) if written => return Ok(Drop::Defer),
        (Place::Backlog, Place::Running) => {
            "put it in Queued: it starts by itself when there is room".into()
        }
        (Place::Queued, Place::Running) => match &task.why {
            Some(why) if task.waiting => format!("it can't start yet. {why}"),
            _ => "it starts by itself when there is room".into(),
        },
        (Place::Running, Place::Backlog | Place::Queued) => {
            "agents are at work on it. Cancel it on its page to stop them".into()
        }
        (Place::NeedsYou, Place::Backlog | Place::Queued | Place::Running) => {
            "it waits for your answer. Open it to decide".into()
        }
        (Place::Done | Place::Archived, _) if to != Place::Archived => "it is finished".into(),
        (_, Place::NeedsYou) => "tasks come here by themselves when they need you".into(),
        (_, Place::Archived) => "archive it with its key instead".into(),
        _ => "it is done once its work is finished and merged".into(),
    })
}

/// The `before` of dropping `dragged` on `target` (a card), or on the queue's empty space
/// (none: last). Dropping a task on itself is no move.
///
/// # Errors
///
/// When either task isn't queued, or they're in different projects.
fn drop_before(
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

    pub(crate) fn task(key: &str, lifecycle: &str, priority: u32) -> SummaryTask {
        SummaryTask {
            id: format!("id-{key}"),
            project_id: "P1".into(),
            key: key.into(),
            title: format!("Task {key}"),
            lifecycle: lifecycle.into(),
            priority,
            iteration: 1,
            queued_at: (lifecycle == "ready").then_some(10),
            updated_at: 1_000,
            ..SummaryTask::default()
        }
    }

    /// `n` tasks spread over every column and two projects, in queue order.
    pub(crate) fn seeded(n: usize) -> Board {
        let states = [
            "inbox",
            "backlog",
            "ready",
            "ready",
            "in_progress",
            "in_progress",
            "awaiting_approval",
            "blocked",
            "done",
        ];
        let mut tasks: Vec<SummaryTask> = (0..n)
            .map(|i| {
                let mut t = task(
                    &format!("SHOP-{}", i + 1),
                    states[i % states.len()],
                    u32::try_from(i % 5).unwrap(),
                );
                t.project_id = if i % 10 == 0 {
                    "P2".into()
                } else {
                    "P1".into()
                };
                t.agents = vec![["Nova", "Orion", "Vega"][i % 3].to_owned()];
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

    fn keys(cards: &[Rc<Card>]) -> Vec<&str> {
        cards.iter().map(|c| c.key.as_str()).collect()
    }

    #[test]
    fn columns_hold_their_tasks_in_queue_order() {
        let b = Board {
            seq: 1,
            now: 0,
            tasks: vec![
                task("S-1", "ready", 1),
                task("S-2", "in_progress", 1),
                task("S-3", "ready", 2),
                task("S-4", "in_progress", 3),
                task("S-5", "done", 3),
            ],
        };
        let m = build(&b, Some("P1"), &Filters::default(), Sort::Column);
        assert_eq!(m.columns.len(), 5, "Archived is hidden");
        let col = |p| keys(&m.columns.iter().find(|c| c.place == p).unwrap().cards).join(",");
        assert_eq!(col(Place::Queued), "S-1,S-3");
        assert_eq!(col(Place::Running), "S-2,S-4");
        assert_eq!(col(Place::Done), "S-5");
        assert!(m.columns[0].cards.is_empty());
        assert!(m.columns[1].cards.iter().all(|c| c.queued));
        // The list sorted by column has a heading per column with tasks, then its rows.
        assert_eq!(
            m.items,
            [
                Item::Heading(Place::Queued, 2),
                Item::Row(0),
                Item::Row(1),
                Item::Heading(Place::Running, 2),
                Item::Row(2),
                Item::Row(3),
                Item::Heading(Place::Done, 1),
                Item::Row(4),
            ]
        );
        assert_eq!(m.row_at(1).map(|c| c.key.as_str()), Some("S-1"));
        assert!(m.row_at(0).is_none());
    }

    #[test]
    fn filters_narrow_by_project_type_workspace_priority_label_source_agent_text_and_activity() {
        let b = seeded(100);
        let all = |f: &Filters| build(&b, Some("P1"), f, Sort::Column);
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
            Sort::Column,
        );
        assert_eq!(every.shown, 100);
        assert_eq!(
            build(&b, None, &Filters::default(), Sort::Column).shown,
            100
        );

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
                .all(|c| matches!(c.place, Place::Running | Place::NeedsYou))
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
        let s = by(Sort::Column);
        assert!(s.rows.windows(2).all(|w| w[0].place <= w[1].place));
        assert_eq!(Sort::Column.next().next().next().next(), Sort::Column);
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
                task("S-1", "ready", 1),
                task("S-2", "ready", 1),
                task("S-3", "ready", 2),
                task("S-4", "backlog", 2),
            ],
        };
        let mut other = task("O-1", "ready", 0);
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
                        Sort::Column,
                        Sort::Priority,
                        Sort::Recent,
                        Sort::Key,
                        Sort::Column,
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
        assert_eq!(filters_set(&f, Sort::Column), 0);
        f.query = "shop".to_owned();
        f.active_only = true;
        assert_eq!(
            filters_set(&f, Sort::Column),
            0,
            "the toolbar shows these itself"
        );
        f.all_projects = true;
        f.agent = Some("Nova".to_owned());
        assert_eq!(filters_set(&f, Sort::Recent), 3);
    }

    #[test]
    fn cards_say_why_they_are_where_they_are() {
        use tako_proto::setup::{SummaryStage, SummaryTrack, SummaryType};
        let mut w = task("S-1", "in_progress", 1);
        w.ai = true;
        w.task_type = Some(SummaryType {
            code: "feature".into(),
            name: "Feature".into(),
            icon: "sparkles".into(),
            color: "#3fcad8".into(),
        });
        w.tracks = vec![SummaryTrack {
            workspace: "BE".into(),
            status: "running".into(),
            agent: "Developer".into(),
            stages: vec![SummaryStage {
                key: "build".into(),
                name: "Build".into(),
                state: "running".into(),
            }],
            ..SummaryTrack::default()
        }];
        let mut asks = w.clone();
        (asks.id, asks.key) = ("id-S-5".into(), "S-5".into());
        asks.asks = Some("clarification".into());
        let mut q = task("S-2", "backlog", 2);
        q.needs_answer = true;
        let mut dep = task("S-6", "ready", 1);
        (dep.waiting, dep.why) = (true, Some("Waits for S-1".into()));
        let b = Board {
            seq: 1,
            now: 0,
            tasks: vec![
                w,
                asks,
                q,
                dep,
                task("S-3", "archived", 2),
                task("S-4", "ready", 2),
                task("S-7", "ready", 2),
            ],
        };
        let hidden = build(&b, Some("P1"), &Filters::default(), Sort::Column);
        assert_eq!((hidden.columns.len(), hidden.shown), (5, 6));
        let shown = Filters {
            archived: true,
            ..Filters::default()
        };
        let m = build(&b, Some("P1"), &shown, Sort::Column);
        let said = |p| -> Vec<(String, String)> {
            let col = m.columns.iter().find(|c| c.place == p).unwrap();
            let one = |c: &Rc<Card>| (c.key.clone(), c.why.text.clone());
            col.cards.iter().map(one).collect()
        };
        let say = |k: &str, w: &str| (k.to_owned(), w.to_owned());
        assert_eq!(
            said(Place::Running),
            [
                say("S-1", "Build, Developer"),
                say("S-5", "Developer asks a question")
            ]
        );
        assert_eq!(said(Place::NeedsYou), [say("S-2", "Asks a question")]);
        assert_eq!(
            said(Place::Queued),
            [
                say("S-6", "Waits for S-1"),
                say("S-4", "Starts next"),
                say("S-7", "Starts when there is room")
            ]
        );
        assert_eq!(said(Place::Archived)[0].0, "S-3");
        let run = &m.columns[2].cards;
        assert!(!run[0].asks && run[1].asks && run[0].ai);
        assert_eq!(run[0].lines[0].steps.len(), 1);
        // Active: what runs, and what waits for you.
        assert_eq!(m.active, 3);
        // The filter reads the line too.
        let find = Filters {
            query: "waits for s-1".into(),
            ..Filters::default()
        };
        assert_eq!(build(&b, None, &find, Sort::Column).rows[0].key, "S-6");
    }

    #[test]
    fn a_drop_starts_defers_or_says_why_not() {
        let mut review = task("S-5", "inbox", 1);
        review.asks = Some("task".into());
        let mut dep = task("S-6", "ready", 3);
        (dep.waiting, dep.why) = (true, Some("Waits for S-3".into()));
        let b = Board {
            seq: 1,
            now: 0,
            tasks: vec![
                task("S-1", "backlog", 1),
                task("S-2", "ready", 1),
                task("S-3", "in_progress", 1),
                task("S-4", "done", 1),
                review,
                dep,
            ],
        };
        let on = |key: &str, to| drop_on(&b, &format!("id-{key}"), to, None);
        assert_eq!(on("S-1", Place::Queued), Ok(Drop::Start));
        assert_eq!(on("S-5", Place::Queued), Ok(Drop::Start));
        assert_eq!(on("S-2", Place::Backlog), Ok(Drop::Defer));
        assert_eq!(on("S-5", Place::Backlog), Ok(Drop::Defer));
        assert_eq!(on("S-2", Place::Queued), Ok(Drop::Queue(None)));
        assert_eq!(on("S-3", Place::Running), Ok(Drop::Stay));
        let no = |key, to| on(key, to).unwrap_err();
        assert!(no("S-1", Place::Running).contains("put it in Queued"));
        assert!(no("S-2", Place::Running).contains("when there is room"));
        assert!(no("S-6", Place::Running).contains("Waits for S-3"));
        assert!(no("S-3", Place::Backlog).contains("Cancel it"));
        assert!(no("S-3", Place::Done).contains("once"));
        assert!(no("S-1", Place::NeedsYou).contains("by themselves"));
        assert!(no("S-4", Place::Queued).contains("finished"));
        assert!(no("S-5", Place::Running).contains("Open it"));
    }
}
