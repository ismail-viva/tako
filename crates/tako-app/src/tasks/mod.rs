//! The Tasks screen: the board (five columns by where tasks are) and the list (sorted rows with
//! the same headings), with filters for project, priority, agent, mode, text and active only.
//! It reads takod's `task.board`, re-read on every event, and moves tasks in the queue or
//! changes their priority through takod's `task.queue_move` and `task.set_priority`, so a
//! move here is a move of the real queue.
//!
//! Keys (the `task_list` context): j/k move, 0 and $ go to the first and last task, h/l go to
//! the next column with tasks, a starts a task and b takes it back to the backlog, v board or
//! list, / filter, o sort, A active only, J/K move down/up the queue, = and - raise or lower the priority,
//! Enter opens, x archives or un-archives. Archived tasks and their column are hidden until the
//! archive key shows them. Cards are dragged to Queued to start them, back to Backlog, and up and
//! down the queue; any other move says why not.

pub(crate) mod card;
pub(crate) mod model;

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, FontWeight, InteractiveElement as _,
    IntoElement, Keystroke, Pixels, Point, Render, ScrollHandle, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, anchored,
    deferred, div, point, px, uniform_list,
};
use tako_proto::setup::{TaskMoveParams, TaskPriorityParams, TaskQueueMoveParams};

use self::model::{Card, Column, Drop, Filters, Item, Model, Sort, View};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, PriorityBadge, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::menu::{Menu, MenuItem};
use crate::connection::Request;
use crate::keys::{FIRST, LAST};
use crate::live::Place;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The height of a column's cards, gap included (each column's list is uniform): with room for
/// the stages, by workspace, where one has them, and for why it is there where one says so.
pub(crate) fn card_h(col: &Column) -> f32 {
    let lines = |c: &Rc<Card>| c.lines.len().min(card::STRIPS);
    let most = col.cards.iter().map(lines).max().unwrap_or(0);
    match (col.place, most) {
        (Place::Running, 2..) => 160.0,
        (Place::Running, _) => 142.0,
        _ if col.cards.iter().all(|c| c.why.text.is_empty()) => 96.0,
        _ => 122.0,
    }
}

