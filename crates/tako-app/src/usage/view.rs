//! The Usage page as it is drawn: the head with its cards and filters, the chart and the
//! rankings beside it, what the cost pays for, what is worth knowing, and the two lists.
//!
//! One colour carries usage everywhere: blue. What is pointed at stays blue while the rest of
//! its bar fades; orange is time that waits for you, green and red are runs that passed and
//! failed.

use std::ops::Range as Rows;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, anchored, deferred, div, point, px, relative, uniform_list,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use tako_proto::usage::StageRun;

use super::model::{self, Range, percent};
use super::page::{
    self, About, Group, Insight, Measure, NO_AGENT, NOT_RECORDED, NOT_REPORTED, PICKS,
    PROJECT_WORK, Page, Row, Sum,
};
use super::{List, card, time_colors};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::look::ws_color;
use crate::components::segmented::Segmented;
use crate::components::{hsla, pop_shadow, wash};
use crate::new_task::{Editing, text_box_at};
use crate::refs::{Ref, with_app};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// Where the list is among the page's parts, to scroll to it.
pub(super) const LIST_AT: usize = 3;

/// The widest the page's content gets.
const PAGE_W: f32 = 1360.0;
/// The plot's height, without the labels over and under it.
const PLOT_H: f32 = 226.0;
/// Room over the plot for the label of a bar that reaches the top.
const PLOT_TOP: f32 = 16.0;
const LABEL_H: f32 = 24.0;
const TICK_H: f32 = 12.0;
/// The rows of a ranking, and of each list before it scrolls.
const RANKS: usize = 7;
const BREAKDOWN_ROWS: usize = 8;
const HISTORY_ROWS: usize = 10;
const ROW_H: f32 = 38.0;
/// The tables' least widths; a narrower page scrolls them.
const BREAKDOWN_W: f32 = 860.0;
const HISTORY_W: f32 = 960.0;
/// The columns' shares of them.
const BREAKDOWN_COLS: [f32; 8] = [0.22, 0.09, 0.09, 0.10, 0.10, 0.08, 0.10, 0.22];
const HISTORY_COLS: [f32; 9] = [0.12, 0.16, 0.14, 0.12, 0.16, 0.08, 0.07, 0.07, 0.08];
/// How tall one option of a filter's list is, and the list at most.
const OPTION_H: f32 = 28.0;
const MENU_H: f32 = 336.0;
/// Bars wide enough for "3 failed" over them.
const LABELLED_BARS: usize = 14;

/// How the page fits the window.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    w: f32,
}

impl Layout {
    fn small(self) -> bool {
        self.w < 640.0
    }

    /// The models stand beside the chart.
    fn beside(self) -> bool {
        self.w >= 860.0
    }

    /// The three cards under the chart share one line.
    fn three(self) -> bool {
        self.w >= 960.0
    }

    /// The numbers stand four, two or one to a line.
    fn cards(self) -> usize {
        match self.w {
            w if w >= 900.0 => 4,
            w if w >= 460.0 => 2,
            _ => 1,
        }
    }

    fn side(self) -> f32 {
        let least: f32 = match self.w {
            w if w >= 960.0 => 28.0,
            w if w >= 640.0 => 20.0,
            _ => 16.0,
        };
        least.max((self.w - PAGE_W) / 2.0)
    }

    fn page(self) -> Div {
        div().w_full().flex_none().px(px(self.side()))
    }
}

/// A handler for a segmented control that runs `f` on the app.
fn on_pick(
    f: impl Fn(&mut TakoApp, usize, &mut Context<TakoApp>) + 'static,
) -> impl Fn(usize, &mut Window, &mut App) + 'static {
    move |i, window, cx| {
        if let Some(Some(app)) = window.root::<TakoApp>() {
            app.update(cx, |app, cx| f(app, i, cx));
        }
    }
}

/// `a` of `b` as a part of 1.
#[allow(clippy::cast_precision_loss)]
fn part(a: i64, b: i64) -> f32 {
    if b <= 0 {
        0.0
    } else {
        (a as f64 / b as f64).clamp(0.0, 1.0) as f32
    }
}

/// Blue faded into the card: what is left of a bar around the part pointed at.
fn faded(t: &Theme) -> Hsla {
    wash(t.c.blue, 0.35)
}

/// The parts of a bar, bottom first.
fn segments(t: &Theme, measure: Measure, s: &Sum, hot: Option<i64>) -> Vec<(i64, Hsla)> {
    if let Some(v) = hot {
        return vec![(v, hsla(t.c.blue)), (measure.of(s) - v, faded(t))];
    }
    match measure {
        Measure::Tokens | Measure::Cost => vec![(measure.of(s), hsla(t.c.blue))],
        Measure::Time => {
            let c = time_colors(t);
            vec![
                (s.time.running_ms, c[0]),
                (s.time.waiting_ms, c[1]),
                (s.time.idle_ms, c[2]),
            ]
        }
        Measure::Runs => vec![
            (s.passed, hsla(t.c.green)),
            (s.runs - s.passed - s.failed, time_colors(t)[2]),
            (s.failed, hsla(t.c.red)),
        ],
    }
}

fn mono(t: &Theme) -> Div {
    div().font(t.fonts.mono.clone()).text_size(px(12.0))
}

/// A card's title: its icon and its name.
fn title(t: &Theme, glyph: Glyph, name: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .min_w_0()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(Icon::new(glyph, t.c.fg3).size(14.0))
        .child(div().min_w_0().truncate().child(name.into()))
}

fn meter(t: &Theme, of: f32, c: Hsla, h: f32) -> Div {
    div()
        .h(px(h))
        .rounded(px(h / 2.0))
        .bg(hsla(t.c.raised2))
        .overflow_hidden()
        .child(div().h_full().w(relative(of)).bg(c).rounded(px(h / 2.0)))
}

/// A button-like pill in the filters' row.
fn pill(t: &Theme, id: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    let c = &t.c;
    let id = id.into();
    let selector = id.to_string();
    div()
        .id(id)
        .debug_selector(move || selector)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(28.0))
        .pl(px(6.0))
        .pr(px(8.0))
        .rounded(px(7.0))
        .border_1()
        .cursor_pointer()
        .text_size(px(12.0))
        .map(|d| {
            if on {
                d.bg(hsla(c.accent_soft)).border_color(hsla(c.accent_ring))
            } else {
                d.bg(hsla(c.raised))
                    .border_color(hsla(c.line2))
                    .hover(|s| s.bg(hsla(c.hover)))
            }
        })
}

/// A dash, a missing price and a model nobody recorded are dimmer than what is there.
fn known(s: &str) -> bool {
    !matches!(s, "—" | "No price" | NOT_RECORDED | NOT_REPORTED)
}

