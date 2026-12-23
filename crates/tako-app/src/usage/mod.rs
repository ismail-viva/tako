//! Usage (step 7.14): tokens and agent working time over a date range, by task, agent, project
//! and CLI. It reads takod's `usage.report` (transcript token totals and session status time,
//! split into buckets), re-read after every event while the screen shows; the groupings, the
//! drill-in filter and the sums are worked out here.
//!
//! Keys: 1 and 2 pick Tokens or Working time, r and R the next or previous range, b the next
//! grouping, j/k or ↓/↑ move, Enter drills into the selected row, x (or Escape) clears that
//! filter, e exports the breakdown as CSV.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, Rgba,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px,
    relative,
};
use jiff::tz::TimeZone;
use tako_proto::usage::{Report, ReportParams, Totals};

use self::model::{Filter, Group, Range, Row, Tab};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::Button;
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::segmented::Segmented;
use crate::components::{hsla, wash};
use crate::connection::Request;
use crate::keys::{list_step, plain_key};
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// The breakdown's number columns and share column, after the design.
const NUM_W: f32 = 78.0;
const SHARE_W: f32 = 170.0;
const SIDE_W: f32 = 300.0;

/// The Usage screen's state.
#[derive(Debug, Default)]
pub(crate) struct UsageState {
    /// Tokens or working time.
    pub(crate) tab: Tab,
    /// The date range.
    pub(crate) range: Range,
    /// What the breakdown groups by.
    pub(crate) group: Group,
    /// The drill-in filter, if any.
    pub(crate) filter: Option<Filter>,
    /// The selected breakdown row, by place.
    pub(crate) selected: usize,
    /// takod's last answer for [`Self::asked`].
    pub(crate) report: Option<Result<Report, String>>,
    /// The params last sent, while the screen shows.
    pub(crate) asked: Option<ReportParams>,
    /// Each bucket's label, for [`Self::asked`].
    pub(crate) labels: Vec<String>,
    /// The clock, in tests; the system clock otherwise.
    pub(crate) clock: Option<i64>,
    /// Where e writes the CSV, in tests; Downloads (or home) otherwise.
    pub(crate) export_dir: Option<PathBuf>,
    weak: Option<WeakEntity<TakoApp>>,
    scroll: ScrollHandle,
}

/// The palette rows, CLIs and agents take their dots from.
fn palette(t: &Theme) -> [Rgba; 6] {
    [
        t.c.blue, t.c.violet, t.c.green, t.c.orange, t.c.yellow, t.c.red,
    ]
}

