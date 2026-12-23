//! The Dashboard: the numbers that matter on top, then what needs you with its answers, the work
//! in progress, up next and finished, the last seven days and where the tasks stand; beside
//! them the agents and the latest activity. It reads takod's `dashboard.summary`, re-read on
//! every event, and one `usage.report` for the week, asked again as it ages.
//!
//! Keys (the `dashboard` context): j/k or the arrows move over the decisions and the tasks,
//! Enter opens, A shows only active tasks, a, c and x decide (see [`crate::needs`]), 1 to 9
//! pick a question's option, h and l pick the chart's day and m what it measures.

mod chart;
mod lists;
pub(crate) mod model;
mod panel;
mod tiles;
pub(crate) mod work;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled as _, div, px,
};
use jiff::tz::TimeZone;
use tako_proto::approval::ApprovalRow;
use tako_proto::usage::{Report, ReportParams};

use self::lists::Rows;
use self::model::{Model, Stop};
use self::work::Work;
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::tooltip::Tooltip;
use crate::connection::Request;
use crate::keys::plain_key;
use crate::needs::model::Act;
use crate::refs::with_app;
use crate::shell::nav::Destination;
use crate::theme::Theme;
use crate::usage::model::Tab;
use crate::usage::{card, now_ms};

/// The window width under which the side panel starts as its rail.
pub(crate) const PANEL_ROOM: f32 = 1440.0;
/// How long the week's usage is shown before it is asked for again.
const USAGE_AGE: i64 = 30_000;

/// The Dashboard's own state, beside the selected row.
#[derive(Debug)]
pub(crate) struct DashState {
    /// The selected row's id: it stays selected as rows come and go around it.
    selected: Option<String>,
    /// The day picked in the chart, 6 for today.
    pub(crate) day: usize,
    /// The chart shows tokens, not agent time.
    pub(crate) by_tokens: bool,
    /// The picked option of the selected question.
    pub(crate) option: usize,
    /// The window is so narrow that the side panel shows as its rail unless opened.
    pub(crate) folded: bool,
    /// The panel was opened in such a window.
    pub(crate) panel_open: bool,
    /// What was asked of takod last, and when.
    asked: Option<(ReportParams, i64)>,
    /// Its last answer.
    usage: Option<Result<Report, String>>,
    /// The clock, in tests; the system clock otherwise.
    pub(crate) clock: Option<i64>,
}

impl Default for DashState {
    fn default() -> Self {
        Self {
            selected: None,
            day: 6,
            by_tokens: false,
            option: 0,
            folded: false,
            panel_open: false,
            asked: None,
            usage: None,
            clock: None,
        }
    }
}

impl DashState {
    /// What the chart measures.
    pub(crate) fn tab(&self) -> Tab {
        if self.by_tokens {
            Tab::Tokens
        } else {
            Tab::Time
        }
    }

    /// Whether `params` is what the Dashboard asked last.
    pub(crate) fn asks(&self, params: &ReportParams) -> bool {
        self.asked.as_ref().is_some_and(|(p, _)| p == params)
    }

    /// Why the usage can't be shown, if takod said so.
    fn failed(&self) -> Option<&str> {
        self.usage.as_ref()?.as_ref().err().map(String::as_str)
    }

    fn time(&self) -> (i64, TimeZone) {
        match self.clock {
            Some(now) => (now, TimeZone::UTC),
            None => (now_ms(), TimeZone::system()),
        }
    }
}

impl TakoApp {
    /// Whether the Dashboard is what shows.
    pub(crate) fn on_dashboard(&self) -> bool {
        self.shell.destination == Destination::Dashboard && !self.on_detail() && !self.on_watch()
    }

    /// The model for the project on show.
    pub(crate) fn dashboard_model(&self) -> Option<Model> {
        let summary = self.store.summary.as_ref()?;
        let project = self.current_project().map(|p| p.id.as_str());
        let (_, tz) = self.dash.time();
        Some(model::build(summary, project, self.active_only, &tz))
    }