/// When a run started, in the local calendar.
fn started(ms: i64, tz: &TimeZone) -> String {
    Timestamp::from_millisecond(ms)
        .map(|t| t.to_zoned(tz.clone()).strftime("%-d %b %H:%M").to_string())
        .unwrap_or_default()
}

/// A run's status as its pill says it.
fn result(t: &Theme, status: &str) -> (&'static str, Glyph, Rgba) {
    let c = &t.c;
    match status {
        "passed" => ("Passed", path::CHECK, c.green),
        "failed" => ("Failed", path::CLOSE, c.red),
        "timed_out" => ("Timed out", path::CLOCK, c.red),
        "skipped" => ("Skipped", path::FORWARD, c.gray),
        "cancelled" => ("Cancelled", path::STOP, c.gray),
        "waiting" => ("Waiting", path::TIMER, c.orange),
        "pending" => ("Pending", path::CLOCK, c.gray),
        _ => ("Running", path::PLAY, c.blue),
    }
}

impl TakoApp {
    /// The Usage screen.
    pub(crate) fn usage_view(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.usage_sync();
        let t = Arc::clone(&self.theme);
        let layout = Layout {
            w: f32::from(window.viewport_size().width) - self.sidebar_width(),
        };
        let page = Rc::clone(&self.usage.page);
        let state = match &self.usage.report {
            None => Some(StateView::loading(&t, "Reading usage…")),
            Some(Err(e)) => Some(StateView::error(&t, "Can't read usage", e.clone())),
            Some(Ok(_)) if page.blank => Some(StateView::empty(
                &t,
                "No usage in this range",
                "Tokens and agent time show here once agents work. A longer range may have some.",
            )),
            Some(Ok(_)) if page.empty => Some(
                StateView::empty(
                    &t,
                    "Nothing matches these filters",
                    "No work in this range passes all of them.",
                )
                .action(
                    Button::new(&t, "usage-empty-clear", "Clear filters")
                        .kind(ButtonKind::Secondary)
                        .shortcut("esc")
                        .on_click(cx.listener(|app, _, _, cx| app.usage_clear(cx))),
                ),
            ),
            Some(Ok(_)) => None,
        };
        let head = self.usage_head(&t, layout, &page, window, cx);
        let body = div()
            .id("usage-scroll")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.usage.scroll)
            .flex()
            .flex_col()
            .child(head);
        if let Some(state) = state {
            return body
                .child(div().flex_1().min_h(px(260.0)).child(state))
                .into_any_element();
        }
        body.child(self.usage_first(&t, layout, &page, cx))
            .child(self.usage_second(&t, layout, &page, cx))
            .child(self.usage_lists(&t, layout, &page, cx))
            .child(
                layout
                    .page()
                    .pt(px(14.0))
                    .pb(px(22.0))
                    .text_size(px(11.5))
                    .line_height(px(17.0))
                    .text_color(hsla(t.c.fg3))
                    .child(
                        "Tokens and models come from each agent CLI's transcript. Costs are \
                         estimates from your model prices, not a bill: a subscription plan is \
                         charged differently. Working time comes from session status changes.",
                    ),
            )
            .into_any_element()
    }

    fn usage_head(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        layout
            .page()
            .flex()
            .flex_col()
            .gap(px(if layout.small() { 12.0 } else { 16.0 }))
            .pt(px(if layout.small() { 14.0 } else { 20.0 }))
            .pb(px(16.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(self.usage_title(t, layout, page, window, cx))
            .when(!page.blank && !page.bars.is_empty(), |d| {
                d.child(self.usage_cards(t, layout, page, cx))
                    .child(self.usage_filters(t, layout, page, window, cx))
            })
    }

    /// The range in words: `Last 7 days`, or its days.
    fn usage_span(&self) -> String {
        let u = &self.usage;
        if u.range != Range::Custom {
            return u.range.words().to_owned();
        }
        let (from, to) = u.days.unwrap_or_else(|| model::two_weeks(u.now(), &u.tz()));
        format!(
            "{} to {}",
            from.strftime("%-d %b %Y"),
            to.strftime("%-d %b %Y")
        )
    }

    fn usage_title(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let u = &self.usage;
        let mut sub = self.usage_span();
        if !page.bars.is_empty() {
            let n = i64::try_from(page.sessions).unwrap_or(i64::MAX);
            sub = format!(
                "{sub} · {} · compared with {}",
                page::count(n, "session", "sessions"),
                u.range.before()
            );
        }
        let at = Range::ALL.iter().position(|r| *r == u.range).unwrap_or(0);
        let ranges = Segmented::new(t, "usage-range", Range::ALL.map(Range::label), at).on_select(
            on_pick(|app, i, cx| {
                if let Some(r) = Range::ALL.get(i) {
                    app.usage_range(*r, cx);
                }
            }),
        );
        let small = layout.small();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(8.0))
            .child(
                div()
                    .flex_none()
                    .text_size(px(20.0))
                    .line_height(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Usage"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(160.0))
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg3))
                    .child(sub),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(ranges)
                    .when(!small, |d| {
                        d.child(Kbd::new(t, self.keys_of("usage.range@usage")))
                    })
                    .when(u.dates.is_some(), |d| {
                        d.child(self.usage_dates_view(t, window, cx))
                    }),
            )
            .child(
                Button::new(t, "usage-export", "Export")
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.keys_of("usage.export@usage"))
                    .on_click(cx.listener(|app, _, _, cx| app.usage_export(cx))),
            )
    }

    /// A box under what opened it. A press anywhere else calls `close`.
    fn usage_popover(
        t: &Theme,
        id: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
        close: fn(&mut Self),
        content: impl IntoElement,
    ) -> Div {
        let room = window.viewport_size();
        let shade = div()
            .id(SharedString::from(format!("{id}-shade")))
            .occlude()
            .w(room.width)
            .h(room.height)
            .on_any_mouse_down(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                close(app);
                cx.notify();
            }));
        let sheet = div()
            .id(id)
            .occlude()
            .rounded(px(t.radii.panel + 1.0))
            .bg(hsla(t.c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .child(content);
        div()
            .absolute()
            .top(px(34.0))
            .left_0()
            .child(
                deferred(anchored().position(point(px(0.0), px(0.0))).child(shade))
                    .with_priority(1),
            )
            .child(deferred(anchored().snap_to_window().child(sheet)).with_priority(2))
    }

    /// The two days of a range of your own.
    fn usage_dates_view(&self, t: &Arc<Theme>, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(dates) = &self.usage.dates else {
            return div();
        };
        let c = &t.c;
        let field = |i: usize, label: &'static str| {
            let on = dates.at == i;
            let edit = on.then(|| {
                Editing::of(
                    dates.caret,
                    Some(cx.entity().downgrade()),
                    |app, at, extend| {
                        if let Some(d) = app.usage.dates.as_mut() {
                            d.caret.place(&d.text[d.at], at, extend);
                        }
                    },
                )
            });
            div()
                .id(("usage-date", i))
                .debug_selector(move || format!("usage-date-{i}"))
                .w(px(130.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .on_click(with_app(move |app: &mut TakoApp, _: &ClickEvent, cx| {
                    if let Some(d) = app.usage.dates.as_mut().filter(|d| d.at != i) {
                        d.step();
                        cx.notify();
                    }
                }))
                .child(div().text_color(hsla(c.fg2)).child(label))
                .child(text_box_at(
                    t,
                    &dates.text[i],
                    "2026-12-24",
                    on,
                    false,
                    edit,
                ))
        };
        let fields = div()
            .flex()
            .gap(px(10.0))
            .child(field(0, "From"))
            .child(field(1, "To"));
        let content = div()
            .p(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .text_size(px(12.0))
            .child(fields)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .w(px(150.0))
                            .text_size(px(11.5))
                            .text_color(hsla(c.red))
                            .children(dates.error.clone()),
                    )
                    .child(
                        Button::new(t, "usage-dates-apply", "Show")
                            .kind(ButtonKind::Primary)
                            .shortcut("⏎")
                            .on_click(cx.listener(|app, _, _, cx| app.usage_dates_apply(cx))),
                    ),
            );
        Self::usage_popover(
            t,
            "usage-dates",
            window,
            cx,
            |app| app.usage.dates = None,
            content,
        )
    }

    /// The four numbers, each of which the page can measure.
    fn usage_cards(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        cx: &mut Context<Self>,
    ) -> Div {
        let (s, b) = (&page.total, &page.before);
        let per = i64::try_from(page.sessions).unwrap_or(1).max(1);
        let cost = |s: &Sum| s.spend.cost.total();
        let unpriced = s.spend.tokens > 0 && s.spend.priced == 0;
        let all = [
            (
                path::MESSAGE,
                "Tokens",
                model::tokens(s.spend.tokens),
                page::change(s.spend.tokens, b.spend.tokens),
                format!("{} per session", model::tokens(s.spend.tokens / per)),
            ),
            (
                path::CLOCK,
                "Working time",
                model::duration(s.time.running_ms),
                page::change(s.time.running_ms, b.time.running_ms),
                format!(
                    "running · {} waiting for you",
                    model::duration(s.time.waiting_ms)
                ),
            ),
            (
                path::MONEY,
                "Estimated cost",
                if unpriced {
                    "—".to_owned()
                } else {
                    model::dollars(cost(s))
                },
                page::change(cost(s), cost(b)),
                if s.spend.tokens == 0 {
                    "No tokens to price".to_owned()
                } else {
                    format!(
                        "{}% of tokens have a price",
                        percent(s.spend.priced, s.spend.tokens)
                    )
                },
            ),
            (
                path::CHECKS,
                "Stage runs",
                s.runs.to_string(),
                page::change(s.runs, b.runs),
                format!(
                    "{} failed · {}% passed",
                    s.failed,
                    percent(s.passed, s.runs)
                ),
            ),
        ];
        let gap = px(if layout.small() { 8.0 } else { 12.0 });
        let cards: Vec<AnyElement> = Measure::ALL
            .into_iter()
            .zip(all)
            .enumerate()
            .map(|(i, (m, (glyph, label, value, change, note)))| {
                let on = self.usage.measure == m;
                card(t)
                    .id(("usage-card", i))
                    .debug_selector(move || format!("usage-card-{i}"))
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .p(px(14.0))
                    .gap(px(6.0))
                    .cursor_pointer()
                    .map(|d| {
                        if on {
                            d.bg(hsla(t.c.accent_soft))
                                .border_color(hsla(t.c.accent_ring))
                        } else {
                            d.hover(|s| s.border_color(hsla(t.c.line2)))
                        }
                    })
                    .on_click(cx.listener(move |app, _, _, cx| app.usage_measure(m, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(11.5))
                            .line_height(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg2))
                            .child(
                                Icon::new(glyph, if on { t.c.accent_fg } else { t.c.fg3 })
                                    .size(14.0),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(label))
                            .child(Kbd::new(t, (i + 1).to_string())),
                    )
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(28.0))
                                    .line_height(px(34.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .child(value),
                            )
                            .children(change.map(|(up, pct)| {
                                let glyph = if up { path::UP } else { path::DOWN };
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(3.0))
                                    .pb(px(5.0))
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(t.c.fg2))
                                    .when(pct > 0, |d| {
                                        d.child(Icon::new(glyph, t.c.fg2).size(12.0))
                                    })
                                    .child(format!("{pct}%"))
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .line_height(px(16.0))
                            .text_color(hsla(t.c.fg3))
                            .truncate()
                            .child(note),
                    )
                    .into_any_element()
            })
            .collect();
        let mut cards = cards.into_iter();
        let mut lines = Vec::new();
        loop {
            let line: Vec<_> = cards.by_ref().take(layout.cards()).collect();
            if line.is_empty() {
                break;
            }
            lines.push(div().flex().gap(gap).children(line));
        }
        div().flex().flex_col().gap(gap).children(lines)
    }

    /// The filters, what is drilled into, and the way back to everything.
    fn usage_filters(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let u = &self.usage;
        let c = &t.c;
        let small = layout.small();
        let pills: Vec<Div> = PICKS
            .iter()
            .enumerate()
            .map(|(i, (group, command))| {
                let value = u.filters.picks[i].as_ref();
                let open = u.menu == Some(i);
                let n = page.choices[i].len();
                div()
                    .relative()
                    .flex_none()
                    .child(
                        pill(t, format!("usage-pick-{i}"), value.is_some() || open)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.usage.menu = Some(i);
                                cx.notify();
                            }))
                            .when(!small, |d| d.child(Kbd::new(t, self.keys_of(command))))
                            .child(div().text_color(hsla(c.fg3)).child(group.label()))
                            .child(
                                div()
                                    .max_w(px(180.0))
                                    .truncate()
                                    .text_color(hsla(if value.is_some() { c.fg } else { c.fg2 }))
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(value.map_or("All".to_owned(), |k| k.name.clone())),
                            )
                            .child(Icon::new(path::DOWN, c.fg3).size(12.0)),
                    )
                    .when(open, |d| d.child(Self::usage_menu(t, i, n, window, cx)))
            })
            .collect();
        let drill = u.filters.drill.as_ref().map(|(g, k)| {
            pill(t, "usage-drill", true)
                .font_weight(FontWeight::MEDIUM)
                .child(format!("{} {}", g.label(), k.name))
                .child(Icon::new(path::CLOSE, c.fg2).size(12.0))
                .on_click(cx.listener(|app, _, _, cx| {
                    app.usage_relist(cx, |u| u.filters.drill = None);
                }))
        });
        let clear = u.filters.any().then(|| {
            div()
                .id("usage-clear")
                .debug_selector(|| "usage-clear".into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.hover)))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.accent_fg))
                .on_click(cx.listener(|app, _, _, cx| app.usage_clear(cx)))
                .child("Clear filters")
                .when(!small, |d| d.child(Kbd::new(t, "esc")))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .children(pills)
            .children(drill)
            .children(clear)
    }

    fn usage_menu(
        t: &Theme,
        pick: usize,
        choices: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        #[allow(clippy::cast_precision_loss)]
        let tall = ((choices + 1) as f32 * OPTION_H).min(MENU_H);
        let rows = uniform_list(
            "usage-options",
            choices + 1,
            cx.processor(move |app: &mut Self, range: Rows<usize>, _, cx| {
                app.usage_options(pick, range, cx)
            }),
        )
        .h(px(tall));
        let content = div()
            .w(px(260.0))
            .p(px(5.0))
            .text_size(px(t.sizes.ui))
            .child(rows);
        Self::usage_popover(
            t,
            "usage-menu",
            window,
            cx,
            |app| app.usage.menu = None,
            content,
        )
    }

    fn usage_options(
        &self,
        pick: usize,
        range: Rows<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let c = self.theme.c;
        let chosen = self.usage.filters.picks[pick].as_ref();
        let choices = &self.usage.page.choices[pick];
        range
            .map(|i| {
                let choice = i.checked_sub(1).and_then(|i| choices.get(i));
                let on = choice == chosen;
                let label = choice.map_or("All".to_owned(), |k| k.name.clone());
                let within = choice.map(|k| k.within.clone()).unwrap_or_default();
                let to = choice.cloned();
                div()
                    .id(("usage-option", i))
                    .debug_selector(move || format!("usage-option-{i}"))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .h(px(OPTION_H))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_color(hsla(c.fg))
                    .hover(move |s| s.bg(hsla(c.hover)))
                    .child(
                        div()
                            .flex_none()
                            .w(px(13.0))
                            .when(on, |d| d.child(Icon::new(path::CHECK, c.fg2).size(13.0))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(div().text_color(hsla(c.fg3)).child(within))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.usage_pick(pick, to.clone(), cx);
                    }))
            })
            .collect()
    }

    /// The chart, with the models beside it.
    fn usage_first(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        cx: &mut Context<Self>,
    ) -> Div {
        let beside = layout.beside();
        layout
            .page()
            .pt(px(16.0))
            .flex()
            .when(!beside, |d| d.flex_col())
            .gap(px(14.0))
            .child(
                self.usage_chart(t, page, cx)
                    .map(|d| if beside { d.flex_1().min_w_0() } else { d }),
            )
            .child(
                self.usage_ranks(t, page, Group::Model, cx)
                    .when(beside, |d| d.w(px(300.0)).flex_none()),
            )
    }

    /// The agents, what the cost pays for, and what is worth knowing.
    fn usage_second(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        cx: &mut Context<Self>,
    ) -> Div {
        let three = layout.three();
        let share = |d: Div| if three { d.flex_1().min_w_0() } else { d };
        layout
            .page()
            .pt(px(14.0))
            .flex()
            .when(!three, |d| d.flex_col())
            .gap(px(14.0))
            .child(share(self.usage_ranks(t, page, Group::Agent, cx)))
            .child(share(usage_kinds(
                t,
                page,
                self.keys_of("usage.prices@usage"),
                cx,
            )))
            .child(share(usage_insights(t, &page.insights)))
    }

    fn usage_chart(&self, t: &Arc<Theme>, page: &Page, cx: &mut Context<Self>) -> Div {
        let u = &self.usage;
        let m = u.measure;
        let now: Vec<i64> = page.bars.iter().map(|b| m.of(b)).collect();
        let most = now.iter().copied().max().unwrap_or(0);
        // Runs aren't compared bar by bar: their colours already say how each went.
        let compared = m != Measure::Runs && page.hot.is_none();
        let was = |i: usize| page.was.get(i).copied().unwrap_or(0);
        let high = if m == Measure::Runs {
            most
        } else {
            (0..now.len()).map(was).fold(most, i64::max)
        };
        let step = m.step(high);
        let top = step * 3;
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.0))
            .gap_y(px(6.0))
            .child(
                title(
                    t,
                    path::CHART,
                    format!("{} · {}", m.name(), u.range.words().to_lowercase()),
                )
                .flex_1(),
            )
            .children(self.usage_legend(t));
        let base = card(t).px(px(14.0)).pt(px(12.0)).pb(px(10.0)).child(head);
        if m == Measure::Cost && page.total.spend.tokens > 0 && page.total.spend.priced == 0 {
            return base.child(
                div().h(px(PLOT_TOP + PLOT_H + LABEL_H)).child(
                    StateView::empty(
                        t,
                        "No model here has a price yet",
                        "Tokens are counted. Set a price per model and the cost of every range \
                         shows at once.",
                    )
                    .action(
                        Button::new(t, "usage-set-prices", "Set prices")
                            .kind(ButtonKind::Secondary)
                            .shortcut(self.keys_of("usage.prices@usage"))
                            .on_click(cx.listener(|app, _, _, cx| app.usage_prices(cx))),
                    ),
                ),
            );
        }
        let ticks = (0..4).rev().map(|i| {
            div()
                .h(px(TICK_H))
                .line_height(px(TICK_H))
                .text_right()
                .whitespace_nowrap()
                .child(m.tick(step * i, step))
        });
        let lines = (0..4).map(|i| {
            div()
                .h(px(1.0))
                .w_full()
                .bg(hsla(if i == 3 { t.c.line2 } else { t.c.line }))
        });
        let peak = now.iter().position(|v| *v == most && most > 0);
        let n = page.bars.len();
        let bars = page.bars.iter().enumerate().map(|(i, s)| {
            let label = if m == Measure::Runs {
                (s.failed > 0 && n <= LABELLED_BARS && page.hot.is_none())
                    .then(|| (format!("{} failed", s.failed), t.c.red))
            } else {
                (peak == Some(i)).then(|| (m.text(now[i]), t.c.fg2))
            };
            let hot = page.hot.as_ref().and_then(|h| h.get(i).copied());
            let segs: Vec<_> = segments(t, m, s, hot)
                .into_iter()
                .filter(|(v, _)| *v > 0)
                .collect();
            let mark = Some(was(i)).filter(|v| compared && *v > 0);
            self.usage_bar(t, page, i, segs, label, mark, top)
        });
        base.child(
            div()
                .mt(px(14.0))
                .flex()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(42.0))
                        .flex_none()
                        .mt(px(PLOT_TOP - TICK_H / 2.0))
                        .h(px(PLOT_H + TICK_H))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .text_size(px(10.5))
                        .text_color(hsla(t.c.fg3))
                        .children(ticks),
                )
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .absolute()
                                .top(px(PLOT_TOP))
                                .left_0()
                                .right_0()
                                .h(px(PLOT_H))
                                .flex()
                                .flex_col()
                                .justify_between()
                                .children(lines),
                        )
                        .child(div().relative().flex().children(bars.collect::<Vec<_>>())),
                ),
        )
    }

    fn usage_legend(&self, t: &Arc<Theme>) -> Vec<Div> {
        let u = &self.usage;
        let entry = |label: &str, c: Hsla, h: f32| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .text_color(hsla(t.c.fg2))
                .child(div().w(px(10.0)).h(px(h)).rounded(px(h.min(2.0))).bg(c))
                .child(label.to_owned())
        };
        if let Some((_, key)) = &u.hot {
            return vec![
                entry(&key.name, hsla(t.c.blue), 10.0),
                entry("Everything else", faded(t), 10.0),
            ];
        }
        let time = time_colors(t);
        let mut out = match u.measure {
            Measure::Time => vec![
                entry("Running", time[0], 10.0),
                entry("Waiting for you", time[1], 10.0),
                entry("Idle", time[2], 10.0),
            ],
            Measure::Runs => vec![
                entry("Passed", hsla(t.c.green), 10.0),
                entry("Failed", hsla(t.c.red), 10.0),
                entry("Skipped or running", time[2], 10.0),
            ],
            Measure::Tokens | Measure::Cost => Vec::new(),
        };
        if u.measure != Measure::Runs {
            let mut before = u.range.before().to_owned();
            if let Some(first) = before.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            out.push(entry(&before, hsla(t.c.fg), 2.0));
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn usage_bar(
        &self,
        t: &Arc<Theme>,
        page: &Page,
        i: usize,
        segs: Vec<(i64, Hsla)>,
        label: Option<(String, Rgba)>,
        was: Option<i64>,
        top: i64,
    ) -> Stateful<Div> {
        let on = self.usage.bar == Some(i);
        let tall: f32 = segs
            .iter()
            .map(|(v, _)| (part(*v, top) * PLOT_H).max(1.0))
            .sum();
        let last = segs.len().saturating_sub(1);
        let stack = segs.iter().enumerate().rev().map(|(at, (v, c))| {
            div()
                .w_full()
                .h(px((part(*v, top) * PLOT_H).max(1.0)))
                .bg(*c)
                .when(at == last, |d| d.rounded_t(px(4.0)))
        });
        // Centred over the column, whatever its width.
        let over = |bottom: f32| {
            div()
                .absolute()
                .left(px(-20.0))
                .right(px(-20.0))
                .bottom(px(bottom))
                .flex()
                .justify_center()
        };
        let plot = div()
            .relative()
            .h(px(PLOT_TOP + PLOT_H))
            .px(relative(0.1))
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .when(on, |d| d.bg(wash(t.c.fg, 0.05)).rounded_t(px(4.0)))
            .child(
                div()
                    .w_full()
                    .max_w(px(36.0))
                    .flex()
                    .flex_col()
                    .children(stack),
            )
            .children(was.map(|v| {
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom(px(part(v, top) * PLOT_H - 1.0))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w(relative(0.7))
                            .max_w(px(52.0))
                            .h(px(2.0))
                            .bg(hsla(t.c.fg)),
                    )
            }))
            .children(label.filter(|_| !on).map(|(text, c)| {
                // Over the mark of the range before, when that is just above the bar.
                let mark = was.map_or(0.0, |v| part(v, top) * PLOT_H);
                let clear = if mark >= tall && mark < tall + 16.0 {
                    mark + 2.0
                } else {
                    tall
                };
                over(clear + 1.0).child(
                    mono(t)
                        .text_size(px(11.0))
                        .line_height(px(14.0))
                        .whitespace_nowrap()
                        .text_color(hsla(c))
                        .child(text),
                )
            }));
        let name = self.usage.labels.get(i).cloned().unwrap_or_default();
        // Thirty labels on a narrow page would run into each other.
        let every = (page.bars.len() / 16) + 1;
        div()
            .id(("usage-bar", i))
            .debug_selector(move || format!("usage-bar-{i}"))
            .relative()
            .flex_1()
            .min_w_0()
            .on_hover(with_app(move |app: &mut TakoApp, over: &bool, cx| {
                if *over {
                    app.usage.bar = Some(i);
                } else if app.usage.bar == Some(i) {
                    app.usage.bar = None;
                }
                cx.notify();
            }))
            .child(plot)
            .child(
                div()
                    .h(px(LABEL_H))
                    .pt(px(7.0))
                    .text_size(px(10.5))
                    .line_height(px(14.0))
                    .text_color(hsla(if on { t.c.fg } else { t.c.fg3 }))
                    .flex()
                    .justify_center()
                    .whitespace_nowrap()
                    .when(i.is_multiple_of(every), |d| d.child(name.short.clone())),
            )
            .when(on, |d| d.child(self.usage_tip(t, page, i, &name.long)))
    }

    /// A bar's numbers, beside it.
    fn usage_tip(&self, t: &Arc<Theme>, page: &Page, i: usize, when: &str) -> Div {
        let Some(s) = page.bars.get(i) else {
            return div();
        };
        let m = self.usage.measure;
        let runs = if s.failed > 0 {
            format!("{} · {} failed", s.runs, s.failed)
        } else {
            s.runs.to_string()
        };
        let was = page.was.get(i).copied().unwrap_or(0);
        let lines = [
            ("Tokens".to_owned(), model::tokens(s.spend.tokens)),
            ("Estimated cost".to_owned(), s.cost()),
            ("Running".to_owned(), model::duration(s.time.running_ms)),
            (
                "Waiting for you".to_owned(),
                model::duration(s.time.waiting_ms),
            ),
            ("Stage runs".to_owned(), runs),
            (
                format!("{}, {}", m.name(), self.usage.range.before()),
                m.text(was),
            ),
        ];
        let tip = div()
            .mx(px(4.0))
            .w(px(280.0))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(8.0))
            .bg(hsla(t.c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(11.5))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(when.to_owned()),
            )
            .children(lines.into_iter().map(|(k, v)| {
                div()
                    .flex()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hsla(t.c.fg2))
                            .child(k),
                    )
                    .child(mono(t).text_size(px(11.5)).whitespace_nowrap().child(v))
            }));
        div()
            .absolute()
            .top_0()
            .map(|d| {
                if i * 2 >= page.bars.len() {
                    d.right(relative(1.0))
                } else {
                    d.left(relative(1.0))
                }
            })
            .child(deferred(tip).with_priority(1))
    }

    /// The models or the agents by what the page measures. Pointing at one shows its part of
    /// every bar; a click keeps only it.
    fn usage_ranks(
        &self,
        t: &Arc<Theme>,
        page: &Page,
        group: Group,
        cx: &mut Context<Self>,
    ) -> Div {
        let u = &self.usage;
        let m = u.measure;
        let c = &t.c;
        let (all, glyph) = match group {
            Group::Agent => (&page.agents, path::AGENTS),
            _ => (&page.models, path::MODEL),
        };
        // Runs nobody did count as runs, and are no agent's work otherwise.
        let all: Vec<&Row> = all
            .iter()
            .filter(|r| m == Measure::Runs || r.key.name != NO_AGENT)
            .collect();
        let whole = m.of(&page.total);
        let big = all.first().map_or(0, |r| m.of(&r.sum));
        let rows: Vec<_> = all
            .iter()
            .take(RANKS)
            .enumerate()
            .map(|(i, r)| {
                let v = m.of(&r.sum);
                let value = match m {
                    Measure::Tokens => r.sum.tokens(),
                    Measure::Cost => r.sum.cost(),
                    _ => m.text(v),
                };
                let there = known(&value);
                let pct = if there {
                    format!("{}%", percent(v, whole))
                } else {
                    String::new()
                };
                let here = (group, r.key.clone());
                let dim = u
                    .hot
                    .as_ref()
                    .is_some_and(|(g, k)| *g == group && *k != r.key);
                let point = here.clone();
                let key = r.key.clone();
                let id = format!("usage-rank-{}-{i}", group.label().to_lowercase());
                let selector = id.clone();
                div()
                    .id(SharedString::from(id))
                    .debug_selector(move || selector)
                    .mx(px(-6.0))
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(c.hover)))
                    .on_hover(cx.listener(move |app, over: &bool, _, cx| {
                        let on = app.usage.hot.as_ref() == Some(&point);
                        if *over != on {
                            let hot = over.then(|| point.clone());
                            app.usage_set(cx, |u| u.hot = hot);
                        }
                    }))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.usage_pick_only(group, key.clone(), cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.5))
                            .line_height(px(20.0))
                            .when(group == Group::Agent, |d| {
                                d.child(self.agent_avatar(&r.key.name, 20.0))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(if known(&r.key.name) { c.fg } else { c.fg2 }))
                                    .child(r.key.name.clone()),
                            )
                            .child(
                                mono(t)
                                    .whitespace_nowrap()
                                    .text_color(hsla(if there { c.fg } else { c.fg3 }))
                                    .child(value),
                            )
                            .child(
                                mono(t)
                                    .w(px(34.0))
                                    .flex_none()
                                    .text_size(px(11.0))
                                    .text_right()
                                    .text_color(hsla(c.fg3))
                                    .child(pct),
                            ),
                    )
                    .child(
                        meter(
                            t,
                            part(v, big),
                            if dim { faded(t) } else { hsla(c.blue) },
                            5.0,
                        )
                        .mt(px(4.0)),
                    )
            })
            .collect();
        let more = all.len().saturating_sub(RANKS);
        card(t)
            .px(px(14.0))
            .py(px(12.0))
            .gap(px(10.0))
            .child(title(
                t,
                glyph,
                format!("{} by {}", m.name(), group.label().to_lowercase()),
            ))
            .children(rows)
            .when(more > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(format!("{more} more in the breakdown")),
                )
            })
    }

    fn usage_lists(
        &self,
        t: &Arc<Theme>,
        layout: Layout,
        page: &Page,
        cx: &mut Context<Self>,
    ) -> Div {
        let u = &self.usage;
        let views = Segmented::new(
            t,
            "usage-list",
            ["Breakdown", "History"],
            usize::from(u.list == List::History),
        )
        .on_select(on_pick(|app, i, cx| {
            app.usage_list(
                if i == 1 {
                    List::History
                } else {
                    List::Breakdown
                },
                cx,
            );
        }));
        let n = i64::try_from(u.len()).unwrap_or(i64::MAX);
        let breakdown = u.list == List::Breakdown;
        let note = if breakdown {
            page::count(n, "row", "rows")
        } else {
            page::count(n, "run", "runs")
        };
        let groups = Segmented::new(
            t,
            "usage-groups",
            Group::ALL.map(Group::label),
            Group::ALL.iter().position(|g| *g == u.group).unwrap_or(0),
        )
        .on_select(on_pick(|app, i, cx| {
            if let Some(g) = Group::ALL.get(i) {
                app.usage_group(*g, cx);
            }
        }));
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.0))
            .gap_y(px(8.0))
            .px(px(8.0))
            .pb(px(8.0))
            .child(views)
            .child(Kbd::new(t, self.keys_of("usage.list@usage")))
            .when(breakdown, |d| {
                d.when(!layout.small(), |d| {
                    d.child(
                        div()
                            .ml(px(8.0))
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg3))
                            .child("Group by"),
                    )
                })
                .child(
                    div()
                        .id("usage-groups-x")
                        .max_w_full()
                        .overflow_x_scroll()
                        .child(groups),
                )
                .child(Kbd::new(t, self.keys_of("usage.group@usage")))
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(hsla(t.c.fg3))
                    .child(note),
            );
        let (table, least) = if breakdown {
            (self.usage_breakdown(t, page, cx), BREAKDOWN_W)
        } else {
            (self.usage_history(t, page, cx), HISTORY_W)
        };
        layout.page().pt(px(14.0)).child(
            card(t)
                .pt(px(10.0))
                .px(px(6.0))
                .pb(px(6.0))
                .child(head)
                .child(
                    div()
                        .id("usage-table-x")
                        .overflow_x_scroll()
                        .child(table.min_w(px(least)).w_full()),
                ),
        )
    }

    fn usage_breakdown(&self, t: &Arc<Theme>, page: &Page, cx: &mut Context<Self>) -> Div {
        let u = &self.usage;
        let heads = [
            u.group.label().to_owned(),
            "Tokens".to_owned(),
            "Cost".to_owned(),
            "Running".to_owned(),
            "Waiting".to_owned(),
            "Sessions".to_owned(),
            "Stage runs".to_owned(),
            format!("Share of {}", u.measure.name().to_lowercase()),
        ];
        let left = |i: usize| i == 0 || i == 7;
        table(
            t,
            heads
                .into_iter()
                .enumerate()
                .map(|(i, h)| (BREAKDOWN_COLS[i], left(i), h)),
        )
        .child(self.usage_rows(page.rows.len(), BREAKDOWN_ROWS, cx, Self::usage_row))
    }

    fn usage_history(&self, t: &Arc<Theme>, page: &Page, cx: &mut Context<Self>) -> Div {
        let heads = [
            "Started", "Stage", "Task", "Agent", "Model", "Took", "Tokens", "Cost", "Result",
        ];
        let left = |i: usize| !(5..8).contains(&i);
        let head = table(
            t,
            heads
                .into_iter()
                .enumerate()
                .map(|(i, h)| (HISTORY_COLS[i], left(i), h.to_owned())),
        );
        if page.history.is_empty() {
            return head.child(
                div()
                    .py(px(24.0))
                    .text_center()
                    .text_size(px(12.5))
                    .text_color(hsla(t.c.fg3))
                    .child("No workflow stage ran in this range."),
            );
        }
        head.child(self.usage_rows(page.history.len(), HISTORY_ROWS, cx, Self::usage_run))
    }

    /// The `n` rows of the list on show, `most` at a time.
    fn usage_rows(
        &self,
        n: usize,
        most: usize,
        cx: &mut Context<Self>,
        row: fn(&Self, usize, &mut Context<Self>) -> Option<AnyElement>,
    ) -> impl IntoElement {
        #[allow(clippy::cast_precision_loss)]
        let tall = n.min(most) as f32 * ROW_H;
        uniform_list(
            "usage-rows",
            n,
            cx.processor(move |app: &mut Self, range: Rows<usize>, _, cx| {
                range.filter_map(|i| row(app, i, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.usage.rows_scroll)
        .h(px(tall))
    }

    /// The box of the list's `i`th row, which a click selects and a double click opens.
    fn usage_line(&self, i: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = &self.theme;
        let on = i == self.usage.selected.min(self.usage.len().saturating_sub(1));
        div()
            .id(("usage-row", i))
            .debug_selector(move || format!("usage-row-{i}"))
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .rounded(px(t.radii.control))
            .border_1()
            .cursor_pointer()
            .text_size(px(12.0))
            .map(|d| {
                if on {
                    d.bg(hsla(t.c.accent_soft))
                        .border_color(hsla(t.c.accent_ring))
                } else {
                    d.border_color(gpui::transparent_black())
                        .hover(|d| d.bg(hsla(t.c.hover)))
                }
            })
            .on_click(cx.listener(move |app, e: &ClickEvent, _, cx| {
                app.usage.selected = i;
                if e.click_count() > 1 {
                    app.usage_open(cx);
                }
                cx.notify();
            }))
    }

    fn usage_row(&self, i: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = &self.theme;
        let c = &t.c;
        let u = &self.usage;
        let page = &u.page;
        let row: &Row = page.rows.get(i)?;
        let s = &row.sum;
        let name = div()
            .min_w_0()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .when(
                matches!(u.group, Group::Task | Group::Model | Group::Cli) && known(&row.key.name),
                |d| d.font(t.fonts.mono.clone()),
            )
            .child(row.key.name.clone());
        let name = match u.group {
            Group::Task if row.key.name != PROJECT_WORK => self
                .link(format!("usage-task-{i}"), Ref::Task(row.key.name.clone()))
                .child(name)
                .into_any_element(),
            Group::Agent => self.agent_link(format!("usage-agent-{i}"), &row.key.name, None, name),
            _ => name.into_any_element(),
        };
        let longest = page.rows.iter().map(|r| r.sum.time.waiting_ms).max();
        let waited = s.time.waiting_ms > 0 && longest == Some(s.time.waiting_ms);
        let share = percent(u.measure.of(s), u.measure.of(&page.total));
        let numbers = [
            (s.tokens(), c.fg2),
            (s.cost(), c.fg2),
            (model::duration(s.time.running_ms), c.fg2),
            (
                model::duration(s.time.waiting_ms),
                if waited { c.orange } else { c.fg2 },
            ),
            (row.sessions.to_string(), c.fg2),
            (s.runs.to_string(), c.fg2),
        ];
        Some(
            self.usage_line(i, cx)
                .child(
                    cell(BREAKDOWN_COLS[0])
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when(u.group == Group::Agent, |d| {
                            d.child(self.agent_avatar(&row.key.name, 20.0))
                        })
                        .child(name)
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(hsla(c.fg3))
                                .child(row.sub.clone()),
                        ),
                )
                .children(numbers.into_iter().enumerate().map(|(at, (text, ink))| {
                    let ink = if known(&text) { ink } else { c.fg3 };
                    cell(BREAKDOWN_COLS[at + 1])
                        .font(t.fonts.mono.clone())
                        .text_right()
                        .whitespace_nowrap()
                        .text_color(hsla(ink))
                        .child(text)
                }))
                .child(
                    cell(BREAKDOWN_COLS[7])
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            meter(
                                t,
                                part(u.measure.of(s), u.measure.of(&page.total)),
                                hsla(c.blue),
                                6.0,
                            )
                            .flex_1(),
                        )
                        .child(
                            mono(t)
                                .w(px(34.0))
                                .flex_none()
                                .text_size(px(11.0))
                                .text_right()
                                .text_color(hsla(c.fg3))
                                .child(format!("{share}%")),
                        ),
                )
                .into_any_element(),
        )
    }

    fn usage_run(&self, i: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = &self.theme;
        let c = &t.c;
        let u = &self.usage;
        let Some(Ok(report)) = &u.report else {
            return None;
        };
        let r: &StageRun = report.runs.get(*u.page.history.get(i)?)?;
        let took = r.finished_at.unwrap_or_else(|| u.now()) - r.started_at;
        let (label, glyph, ink) = result(t, &r.status);
        let agent = r.agent.as_deref();
        let text = |i: usize, s: String, ink: Rgba| {
            let ink = if known(&s) { ink } else { c.fg3 };
            cell(HISTORY_COLS[i])
                .font(t.fonts.mono.clone())
                .truncate()
                .when((5..8).contains(&i), |d| d.text_right())
                .text_color(hsla(ink))
                .child(s)
        };
        Some(
            self.usage_line(i, cx)
                .child(text(0, started(r.started_at, &u.tz()), c.fg3))
                .child(
                    cell(HISTORY_COLS[1])
                        .flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::MEDIUM)
                                .child(r.stage.clone()),
                        )
                        .when(r.attempt > 1, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_color(hsla(c.fg3))
                                    .child(format!("try {}", r.attempt)),
                            )
                        }),
                )
                .child(
                    cell(HISTORY_COLS[2])
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            self.link(format!("usage-run-task-{i}"), Ref::Task(r.task.clone()))
                                .flex_none()
                                .font(t.fonts.mono.clone())
                                .child(r.task.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(hsla(
                                    self.usage_ws_color(&r.project, &r.workspace)
                                        .unwrap_or(c.fg3),
                                ))
                                .child(r.workspace.clone()),
                        ),
                )
                .child(
                    cell(HISTORY_COLS[3])
                        .flex()
                        .items_center()
                        .gap(px(7.0))
                        .children(agent.map(|a| self.agent_avatar(a, 20.0)))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(agent.unwrap_or("—").to_owned()),
                        ),
                )
                .child(text(
                    4,
                    r.model.clone().unwrap_or_else(|| "—".to_owned()),
                    c.fg2,
                ))
                .child(text(5, model::duration(took.max(0)), c.fg2))
                .child(text(6, page::tokens_text(&r.spend), c.fg2))
                .child(text(7, page::cost_text(&r.spend), c.fg2))
                .child(
                    cell(HISTORY_COLS[8]).flex().child(
                        StatusBadge::new(t, r.status.clone())
                            .label(label)
                            .mark(glyph, ink),
                    ),
                )
                .into_any_element(),
        )
    }

    /// The colour of the workspace `name` of the project `project`.
    fn usage_ws_color(&self, project: &str, name: &str) -> Option<Rgba> {
        let id = &self.store.projects.iter().find(|p| p.name == project)?.id;
        let is = |w: &serde_json::Value, k: &str, v: &str| w.get(k).is_some_and(|x| x == v);
        let w = self
            .store
            .setup
            .as_deref()?
            .workspaces
            .iter()
            .find(|w| is(w, "name", name) && is(w, "project_id", id))?;
        Some(ws_color(&self.theme, w.get("color")?.as_str()?))
    }
}

