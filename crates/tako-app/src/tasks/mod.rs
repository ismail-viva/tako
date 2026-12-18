//! The Tasks screen (step 7.3): the board (columns by status) and the list (sorted rows with
//! stage headings), with filters for project, priority, agent, mode, text and active only.
//! It reads takod's `task.board`, re-read on every event, and moves tasks in the queue or
//! changes their priority through takod's `task.queue_move` and `task.set_priority`, so a
//! move here is a move of the real queue.
//!
//! Keys (the `task_list` context): j/k move, h/l change column, v board or list, / filter,
//! o sort, A active only, J/K move down/up the queue, = and - raise or lower the priority,
//! Enter opens. Dragging a queued card onto another queued card moves it there.

pub(crate) mod model;

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, FontWeight, InteractiveElement as _,
    IntoElement, Keystroke, ParentElement as _, Pixels, Point, Render, ScrollStrategy,
    SharedString, StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window,
    div, px, uniform_list,
};
use tako_proto::setup::{TaskPriorityParams, TaskQueueMoveParams};

use self::model::{Card, Filters, Item, Model, Sort, View};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, PriorityBadge, StatusBadge};
use crate::components::feedback::StateView;
use crate::components::segmented::Segmented;
use crate::components::{hsla, wash};
use crate::connection::Request;
use crate::theme::Theme;

/// A board card's height, gap included (the board's lists are uniform).
const CARD_H: f32 = 92.0;
/// A list line's height.
const ROW_H: f32 = 34.0;
/// A board column's width.
const COLUMN_W: f32 = 264.0;

/// The screen's state: what is shown and what is selected.
#[derive(Debug, Default)]
pub(crate) struct TasksState {
    /// Board or list.
    pub(crate) view: View,
    /// The list's order.
    pub(crate) sort: Sort,
    /// What's shown.
    pub(crate) filters: Filters,
    /// Typing a filter (/): plain keys go to the query.
    pub(crate) typing: bool,
    /// The board's selected column.
    pub(crate) col: usize,
    /// The selected card in that column.
    pub(crate) row: usize,
    /// The list's selected line.
    pub(crate) line: usize,
    list_scroll: UniformListScrollHandle,
    column_scroll: Vec<UniformListScrollHandle>,
    /// The last model built and what it was built from, so a frame builds it at most once.
    cache: std::cell::RefCell<Option<(CacheKey, Rc<Model>)>>,
}

/// What a model is built from: takod's board (by its sequence and time), the project, the
/// filters and the sort.
type CacheKey = (i64, i64, usize, Option<String>, Filters, Sort);

/// A card while it is dragged.
#[derive(Debug, Clone)]
pub(crate) struct DraggedTask {
    /// Its id.
    pub(crate) id: String,
    key: String,
    title: String,
    theme: Arc<Theme>,
}

impl Render for DraggedTask {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        div()
            .w(px(COLUMN_W - 24.0))
            .p(px(10.0))
            .rounded(px(t.radii.panel))
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.accent_ring))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.0))
                    .text_color(hsla(t.c.fg3))
                    .child(self.key.clone()),
            )
            .child(div().truncate().child(self.title.clone()))
    }
}

impl TakoApp {
    /// Whether the Tasks screen is on show.
    #[must_use]
    pub(crate) fn on_tasks(&self) -> bool {
        self.shell.destination == crate::shell::nav::Destination::Tasks
    }

    /// The model for the project on show, with the screen's filters and sort.
    pub(crate) fn tasks_model(&self) -> Option<Rc<Model>> {
        let board = self.store.board.as_ref()?;
        let project = self.current_project().map(|p| p.id.clone());
        let key: CacheKey = (
            board.seq,
            board.now,
            board.tasks.len(),
            project,
            self.tasks.filters.clone(),
            self.tasks.sort,
        );
        let mut cache = self.tasks.cache.borrow_mut();
        if let Some((k, m)) = cache.as_ref()
            && *k == key
        {
            return Some(Rc::clone(m));
        }
        let m = Rc::new(model::build(
            board,
            key.3.as_deref(),
            &self.tasks.filters,
            self.tasks.sort,
        ));
        *cache = Some((key, Rc::clone(&m)));
        Some(m)
    }