    /// The week's agent time and tokens, once takod has answered.
    fn dashboard_work(&self) -> Option<Work> {
        let report = self.dash.usage.as_ref()?.as_ref().ok()?;
        let project = self.current_project().map(|p| p.name.as_str());
        let (now, tz) = self.dash.time();
        Some(work::build(report, project, now, &tz))
    }

    /// Asks takod for the week's usage when there is none yet or it has aged.
    fn dashboard_ask(&mut self) {
        let (now, tz) = self.dash.time();
        if let Some((_, at)) = self.dash.asked
            && (now - at).abs() < USAGE_AGE
        {
            return;
        }
        let Some(params) = work::params(now, &tz) else {
            return;
        };
        // Until the connection is up nothing is asked; the next draw asks again.
        if self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::WeekUsage(params)))
        {
            self.dash.asked = Some((params, now));
        }
    }

    /// takod's answer to what the Dashboard asked last.
    pub(crate) fn dashboard_usage_result(
        &mut self,
        result: Result<Report, String>,
        cx: &mut Context<Self>,
    ) {
        self.dash.usage = Some(result);
        cx.notify();
    }

    /// The selected row's place: where its id is now, else the place it had.
    fn dashboard_selected(&self, m: &Model) -> Option<usize> {
        let n = m.stops().count();
        let known = self
            .dash
            .selected
            .as_deref()
            .and_then(|id| m.stops().position(|s| s.id == id));
        (n > 0).then(|| known.unwrap_or(self.dash_sel).min(n - 1))
    }

    /// Runs `f` on the selected row.
    fn dashboard_stop<T>(&self, f: impl FnOnce(Stop<'_>) -> T) -> Option<T> {
        let m = self.dashboard_model()?;
        let at = self.dashboard_selected(&m)?;
        m.stops().nth(at).map(f)
    }

    /// Selects the row `id`, at `index`.
    fn dashboard_select(&mut self, index: usize, id: String, cx: &mut Context<Self>) {
        if self.dash.selected.as_ref() != Some(&id) {
            self.dash.option = 0;
        }
        self.dash_sel = index;
        self.dash.selected = Some(id);
        cx.notify();
    }

    /// Moves the selection by `by` rows (j/k).
    pub(crate) fn dashboard_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(m) = self.dashboard_model() else {
            return;
        };
        let Some(at) = self.dashboard_selected(&m) else {
            return;
        };
        let to = crate::keys::wrap(at, by, m.stops().count());
        if let Some(id) = m.stops().nth(to).map(|s| s.id.to_owned()) {
            self.dashboard_select(to, id, cx);
            self.dash_reveal.follow(by);
        }
    }

    /// Opens the selected task's detail (Enter), or Needs you for a decision without a task.
    pub(crate) fn dashboard_open(&mut self, cx: &mut Context<Self>) {
        match self.dashboard_stop(|s| (s.id.to_owned(), s.task.to_owned())) {
            Some((id, task)) if task.is_empty() => self.needs_open_id(&id, "", cx),
            Some((_, task)) => self.open_detail(task, cx),
            None => {}
        }
    }

    /// The selected row's task, by key.
    pub(crate) fn dashboard_selected_key(&self) -> Option<String> {
        self.dashboard_stop(|s| s.task.to_owned())
            .filter(|key| !key.is_empty())
    }

    /// Shows only active tasks, or all (A).
    pub(crate) fn dashboard_toggle_active(&mut self, cx: &mut Context<Self>) {
        self.active_only = !self.active_only;
        self.dash_sel = 0;
        self.dash.selected = None;
        self.dash.option = 0;
        cx.notify();
    }

    /// The pending approval of the row `id`: its own, else its task's oldest.
    fn dash_approval(&self, id: &str, task: &str) -> Option<&ApprovalRow> {
        let rows = self.needs_rows();
        rows.iter()
            .find(|r| r.id == id)
            .or_else(|| {
                rows.iter()
                    .find(|r| !task.is_empty() && r.task.as_deref() == Some(task))
            })
            .copied()
    }

    /// a, c and x: decides what the selected row asks.
    pub(crate) fn dashboard_decide(&mut self, act: Act, cx: &mut Context<Self>) {
        let Some((id, task)) = self.dashboard_stop(|s| (s.id.to_owned(), s.task.to_owned())) else {
            return;
        };
        match self.dash_approval(&id, &task).map(|a| a.id.clone()) {
            Some(approval) => self.dashboard_need_decide(&approval, act, cx),
            None => self.toast(format!("{task} has nothing waiting for you"), cx),
        }
    }

    /// Decides the approval `id`, with the picked option as the answer where it has options.
    /// One that needs words opens in Needs you.
    pub(crate) fn dashboard_need_decide(&mut self, id: &str, act: Act, cx: &mut Context<Self>) {
        let answer = self
            .needs_rows()
            .into_iter()
            .find(|r| r.id == id)
            .filter(|_| act == Act::Approve)
            .and_then(|r| {
                let last = r.options.len().checked_sub(1)?;
                r.options.get(self.dash.option.min(last)).cloned()
            })
            .unwrap_or_default();
        self.needs_decide_id(id, act, &answer, cx);
    }

    /// Picks option `n` (from 1) of the selected question; false when it has none such.
    fn dashboard_pick(&mut self, n: usize, cx: &mut Context<Self>) -> bool {
        let options = self
            .dashboard_stop(|s| (s.id.to_owned(), s.task.to_owned(), s.need))
            .filter(|(_, _, need)| *need)
            .and_then(|(id, task, _)| self.dash_approval(&id, &task))
            .map_or(0, |a| a.options.len());
        if n == 0 || n > options {
            return false;
        }
        self.dash.option = n - 1;
        cx.notify();
        true
    }

    /// A key only the Dashboard has; true when it was used.
    pub(crate) fn dashboard_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        match key.as_str() {
            "h" | "left" => self.dash.day = self.dash.day.saturating_sub(1),
            "l" | "right" => self.dash.day = (self.dash.day + 1).min(6),
            "m" => self.dash.by_tokens = !self.dash.by_tokens,
            _ => {
                return key
                    .parse::<usize>()
                    .is_ok_and(|n| self.dashboard_pick(n, cx));
            }
        }
        cx.notify();
        true
    }

    /// ⌥⌘B in a window that folds the panel by itself opens it; false when that isn't so.
    pub(crate) fn dashboard_unfold(&mut self, cx: &mut Context<Self>) -> bool {
        let folded = self.on_dashboard()
            && self.dash.folded
            && !self.dash.panel_open
            && self.shell.side_panel == crate::shell::state::PanelMode::Full;
        if folded {
            self.dash.panel_open = true;
            cx.notify();
        }
        folded
    }

    /// The main area.
    pub(crate) fn dashboard_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(m) = self.dashboard_model() else {
            return StateView::loading(&t, "Loading the dashboard…").into_any_element();
        };
        self.dashboard_ask();
        let work = self.dashboard_work();
        let page = div()
            .id("dashboard")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(self.dash_reveal.handle())
            .flex()
            .flex_col()
            .gap(px(14.0))
            .pt(px(20.0))
            .px(px(20.0))
            .pb(px(28.0))
            .child(tiles::tiles(self, &m, work.as_ref()));
        if m.empty {
            return page.child(first_task(&t)).into_any_element();
        }
        // j and k go down the left column first, then on to what finished on the right.
        let mut rows = Rows::new(self.dashboard_selected(&m));
        let left = column(1.55, 460.0)
            .child(self.dash_needs(&m, &mut rows))
            .child(self.dash_running(&m, &mut rows))
            .when(!m.queue.is_empty(), |d| {
                d.child(self.dash_queue(&m, &mut rows))
            });
        let right = column(1.0, 320.0)
            .child(chart::week(self, work.as_ref()))
            .child(chart::stand(&t, &m.stand))
            .when(!m.done.is_empty(), |d| {
                d.child(self.dash_done(&m, &mut rows))
            });
        page.when(self.active_only, |d| d.child(active_chip(&t, cx)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_start()
                    .gap(px(14.0))
                    .child(left)
                    .child(right),
            )
            .into_any_element()
    }
}

