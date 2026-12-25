//! Usage: tokens, working time, estimated cost and stage runs over a date range, by task, agent,
//! model, project, workspace and CLI. It reads takod's `usage.report`, re-read after every event
//! while the screen shows; [`page`] works out what to show of it, [`view`] draws it and
//! [`prices`] is the Model prices sheet. It is the second tab of Activity, whose row in the
//! sidebar stands for both.
//!
//! Keys: t goes to Activity, 1 to 4 pick what the page measures, r and R the next or previous range, p w g m the
//! next project, workspace, agent or model, v Breakdown or History, b the next grouping, j/k or
//! ↓/↑ move, Enter drills into the selected row (or opens the run's task), Escape clears the
//! filters, c opens the prices, e exports the list as CSV.

pub(crate) mod model;
pub(crate) mod page;
pub(crate) mod prices;
#[cfg(test)]
mod tests;
mod view;

use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    Context, Keystroke, ScrollHandle, ScrollStrategy, Styled as _, UniformListScrollHandle,
};
use gpui::{div, px};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use tako_proto::usage::{Report, ReportParams, Totals};

use self::model::{Label, Range, Tab};
use self::page::{Ask, Filters, Group, Key, Measure, PICKS, Page};
use self::prices::Sheet;
use crate::app::TakoApp;
use crate::components::{hsla, wash};
use crate::connection::Request;
use crate::keys::{TextForm, form_clipboard, list_step, plain_key, typed};
use crate::refs::Ref;
use crate::shell::nav::Destination;
use crate::textedit::Caret;
use crate::theme::Theme;

/// Which list the page ends with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum List {
    /// The sums by task, agent and so on.
    #[default]
    Breakdown,
    /// The stage runs, newest first.
    History,
}

/// The first and last day being typed for a range of your own.
#[derive(Debug, Clone, Default)]
pub(crate) struct Dates {
    /// Both, as `2026-12-24`.
    pub(crate) text: [String; 2],
    /// The one typed in.
    pub(crate) at: usize,
    /// Why they can't be used.
    pub(crate) error: Option<String>,
    caret: Caret,
}

impl Dates {
    fn step(&mut self) {
        self.at = 1 - self.at;
        self.caret.reset();
    }

    /// The days, when they are in order and not after `today`.
    fn days(&self, today: Date) -> Result<(Date, Date), (usize, String)> {
        let day = |i: usize| {
            self.text[i]
                .trim()
                .parse::<Date>()
                .map_err(|_| (i, "Write a day like 2026-12-24".to_owned()))
        };
        let (from, to) = (day(0)?, day(1)?);
        if to > today {
            Err((1, "The last day can't be after today".into()))
        } else if from > to {
            Err((0, "The first day must come before the last".into()))
        } else {
            Ok((from, to))
        }
    }
}

impl TextForm for Dates {
    fn type_text(&mut self, text: &str) {
        self.caret.insert(&mut self.text[self.at], text, Some(10));
        self.error = None;
    }

    fn field_text(&self) -> Option<String> {
        Some(self.caret.copied(&self.text[self.at]))
    }

    fn clear_field(&mut self) {
        self.caret.cut(&mut self.text[self.at]);
    }
}

/// The Usage screen's state.
#[derive(Debug, Default)]
pub(crate) struct UsageState {
    /// What the cards, the chart and the rankings measure.
    pub(crate) measure: Measure,
    /// The date range.
    pub(crate) range: Range,
    /// The days of [`Range::Custom`], once chosen.
    pub(crate) days: Option<(Date, Date)>,
    /// The days being typed.
    pub(crate) dates: Option<Dates>,
    /// Which list shows.
    pub(crate) list: List,
    /// What the breakdown groups by.
    pub(crate) group: Group,
    /// What the page is narrowed to.
    pub(crate) filters: Filters,
    /// The filter whose list is open, by place in [`PICKS`].
    pub(crate) menu: Option<usize>,
    /// The model or agent pointed at.
    pub(crate) hot: Option<(Group, Key)>,
    /// The bar pointed at.
    pub(crate) bar: Option<usize>,
    /// The Model prices sheet.
    pub(crate) sheet: Option<Sheet>,
    /// The selected row of the list, by place.
    pub(crate) selected: usize,
    /// takod's last answer for [`Self::asked`].
    pub(crate) report: Option<Result<Report, String>>,
    /// What shows of the report.
    pub(crate) page: Rc<Page>,
    /// The params last sent, while the screen shows.
    pub(crate) asked: Option<ReportParams>,
    /// Each bucket's label, for [`Self::asked`].
    pub(crate) labels: Vec<Label>,
    /// The clock, in tests; the system clock otherwise.
    pub(crate) clock: Option<i64>,
    /// Where e writes the CSV, in tests; Downloads (or home) otherwise.
    pub(crate) export_dir: Option<PathBuf>,
    scroll: ScrollHandle,
    rows_scroll: UniformListScrollHandle,
}