    /// The selected task, if any.
    pub(crate) fn tasks_selected(&self, m: &Model) -> Option<Card> {
        match self.tasks.view {
            View::Board => {
                let col = m.columns.get(self.tasks.col)?;
                let n = col.cards.len();
                (n > 0)
                    .then(|| col.cards.get(self.tasks.row.min(n - 1)).cloned())
                    .flatten()
            }
            View::List => m.row_at(self.tasks.line).cloned(),
        }
    }

    /// Moves the selection by `by` cards or rows (j/k).
    pub(crate) fn tasks_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(m) = self.tasks_model() else {
            return;
        };
        match self.tasks.view {
            View::Board => {
                let n = m.columns.get(self.tasks.col).map_or(0, |c| c.cards.len());
                if n == 0 {
                    return;
                }
                let at = self.tasks.row.min(n - 1);
                self.tasks.row = at.saturating_add_signed(by).min(n - 1);
                if let Some(s) = self.tasks.column_scroll.get(self.tasks.col) {
                    s.scroll_to_item(self.tasks.row, ScrollStrategy::Nearest);
                }
            }
            View::List => {
                let Some(line) = next_row(&m.items, self.tasks.line, by) else {
                    return;
                };
                self.tasks.line = line;
                self.tasks
                    .list_scroll
                    .scroll_to_item(line, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    /// Moves to the column on the left or right (h/l), on the board.
    pub(crate) fn tasks_column(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.tasks.view != View::Board {
            return;
        }
        let last = model::COLUMNS.len() - 1;
        self.tasks.col = self.tasks.col.saturating_add_signed(by).min(last);
        self.tasks.row = 0;
        cx.notify();
    }

    /// Board or list (v).
    pub(crate) fn tasks_toggle_view(&mut self, cx: &mut Context<Self>) {
        self.tasks.view = match self.tasks.view {
            View::Board => View::List,
            View::List => View::Board,
        };
        cx.notify();
    }

    /// The next sort (o); the list shows it.
    pub(crate) fn tasks_cycle_sort(&mut self, cx: &mut Context<Self>) {
        self.tasks.sort = self.tasks.sort.next();
        self.tasks.view = View::List;
        self.tasks.line = 0;
        cx.notify();
    }

    /// Only active tasks, or all (A).
    pub(crate) fn tasks_toggle_active(&mut self, cx: &mut Context<Self>) {
        self.tasks.filters.active_only = !self.tasks.filters.active_only;
        self.reset_selection();
        cx.notify();
    }

    /// Starts typing a filter (/).
    pub(crate) fn tasks_start_filter(&mut self, cx: &mut Context<Self>) {
        self.tasks.typing = true;
        cx.notify();
    }

    fn reset_selection(&mut self) {
        self.tasks.row = 0;
        self.tasks.line = 0;
    }

    /// A keystroke while typing a filter; true when it was used.
    pub(crate) fn tasks_filter_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.tasks
                    .filters
                    .query
                    .push_str(&crate::keys::paste_text(&text, false));
                self.reset_selection();
                cx.notify();
            }
            return true;
        }
        let Some(key) = crate::keys::plain_key(ks) else {
            return false;
        };
        match key.as_str() {
            "escape" => {
                self.tasks.filters.query.clear();
                self.tasks.typing = false;
            }
            "enter" => self.tasks.typing = false,
            "backspace" => {
                self.tasks.filters.query.pop();
            }
            k if k.chars().count() == 1 => self.tasks.filters.query.push_str(k),
            "space" => self.tasks.filters.query.push(' '),
            _ => return true,
        }
        self.reset_selection();
        cx.notify();
        true
    }

    /// Opens the selected task (Enter). Task detail is step 7.4.
    pub(crate) fn tasks_open(&mut self, cx: &mut Context<Self>) {
        let Some(card) = self.tasks_model().and_then(|m| self.tasks_selected(&m)) else {
            return;
        };
        self.open_detail(card.key, cx);
    }