/// A cell `of` its table's width.
fn cell(of: f32) -> Div {
    div().w(relative(of)).flex_none().min_w_0().px(px(10.0))
}

/// A table's head: each column's width, whether it reads from the left, and its name.
fn table(t: &Theme, heads: impl Iterator<Item = (f32, bool, String)>) -> Div {
    div().flex().flex_col().child(
        div()
            .flex()
            .py(px(6.0))
            .mb(px(2.0))
            // As far in as the rows, which have an edge.
            .px(px(1.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .text_size(px(11.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(hsla(t.c.fg3))
            .children(heads.map(|(w, left, name)| {
                cell(w)
                    .whitespace_nowrap()
                    .when(!left, |d| d.text_right())
                    .child(name)
            })),
    )
}

fn usage_kinds(t: &Arc<Theme>, page: &Page, key: String, cx: &mut Context<TakoApp>) -> Div {
    let c = &t.c;
    let s = &page.total.spend;
    let kinds = page::kinds(s);
    let priced = s.cost.total() > 0;
    let color = |i: usize| wash(c.blue, [1.0, 0.74, 0.50, 0.28][i]);
    let bar = kinds
        .iter()
        .enumerate()
        .filter(|(_, (_, _, cost))| *cost > 0)
        .map(|(i, (_, _, cost))| {
            div()
                .h_full()
                .min_w(px(1.0))
                .flex_basis(relative(part(*cost, s.cost.total())))
                .flex_shrink(1.0)
                .bg(color(i))
        });
    let line = |name: AnyElement, tokens: String, cost: String, head: bool| {
        let number = |text: String, ink: Rgba| {
            div()
                .w(px(72.0))
                .flex_none()
                .text_right()
                .map(|d| {
                    if head {
                        d.text_color(hsla(c.fg3))
                    } else {
                        d.font(t.fonts.mono.clone())
                            .text_size(px(12.0))
                            .text_color(hsla(ink))
                    }
                })
                .child(text)
        };
        div()
            .flex()
            .items_center()
            .text_size(px(if head { 11.5 } else { 12.5 }))
            .line_height(px(18.0))
            .child(div().flex_1().min_w_0().child(name))
            .child(number(tokens, c.fg2))
            .child(number(cost, c.fg))
    };
    let head = line(
        div()
            .text_color(hsla(c.fg3))
            .child("Kind")
            .into_any_element(),
        "Tokens".into(),
        "Cost".into(),
        true,
    );
    let rows = kinds.iter().enumerate().map(|(i, (name, tokens, cost))| {
        let name = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(div().size(px(9.0)).rounded(px(2.0)).bg(color(i)))
            .child(*name);
        let cost = if priced {
            model::dollars(*cost)
        } else {
            "—".into()
        };
        line(name.into_any_element(), model::tokens(*tokens), cost, false)
    });
    card(t)
        .px(px(14.0))
        .py(px(12.0))
        .gap(px(9.0))
        .child(
            div()
                .flex()
                .items_center()
                .child(title(t, path::MONEY, "What the cost pays for").flex_1())
                .child(
                    div()
                        .id("usage-prices-open")
                        .debug_selector(|| "usage-prices-open".into())
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(6.0))
                        .my(px(-4.0))
                        .mr(px(-6.0))
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(|s| s.bg(hsla(c.hover)))
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.accent_fg))
                        .on_click(cx.listener(|app, _, _, cx| app.usage_prices(cx)))
                        .child("Prices")
                        .child(Kbd::new(t, key)),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(2.0))
                .h(px(10.0))
                .rounded(px(5.0))
                .overflow_hidden()
                .bg(hsla(c.raised2))
                .children(bar),
        )
        .child(head)
        .children(rows)
        .child(
            div()
                .mt_auto()
                .pt(px(10.0))
                .border_t_1()
                .border_color(hsla(c.line))
                .text_size(px(11.5))
                .line_height(px(16.0))
                .text_color(hsla(c.fg3))
                .child(page::price_note(page)),
        )
}

fn usage_insights(t: &Arc<Theme>, insights: &[Insight]) -> Div {
    let c = &t.c;
    let last = insights.len().saturating_sub(1);
    let rows = insights.iter().enumerate().map(|(i, x)| {
        let (glyph, ink) = match x.about {
            About::Cost => (path::MONEY, c.blue),
            About::Wait => (path::TIMER, c.orange),
            About::Repeats => (path::REFRESH, c.violet),
            About::Nothing => (path::INFO, c.gray),
        };
        div()
            .flex()
            .gap(px(10.0))
            .py(px(9.0))
            .when(i != last, |d| d.border_b_1().border_color(hsla(c.line)))
            .child(
                div()
                    .size(px(26.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(7.0))
                    .bg(wash(ink, 0.15))
                    .child(Icon::new(glyph, ink).size(14.0)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .line_height(px(18.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(x.head.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg3))
                            .child(x.sub.clone()),
                    ),
            )
    });
    card(t)
        .px(px(14.0))
        .py(px(12.0))
        .gap(px(4.0))
        .child(title(t, path::BULB, "Worth knowing"))
        .children(rows)
}