impl UsageState {
    fn now(&self) -> i64 {
        self.clock.unwrap_or_else(now_ms)
    }

    fn tz(&self) -> TimeZone {
        if self.clock.is_some() {
            TimeZone::UTC
        } else {
            TimeZone::system()
        }
    }

    /// Works out the page again, after the report or how it's shown changed.
    fn arrange(&mut self) {
        self.page = Rc::new(match &self.report {
            Some(Ok(r)) => page::page(
                r,
                Ask {
                    measure: self.measure,
                    group: self.group,
                    filters: &self.filters,
                    hot: self.hot.as_ref(),
                },
            ),
            _ => Page::default(),
        });
    }

    /// How many rows the list has.
    fn len(&self) -> usize {
        match self.list {
            List::Breakdown => self.page.rows.len(),
            List::History => self.page.history.len(),
        }
    }
}

/// The colours of running, waiting and idle time.
pub(crate) fn time_colors(t: &Theme) -> [gpui::Hsla; 3] {
    [hsla(t.c.blue), hsla(t.c.orange), wash(t.c.fg3, 0.55)]
}

/// The system clock, in Unix ms.
pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A raised panel, for its children to be added to.
pub(crate) fn card(t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

const HOUR: i64 = 3_600_000;

/// An axis tick: whole hours read `20h`, the rest as tokens or a duration.
pub(crate) fn axis(tab: Tab, v: i64) -> String {
    match tab {
        _ if v == 0 => "0".to_owned(),
        Tab::Time if v >= HOUR && v % HOUR == 0 => format!("{}h", v / HOUR),
        Tab::Time => model::duration(v),
        Tab::Tokens => model::tokens(v),
    }
}

/// The stacked parts of one bucket, bottom first, with their colours.
pub(crate) fn parts(t: &Theme, tab: Tab, s: &Totals) -> Vec<(i64, gpui::Hsla)> {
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

impl TakoApp {
    /// Whether Usage is what shows.
    pub(crate) fn on_usage(&self) -> bool {
        self.shell.destination == Destination::Usage && !self.on_detail()
    }

    /// Starts or stops reading the report as Usage comes and goes (called after every move).
    pub(crate) fn usage_sync(&mut self) {
        let wanted = self.shell.destination == Destination::Usage;
        if wanted && self.usage.asked.is_none() {
            self.usage_ask();
        } else if !wanted && self.usage.asked.is_some() {
            let u = &mut self.usage;
            u.asked = None;
            u.menu = None;
            u.dates = None;
            u.sheet = None;
            u.bar = None;
            if u.hot.take().is_some() {
                u.arrange();
            }
            if let Some(c) = &self.control {
                c.send(Request::Usage(None));
            }
        }
    }

    fn usage_ask(&mut self) {
        let u = &self.usage;
        let (params, labels) = u.range.window(u.now(), &u.tz(), u.days);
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
        self.usage.arrange();
        cx.notify();
    }

    /// Changes how the page is set, and works it out again.
    fn usage_set(&mut self, cx: &mut Context<Self>, set: impl FnOnce(&mut UsageState)) {
        set(&mut self.usage);
        self.usage.arrange();
        cx.notify();
    }

    /// [`Self::usage_set`] for what changes the list's rows: it starts over at the first.
    fn usage_relist(&mut self, cx: &mut Context<Self>, set: impl FnOnce(&mut UsageState)) {
        self.usage_set(cx, |u| {
            set(u);
            u.selected = 0;
            u.rows_scroll.scroll_to_item(0, ScrollStrategy::Top);
        });
    }

    fn usage_reload(&mut self, cx: &mut Context<Self>) {
        self.usage_relist(cx, |u| {
            u.report = None;
            u.hot = None;
            u.bar = None;
        });
        self.usage_ask();
    }

    fn usage_range(&mut self, range: Range, cx: &mut Context<Self>) {
        let u = &mut self.usage;
        u.menu = None;
        u.dates = (range == Range::Custom).then(|| {
            let (from, to) = u
                .days
                .unwrap_or_else(|| model::two_weeks(u.clock.unwrap_or_else(now_ms), &u.tz()));
            Dates {
                text: [from.to_string(), to.to_string()],
                ..Dates::default()
            }
        });
        if u.range == range {
            cx.notify();
            return;
        }
        u.range = range;
        self.usage_reload(cx);
    }

    /// Enter in the dates: shows them.
    fn usage_dates_apply(&mut self, cx: &mut Context<Self>) {
        let (now, tz) = (self.usage.now(), self.usage.tz());
        let today = model::two_weeks(now, &tz).1;
        let Some(dates) = self.usage.dates.as_mut() else {
            return;
        };
        cx.notify();
        match dates.days(today) {
            Ok(days) => {
                self.usage.dates = None;
                self.usage.range = Range::Custom;
                self.usage.days = Some(days);
                self.usage_reload(cx);
            }
            Err((at, why)) => {
                if dates.at != at {
                    dates.step();
                }
                dates.error = Some(why);
            }
        }
    }

    fn usage_measure(&mut self, measure: Measure, cx: &mut Context<Self>) {
        self.usage_relist(cx, |u| {
            u.measure = measure;
            if measure == Measure::Runs {
                u.list = List::History;
            }
        });
    }

    fn usage_list(&mut self, list: List, cx: &mut Context<Self>) {
        self.usage_relist(cx, |u| u.list = list);
        self.usage.scroll.scroll_to_item(view::LIST_AT);
    }

    fn usage_group(&mut self, group: Group, cx: &mut Context<Self>) {
        self.usage_relist(cx, |u| {
            u.group = group;
            u.list = List::Breakdown;
        });
        self.usage.scroll.scroll_to_item(view::LIST_AT);
    }

    /// Narrows the page to `key` with the filter at `i` of [`PICKS`], or widens it again.
    fn usage_pick(&mut self, i: usize, key: Option<Key>, cx: &mut Context<Self>) {
        self.usage_relist(cx, |u| {
            u.menu = None;
            u.hot = None;
            u.filters.picks[i] = key;
        });
    }

    /// p w a m: the filter's next value, then all again.
    fn usage_pick_next(&mut self, i: usize, cx: &mut Context<Self>) {
        let choices = &self.usage.page.choices[i];
        let next = match &self.usage.filters.picks[i] {
            None => choices.first(),
            Some(k) => choices
                .iter()
                .position(|c| c == k)
                .and_then(|at| choices.get(at + 1)),
        };
        let next = next.cloned();
        self.usage_pick(i, next, cx);
    }

    /// A click on a model or an agent beside the chart: only it, or all again.
    fn usage_pick_only(&mut self, group: Group, key: Key, cx: &mut Context<Self>) {
        if let Some(i) = PICKS.iter().position(|(g, _)| *g == group) {
            let on = self.usage.filters.picks[i].as_ref() == Some(&key);
            self.usage_pick(i, (!on).then_some(key), cx);
        }
    }

    fn usage_clear(&mut self, cx: &mut Context<Self>) {
        self.usage_relist(cx, |u| {
            u.menu = None;
            u.hot = None;
            u.filters = Filters::default();
        });
    }

    fn usage_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let u = &mut self.usage;
        let n = u.len();
        if n == 0 {
            return;
        }
        u.selected = crate::keys::wrap(u.selected, by, n);
        u.rows_scroll
            .scroll_to_item(u.selected, ScrollStrategy::Nearest);
        u.scroll.scroll_to_item(view::LIST_AT);
        cx.notify();
    }

    /// Enter: only the selected row's work, grouped the next way; or the selected run's task.
    pub(crate) fn usage_open(&mut self, cx: &mut Context<Self>) {
        let u = &self.usage;
        let at = u.selected.min(u.len().saturating_sub(1));
        match u.list {
            List::Breakdown => {
                let Some(row) = u.page.rows.get(at) else {
                    return;
                };
                let (group, key) = (u.group, row.key.clone());
                self.usage_relist(cx, |u| {
                    u.hot = None;
                    u.filters.drill = Some((group, key));
                    u.group = group.drill();
                });
            }
            List::History => {
                let run = match &u.report {
                    Some(Ok(r)) => u.page.history.get(at).and_then(|i| r.runs.get(*i)),
                    _ => None,
                };
                if let Some(task) = run.map(|r| r.task.clone()) {
                    self.open_ref(&Ref::Task(task), cx);
                }
            }
        }
    }

    /// e: the list on show as CSV, to Downloads (or home).
    pub(crate) fn usage_export(&mut self, cx: &mut Context<Self>) {
        let u = &self.usage;
        let (Some(Ok(report)), 1..) = (&u.report, u.len()) else {
            self.toast("Nothing to export in this range".into(), cx);
            return;
        };
        let dir = u
            .export_dir
            .clone()
            .or_else(dirs::download_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let (name, csv) = match u.list {
            List::Breakdown => ("tako-usage.csv", page::breakdown_csv(u.group, &u.page.rows)),
            List::History => (
                "tako-stage-runs.csv",
                page::history_csv(report, &u.page.history),
            ),
        };
        let path = dir.join(name);
        match std::fs::write(&path, csv) {
            Ok(()) => self.toast(format!("Exported usage as CSV to {}", path.display()), cx),
            Err(e) => self.toast_error(format!("Couldn't write {}: {e}", path.display()), cx),
        }
    }

    /// A key while an open list or the dates take it; true when it was used.
    pub(crate) fn usage_type_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.usage.menu.take().is_some() {
            cx.notify();
            return ks.key == "escape";
        }
        let Some(d) = self.usage.dates.as_mut() else {
            return false;
        };
        cx.notify();
        match ks.key.as_str() {
            "escape" => self.usage.dates = None,
            "enter" => self.usage_dates_apply(cx),
            "tab" => d.step(),
            _ if form_clipboard(d, ks, cx) => {}
            _ => match (d.caret.key(&mut d.text[d.at], ks, false), typed(ks)) {
                (Some(changed), _) => {
                    if changed {
                        d.error = None;
                    }
                }
                (None, Some(text)) => d.type_text(text),
                (None, None) => return false,
            },
        }
        true
    }

    /// Whether a list or the dates are open, and take the keys.
    pub(crate) fn usage_typing(&self) -> bool {
        self.on_usage() && (self.usage.menu.is_some() || self.usage.dates.is_some())
    }

    /// One of Usage's fixed keys; true when it was used.
    pub(crate) fn usage_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(by) = list_step(ks) {
            self.usage_move(by, cx);
            return true;
        }
        match plain_key(ks).as_deref() {
            Some("enter") => self.usage_open(cx),
            Some("escape") if self.usage.filters.any() => self.usage_clear(cx),
            _ => return false,
        }
        true
    }

    /// Runs a `usage.` command; false for one it doesn't have.
    pub(crate) fn usage_command(&mut self, verb: &str, arg: &str, cx: &mut Context<Self>) -> bool {
        match verb {
            "measure" => self.usage_measure(
                match arg {
                    "time" => Measure::Time,
                    "cost" => Measure::Cost,
                    "runs" => Measure::Runs,
                    _ => Measure::Tokens,
                },
                cx,
            ),
            "range" => self.usage_range(self.usage.range.step(1), cx),
            "range_back" => self.usage_range(self.usage.range.step(-1), cx),
            "list" => {
                let other = match self.usage.list {
                    List::Breakdown => List::History,
                    List::History => List::Breakdown,
                };
                self.usage_list(other, cx);
            }
            "group" => self.usage_group(self.usage.group.next(), cx),
            "clear" => self.usage_clear(cx),
            "prices" => self.usage_prices(cx),
            "export" => self.usage_export(cx),
            "next_tab" => self.go(Destination::Activity, cx),
            _ => {
                let id = format!("usage.{verb}@usage");
                let Some(i) = PICKS.iter().position(|(_, c)| *c == id) else {
                    return false;
                };
                self.usage_pick_next(i, cx);
            }
        }
        true
    }
}