/// The chart's colours: tokens in one, time as running, waiting and idle.
fn time_colors(t: &Theme) -> [gpui::Hsla; 3] {
    [hsla(t.c.blue), hsla(t.c.orange), wash(t.c.fg3, 0.55)]
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl TakoApp {
    /// Whether Usage is what shows.
    pub(crate) fn on_usage(&self) -> bool {
        self.shell.destination == Destination::Usage && !self.on_detail() && !self.on_watch()
    }

    /// Starts or stops reading the report as Usage comes and goes (called after every move).
    pub(crate) fn usage_sync(&mut self) {
        let wanted = self.shell.destination == Destination::Usage;
        if wanted && self.usage.asked.is_none() {
            self.usage_ask();
        } else if !wanted && self.usage.asked.is_some() {
            self.usage.asked = None;
            if let Some(c) = &self.control {
                c.send(Request::Usage(None));
            }
        }
    }

    fn usage_ask(&mut self) {
        let now = self.usage.clock.unwrap_or_else(now_ms);
        let tz = if self.usage.clock.is_some() {
            TimeZone::UTC
        } else {
            TimeZone::system()
        };
        let (params, labels) = self.usage.range.window(now, &tz);
        // Until the connection is up nothing is asked; the next draw asks again.
        let sent = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Usage(Some(params))));
        self.usage.labels = labels;
        self.usage.asked = sent.then_some(params);
    }

    /// takod's answer for `params`; a stale one (the range changed since) is dropped.
    pub(crate) fn usage_result(
        &mut self,
        params: &ReportParams,
        result: Result<Report, String>,
        cx: &mut Context<Self>,
    ) {
        if self.usage.asked.as_ref() != Some(params) {
            return;
        }
        self.usage.report = Some(result);
        cx.notify();
    }

    /// The breakdown rows on show.
    pub(crate) fn usage_rows(&self) -> Vec<Row> {
        let u = &self.usage;
        match &u.report {
            Some(Ok(r)) => model::rows(r, u.filter.as_ref(), u.group, u.tab),
            _ => Vec::new(),
        }
    }

    fn usage_range(&mut self, range: Range, cx: &mut Context<Self>) {
        self.usage.range = range;
        self.usage.report = None;
        self.usage_ask();
        cx.notify();
    }

    fn usage_group(&mut self, group: Group, cx: &mut Context<Self>) {
        self.usage.group = group;
        self.usage.selected = 0;
        cx.notify();
    }

    fn usage_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let n = self.usage_rows().len();
        if n == 0 {
            return;
        }
        let to = crate::keys::wrap(self.usage.selected, by, n);
        self.usage.selected = to;
        self.usage.scroll.scroll_to_item(to);
        cx.notify();
    }

    /// Enter: only the selected row's sessions, grouped the next way.
    pub(crate) fn usage_drill(&mut self, cx: &mut Context<Self>) {
        let rows = self.usage_rows();
        let Some(row) = rows.get(self.usage.selected.min(rows.len().saturating_sub(1))) else {
            return;
        };
        let group = self.usage.group;
        self.usage.filter = Some(Filter {
            group,
            key: row.key.clone(),
        });
        self.usage.group = group.drill();
        self.usage.selected = 0;
        cx.notify();
    }

    fn usage_clear(&mut self, cx: &mut Context<Self>) {
        self.usage.filter = None;
        self.usage.selected = 0;
        cx.notify();
    }

    /// e: the breakdown as CSV, to Downloads (or home).
    pub(crate) fn usage_export(&mut self, cx: &mut Context<Self>) {
        let rows = self.usage_rows();
        if rows.is_empty() {
            self.toast("Nothing to export in this range".into(), cx);
            return;
        }
        let dir = self
            .usage
            .export_dir
            .clone()
            .or_else(dirs::download_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let path = dir.join("tako-usage.csv");
        match std::fs::write(&path, model::csv(self.usage.group, &rows)) {
            Ok(()) => self.toast(format!("Exported usage as CSV to {}", path.display()), cx),
            Err(e) => self.toast_error(format!("Couldn't write {}: {e}", path.display()), cx),
        }
    }

    /// A key on Usage; true when it was used.
    pub(crate) fn usage_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        if let Some(by) = list_step(ks) {
            self.usage_move(by, cx);
            return true;
        }
        let shift = ks.modifiers.shift;
        match key.as_str() {
            "1" => {
                self.usage.tab = Tab::Tokens;
                cx.notify();
            }
            "2" => {
                self.usage.tab = Tab::Time;
                cx.notify();
            }
            "R" => self.usage_range(self.usage.range.step(-1), cx),
            "r" => self.usage_range(self.usage.range.step(if shift { -1 } else { 1 }), cx),
            "b" => self.usage_group(next_group(self.usage.group), cx),
            "enter" => self.usage_drill(cx),
            "x" => self.usage_clear(cx),
            "escape" if self.usage.filter.is_some() => self.usage_clear(cx),
            "e" => self.usage_export(cx),
            _ => return false,
        }
        true
    }

    /// The Usage screen.
    pub(crate) fn usage_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.usage_sync();
        if self.usage.weak.is_none() {
            self.usage.weak = Some(cx.entity().downgrade());
        }
        let t = Arc::clone(&self.theme);
        let bar = self.usage_bar(&t, cx);
        let body = match &self.usage.report {
            None => StateView::loading(&t, "Reading usage…").into_any_element(),
            Some(Err(e)) => StateView::error(&t, "Can't read usage", e.clone()).into_any_element(),
            Some(Ok(r)) if r.sessions.is_empty() => StateView::empty(
                &t,
                "No usage in this range",
                "Tokens and agent time show here once agents work. Press r for a longer range.",
            )
            .into_any_element(),
            Some(Ok(r)) => {
                let report = r.clone();
                self.usage_body(&t, &report, cx)
            }
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(bar)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn usage_bar(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> AnyElement {
        let u = &self.usage;
        let weak = u.weak.clone();
        let tabs = Segmented::new(
            t,
            "usage-tabs",
            ["Tokens", "Working time"],
            usize::from(u.tab == Tab::Time),
        )
        .on_select(move |i, _, cx| {
            if let Some(this) = &weak {
                let _gone = this.update(cx, |app, cx| {
                    app.usage.tab = if i == 1 { Tab::Time } else { Tab::Tokens };
                    cx.notify();
                });
            }
        });
        let ranges = Range::ALL.iter().fold(
            div().flex().flex_row().items_center().gap(px(5.0)),
            |d, r| {
                let r = *r;
                d.child(
                    chip(
                        t,
                        SharedString::from(format!("usage-range-{}", r.label())),
                        r.label(),
                        u.range == r,
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.usage_range(r, cx))),
                )
            },
        );
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px(px(20.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(tabs)
            .child(Kbd::new(t, "1 2"))
            .child(div().h(px(18.0)).w(px(1.0)).bg(hsla(t.c.line)))
            .child(ranges)
            .child(Kbd::new(t, "r"))
            .child(div().flex_1())
            .when_some(u.filter.as_ref(), |d, f| {
                d.child(
                    chip(t, "usage-filter".into(), &format!("{}  ✕", f.label()), true)
                        .on_click(cx.listener(|app, _, _, cx| app.usage_clear(cx))),
                )
            })
            .child(
                Button::new(t, "usage-export", "Export")
                    .shortcut("e")
                    .on_click(cx.listener(|app, _, _, cx| app.usage_export(cx))),
            )
            .into_any_element()
    }

    fn usage_body(&self, t: &Arc<Theme>, report: &Report, cx: &mut Context<Self>) -> AnyElement {
        let u = &self.usage;
        let filter = u.filter.as_ref();
        let (sum, sessions) = model::total(report, filter);
        let rows = model::rows(report, filter, u.group, u.tab);
        let series = model::series(report, filter, u.labels.len());
        let stats = stats(t, u, &sum, sessions, &rows, &series);
        div()
            .id("usage-scroll")
            .size_full()
            .overflow_y_scroll()
            .px(px(20.0))
            .pt(px(16.0))
            .pb(px(22.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(stats)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(14.0))
                    .child(chart(t, u, &series))
                    .child(side(t, u.tab, report, filter, &sum, sessions)),
            )
            .child(self.usage_breakdown(t, &rows, &sum, cx))
            .child(div().text_size(px(11.5)).text_color(hsla(t.c.fg3)).child(
                "Tokens come from each agent CLI's transcript. Working time comes from \
                         session status changes: running, waiting for you (an approval) and idle.",
            ))
            .into_any_element()
    }

    fn usage_breakdown(
        &self,
        t: &Arc<Theme>,
        rows: &[Row],
        sum: &Totals,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let u = &self.usage;
        let weak = u.weak.clone();
        let groups = Segmented::new(
            t,
            "usage-groups",
            Group::ALL.map(Group::label),
            Group::ALL.iter().position(|g| *g == u.group).unwrap_or(0),
        )
        .on_select(move |i, _, cx| {
            if let Some(this) = &weak {
                let _gone = this.update(cx, |app, cx| {
                    app.usage_group(Group::ALL[i.min(Group::ALL.len() - 1)], cx);
                });
            }
        });
        let heads = match u.tab {
            Tab::Tokens => ["Tokens", "Entries", "Sessions", "Per session"],
            Tab::Time => ["Running", "Waiting", "Idle", "Sessions"],
        };
        let head = heads
            .iter()
            .fold(
                cells()
                    .py(px(6.0))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg3))
                    .child(div().flex_1().min_w_0().child(u.group.label())),
                |d, h| d.child(div().w(px(NUM_W)).flex_none().text_right().child(*h)),
            )
            .child(div().w(px(SHARE_W)).flex_none().child("Share"));
        let whole = model::measure(sum, u.tab);
        let selected = u.selected.min(rows.len().saturating_sub(1));
        let list = rows.iter().enumerate().fold(
            div()
                .id("usage-rows")
                .flex()
                .flex_col()
                .track_scroll(&u.scroll),
            |d, (i, row)| {
                let name = div().child(row.key.clone());
                let name = match u.group {
                    Group::Task if row.key != model::PROJECT_WORK => self
                        .link(format!("usage-task-{i}"), Ref::Task(row.key.clone()))
                        .child(name)
                        .into_any_element(),
                    Group::Agent => {
                        self.agent_link(format!("usage-agent-{i}"), &row.key, None, name)
                    }
                    _ => name.into_any_element(),
                };
                d.child(
                    breakdown_row(t, u.tab, i, row, name, whole, i == selected).on_click(
                        cx.listener(move |app, e: &gpui::ClickEvent, _, cx| {
                            app.usage.selected = i;
                            cx.notify();
                            if e.click_count() > 1 {
                                app.usage_drill(cx);
                            }
                        }),
                    ),
                )
            },
        );
        div()
            .flex()
            .flex_col()
            .pt(px(10.0))
            .px(px(6.0))
            .pb(px(6.0))
            .rounded(px(t.radii.window))
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(8.0))
                    .pb(px(8.0))
                    .child(card_title(t, path::LAYERS, "Breakdown"))
                    .child(groups)
                    .child(Kbd::new(t, "b"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(t.c.fg3))
                            .child("j k to move · ⏎ or double-click to drill in · x to clear"),
                    ),
            )
            .child(head)
            .child(list)
            .into_any_element()
    }
}