/// One of the page's two columns: they stand one over the other where both don't fit.
fn column(grow: f32, least: f32) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .flex_basis(px(least))
        .flex_grow(grow)
        .min_w_0()
}

/// `1 task`, `3 tasks`.
fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A card's or section's heading: an icon in its colour and a name.
fn title(t: &Theme, glyph: Glyph, c: Rgba, name: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(Icon::new(glyph, c).size(14.0))
        .child(div().whitespace_nowrap().child(name))
}

/// A heading with how many there are.
fn counted(t: &Theme, glyph: Glyph, c: Rgba, name: &'static str, n: usize) -> gpui::Div {
    title(t, glyph, c, name).child(
        div()
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.fg3))
            .child(n.to_string()),
    )
}

/// A small link to the screen with the rest.
fn more(t: &Theme, id: &'static str, label: String, to: Destination) -> impl IntoElement {
    div().flex().flex_none().child(
        div()
            .id(id)
            .debug_selector(move || id.into())
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.accent_fg))
            .hover(|d| d.bg(hsla(t.c.hover)))
            .on_click(with_app(move |app: &mut TakoApp, _: &ClickEvent, cx| {
                app.go(to, cx);
            }))
            .child(label),
    )
}

/// What a project without tasks shows under its numbers.
fn first_task(t: &Arc<Theme>) -> impl IntoElement {
    card(t)
        .items_center()
        .gap(px(10.0))
        .px(px(24.0))
        .py(px(56.0))
        .child(Icon::new(path::TAKO, t.c.accent_fg).size(48.0))
        .child(
            div()
                .mt(px(6.0))
                .text_size(px(18.0))
                .line_height(px(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Give your agents their first task"),
        )
        .child(
            div()
                .max_w(px(420.0))
                .text_center()
                .line_height(px(20.0))
                .text_color(hsla(t.c.fg2))
                .child(
                    "Say what you want in a sentence or two. Your lead plans it, agents build \
                     and test it, and you approve the steps that matter.",
                ),
        )
        .child(
            div().mt(px(8.0)).child(
                Button::new(t, "dash-new-task", "New task")
                    .kind(ButtonKind::Primary)
                    .icon(path::PLUS)
                    .shortcut(crate::shell::actions::key("⌘N", "⌃N"))
                    .on_click(with_app(|app: &mut TakoApp, _: &ClickEvent, cx| {
                        app.open_new_task(cx);
                    })),
            ),
        )
        .child(
            div()
                .mt(px(12.0))
                .text_size(px(11.5))
                .text_color(hsla(t.c.fg3))
                .child("Agent time and finished tasks show here after the first one runs."),
        )
}

/// The small chip that says only active tasks show; a click (or A) shows all again.
fn active_chip(t: &Arc<Theme>, cx: &mut Context<TakoApp>) -> impl IntoElement {
    div().flex().flex_row().justify_end().child(
        div()
            .id("dash-active-only")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(22.0))
            .pl(px(8.0))
            .pr(px(4.0))
            .rounded(px(11.0))
            .cursor_pointer()
            .bg(hsla(t.c.accent_soft))
            .border_1()
            .border_color(hsla(t.c.accent_ring))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.accent_fg))
            .hover(|d| d.bg(hsla(t.c.hover)))
            .tooltip(Tooltip::text(t, "Show all tasks"))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| app.dashboard_toggle_active(cx)))
            .child(Icon::new(path::FILTER, t.c.accent_fg).size(12.0))
            .child("Active tasks only")
            .child(Kbd::new(t, "A")),
    )
}

#[cfg(test)]
mod tests;