/// A list line's height.
const ROW_H: f32 = 36.0;
/// The list's column widths (the design's `.lhead`) and the gap between them.
const LIST_GAP: f32 = 10.0;
const LIST_KEY: f32 = 64.0;
const LIST_STAGE: f32 = 104.0;
const LIST_WHERE: f32 = 72.0;
const LIST_AGENTS: f32 = 84.0;
const LIST_PRIO: f32 = 72.0;
const LIST_NOTE: f32 = 230.0;
const LIST_AGE: f32 = 34.0;
/// The least width of a board column; they share what room there is.
pub(crate) const COLUMN_W: f32 = 216.0;
/// The gap between the board's columns, and the room at its sides.
const COLUMN_GAP: f32 = 12.0;
const BOARD_PAD: f32 = 20.0;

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
    /// The toolbar's Filters menu is open.
    pub(crate) filters_open: bool,
    /// The board's selected column.
    pub(crate) col: usize,
    /// The selected card in that column.
    pub(crate) row: usize,
    /// The list's selected line.
    pub(crate) line: usize,
    list_scroll: UniformListScrollHandle,
    column_scroll: Vec<UniformListScrollHandle>,
    /// The board's sideways scroll.
    board_scroll: ScrollHandle,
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
        let filters = Filters {
            archived: self.show_archived,
            ..self.tasks.filters.clone()
        };
        let key: CacheKey = (
            board.seq,
            board.now,
            board.tasks.len(),
            project,
            filters,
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
            &key.4,
            self.tasks.sort,
        ));
        *cache = Some((key, Rc::clone(&m)));
        Some(m)
    }

    /// The selected task, if any.
    pub(crate) fn tasks_selected(&self, m: &Model) -> Option<Rc<Card>> {
        match self.tasks.view {
            View::Board => {
                let col = m.columns.get(self.tasks.col)?;
                let n = col.cards.len();
                (n > 0)
                    .then(|| col.cards.get(self.tasks.row.min(n - 1)).cloned())
                    .flatten()
            }
            View::List => m.row_at(m.row_line(self.tasks.line)?).cloned(),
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
                self.tasks.row = crate::keys::wrap(self.tasks.row, by, n);
                if let Some(s) = self.tasks.column_scroll.get(self.tasks.col) {
                    s.scroll_to_item(self.tasks.row, ScrollStrategy::Nearest);
                }
            }
            View::List => {
                // From the row on show as selected: on a heading that is its first task.
                let Some(at) = m.row_line(self.tasks.line) else {
                    return;
                };
                let Some(line) = next_row(&m.items, at, by) else {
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

    /// Moves to the next column with tasks on the left or right (h/l), on the board.
    pub(crate) fn tasks_column(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.tasks.view != View::Board {
            return;
        }
        let Some(m) = self.tasks_model() else {
            return;
        };
        let filled: Vec<bool> = m.columns.iter().map(|c| !c.cards.is_empty()).collect();
        let Some(col) = next_filled(&filled, self.tasks.col, by) else {
            return;
        };
        self.tasks.col = col;
        self.tasks.row = 0;
        self.tasks.show_column(col, m.columns.len());
        if let Some(s) = self.tasks.column_scroll.get(col) {
            s.scroll_to_item(0, ScrollStrategy::Nearest);
        }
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

    pub(crate) fn reset_selection(&mut self) {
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
        self.open_detail(card.key.clone(), cx);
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
                id: card.id.clone(),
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
            Err(why) => self.toast_error(format!("{}: {why}", card.key), cx),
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
                        id: card.id.clone(),
                        before,
                    }),
                    cx,
                );
            }
        }
    }

    /// A card dropped on the column `to`: on its card `target`, or on its empty space.
    pub(crate) fn tasks_drop(
        &mut self,
        dragged: &DraggedTask,
        to: Place,
        target: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(board) = self.store.board.as_ref() else {
            return;
        };
        match model::drop_on(board, &dragged.id, to, target) {
            Err(why) => self.toast_error(format!("{}: {why}", dragged.key), cx),
            Ok(Drop::Stay) => {}
            Ok(Drop::Start) => self.task_move(&dragged.id, "approve", cx),
            Ok(Drop::Defer) => self.task_move(&dragged.id, "backlog", cx),
            Ok(Drop::Queue(before)) => self.send_task(
                Request::QueueMove(TaskQueueMoveParams {
                    id: dragged.id.clone(),
                    before,
                }),
                cx,
            ),
        }
    }

    /// Starts the selected task (a: into the queue) or takes it back to the backlog (b), or
    /// says why it can't.
    pub(crate) fn tasks_to(&mut self, to: Place, cx: &mut Context<Self>) {
        let Some(card) = self.tasks_model().and_then(|m| self.tasks_selected(&m)) else {
            return;
        };
        if card.place == to {
            let where_to = to.label().to_lowercase();
            self.toast(format!("{} is in {where_to} already", card.key), cx);
            return;
        }
        let dragged = DraggedTask {
            id: card.id.clone(),
            key: card.key.clone(),
            title: card.title.clone(),
            theme: Arc::clone(&self.theme),
        };
        self.tasks_drop(&dragged, to, None, cx);
    }

    fn task_move(&mut self, id: &str, action: &str, cx: &mut Context<Self>) {
        self.send_task(
            Request::MoveTask(TaskMoveParams {
                id: id.to_owned(),
                action: action.to_owned(),
                reason: None,
            }),
            cx,
        );
    }

    fn send_task(&mut self, request: Request, cx: &mut Context<Self>) {
        let sent = self.control.as_ref().is_some_and(|c| c.send(request));
        if !sent {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// takod's answer to a priority change or a queue move.
    pub(crate) fn task_changed(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Ok(text) => self.toast(text, cx),
            Err(e) => self.toast_error(format!("Not changed: {e}"), cx),
        }
        self.needs_read(true);
    }

    /// The main area.
    pub(crate) fn tasks_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(m) = self.tasks_model() else {
            return StateView::loading(&t, "Loading tasks…").into_any_element();
        };
        let selected = self.tasks_selected(&m).map(|c| c.id.clone());
        let body = if m.shown == 0 {
            if self.tasks.filters == Filters::default() {
                StateView::empty(
                    &t,
                    "No tasks yet",
                    "Say what you want done. Agents plan it, build it and check it.",
                )
                .action(self.first_step(cx))
            } else {
                StateView::empty(
                    &t,
                    "No task matches",
                    "Change the filters, or press Escape while typing to clear the text.",
                )
            }
            .into_any_element()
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

    /// The one toolbar (the design's): Board/List, the filter box, Active only, a Filters menu
    /// for the rest, the count and New task.
    fn toolbar(&self, t: &Arc<Theme>, m: &Model, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.tasks.filters;
        // The empty board has the one main button in its middle.
        let empty = m.shown == 0 && *f == Filters::default();
        let new_task = Button::new(t, "tasks-new", "New task")
            .kind(if empty {
                ButtonKind::Secondary
            } else {
                ButtonKind::Primary
            })
            .icon(path::PLUS)
            .shortcut(self.key_hint("task.new").unwrap_or_else(|| "n".to_owned()))
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(crate::shell::actions::NewTask), cx);
            });
        let active = chip(t, "active", None, "Active only".to_owned(), f.active_only)
            .child(Kbd::new(
                t,
                self.key_hint("filter.active_only")
                    .unwrap_or_else(|| "A".to_owned()),
            ))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.tasks_toggle_active(cx)));
        let archived = chip(
            t,
            "archived",
            Some(path::ARCHIVE),
            "Archived".to_owned(),
            self.show_archived,
        )
        .children(self.key_hint("archive.toggle").map(|k| Kbd::new(t, k)))
        .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.toggle_archived(cx)));
        div()
            .flex()
            .flex_row()
            .flex_none()
            // A narrow window puts what doesn't fit on a second line: New task and the
            // filters were off its edge, with no way to reach them by mouse.
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .px(px(20.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(self.view_switch(t, cx))
            .child(Kbd::new(
                t,
                self.key_hint("board.toggle_view")
                    .unwrap_or_else(|| "v".to_owned()),
            ))
            .child(div().ml(px(6.0)).child(self.filter_box(t, cx)))
            .child(active)
            .child(archived)
            .child(self.filters_button(t, m, cx))
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(t.c.fg3))
                    .child(format!("{} tasks · {} active", m.shown, m.active)),
            )
            .child(new_task)
    }

    /// Board or List, each with its icon (the design's `.seg`).
    fn view_switch(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> impl IntoElement {
        let options = [
            (View::Board, path::BOARD, "Board"),
            (View::List, path::LIST, "List"),
        ];
        let segs = options.into_iter().map(|(view, glyph, label)| {
            let on = self.tasks.view == view;
            let fg = if on { t.c.fg } else { t.c.fg2 };
            div()
                .id(SharedString::from(format!("tasks-view-{label}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .h(px(22.0))
                .px(px(10.0))
                .rounded(px(5.0))
                .text_size(px(12.0))
                .text_color(hsla(fg))
                .child(Icon::new(glyph, fg).size(13.0))
                .child(label)
                .map(|d| {
                    if on {
                        d.bg(hsla(t.c.content)).shadow_sm()
                    } else {
                        d.hover(|d| d.text_color(hsla(t.c.fg)))
                    }
                })
                .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
                    app.tasks.view = view;
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_row()
            .flex_none()
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(7.0))
            .bg(hsla(t.c.raised2))
            .border_1()
            .border_color(hsla(t.c.line2))
            .children(segs)
    }

    /// The filter box (the design's `.srch`, 230 px).
    fn filter_box(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.tasks.filters;
        let typing = self.tasks.typing;
        let query = if f.query.is_empty() && !typing {
            "Filter by key, title or note".to_owned()
        } else if typing {
            format!("{}▏", f.query)
        } else {
            f.query.clone()
        };
        div()
            .id("tasks-filter")
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .h(px(28.0))
            .w(px(230.0))
            .pl(px(9.0))
            .pr(px(6.0))
            .rounded(px(7.0))
            .bg(hsla(t.c.raised2))
            .border_1()
            .border_color(hsla(if typing { t.c.accent_ring } else { t.c.line2 }))
            .cursor_text()
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.tasks_start_filter(cx)))
            .child(Icon::new(path::SEARCH, t.c.fg2).size(13.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(if f.query.is_empty() && !typing {
                        t.c.fg3
                    } else {
                        t.c.fg
                    }))
                    .child(query),
            )
            .child(Kbd::new(t, self.keys_of("list.filter@task_list")))
    }

    /// The Filters chip and, while open, its menu: project, priority, agent, mode and sort,
    /// each cycled by a click, and Reset.
    fn filters_button(&self, t: &Arc<Theme>, m: &Model, cx: &mut Context<Self>) -> AnyElement {
        let f = &self.tasks.filters;
        let sort = self.tasks.sort;
        let set = model::filters_set(f, sort);
        let label = if set == 0 {
            "Filters".to_owned()
        } else {
            format!("Filters · {set}")
        };
        let button = chip(
            t,
            "filters",
            Some(path::FILTER),
            label,
            set > 0 || self.tasks.filters_open,
        )
        .child(Icon::new(path::DOWN, t.c.fg3).size(11.0))
        .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
            app.tasks.filters_open = !app.tasks.filters_open;
            cx.notify();
        }));
        let mut wrap = div().relative().flex_none().child(button);
        if self.tasks.filters_open {
            wrap = wrap.child(self.filters_menu(t, m, cx));
        }
        wrap.into_any_element()
    }

    fn filters_menu(&self, t: &Arc<Theme>, m: &Model, cx: &mut Context<Self>) -> impl IntoElement {
        let f = &self.tasks.filters;
        let items = vec![
            MenuItem::with_shortcut(
                "Project",
                if f.all_projects {
                    "All projects"
                } else {
                    "This project"
                },
            ),
            MenuItem::with_shortcut(
                "Priority",
                f.priority
                    .map_or_else(|| "Any".to_owned(), |p| format!("P{p}")),
            ),
            MenuItem::with_shortcut("Type", any(f.task_type.as_ref())),
            MenuItem::with_shortcut("Workspace", any(f.workspace.as_ref())),
            MenuItem::with_shortcut("Label", any(f.label.as_ref())),
            MenuItem::with_shortcut("Source", any(f.source.as_ref())),
            MenuItem::with_shortcut("Agent", any(f.agent.as_ref())),
            MenuItem::with_shortcut("Sort", self.tasks.sort.label()),
            MenuItem::Separator,
            MenuItem::action("Reset filters"),
        ];
        let m = Rc::new(Choices {
            types: m.types.clone(),
            workspaces: m.workspaces.clone(),
            labels: m.labels.clone(),
            sources: m.sources.clone(),
            agents: m.agents.clone(),
        });
        let this = cx.entity().downgrade();
        let menu = Menu::new(t, items).on_pick(move |i, _, cx| {
            let m = Rc::clone(&m);
            let _gone = this.update(cx, |app, cx| {
                let f = &mut app.tasks.filters;
                match i {
                    0 => f.all_projects = !f.all_projects,
                    1 => f.priority = model::cycle_priority(f.priority),
                    2 => f.task_type = model::cycle(f.task_type.as_ref(), &m.types),
                    3 => f.workspace = model::cycle(f.workspace.as_ref(), &m.workspaces),
                    4 => f.label = model::cycle(f.label.as_ref(), &m.labels),
                    5 => f.source = model::cycle(f.source.as_ref(), &m.sources),
                    6 => f.agent = model::cycle(f.agent.as_ref(), &m.agents),
                    7 => app.tasks.sort = app.tasks.sort.next(),
                    _ => {
                        let query = std::mem::take(&mut f.query);
                        let active_only = f.active_only;
                        *f = Filters {
                            query,
                            active_only,
                            ..Filters::default()
                        };
                        app.tasks.sort = Sort::default();
                        app.tasks.filters_open = false;
                    }
                }
                app.reset_selection();
                cx.notify();
            });
        });
        div().absolute().top(px(30.0)).left_0().child(
            deferred(
                anchored().snap_to_window().child(
                    div()
                        .id("tasks-filters-menu")
                        .occlude()
                        .min_w(px(220.0))
                        .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                            app.tasks.filters_open = false;
                            cx.notify();
                        }))
                        .child(menu),
                ),
            )
            .with_priority(1),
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
            .track_scroll(&self.tasks.board_scroll)
            .flex()
            .flex_row()
            .gap(px(COLUMN_GAP))
            .pt(px(14.0))
            .px(px(BOARD_PAD))
            .pb(px(16.0));
        for (ci, col) in m.columns.iter().enumerate() {
            let scroll = self
                .tasks
                .column_scroll
                .get(ci)
                .cloned()
                .unwrap_or_default();
            let n = col.cards.len();
            let place = col.place;
            let current = ci == self.tasks.col;
            let cards: AnyElement = if n == 0 {
                div()
                    .mx(px(2.0))
                    .mt(px(4.0))
                    .mb(px(10.0))
                    .px(px(8.0))
                    .py(px(16.0))
                    .rounded(px(t.radii.panel))
                    .border_1()
                    .border_dashed()
                    .border_color(hsla(t.c.line2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(t.c.fg3))
                    .text_center()
                    .child(nothing_in(place))
                    .into_any_element()
            } else {
                let m = Rc::clone(m);
                let selected = selected.map(ToOwned::to_owned);
                let theme = Arc::clone(t);
                let tall = card_h(col);
                uniform_list(
                    SharedString::from(format!("column-{}", place.id())),
                    n,
                    cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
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
                                board_card(app, &theme, c, (ci, i), (on, tall), cx)
                            })
                            .collect()
                    }),
                )
                .track_scroll(&scroll)
                .flex_1()
                .pt(px(2.0))
                .into_any_element()
            };
            let over = t.c.accent_soft;
            let column = div()
                .id(SharedString::from(format!("col-{}", place.id())))
                .debug_selector(move || format!("col-{}", place.id()))
                .flex_1()
                .flex_basis(px(0.0))
                .min_w(px(COLUMN_W))
                .h_full()
                .flex()
                .flex_col()
                .rounded(px(12.0))
                .role(gpui::Role::List)
                .aria_label(SharedString::from(format!("{}, {n} tasks", place.label())))
                .child(column_head(t, place, n, current))
                .child(div().flex_1().min_h_0().flex().flex_col().child(cards))
                .drag_over::<DraggedTask>(move |s, _, _, _| s.bg(hsla(over)))
                .on_drop(cx.listener(move |app, d: &DraggedTask, _, cx| {
                    app.tasks_drop(d, place, None, cx);
                }));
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
        // A column no task in scope has anything for is left out: the title gets its width.
        let cols = (!m.workspaces.is_empty(), !m.agents.is_empty());
        let header = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(LIST_GAP))
            .mx(px(20.0))
            .px(px(12.0))
            .pt(px(14.0))
            .pb(px(6.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.fg2))
            .child(div().w(px(18.0)).flex_none())
            .child(cell(LIST_KEY).child("Key"))
            .child(div().flex_1().min_w_0().child("Title"))
            .child(cell(LIST_STAGE).child("Where it is"))
            .when(cols.0, |d| d.child(cell(LIST_WHERE).child("Repo")))
            .when(cols.1, |d| d.child(cell(LIST_AGENTS).child("Agents")))
            .child(cell(LIST_PRIO).child("Prio"))
            .child(cell(LIST_NOTE).child("Why"))
            .child(cell(LIST_AGE).flex().justify_end().child("Age"));
        let m2 = Rc::clone(m);
        let selected = selected.map(ToOwned::to_owned);
        let theme = Arc::clone(t);
        let lines = uniform_list(
            "tasks-list",
            m.items.len(),
            cx.processor(move |app, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| {
                        Some(match m2.items.get(i)? {
                            Item::Heading(p, n) => heading(&theme, *p, *n).into_any_element(),
                            Item::Row(r) => {
                                let c = m2.rows.get(*r)?;
                                let on = selected.as_deref() == Some(c.id.as_str());
                                list_row(app, &theme, c, i, on, cols, cx)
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
            column_scroll: Place::ALL
                .iter()
                .map(|_| UniformListScrollHandle::new())
                .collect(),
            ..Self::default()
        }
    }

    /// Scrolls the board sideways just enough to show column `col` with the room beside it.
    fn show_column(&self, col: usize, columns: usize) {
        let room = f32::from(self.board_scroll.bounds().size.width);
        #[allow(clippy::cast_precision_loss)]
        let (at, n) = (col as f32, columns.max(1) as f32);
        let share = (room - 2.0 * BOARD_PAD - (n - 1.0) * COLUMN_GAP) / n;
        let wide = share.max(COLUMN_W);
        let left = at * (wide + COLUMN_GAP);
        let right = left + wide + 2.0 * BOARD_PAD;
        let now = self.board_scroll.offset();
        let x = (-f32::from(now.x)).max(right - room).min(left);
        self.board_scroll.set_offset(point(px(-x), now.y));
    }
}

/// The next column with tasks from `at`, one way (`by` 1 or -1), going round; `None` when no
/// other column has any.
fn next_filled(filled: &[bool], at: usize, by: isize) -> Option<usize> {
    let mut col = at;
    for _ in 1..filled.len() {
        col = crate::keys::wrap(col, by, filled.len());
        if filled.get(col) == Some(&true) {
            return Some(col);
        }
    }
    None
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
    let pos = if rows.get(here) == Some(&at) || matches!(by, FIRST | LAST) {
        crate::keys::wrap(here, by, rows.len())
    } else {
        here
    };
    rows.get(pos).copied()
}

/// A toolbar chip (the design's `.chip`), with an optional icon before its label.
fn chip(
    t: &Theme,
    id: &'static str,
    icon: Option<Glyph>,
    label: String,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    let fg = if on { t.c.fg } else { t.c.fg2 };
    div()
        .id(SharedString::from(format!("tasks-chip-{id}")))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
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
        .children(icon.map(|g| Icon::new(g, fg).size(12.0)))
        .child(label)
}

fn heading(t: &Theme, place: Place, n: usize) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_end()
        .gap(px(8.0))
        .h(px(ROW_H))
        .mx(px(20.0))
        .px(px(12.0))
        .pb(px(6.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(
            div()
                .size(px(7.0))
                .mb(px(4.0))
                .rounded_full()
                .bg(hsla(t.lifecycle_color(place.state()))),
        )
        .child(place.label())
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(t.c.fg3))
                .child(n.to_string()),
        )
}

/// What an empty column says.
fn nothing_in(place: Place) -> &'static str {
    match place {
        Place::Backlog => "Tasks for later",
        Place::Queued => "Drop a task here to start it",
        Place::Running => "Nothing is running",
        Place::NeedsYou => "Nothing waits for you",
        Place::Done => "Nothing finished yet",
        Place::Archived => "Nothing archived",
    }
}

/// A board column's heading: a dot in its colour, its name and count. The `current` column's is
/// on an accent wash.
fn column_head(t: &Theme, place: Place, n: usize, current: bool) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .h(px(30.0))
        .mx(px(2.0))
        .mb(px(6.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .when(current, |d| d.bg(hsla(t.c.accent_soft)))
        .text_size(px(12.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(
            div()
                .size(px(8.0))
                .flex_none()
                .rounded_full()
                .bg(hsla(t.lifecycle_color(place.state()))),
        )
        .child(place.label())
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(if current { t.c.fg2 } else { t.c.fg3 }))
                .child(n.to_string()),
        )
}

/// The Filters menu's choices.
struct Choices {
    types: Vec<String>,
    workspaces: Vec<String>,
    labels: Vec<String>,
    sources: Vec<String>,
    agents: Vec<String>,
}

/// A filter's value, or `Any`.
fn any(v: Option<&String>) -> String {
    v.cloned().unwrap_or_else(|| "Any".to_owned())
}

/// A fixed-width list cell.
fn cell(w: f32) -> gpui::Div {
    div().w(px(w)).flex_none().min_w_0().overflow_hidden()
}

/// A workspace's code as a chip in its colour (the design's `.wchip`).
fn ws_chip(app: &TakoApp, t: &Theme, code: &str) -> AnyElement {
    let c = app.ws_color_of(code).unwrap_or(t.c.fg2);
    card::ws_chip(t, code, c).into_any_element()
}

/// A task's agents' avatars, overlapping (the design's `.avs`), at most `max`; each opens its
/// agent's session.
fn avatars(app: &TakoApp, c: &Card, max: usize) -> gpui::Div {
    div().flex().flex_row().flex_none().items_center().children(
        c.agents.iter().take(max).enumerate().map(|(i, name)| {
            div()
                .flex_none()
                .when(i > 0, |d| d.ml(px(-5.0)))
                .child(app.agent_link(
                    format!("card-agent-{}-{name}", c.id),
                    name,
                    Some(&c.key),
                    app.agent_avatar(name, 16.0),
                ))
        }),
    )
}

/// A click on a task: the first selects it, the second opens its detail.
fn select(
    selected_line: usize,
    col: Option<usize>,
) -> impl Fn(&mut TakoApp, &ClickEvent, &mut Window, &mut Context<TakoApp>) + 'static {
    move |app, e, _, cx| {
        match col {
            Some(c) => {
                app.tasks.col = c;
                app.tasks.row = selected_line;
            }
            None => app.tasks.line = selected_line,
        }
        cx.notify();
        if e.click_count() > 1 {
            app.tasks_open(cx);
        }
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
    app: &TakoApp,
    t: &Arc<Theme>,
    c: &Card,
    (ci, i): (usize, usize),
    (selected, tall): (bool, f32),
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let (target, place) = (c.id.clone(), c.place);
    let fallback = t.c.fg2;
    let inner = card::card_face(
        t,
        c,
        selected,
        &|code| app.ws_color_of(code).unwrap_or(fallback),
        avatars(app, c, 3).into_any_element(),
    );
    let card = div()
        .id(SharedString::from(format!("card-{}", c.id)))
        .debug_selector(|| format!("card-{}", c.key))
        .h(px(tall))
        .px(px(2.0))
        .pb(px(8.0))
        .cursor_pointer()
        .on_click(cx.listener(select(i, Some(ci))))
        .child(inner);
    // Finished tasks stay; dropped on a card, the others go before it.
    if matches!(place, Place::Done | Place::Archived) {
        return card.into_any_element();
    }
    card.on_drag(
        DraggedTask {
            id: c.id.clone(),
            key: c.key.clone(),
            title: c.title.clone(),
            theme: Arc::clone(t),
        },
        drag_ghost,
    )
    .when(place == Place::Queued, |d| {
        d.drag_over::<DraggedTask>(|s, _, _, _| s.opacity(0.6))
    })
    .on_drop(cx.listener(move |app, d: &DraggedTask, _, cx| {
        cx.stop_propagation();
        app.tasks_drop(d, place, Some(&target), cx);
    }))
    .into_any_element()
}

fn list_row(
    app: &TakoApp,
    t: &Arc<Theme>,
    c: &Card,
    line: usize,
    selected: bool,
    cols: (bool, bool),
    cx: &mut Context<TakoApp>,
) -> AnyElement {
    let dim = |w: f32, col| cell(w).truncate().text_size(px(12.0)).text_color(hsla(col));
    let row = div()
        .w_full()
        .h_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(LIST_GAP))
        .px(px(12.0))
        .rounded(px(7.0))
        .hover(|d| d.bg(hsla(t.c.hover)))
        .when(selected, |d| {
            d.bg(hsla(t.c.accent_soft))
                .border_1()
                .border_color(hsla(t.c.accent_ring))
        })
        .child(
            div().w(px(18.0)).flex_none().flex().justify_center().child(
                div()
                    .size(px(7.0))
                    .rounded_full()
                    .bg(hsla(t.lifecycle_color(c.place.state()))),
            ),
        )
        .child(
            cell(LIST_KEY)
                .font(t.fonts.mono.clone())
                .text_size(px(12.0))
                .text_color(hsla(t.c.fg2))
                .child(c.key.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::MEDIUM)
                .child(c.title.clone()),
        )
        // The cells are rows so a pill is as wide as its text, not as its column.
        .child(
            cell(LIST_STAGE)
                .flex()
                .child(StatusBadge::new(t, c.place.state()).label(c.place.label())),
        )
        .when(cols.0, |d| {
            d.child(
                cell(LIST_WHERE)
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .children(c.workspaces.iter().take(2).map(|w| ws_chip(app, t, w))),
            )
        })
        .when(cols.1, |d| d.child(cell(LIST_AGENTS).child(avatars(app, c, 4))))
        .child(
            cell(LIST_PRIO)
                .flex()
                .gap(px(4.0))
                .child(PriorityBadge::new(t, u8::try_from(c.priority).unwrap_or(4)))
                .children(
                    c.profile
                        .as_deref()
                        .map(|p| crate::components::badge::ProfileBadge::new(t, p)),
                ),
        )
        .child(
            dim(LIST_NOTE, t.c.fg2)
                .when(matches!(c.place, Place::NeedsYou) || c.asks, |d| {
                    d.text_color(hsla(card::tone_color(t, c.why.tone)))
                })
                .child(c.why.text.clone()),
        )
        .child(
            dim(LIST_AGE, t.c.fg3)
                .flex()
                .justify_end()
                .child(c.age.clone()),
        );
    div()
        .id(SharedString::from(format!("row-{}", c.id)))
        .debug_selector(|| format!("row-{}", c.key))
        .w_full()
        .h(px(ROW_H))
        .px(px(20.0))
        .cursor_pointer()
        .on_click(cx.listener(select(line, None)))
        .child(row)
        .into_any_element()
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

    fn selected(view: &Entity<TakoApp>, cx: &mut VisualTestContext) -> Rc<Card> {
        view.read_with(cx, |app, _| {
            let m = app.tasks_model().unwrap();
            app.tasks_selected(&m).unwrap()
        })
    }

    #[test]
    fn the_next_column_is_one_with_tasks() {
        let filled = [true, false, false, true, false];
        assert_eq!(next_filled(&filled, 0, 1), Some(3));
        assert_eq!(next_filled(&filled, 3, 1), Some(0), "round the end");
        assert_eq!(next_filled(&filled, 0, -1), Some(3));
        // From an empty one, to the nearest that way.
        assert_eq!(next_filled(&filled, 1, 1), Some(3));
        assert_eq!(next_filled(&filled, 1, -1), Some(0));
        // Nowhere to go.
        assert_eq!(next_filled(&[false, true, false], 1, 1), None);
        assert_eq!(next_filled(&[false; 3], 1, 1), None);
        assert_eq!(next_filled(&[], 0, 1), None);
    }

    /// h and l skip the empty columns, both ways, and stay put when only one has tasks; 0 and $
    /// go to the first and last card of the column, and of the list.
    #[gpui::test]
    fn h_and_l_skip_empty_columns_and_0_and_dollar_go_to_the_ends(cx: &mut TestAppContext) {
        let (view, cx, _asked) = open(60, cx);
        let keep = |view: &Entity<TakoApp>, cx: &mut VisualTestContext, stages: &[&str]| {
            view.update(cx, |app, cx| {
                let mut board = model::tests::seeded(60);
                board.seq += stages.len() as i64;
                board
                    .tasks
                    .retain(|t| stages.contains(&t.lifecycle.as_str()));
                app.store.board = Some(board);
                app.tasks.col = 0;
                cx.notify();
            });
            cx.run_until_parked();
        };
        keep(&view, cx, &["inbox", "in_progress"]);
        cx.simulate_keystrokes("l");
        assert_eq!(selected(&view, cx).lifecycle, "in_progress");
        cx.simulate_keystrokes("l");
        assert_eq!(selected(&view, cx).lifecycle, "inbox", "round to the first");
        cx.simulate_keystrokes("h");
        assert_eq!(selected(&view, cx).lifecycle, "in_progress");

        let cards = |view: &Entity<TakoApp>, cx: &mut VisualTestContext| {
            view.read_with(cx, |app, _| {
                let m = app.tasks_model().unwrap();
                let ids = m.columns[app.tasks.col].cards.iter().map(|c| c.id.clone());
                ids.collect::<Vec<_>>()
            })
        };
        let all = cards(&view, cx);
        assert!(all.len() > 1);
        cx.simulate_keystrokes("$");
        assert_eq!(Some(&selected(&view, cx).id), all.last());
        cx.simulate_keystrokes("0");
        assert_eq!(Some(&selected(&view, cx).id), all.first());

        // Nothing else to go to: the selection stays where it is.
        keep(&view, cx, &["inbox"]);
        cx.simulate_keystrokes("$");
        let last = selected(&view, cx).id.clone();
        cx.simulate_keystrokes("l h");
        assert_eq!(selected(&view, cx).id, last);

        // The list, from a row or from the heading above the first.
        cx.simulate_keystrokes("v $");
        let rows = view.read_with(cx, |app, _| app.tasks_model().unwrap().rows.clone());
        assert_eq!(
            Some(selected(&view, cx).id.clone()),
            rows.last().map(|c| c.id.clone())
        );
        cx.simulate_keystrokes("0");
        assert_eq!(
            Some(selected(&view, cx).id.clone()),
            rows.first().map(|c| c.id.clone())
        );
        // Typed into the filter, they are text.
        cx.simulate_keystrokes("/ 0 $");
        view.read_with(cx, |app, _| assert_eq!(app.tasks.filters.query, "0$"));
    }

    /// a starts a backlog task and b takes a queued one back; a running one says why it stays.
    #[gpui::test]
    fn a_starts_and_b_takes_back(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = open(60, cx);
        let pick = |cx: &mut VisualTestContext, place: Place| {
            view.update(cx, |app, _| {
                let m = app.tasks_model().unwrap();
                app.tasks.col = m.columns.iter().position(|c| c.place == place).unwrap();
                app.tasks.row = 0;
            });
            selected(&view, cx)
        };
        for (place, key, action) in [
            (Place::Backlog, "a", "approve"),
            (Place::Queued, "b", "backlog"),
        ] {
            let card = pick(cx, place);
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            match asked.try_recv().unwrap() {
                Request::MoveTask(p) => {
                    assert_eq!((p.id, p.action.as_str()), (card.id.clone(), action));
                }
                other => panic!("expected a move, got {other:?}"),
            }
        }
        pick(cx, Place::Running);
        cx.simulate_keystrokes("b");
        cx.run_until_parked();
        assert!(asked.try_recv().is_err());
        view.read_with(cx, |app, _| {
            let said = app.toast_error.clone().unwrap();
            assert!(said.contains("agents are at work"), "{said}");
        });
    }

    /// Keys move around the board and list, filter, and send queue moves and priority
    /// changes to takod; a drop sends a queue move too.
    #[gpui::test]
    fn keys_and_drops_reach_takod(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = open(60, cx);
        let board = view.read_with(cx, |app, _| app.store.board.clone().unwrap());
        assert_eq!(selected(&view, cx).lifecycle, "inbox");
        cx.simulate_keystrokes("l");
        assert_eq!(selected(&view, cx).lifecycle, "ready", "the Queued column");
        // Pick the first two that wait in line.
        let queued: Vec<usize> = view.read_with(cx, |app, _| {
            let m = app.tasks_model().unwrap();
            m.columns[app.tasks.col]
                .cards
                .iter()
                .enumerate()
                .filter(|(_, c)| c.queued)
                .map(|(i, _)| i)
                .collect()
        });
        view.update(cx, |app, _| app.tasks.row = queued[0]);
        let first = selected(&view, cx);
        view.update(cx, |app, _| app.tasks.row = queued[1]);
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
        let p0 = model::build(&board, Some("P1"), &Filters::default(), Sort::Column);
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

        // A drop on the first queued card sends a move before it; a finished task doesn't go
        // back in the queue.
        let ghost = |c: &Card, t: Arc<Theme>| DraggedTask {
            id: c.id.clone(),
            key: c.key.clone(),
            title: c.title.clone(),
            theme: t,
        };
        view.update(cx, |app, cx| {
            let t = Arc::clone(&app.theme);
            app.tasks_drop(&ghost(&second, t), Place::Queued, Some(&first.id), cx);
        });
        match asked.try_recv().unwrap() {
            Request::QueueMove(p) => assert_eq!(p.before.as_deref(), Some(first.id.as_str())),
            other => panic!("expected a queue move, got {other:?}"),
        }
        let done = p0
            .columns
            .iter()
            .find(|c| c.place == Place::Done)
            .unwrap()
            .cards[0]
            .clone();
        view.update(cx, |app, cx| {
            let t = Arc::clone(&app.theme);
            app.tasks_drop(&ghost(&done, t), Place::Queued, Some(&first.id), cx);
        });
        assert!(asked.try_recv().is_err());
        view.read_with(cx, |app, _| {
            assert!(
                app.toast_error
                    .as_deref()
                    .unwrap()
                    .contains("it is finished")
            );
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

    /// The best frame time of the board and of the list with `n` tasks, moving the selection
    /// before each frame.
    pub(crate) fn best_frames(n: usize, cx: &mut TestAppContext) -> [Duration; 2] {
        let (view, cx, _asked) = open(n, cx);
        ["", "v"].map(|view_key| {
            if !view_key.is_empty() {
                cx.simulate_keystrokes(view_key);
            }
            (0..10)
                .map(|_| {
                    // The move draws a frame of its own, as every change does; that isn't timed.
                    view.update(cx, |app, cx| app.tasks_move(7, cx));
                    let start = Instant::now();
                    cx.update(|window, cx| window.draw(cx).clear(cx));
                    start.elapsed()
                })
                .min()
                .unwrap_or_default()
        })
    }

    /// The list opens with its first task selected, so Enter works before any j, and j goes on
    /// from there.
    #[gpui::test]
    fn the_list_opens_with_its_first_task_selected(cx: &mut TestAppContext) {
        let (view, cx, _asked) = open(20, cx);
        cx.simulate_keystrokes("v");
        let first = selected(&view, cx);
        cx.simulate_keystrokes("j");
        assert_ne!(
            selected(&view, cx).id,
            first.id,
            "j moves on to the second task"
        );
        cx.simulate_keystrokes("k enter");
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.detail.as_ref().map(|d| d.task.clone()),
                Some(first.key.clone())
            );
        });
    }

    /// A frame with 5,000 tasks costs about the same as with 500, since the board's columns and
    /// the list draw only the rows on screen, and neither is slow. What a release build takes is
    /// checked by `cargo xtask bench` (`perf`); a debug build takes about ten times as long, and
    /// tests share the machine, so the limit here is loose.
    #[gpui::test]
    fn five_hundred_tasks_draw_within_a_frame(cx: &mut TestAppContext) {
        let budget = Duration::from_millis(160);
        let five_hundred = best_frames(500, cx);
        let five_thousand = best_frames(5_000, cx);
        for (name, few, many) in [
            ("board", five_hundred[0], five_thousand[0]),
            ("list", five_hundred[1], five_thousand[1]),
        ] {
            assert!(
                few < budget,
                "a frame of the {name} with 500 tasks took {few:?}, over {budget:?}"
            );
            assert!(
                many < few * 2 + Duration::from_millis(5),
                "the {name} with 5,000 tasks took {many:?} a frame against {few:?} for 500"
            );
        }
    }
}