fn next_group(g: Group) -> Group {
    let at = Group::ALL.iter().position(|x| *x == g).unwrap_or(0);
    Group::ALL[(at + 1) % Group::ALL.len()]
}

fn cells() -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
}

fn card(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

/// The design's `.ctitle`: a 14px icon in the meta colour, then the title.
fn card_title(t: &Theme, glyph: Glyph, s: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(Icon::new(glyph, t.c.fg3).size(14.0))
        .text_size(px(t.sizes.small))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(t.c.fg2))
        .child(s.into())
}

fn chip(t: &Theme, id: SharedString, label: &str, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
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
                    .font_weight(FontWeight::MEDIUM)
            } else {
                d.bg(hsla(t.c.raised2))
                    .border_color(hsla(t.c.line))
                    .text_color(hsla(t.c.fg2))
                    .hover(|d| d.bg(hsla(t.c.hover)))
            }
        })
        .child(label.to_owned())
}

/// A value in the tab's unit.
fn fmt(tab: Tab, v: i64) -> String {
    match tab {
        Tab::Tokens => model::tokens(v),
        Tab::Time => model::duration(v),
    }
}

const HOUR: i64 = 3_600_000;

/// An axis tick: whole hours read `20h`, the rest as [`fmt`].
fn axis(tab: Tab, v: i64) -> String {
    if v == 0 {
        "0".to_owned()
    } else if tab == Tab::Time && v >= HOUR && v % HOUR == 0 {
        format!("{}h", v / HOUR)
    } else {
        fmt(tab, v)
    }
}