    /// Raises (`up`) or lowers the selected task's priority (= and -).
    pub(crate) fn tasks_priority(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(card) = self.tasks_model().and_then(|m| self.tasks_selected(&m)) else {
            return;
        };
        let priority = if up {
            card.priority.checked_sub(1)
        } else {
            (card.priority < 4).then_some(card.priority + 1)
        };
        let Some(priority) = priority else {
            let end = if up { "highest (P0)" } else { "lowest (P4)" };
            self.toast(format!("{} is already at the {end}", card.key), cx);
            return;
        };
        self.send_task(
            Request::SetPriority(TaskPriorityParams {
                id: card.id,
                priority,
            }),
            cx,
        );
    }

    /// Moves the selected task one place up (`up`) or down the queue (K and J).
    pub(crate) fn tasks_queue_step(&mut self, up: bool, cx: &mut Context<Self>) {
        let Some(card) = self.tasks_model().and_then(|m| self.tasks_selected(&m)) else {
            return;
        };
        let Some(board) = self.store.board.as_ref() else {
            return;
        };
        match model::step(board, &card.id, up) {
            Err(why) => self.toast(format!("{}: {why}", card.key), cx),
            Ok(None) => {
                let end = if up { "top" } else { "bottom" };
                self.toast(
                    format!("{} is already at the {end} of the queue", card.key),
                    cx,
                );
            }
            Ok(Some(before)) => {
                // Follow the card: up one place, or down one.
                if self.tasks.view == View::Board {
                    self.tasks.row = if up {
                        self.tasks.row.saturating_sub(1)
                    } else {
                        self.tasks.row + 1
                    };
                }
                self.send_task(
                    Request::QueueMove(TaskQueueMoveParams {
                        id: card.id,
                        before,
                    }),
                    cx,
                );
            }
        }
    }

    /// A card dropped on `target` (a card), or on a column's empty space.
    pub(crate) fn tasks_drop(
        &mut self,
        dragged: &DraggedTask,
        target: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(board) = self.store.board.as_ref() else {
            return;
        };
        match model::drop_before(board, &dragged.id, target) {
            Err(why) => self.toast(format!("{}: {why}", dragged.key), cx),
            Ok(None) => {}
            Ok(Some(before)) => self.send_task(
                Request::QueueMove(TaskQueueMoveParams {
                    id: dragged.id.clone(),
                    before,
                }),
                cx,
            ),
        }
    }

    fn send_task(&mut self, request: Request, cx: &mut Context<Self>) {
        let sent = self.control.as_ref().is_some_and(|c| c.send(request));
        if !sent {
            self.toast("Can't reach takod".into(), cx);
        }
    }

    /// takod's answer to a priority change or a queue move.
    pub(crate) fn task_changed(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        let text = match result {
            Ok(text) => text,
            Err(e) => format!("Not moved: {e}"),
        };
        self.toast(text, cx);
    }