fn stat(t: &Theme, label: &str, value: String, note: String, warn: bool) -> AnyElement {
    card(t)
        .flex_1()
        .min_w_0()
        .px(px(14.0))
        .py(px(12.0))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg3))
                .child(label.to_owned()),
        )
        .child(
            div()
                .mt(px(4.0))
                .text_size(px(22.0))
                .font_weight(FontWeight(650.0))
                .text_color(hsla(t.c.fg))
                .truncate()
                .child(value),
        )
        .child(
            div()
                .mt(px(2.0))
                .text_size(px(11.5))
                .text_color(hsla(if warn { t.c.orange } else { t.c.fg3 }))
                .truncate()
                .child(note),
        )
        .into_any_element()
}

fn stats(
    t: &Theme,
    u: &UsageState,
    sum: &Totals,
    sessions: usize,
    rows: &[Row],
    series: &[Totals],
) -> AnyElement {
    let whole = model::measure(sum, u.tab);
    // With nothing measured there is no "most": the first row would show as the top, with 0%.
    let top = rows.first().filter(|r| r.measure(u.tab) > 0).map_or_else(
        || ("—".to_owned(), String::new()),
        |r| {
            let v = r.measure(u.tab);
            (
                r.key.clone(),
                format!("{} · {}% of all", fmt(u.tab, v), model::percent(v, whole)),
            )
        },
    );
    let n = |k: usize, one: &str, many: &str| format!("{k} {}", if k == 1 { one } else { many });
    let cards = match u.tab {
        Tab::Tokens => {
            let busiest = series
                .iter()
                .enumerate()
                .max_by_key(|(i, s)| (s.tokens, std::cmp::Reverse(*i)))
                .filter(|(_, s)| s.tokens > 0);
            let per = i64::try_from(sessions).unwrap_or(1).max(1);
            [
                stat(
                    t,
                    "Tokens",
                    model::tokens(sum.tokens),
                    n(
                        usize::try_from(sum.entries).unwrap_or(0),
                        "transcript entry",
                        "transcript entries",
                    ),
                    false,
                ),
                stat(
                    t,
                    "Per session",
                    model::tokens(sum.tokens / per),
                    n(sessions, "session", "sessions"),
                    false,
                ),
                stat(
                    t,
                    "Busiest",
                    busiest.map_or_else(|| "—".to_owned(), |(_, s)| model::tokens(s.tokens)),
                    busiest
                        .and_then(|(i, _)| u.labels.get(i).cloned())
                        .unwrap_or_default(),
                    false,
                ),
                stat(t, "Most tokens", top.0, top.1, false),
            ]
        }
        Tab::Time => {
            let busy = sum.running_ms + sum.waiting_ms;
            [
                stat(
                    t,
                    "Agent time running",
                    model::duration(sum.running_ms),
                    n(sessions, "session", "sessions"),
                    false,
                ),
                stat(
                    t,
                    "Waiting for you",
                    model::duration(sum.waiting_ms),
                    format!("{}% of busy time", model::percent(sum.waiting_ms, busy)),
                    sum.waiting_ms > 0,
                ),
                stat(
                    t,
                    "Idle",
                    model::duration(sum.idle_ms),
                    "Sessions open, nothing to do".to_owned(),
                    false,
                ),
                stat(t, "Most agent time", top.0, top.1, false),
            ]
        }
    };
    div()
        .flex()
        .flex_row()
        .gap(px(12.0))
        .children(cards)
        .into_any_element()
}

/// The stacked parts of one bucket, bottom first, with their colours.
fn parts(t: &Theme, tab: Tab, s: &Totals) -> Vec<(i64, gpui::Hsla)> {
    match tab {
        Tab::Tokens => vec![(s.tokens, hsla(t.c.blue))],
        Tab::Time => {
            let c = time_colors(t);
            vec![
                (s.running_ms, c[0]),
                (s.waiting_ms, c[1]),
                (s.idle_ms, c[2]),
            ]
        }
    }
}

fn legend(t: &Theme, label: &str, c: gpui::Hsla) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .text_color(hsla(t.c.fg2))
        .child(div().size(px(9.0)).rounded(px(2.0)).bg(c))
        .child(label.to_owned())
}

fn chart(t: &Theme, u: &UsageState, series: &[Totals]) -> AnyElement {
    let max = series
        .iter()
        .map(|s| model::measure(s, u.tab))
        .max()
        .unwrap_or(0);
    // Thirds that read as round numbers.
    let unit = match u.tab {
        Tab::Tokens => 1,
        Tab::Time if max > 3 * HOUR => HOUR,
        Tab::Time => 60_000,
    };
    let step = model::nice_max((max + 3 * unit - 1) / (3 * unit)).max(1) * unit;
    let top = step * 3;
    let legends = match u.tab {
        Tab::Tokens => div().child(legend(t, "Tokens", hsla(t.c.blue))),
        Tab::Time => {
            let c = time_colors(t);
            div()
                .flex()
                .flex_row()
                .gap(px(12.0))
                .child(legend(t, "Running", c[0]))
                .child(legend(t, "Waiting for you", c[1]))
                .child(legend(t, "Idle", c[2]))
        }
    };
    let title = format!(
        "{} · {}",
        match u.tab {
            Tab::Tokens => "Tokens",
            Tab::Time => "Agent time",
        },
        u.range.words().to_lowercase()
    );
    let ticks = (0..4).rev().fold(
        div()
            .w(px(40.0))
            .flex_none()
            .flex()
            .flex_col()
            .justify_between()
            .pb(px(18.0))
            .text_size(px(10.5))
            .text_color(hsla(t.c.fg3)),
        |d, i| {
            d.child(
                div()
                    .text_right()
                    .whitespace_nowrap()
                    .child(axis(u.tab, step * i)),
            )
        },
    );
    let gap = if series.len() > 20 { 2.0 } else { 4.0 };
    let bars = series.iter().enumerate().fold(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .gap(px(gap))
            .pl(px(6.0))
            .border_l_1()
            .border_color(hsla(t.c.line)),
        |d, (i, s)| {
            let segs = parts(t, u.tab, s);
            let n = segs.iter().filter(|(v, _)| *v > 0).count();
            let mut seen = 0;
            let column = segs.into_iter().rev().fold(
                div().flex_1().flex().flex_col().justify_end(),
                |col, (v, c)| {
                    if v <= 0 {
                        return col;
                    }
                    seen += 1;
                    #[allow(clippy::cast_precision_loss)]
                    let h = (v as f32 / top as f32).clamp(0.0, 1.0);
                    col.child(
                        div()
                            .w_full()
                            .h(relative(h))
                            .min_h(px(1.0))
                            .bg(c)
                            .when(seen == 1, |d| d.rounded_t(px(3.0)))
                            .when(n == 1 && seen == 1, |d| d.rounded_t(px(3.0))),
                    )
                },
            );
            let label = u.labels.get(i).cloned().unwrap_or_default();
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(column)
                    .child(
                        div()
                            .h(px(18.0))
                            .pt(px(4.0))
                            .text_size(px(10.5))
                            .text_color(hsla(t.c.fg3))
                            .text_center()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(label),
                    ),
            )
        },
    );
    card(t)
        .flex_1()
        .min_w_0()
        .px(px(14.0))
        .pt(px(12.0))
        .pb(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .child(card_title(t, path::CHART, title))
                .child(div().flex_1())
                .child(legends),
        )
        .child(
            div()
                .mt(px(10.0))
                .flex_1()
                .min_h(px(190.0))
                .flex()
                .flex_row()
                .gap(px(10.0))
                .child(ticks)
                .child(bars),
        )
        .into_any_element()
}