    /// The main area.
    pub(crate) fn tasks_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(m) = self.tasks_model() else {
            return StateView::loading(&t, "Loading tasks…").into_any_element();
        };
        let selected = self.tasks_selected(&m).map(|c| c.id);
        let body = if m.shown == 0 {
            let (head, text) = if self.tasks.filters == Filters::default() {
                (
                    "No tasks yet",
                    crate::shell::actions::key("Press ⌘N to add one.", "Press Ctrl+N to add one."),
                )
            } else {
                (
                    "No task matches",
                    "Change the filters, or press Escape while typing to clear the text.",
                )
            };
            StateView::empty(&t, head, text).into_any_element()
        } else {
            match self.tasks.view {
                View::Board => self.board(&t, &m, selected.as_deref(), cx),
                View::List => self.list(&t, &m, selected.as_deref(), cx),
            }
        };
        div()
            .id("tasks")
            .size_full()
            .flex()
            .flex_col()
            .child(self.toolbar(&t, &m, cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn toolbar(&self, t: &Arc<Theme>, m: &Model, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.tasks.filters;
        let view = Segmented::new(
            t,
            "tasks-view",
            ["Board", "List"],
            usize::from(self.tasks.view == View::List),
        )
        .on_select({
            let this = cx.entity().downgrade();
            move |i, _, cx| {
                let _gone = this.update(cx, |app, cx| {
                    app.tasks.view = if i == 0 { View::Board } else { View::List };
                    cx.notify();
                });
            }
        });
        let query = if f.query.is_empty() && !self.tasks.typing {
            "Filter by key, title or note".to_owned()
        } else if self.tasks.typing {
            format!("{}▏", f.query)
        } else {
            f.query.clone()
        };
        let filter_box = div()
            .id("tasks-filter")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(28.0))
            .w(px(240.0))
            .px(px(10.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(if self.tasks.typing {
                t.c.accent_ring
            } else {
                t.c.line2
            }))
            .cursor_text()
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.tasks_start_filter(cx)))
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(if f.query.is_empty() && !self.tasks.typing {
                        t.c.fg3
                    } else {
                        t.c.fg
                    }))
                    .child(query),
            )
            .child(Kbd::new(t, "/"));
        let agents = m.agents.clone();
        let modes = m.modes.clone();
        let chips = [
            (
                "project",
                if f.all_projects {
                    "All projects".to_owned()
                } else {
                    "This project".to_owned()
                },
                f.all_projects,
            ),
            (
                "priority",
                f.priority
                    .map_or_else(|| "Any priority".to_owned(), |p| format!("P{p}")),
                f.priority.is_some(),
            ),
            (
                "agent",
                f.agent.clone().unwrap_or_else(|| "Any agent".to_owned()),
                f.agent.is_some(),
            ),
            (
                "mode",
                f.mode.clone().unwrap_or_else(|| "Any mode".to_owned()),
                f.mode.is_some(),
            ),
            ("active", "Active only".to_owned(), f.active_only),
            (
                "sort",
                format!("Sort: {}", self.tasks.sort.label()),
                self.tasks.sort != Sort::Stage,
            ),
        ];
        let chips = chips.into_iter().map(|(id, label, on)| {
            let agents = agents.clone();
            let modes = modes.clone();
            chip(t, id, label, on).on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                let f = &mut app.tasks.filters;
                match id {
                    "project" => f.all_projects = !f.all_projects,
                    "priority" => f.priority = model::cycle_priority(f.priority),
                    "agent" => f.agent = model::cycle(f.agent.as_ref(), &agents),
                    "mode" => f.mode = model::cycle(f.mode.as_ref(), &modes),
                    "active" => f.active_only = !f.active_only,
                    _ => app.tasks.sort = app.tasks.sort.next(),
                }
                app.reset_selection();
                cx.notify();
            }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(22.0))
            .pt(px(18.0))
            .pb(px(12.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Tasks"),
                    )
                    .child(view)
                    .child(Kbd::new(t, "v"))
                    .child(filter_box)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(t.c.fg3))
                            .child(format!("{} tasks · {} active", m.shown, m.active)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(chips),
            )
    }

    fn board(
        &self,
        t: &Arc<Theme>,
        m: &Rc<Model>,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = div()
            .id("tasks-board")
            .size_full()
            .overflow_x_scroll()
            .flex()
            .flex_row()
            .gap(px(12.0))
            .p(px(16.0));
        for (ci, col) in m.columns.iter().enumerate() {
            let scroll = self
                .tasks
                .column_scroll
                .get(ci)
                .cloned()
                .unwrap_or_default();
            let n = col.cards.len();
            let queue = col.id == "todo";
            let current = ci == self.tasks.col;
            let cards: AnyElement = if n == 0 {
                div()
                    .mx(px(8.0))
                    .mt(px(4.0))
                    .mb(px(10.0))
                    .py(px(14.0))
                    .rounded(px(t.radii.panel))
                    .border_1()
                    .border_dashed()
                    .border_color(hsla(t.c.line2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(t.c.fg3))
                    .child("Drop a task here")
                    .into_any_element()
            } else {
                let m = Rc::clone(m);
                let selected = selected.map(ToOwned::to_owned);
                let theme = Arc::clone(t);
                uniform_list(
                    SharedString::from(format!("column-{}", col.id)),
                    n,
                    cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                        let Some(col) = m.columns.get(ci) else {
                            return Vec::new();
                        };
                        col.cards
                            .get(range.clone())
                            .unwrap_or_default()
                            .iter()
                            .zip(range)
                            .map(|(c, i)| {
                                let on = selected.as_deref() == Some(c.id.as_str());
                                board_card(&theme, c, ci, i, on, queue, cx)
                            })
                            .collect()
                    }),
                )
                .track_scroll(&scroll)
                .flex_1()
                .into_any_element()
            };
            let mut column = div()
                .id(SharedString::from(format!("col-{}", col.id)))
                .flex_none()
                .w(px(COLUMN_W))
                .h_full()
                .flex()
                .flex_col()
                .rounded(px(11.0))
                .bg(wash(t.c.raised2, 0.55))
                .border_1()
                .border_color(hsla(if current { t.c.line2 } else { t.c.line }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(12.0))
                        .py(px(10.0))
                        .child(
                            div()
                                .size(px(8.0))
                                .rounded_full()
                                .bg(hsla(t.status_color(col.id))),
                        )
                        .child(
                            div()
                                .text_size(px(t.sizes.small))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(col.label),
                        )
                        .child(
                            div()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(t.c.fg3))
                                .child(n.to_string()),
                        ),
                )
                .child(div().flex_1().min_h_0().flex().flex_col().child(cards));
            if queue {
                let wash = t.c.accent_soft;
                column = column
                    .drag_over::<DraggedTask>(move |s, _, _, _| s.bg(hsla(wash)))
                    .on_drop(cx.listener(|app, d: &DraggedTask, _, cx| {
                        app.tasks_drop(d, None, cx);
                    }));
            }
            row = row.child(column);
        }
        row.into_any_element()
    }

    fn list(
        &self,
        t: &Arc<Theme>,
        m: &Rc<Model>,
        selected: Option<&str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .h(px(28.0))
            .px(px(22.0))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.fg3))
            .child(div().w(px(88.0)).child("Key"))
            .child(div().flex_1().child("Title"))
            .child(div().w(px(130.0)).child("Stage"))
            .child(div().w(px(90.0)).child("Where"))
            .child(div().w(px(110.0)).child("Agents"))
            .child(div().w(px(34.0)).child("Prio"))
            .child(div().w(px(170.0)).child("Note"))
            .child(div().w(px(40.0)).child("Age"));
        let m2 = Rc::clone(m);
        let selected = selected.map(ToOwned::to_owned);
        let theme = Arc::clone(t);
        let lines = uniform_list(
            "tasks-list",
            m.items.len(),
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        Some(match m2.items.get(i)? {
                            Item::Heading(ci, n) => heading(&theme, *ci, *n).into_any_element(),
                            Item::Row(r) => {
                                let c = m2.rows.get(*r)?;
                                let on = selected.as_deref() == Some(c.id.as_str());
                                list_row(&theme, c, i, on, cx)
                            }
                        })
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.tasks.list_scroll)
        .flex_1();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header)
            .child(lines)
            .into_any_element()
    }
}