struct SideLine {
    label: String,
    value: String,
    pct: f32,
    color: gpui::Hsla,
}

fn side(
    t: &Theme,
    tab: Tab,
    report: &Report,
    filter: Option<&Filter>,
    sum: &Totals,
    sessions: usize,
) -> AnyElement {
    let colors = palette(t);
    let (title, lines, foot_label, foot_value, foot_pct, foot_note) = match tab {
        Tab::Tokens => {
            let by = model::rows(report, filter, Group::Cli, Tab::Tokens);
            let lines: Vec<SideLine> = by
                .iter()
                .take(6)
                .enumerate()
                .map(|(i, r)| SideLine {
                    label: r.key.clone(),
                    value: model::tokens(r.totals.tokens),
                    pct: share(r.totals.tokens, sum.tokens),
                    color: hsla(colors[i % colors.len()]),
                })
                .collect();
            let with = model::kept(report, filter)
                .filter(|s| s.totals.tokens > 0)
                .count();
            (
                "Tokens by CLI",
                lines,
                "Sessions with tokens",
                format!("{with} of {sessions}"),
                share(
                    i64::try_from(with).unwrap_or(0),
                    i64::try_from(sessions).unwrap_or(0),
                ),
                "A CLI that writes no transcript still counts toward working time.",
            )
        }
        Tab::Time => {
            let mut by = model::rows(report, filter, Group::Agent, Tab::Time);
            by.sort_by(|a, b| {
                b.totals
                    .running_ms
                    .cmp(&a.totals.running_ms)
                    .then(a.key.cmp(&b.key))
            });
            let lines: Vec<SideLine> = by
                .iter()
                .take(6)
                .enumerate()
                .map(|(i, r)| SideLine {
                    label: format!(
                        "{} · {} waiting",
                        r.key,
                        model::duration(r.totals.waiting_ms)
                    ),
                    value: model::duration(r.totals.running_ms),
                    pct: share(r.totals.running_ms, sum.running_ms),
                    color: hsla(colors[i % colors.len()]),
                })
                .collect();
            let busy = sum.running_ms + sum.waiting_ms;
            (
                "Where agent time went",
                lines,
                "Waiting share",
                format!("{}%", model::percent(sum.waiting_ms, busy)),
                share(sum.waiting_ms, busy),
                "Answering sooner is the quickest way to shorten tasks.",
            )
        }
    };
    let list = lines
        .into_iter()
        .fold(div().flex().flex_col().gap(px(10.0)), |d, l| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(12.5))
                            .child(div().size(px(8.0)).flex_none().rounded_full().bg(l.color))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(hsla(t.c.fg))
                                    .child(l.label),
                            )
                            .child(
                                div()
                                    .font(t.fonts.mono.clone())
                                    .text_size(px(12.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(l.value),
                            ),
                    )
                    .child(meter(t, l.pct, l.color, 5.0).ml(px(16.0)).mt(px(5.0))),
            )
        });
    card(t)
        .w(px(SIDE_W))
        .flex_none()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(12.0))
        .child(card_title(
            t,
            match tab {
                Tab::Tokens => path::MODEL,
                Tab::Time => path::CLOCK,
            },
            title,
        ))
        .child(list)
        .child(
            div()
                .mt_auto()
                .pt(px(10.0))
                .border_t_1()
                .border_color(hsla(t.c.line))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .text_size(px(12.0))
                        .child(
                            div()
                                .flex_1()
                                .text_color(hsla(t.c.fg3))
                                .font_weight(FontWeight::MEDIUM)
                                .child(foot_label),
                        )
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_color(hsla(t.c.fg))
                                .child(foot_value),
                        ),
                )
                .child(meter(t, foot_pct, hsla(t.c.accent), 6.0).mt(px(6.0)))
                .child(
                    div()
                        .mt(px(6.0))
                        .text_size(px(11.0))
                        .text_color(hsla(t.c.fg3))
                        .child(foot_note),
                ),
        )
        .into_any_element()
}

#[allow(clippy::cast_precision_loss)]
fn share(part: i64, whole: i64) -> f32 {
    if whole <= 0 {
        0.0
    } else {
        (part as f32 / whole as f32).clamp(0.0, 1.0)
    }
}

fn meter(t: &Theme, pct: f32, c: gpui::Hsla, h: f32) -> gpui::Div {
    div()
        .h(px(h))
        .rounded(px(h / 2.0))
        .bg(hsla(t.c.raised2))
        .overflow_hidden()
        .child(div().h_full().w(relative(pct)).bg(c).rounded(px(h / 2.0)))
}

fn breakdown_row(
    t: &Theme,
    tab: Tab,
    i: usize,
    row: &Row,
    name: AnyElement,
    whole: i64,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    let mono = t.fonts.mono.clone();
    let tot = &row.totals;
    let colors = palette(t);
    let mine = row.measure(tab);
    let bar = parts(t, tab, tot).into_iter().fold(
        div()
            .flex_1()
            .h(px(6.0))
            .rounded(px(3.0))
            .bg(hsla(t.c.raised2))
            .overflow_hidden()
            .flex()
            .flex_row(),
        |d, (v, c)| d.child(div().h_full().w(relative(share(v, whole))).bg(c)),
    );
    let mut line = cells().min_h(px(38.0)).text_size(px(12.5)).child(
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .size(px(9.0))
                    .flex_none()
                    .rounded(px(3.0))
                    .bg(hsla(colors[i % colors.len()])),
            )
            .child(
                div()
                    .flex_none()
                    .font(mono.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg))
                    .child(name),
            )
            .when(!row.sub.is_empty(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(t.c.fg3))
                        .child(row.sub.clone()),
                )
            }),
    );
    let values = match tab {
        Tab::Tokens => {
            let per = i64::try_from(row.sessions).unwrap_or(1).max(1);
            [
                model::tokens(tot.tokens),
                tot.entries.to_string(),
                row.sessions.to_string(),
                model::tokens(tot.tokens / per),
            ]
        }
        Tab::Time => [
            model::duration(tot.running_ms),
            model::duration(tot.waiting_ms),
            model::duration(tot.idle_ms),
            row.sessions.to_string(),
        ],
    };
    for v in values {
        line = line.child(
            div()
                .w(px(NUM_W))
                .flex_none()
                .text_right()
                .font(mono.clone())
                .text_size(px(12.0))
                .text_color(hsla(t.c.fg2))
                .child(v),
        );
    }
    line = line.child(
        div()
            .w(px(SHARE_W))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(bar)
            .child(
                div()
                    .w(px(34.0))
                    .text_right()
                    .font(mono)
                    .text_size(px(11.0))
                    .text_color(hsla(t.c.fg3))
                    .child(format!("{}%", model::percent(mine, whole))),
            ),
    );
    div()
        .id(SharedString::from(format!("usage-row-{i}")))
        .rounded(px(t.radii.control))
        .border_1()
        .cursor_pointer()
        .map(|d| {
            if on {
                d.bg(hsla(t.c.accent_soft))
                    .border_color(hsla(t.c.accent_ring))
            } else {
                d.border_color(gpui::transparent_black())
                    .hover(|d| d.bg(hsla(t.c.hover)))
            }
        })
        .child(line)
}