impl TasksState {
    /// A fresh state with one scroll handle per board column.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            column_scroll: model::COLUMNS
                .iter()
                .map(|_| UniformListScrollHandle::new())
                .collect(),
            ..Self::default()
        }
    }
}

/// The next row line from `at` by `by` steps, skipping headings.
fn next_row(items: &[Item], at: usize, by: isize) -> Option<usize> {
    let rows: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, it)| matches!(it, Item::Row(_)))
        .map(|(i, _)| i)
        .collect();
    let last = rows.len().checked_sub(1)?;
    let here = rows.iter().position(|&i| i >= at).unwrap_or(last);
    // From a heading (or past the end) the first step lands on the row it points at.
    let pos = if rows.get(here) == Some(&at) {
        here.saturating_add_signed(by).min(last)
    } else {
        here
    };
    rows.get(pos).copied()
}

fn chip(t: &Theme, id: &'static str, label: String, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(format!("tasks-chip-{id}")))
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(9.0))
        .rounded(px(12.0))
        .border_1()
        .cursor_pointer()
        .text_size(px(t.sizes.small))
        .map(|d| {
            if on {
                d.bg(hsla(t.c.accent_soft))
                    .border_color(hsla(t.c.accent_ring))
                    .text_color(hsla(t.c.fg))
            } else {
                d.bg(hsla(t.c.raised2))
                    .border_color(hsla(t.c.line))
                    .text_color(hsla(t.c.fg2))
                    .hover(|d| d.bg(hsla(t.c.hover)))
            }
        })
        .child(label)
}

fn heading(t: &Theme, ci: usize, n: usize) -> impl IntoElement {
    let (id, label, _) = model::COLUMNS
        .get(ci)
        .copied()
        .unwrap_or(("backlog", "", &[]));
    div()
        .flex()
        .flex_row()
        .items_end()
        .gap(px(6.0))
        .h(px(ROW_H))
        .px(px(22.0))
        .pb(px(6.0))
        .text_size(px(t.sizes.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(
            div()
                .size(px(7.0))
                .mb(px(4.0))
                .rounded_full()
                .bg(hsla(t.status_color(id))),
        )
        .child(label)
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.fg3))
                .child(n.to_string()),
        )
}

fn select<T: 'static>(
    selected_line: usize,
    col: Option<usize>,
) -> impl Fn(&mut TakoApp, &T, &mut Window, &mut Context<TakoApp>) + 'static {
    move |app, _, _, cx| {
        match col {
            Some(c) => {
                app.tasks.col = c;
                app.tasks.row = selected_line;
            }
            None => app.tasks.line = selected_line,
        }
        cx.notify();
    }
}

fn drag_ghost(
    d: &DraggedTask,
    _: Point<Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> gpui::Entity<DraggedTask> {
    let d = d.clone();
    cx.new(|_| d)
}

fn board_card(
    t: &Arc<Theme>,
    c: &Card,
    ci: usize,
    i: usize,
    selected: bool,
    queue: bool,
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let target = c.id.clone();
    let inner = div()
        .size_full()
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .rounded(px(t.radii.panel))
        .bg(hsla(t.c.content))
        .border_1()
        .border_color(hsla(if selected { t.c.accent_ring } else { t.c.line }))
        .hover(|d| d.border_color(hsla(t.c.line2)))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_size(px(11.0))
                        .text_color(hsla(t.c.fg3))
                        .child(c.key.clone()),
                )
                .child(PriorityBadge::new(t, u8::try_from(c.priority).unwrap_or(4)))
                .children(c.workspaces.iter().take(2).map(|w| tag(t, w)))
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(t.c.fg3))
                        .child(c.age.clone()),
                ),
        )
        .child(
            div()
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .child(c.title.clone()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .children(c.progress.map(|p| progress(t, p)))
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_size(px(11.0))
                        .text_color(hsla(t.c.fg2))
                        .child(c.meta.clone()),
                )
                .children(
                    c.agents
                        .iter()
                        .take(3)
                        .map(|a| crate::dashboard::initial(t, a)),
                ),
        );
    let mut card = div()
        .id(SharedString::from(format!("card-{}", c.id)))
        .h(px(CARD_H))
        .px(px(6.0))
        .pb(px(6.0))
        .cursor_pointer()
        .on_click(cx.listener(select::<ClickEvent>(i, Some(ci))))
        .child(inner);
    if queue {
        card = card
            .on_drag(
                DraggedTask {
                    id: c.id.clone(),
                    key: c.key.clone(),
                    title: c.title.clone(),
                    theme: Arc::clone(t),
                },
                drag_ghost,
            )
            .drag_over::<DraggedTask>(|s, _, _, _| s.opacity(0.6))
            .on_drop(cx.listener(move |app, d: &DraggedTask, _, cx| {
                cx.stop_propagation();
                app.tasks_drop(d, Some(&target), cx);
            }));
    }
    card.into_any_element()
}

fn list_row(
    t: &Arc<Theme>,
    c: &Card,
    line: usize,
    selected: bool,
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let small = |text: String, w: f32, col| {
        div()
            .w(px(w))
            .flex_none()
            .truncate()
            .text_size(px(t.sizes.small))
            .text_color(hsla(col))
            .child(text)
    };
    div()
        .id(SharedString::from(format!("row-{}", c.id)))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(ROW_H))
        .px(px(22.0))
        .cursor_pointer()
        .hover(|d| d.bg(hsla(t.c.hover)))
        .when(selected, |d| d.bg(hsla(t.c.accent_soft)))
        .on_click(cx.listener(select::<ClickEvent>(line, None)))
        .child(
            div()
                .w(px(88.0))
                .flex_none()
                .font(t.fonts.mono.clone())
                .text_size(px(11.0))
                .text_color(hsla(t.c.fg3))
                .child(c.key.clone()),
        )
        .child(div().flex_1().min_w_0().truncate().child(c.title.clone()))
        .child(
            div()
                .w(px(130.0))
                .flex_none()
                .child(StatusBadge::new(t, c.status.clone()).label(c.status_label.clone())),
        )
        .child(small(c.workspaces.join(" "), 90.0, t.c.fg2))
        .child(small(c.agents.join(", "), 110.0, t.c.fg2))
        .child(
            div()
                .w(px(34.0))
                .flex_none()
                .child(PriorityBadge::new(t, u8::try_from(c.priority).unwrap_or(4))),
        )
        .child(small(c.meta.clone(), 170.0, t.c.fg2))
        .child(small(c.age.clone(), 40.0, t.c.fg3))
        .into_any_element()
}

fn tag(t: &Theme, text: &str) -> impl IntoElement {
    div()
        .px(px(4.0))
        .rounded(px(t.radii.chip))
        .border_1()
        .border_color(hsla(t.c.line2))
        .text_size(px(10.0))
        .text_color(hsla(t.c.fg2))
        .child(text.to_owned())
}

fn progress(t: &Theme, percent: u32) -> impl IntoElement {
    #[allow(clippy::cast_precision_loss)]
    let w = 40.0 * percent.min(100) as f32 / 100.0;
    div()
        .w(px(40.0))
        .h(px(4.0))
        .rounded(px(2.0))
        .bg(hsla(t.c.line2))
        .child(div().w(px(w)).h_full().rounded(px(2.0)).bg(hsla(t.c.blue)))
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::time::{Duration, Instant};

    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use tako_proto::setup::Counts;

    use super::*;
    use crate::connection::Control;
    use crate::shell::nav::Destination;
    use crate::store::{ProjectInfo, Update};

    /// The app on the Tasks screen with `n` seeded tasks, and the requests it sends.
    pub(crate) fn open(
        n: usize,
        cx: &mut TestAppContext,
    ) -> (
        Entity<TakoApp>,
        &mut VisualTestContext,
        UnboundedReceiver<Request>,
    ) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        let (control, asked) = Control::for_test();
        view.update(cx, |app, _| app.control = Some(control));
        let send = |u: Update| tx.unbounded_send(u).unwrap();
        send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: Counts {
                projects: 1,
                seq: 1,
                ..Counts::default()
            },
        });
        send(Update::Projects(vec![ProjectInfo {
            id: "P1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            workspaces: 1,
            ..ProjectInfo::default()
        }]));
        send(Update::Board(model::tests::seeded(n)));
        cx.run_until_parked();
        view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
        cx.run_until_parked();
        (view, cx, asked)
    }

    fn selected(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Card {
        view.read_with(cx, |app, _| {
            let m = app.tasks_model().unwrap();
            app.tasks_selected(&m).unwrap()
        })
    }

    /// Keys move around the board and list, filter, and send queue moves and priority
    /// changes to takod; a drop sends a queue move too.
    #[gpui::test]
    fn keys_and_drops_reach_takod(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = open(60, cx);
        let board = view.read_with(cx, |app, _| app.store.board.clone().unwrap());
        assert_eq!(selected(&view, cx).status, "backlog");
        cx.simulate_keystrokes("l l");
        let first = selected(&view, cx);
        assert_eq!(first.status, "todo", "the Queued column");
        cx.simulate_keystrokes("j");
        let second = selected(&view, cx);
        assert_ne!(second.id, first.id);

        // K moves the second queued task above the first.
        cx.simulate_keystrokes("shift-k");
        cx.run_until_parked();
        match asked.try_recv().unwrap() {
            Request::QueueMove(p) => {
                assert_eq!(p.id, second.id);
                assert_eq!(p.before.as_deref(), Some(first.id.as_str()));
            }
            other => panic!("expected a queue move, got {other:?}"),
        }
        // Already at the top: nothing is sent.
        cx.simulate_keystrokes("shift-k");
        cx.run_until_parked();
        assert!(asked.try_recv().is_err());

        // = raises the priority of a task below P0.
        let p0 = model::build(&board, Some("P1"), &Filters::default(), Sort::Stage);
        let col = view.read_with(cx, |app, _| app.tasks.col);
        let at = p0.columns[col]
            .cards
            .iter()
            .position(|c| c.priority > 0)
            .unwrap();
        view.update(cx, |app, _| app.tasks.row = at);
        let card = selected(&view, cx);
        cx.simulate_keystrokes("=");
        cx.run_until_parked();
        match asked.try_recv().unwrap() {
            Request::SetPriority(p) => {
                assert_eq!(p.id, card.id);
                assert_eq!(p.priority, card.priority - 1);
            }
            other => panic!("expected a priority change, got {other:?}"),
        }

        // A drop on the first queued card sends a move before it; a drop on a task that
        // isn't queued is refused here.
        let ghost = |c: &Card, t: Arc<Theme>| DraggedTask {
            id: c.id.clone(),
            key: c.key.clone(),
            title: c.title.clone(),
            theme: t,
        };
        view.update(cx, |app, cx| {
            let t = Arc::clone(&app.theme);
            app.tasks_drop(&ghost(&second, t), Some(&first.id), cx);
        });
        match asked.try_recv().unwrap() {
            Request::QueueMove(p) => assert_eq!(p.before.as_deref(), Some(first.id.as_str())),
            other => panic!("expected a queue move, got {other:?}"),
        }
        let done = p0.columns.last().unwrap().cards[0].clone();
        view.update(cx, |app, cx| {
            let t = Arc::clone(&app.theme);
            app.tasks_drop(&ghost(&done, t), Some(&first.id), cx);
        });
        assert!(asked.try_recv().is_err());
        view.read_with(cx, |app, _| {
            assert!(app.toast.as_deref().unwrap().contains(model::NOT_QUEUED));
        });

        // v shows the list, o sorts it, / filters it by text, Escape clears.
        cx.simulate_keystrokes("v");
        view.read_with(cx, |app, _| assert_eq!(app.tasks.view, View::List));
        cx.simulate_keystrokes("o");
        view.read_with(cx, |app, _| assert_eq!(app.tasks.sort, Sort::Priority));
        cx.simulate_keystrokes("/ s h o p - 4 2");
        view.read_with(cx, |app, _| {
            assert!(app.tasks.typing);
            assert_eq!(app.tasks.filters.query, "shop-42");
            assert_eq!(app.tasks_model().unwrap().shown, 1);
        });
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| assert!(!app.tasks.typing));
        cx.simulate_keystrokes("/ escape");
        view.read_with(cx, |app, _| {
            assert!(app.tasks.filters.query.is_empty());
            assert!(app.tasks_model().unwrap().shown > 1);
        });
        // takod's answer shows as a toast.
        view.update(cx, |app, cx| {
            app.task_changed(Ok("SHOP-3 is now P1".into()), cx);
        });
        view.read_with(cx, |app, _| {
            assert_eq!(app.toast.as_deref(), Some("SHOP-3 is now P1"));
        });
    }

    /// The best frame time over the board and the list, moving the selection each frame.
    fn best_frame(n: usize, cx: &mut TestAppContext) -> Duration {
        let (view, cx, _asked) = open(n, cx);
        let mut best = Duration::MAX;
        for view_key in ["", "v"] {
            if !view_key.is_empty() {
                cx.simulate_keystrokes(view_key);
            }
            for _ in 0..10 {
                let start = Instant::now();
                view.update(cx, |app, cx| app.tasks_move(7, cx));
                cx.update(|window, cx| window.draw(cx).clear(cx));
                best = best.min(start.elapsed());
            }
        }
        best
    }

    /// 500 tasks scroll within a 60 fps frame (16 ms) in a release build, and 5,000 cost about
    /// the same, since the board's columns and the list draw only the rows on screen. Debug
    /// builds draw several times slower (about 17 ms here, 2 ms in release), so they get a
    /// looser budget.
    #[gpui::test]
    fn five_hundred_tasks_draw_within_a_frame(cx: &mut TestAppContext) {
        let budget = if cfg!(debug_assertions) {
            Duration::from_millis(80)
        } else {
            Duration::from_millis(16)
        };
        let five_hundred = best_frame(500, cx);
        let five_thousand = best_frame(5_000, cx);
        assert!(
            five_hundred < budget,
            "a frame with 500 tasks took {five_hundred:?}, over {budget:?}"
        );
        assert!(
            five_thousand < five_hundred * 2 + Duration::from_millis(5),
            "5,000 tasks took {five_thousand:?} a frame against {five_hundred:?} for 500"
        );
    }
}
