//! Activity: what agents, Tako and you did, newest first under headings by when it happened. It
//! reads takod's `activity.feed` (re-read after every event) with the tool calls agents made;
//! [`story`] turns those into rows, [`bar`] draws the cards and filters above them and
//! [`line`] the rows with their details.
//!
//! It is the first of the page's two tabs; the other is Usage ([`crate::usage`]).
//!
//! Keys (the `activity` context, but for moving, Enter and Escape): j/k or ↓/↑ move, Enter
//! opens, t goes to Usage, z shows or hides the details, f picks the next kind and s the next
//! card, p, ⇧T and g cycle the project, task and agent, m is Minimal, / searches, y copies, and
//! Escape clears the filters.

mod bar;
mod line;
pub(crate) mod model;
mod story;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::Arc;

use gpui::{
    AnyElement, ClipboardItem, Context, IntoElement, Keystroke, ListAlignment, ListOffset,
    ListState, ParentElement as _, StatefulInteractiveElement as _, Styled as _, Window, div, list,
    prelude::*, px,
};
use jiff::tz::TimeZone;
use tako_proto::setup::{Feed, FeedParams};

use self::bar::{Layout, Pick};
use self::model::{Choice, Filters, Item, Outcome, Tally, Target};
use self::story::{Row, RowId};
use crate::app::TakoApp;
use crate::components::feedback::StateView;
use crate::connection::Request;
use crate::keys::{FIRST, LAST, list_step, plain_key, typed, wrap};
use crate::shell::nav::Destination;

/// How far past the window rows are drawn.
const OVERDRAW: f32 = 600.0;

/// What the page keeps of takod's answer besides its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Read {
    /// takod's clock at the answer, and on from there.
    pub(crate) now: i64,
    /// Older entries are left out.
    more: bool,
}

/// What a list item is, however its place changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Head,
    Heading(&'static str),
    Row(RowId),
}

/// The Activity screen's state.
#[derive(Debug)]
pub(crate) struct ActivityState {
    /// The filters on show.
    pub(crate) filters: Filters,
    /// The selected row; the first on show when it is gone.
    selected: Option<RowId>,
    /// takod's last answer for [`Self::asked`].
    pub(crate) feed: Option<Result<Read, String>>,
    /// The params last sent, while the screen shows.
    pub(crate) asked: Option<FeedParams>,
    /// The filters were set up once (the current project picked).
    opened: bool,
    /// Every row of the answer, newest first.
    rows: Vec<Row>,
    /// What shows of them.
    items: Vec<Item>,
    /// What each item is, to keep the place when rows come and go.
    keys: Vec<Key>,
    /// The cards.
    cards: [Tally; 5],
    /// The minute the items were arranged in: headings and ages move with the clock.
    minute: i64,
    /// The rows whose details show.
    open: HashSet<RowId>,
    /// Keys go to the search field.
    typing: bool,
    /// The filter whose list is open.
    menu: Option<Pick>,
    /// z was pressed: a shows or hides the details.
    /// The head scrolls with the rows, on a small window.
    head: bool,
    list: ListState,
}

impl Default for ActivityState {
    fn default() -> Self {
        Self {
            filters: Filters::default(),
            selected: None,
            feed: None,
            asked: None,
            opened: false,
            rows: Vec::new(),
            items: Vec::new(),
            keys: Vec::new(),
            cards: Default::default(),
            minute: 0,
            open: HashSet::new(),
            typing: false,
            menu: None,
            head: false,
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
        }
    }
}

impl ActivityState {
    fn now(&self) -> i64 {
        match &self.feed {
            Some(Ok(f)) => f.now,
            _ => 0,
        }
    }

    /// Works out what shows of the rows, keeping the list where it is.
    fn arrange(&mut self) {
        let now = self.now();
        self.minute = now / 60_000;
        let (mut items, cards) =
            model::arrange(&self.rows, &self.filters, now, &TimeZone::system());
        if self.head {
            items.insert(0, Item::Head);
        }
        let keys: Vec<Key> = items
            .iter()
            .filter_map(|i| match i {
                Item::Head => Some(Key::Head),
                Item::Heading(h) => Some(Key::Heading(h)),
                Item::Row { ix, .. } => self.rows.get(*ix).map(|r| Key::Row(r.id.clone())),
            })
            .collect();
        let same =
            |a: &mut dyn Iterator<Item = (&Key, &Key)>| a.take_while(|(x, y)| x == y).count();
        let head = same(&mut self.keys.iter().zip(&keys));
        let most = self.keys.len().min(keys.len()) - head;
        let tail = same(&mut self.keys.iter().rev().zip(keys.iter().rev())).min(most);
        self.list
            .splice(head..self.keys.len() - tail, keys.len() - tail - head);
        (self.items, self.keys, self.cards) = (items, keys, cards);
    }

    /// The rows on show, by place, newest first.
    fn shown(&self) -> impl Iterator<Item = &Row> {
        self.items.iter().filter_map(|i| match i {
            Item::Row { ix, .. } => self.rows.get(*ix),
            _ => None,
        })
    }

    /// The selected row and its place among those on show.
    fn at(&self) -> Option<(usize, &Row)> {
        self.shown()
            .enumerate()
            .find(|(_, r)| Some(&r.id) == self.selected.as_ref())
            .or_else(|| self.shown().enumerate().next())
    }

    /// Shows or hides the details of the row `id`.
    fn fold(&mut self, id: &RowId) {
        if !self.open.remove(id) {
            self.open.insert(id.clone());
        }
        if let Some(ix) = self
            .keys
            .iter()
            .position(|k| matches!(k, Key::Row(r) if r == id))
        {
            self.list.remeasure_items(ix..ix + 1);
        }
    }
}

impl TakoApp {
    /// Whether Activity is what shows.
    pub(crate) fn on_activity(&self) -> bool {
        self.shell.destination == Destination::Activity && !self.on_detail()
    }

    /// Starts or stops reading the feed as Activity comes and goes (called after every move).
    pub(crate) fn activity_sync(&mut self) {
        let wanted = self.shell.destination == Destination::Activity;
        if wanted && self.activity.asked.is_none() {
            if !self.activity.opened {
                self.activity.opened = true;
                self.activity.filters.project = self
                    .current_project()
                    .map(|p| Choice::new(p.id.clone(), p.name.clone()));
            }
            self.activity_ask();
        } else if !wanted && self.activity.asked.is_some() {
            self.activity.asked = None;
            self.activity.typing = false;
            self.activity.menu = None;
            if let Some(c) = &self.control {
                c.send(Request::Feed(None));
            }
        }
    }

    fn activity_ask(&mut self) {
        let params = self.activity.filters.params();
        // Until the connection is up nothing is asked; the next draw asks again.
        let sent = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Feed(Some(params.clone()))));
        self.activity.asked = sent.then_some(params);
    }

    /// The filters changed: takod is asked again when it has a part in them, else what it
    /// answered is only shown anew.
    fn activity_refilter(&mut self, cx: &mut Context<Self>) {
        let a = &mut self.activity;
        a.selected = None;
        if a.asked.as_ref() == Some(&a.filters.params()) {
            a.arrange();
        } else {
            a.feed = None;
            a.rows.clear();
            a.items.clear();
            a.keys.clear();
            a.list.reset(0);
            self.activity_ask();
        }
        self.activity.list.scroll_to(ListOffset::default());
        cx.notify();
    }

    /// takod's answer for `params`; a stale one (the filters changed since) is dropped.
    pub(crate) fn activity_result(
        &mut self,
        params: &FeedParams,
        result: Result<Feed, String>,
        cx: &mut Context<Self>,
    ) {
        let a = &mut self.activity;
        if a.asked.as_ref() != Some(params) {
            return;
        }
        a.feed = Some(match result {
            Ok(feed) => {
                let rows = story::rows(&feed, &TimeZone::system());
                let changed = rows != a.rows;
                a.rows = rows;
                let read = Read {
                    now: feed.now,
                    more: feed.more,
                };
                a.feed = Some(Ok(read));
                a.arrange();
                if changed {
                    a.list.remeasure();
                }
                Ok(read)
            }
            Err(e) => Err(e),
        });
        cx.notify();
    }

    fn activity_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let a = &mut self.activity;
        let n = a.shown().count();
        let Some(at) = a.at().map(|(i, _)| i) else {
            return;
        };
        let to = wrap(at, by, n);
        let id = a.shown().nth(to).map(|r| r.id.clone());
        a.selected = id;
        if to == 0 || by == FIRST {
            // With the heading above it.
            a.list.scroll_to(ListOffset::default());
        } else if to + 1 == n || by == LAST {
            a.list.scroll_to_end();
        } else if let Some(item) = a
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| matches!(i, Item::Row { .. }))
            .nth(to)
            .map(|(i, _)| i)
        {
            a.list.scroll_to_reveal_item(item);
        }
        cx.notify();
    }

    /// Enter: the item the selected row is about.
    fn activity_open(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.activity.at().map(|(_, r)| r.target.clone()) else {
            return;
        };
        self.activity_goto(target, cx);
    }

    fn activity_goto(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Task(key) => self.open_detail(key, cx),
            Target::Session { id, handle } => self.open_session(id, handle, cx),
            Target::Approval(id) => {
                self.needs_show(Some(id), cx);
            }
            Target::Screen(to) => self.go(to, cx),
            Target::Nothing => self.toast("Nothing to open for this entry".into(), cx),
        }
    }

    /// Every value of `pick`: what the filter keeps, and how its list names it.
    fn activity_choices(&self, pick: Pick) -> Vec<(Choice, String)> {
        let plain = |id: &str, label: &str| (Choice::new(id, label), label.to_owned());
        match pick {
            Pick::Kind => model::KINDS
                .iter()
                .skip(1)
                .map(|k| plain(k.key, k.label))
                .collect(),
            Pick::Project => self
                .store
                .projects
                .iter()
                .map(|p| plain(&p.id, &p.name))
                .collect(),
            Pick::Task => self
                .store
                .finder
                .tasks
                .iter()
                .map(|t| {
                    let key = t.label.split_whitespace().next().unwrap_or(&t.label);
                    (Choice::new(t.id.clone(), key), t.label.clone())
                })
                .collect(),
            Pick::Agent => self
                .store
                .finder
                .agents
                .iter()
                .map(|a| plain(&a.id, &a.label))
                .collect(),
        }
    }

    /// Sets `pick` to a choice, or to all.
    fn activity_set(&mut self, pick: Pick, choice: Option<Choice>, cx: &mut Context<Self>) {
        let a = &mut self.activity;
        a.menu = None;
        let f = &mut a.filters;
        match pick {
            Pick::Kind => {
                f.kind = choice
                    .and_then(|c| model::KINDS.iter().position(|k| k.key == c.id))
                    .unwrap_or(0);
            }
            Pick::Project => f.project = choice,
            Pick::Task => f.task = choice,
            Pick::Agent => f.agent = choice,
        }
        self.activity_refilter(cx);
    }

    fn activity_cycle(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let all: Vec<Choice> = self
            .activity_choices(pick)
            .into_iter()
            .map(|(c, _)| c)
            .collect();
        let next = model::cycle(pick.chosen(&self.activity.filters), &all);
        self.activity_set(pick, next, cx);
    }

    fn activity_kind(&mut self, kind: usize, cx: &mut Context<Self>) {
        self.activity.filters.kind = kind;
        self.activity_refilter(cx);
    }

    /// A press on a card: only what came out so, or everything again.
    fn activity_outcome(&mut self, o: Outcome, cx: &mut Context<Self>) {
        let f = &mut self.activity.filters;
        f.outcome = (f.outcome != Some(o)).then_some(o);
        self.activity_refilter(cx);
    }

    fn activity_minimal(&mut self, minimal: bool, cx: &mut Context<Self>) {
        self.activity.filters.minimal = minimal;
        self.activity_refilter(cx);
    }

    fn activity_search(&mut self, cx: &mut Context<Self>) {
        self.activity.typing = true;
        self.activity.menu = None;
        cx.notify();
    }

    fn activity_clear(&mut self, cx: &mut Context<Self>) {
        self.activity.filters.clear();
        self.activity.typing = false;
        self.activity_refilter(cx);
    }

    /// Copies the row `id` with its details.
    fn activity_copy(&mut self, id: &RowId, cx: &mut Context<Self>) {
        let text = self
            .activity
            .rows
            .iter()
            .find(|r| r.id == *id)
            .map(|r| r.copied(&TimeZone::system()));
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.toast("Copied the details".into(), cx);
        }
    }

    /// Whether the open list or the search field takes the keys.
    pub(crate) fn activity_typing(&self) -> bool {
        self.on_activity() && (self.activity.typing || self.activity.menu.is_some())
    }

    /// A key while a list is open or the search is typed: false leaves it to the screen.
    pub(crate) fn activity_type_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.activity.menu.take().is_some() {
            cx.notify();
            return ks.key == "escape";
        }
        match ks.key.as_str() {
            "escape" if self.activity.filters.search.is_empty() => {
                self.activity.typing = false;
                cx.notify();
            }
            "escape" => {
                self.activity.typing = false;
                self.activity.filters.search.clear();
                self.activity_refilter(cx);
            }
            "enter" => {
                self.activity.typing = false;
                cx.notify();
            }
            "backspace" => {
                self.activity.filters.search.pop();
                self.activity_refilter(cx);
            }
            _ => {
                let Some(text) = typed(ks) else {
                    return false;
                };
                self.activity.filters.search.push_str(text);
                self.activity_refilter(cx);
            }
        }
        true
    }

    /// One of Activity's fixed keys; true when it was used.
    pub(crate) fn activity_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(by) = list_step(ks) {
            self.activity_move(by, cx);
            return true;
        }
        match plain_key(ks).as_deref() {
            Some("enter") => self.activity_open(cx),
            Some("escape") if self.activity.filters.any() => self.activity_clear(cx),
            _ => return false,
        }
        true
    }

    /// Runs an `activity.` command; false for one it doesn't have.
    pub(crate) fn activity_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        match verb {
            "details" => {
                if let Some(id) = self.activity.at().map(|(_, r)| r.id.clone()) {
                    self.activity.fold(&id);
                }
            }
            "kind" => {
                self.activity.filters.next_kind();
                self.activity_refilter(cx);
            }
            "status" => {
                self.activity.filters.next_outcome();
                self.activity_refilter(cx);
            }
            "project" => self.activity_cycle(Pick::Project, cx),
            "task" => self.activity_cycle(Pick::Task, cx),
            "agent" => self.activity_cycle(Pick::Agent, cx),
            "minimal" => self.activity_minimal(!self.activity.filters.minimal, cx),
            "search" => self.activity_search(cx),
            "copy" => {
                if let Some(id) = self.activity.at().map(|(_, r)| r.id.clone()) {
                    self.activity_copy(&id, cx);
                }
            }
            "clear" => self.activity_clear(cx),
            "next_tab" => self.go(Destination::Usage, cx),
            _ => return false,
        }
        true
    }

    /// The Activity screen.
    pub(crate) fn activity_view(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        self.activity_sync();
        let t = Arc::clone(&self.theme);
        let room = window.viewport_size();
        let layout = Layout::of(
            f32::from(room.width) - self.sidebar_width(),
            f32::from(room.height),
        );
        let a = &mut self.activity;
        if a.head != layout.scrolls() || (a.minute != a.now() / 60_000 && a.feed.is_some()) {
            a.head = layout.scrolls();
            a.arrange();
        }
        let body = match &self.activity.feed {
            None => Some(StateView::loading(&t, "Reading activity…")),
            Some(Err(e)) => Some(StateView::error(&t, "Can't read activity", e.clone())),
            Some(Ok(_)) if self.activity.at().is_none() => Some(
                if self.activity.rows.is_empty() && !self.activity.filters.any() {
                    StateView::empty(
                        &t,
                        "No activity yet",
                        "Everything agents, Tako and you do shows here as it happens.",
                    )
                    .action(self.first_step(cx))
                } else {
                    StateView::empty(
                        &t,
                        "Nothing matches these filters",
                        "Press Escape to show all activity.",
                    )
                },
            ),
            Some(Ok(_)) => None,
        };
        let page = div().size_full().flex().flex_col();
        if let Some(body) = body {
            let head = self.activity_head(layout, window, cx);
            return if layout.scrolls() {
                page.id("activity-page")
                    .overflow_y_scroll()
                    .child(head)
                    .child(div().flex_none().h(px(220.0)).child(body))
                    .into_any_element()
            } else {
                page.child(head)
                    .child(div().flex_1().min_h_0().child(body))
                    .into_any_element()
            };
        }
        let head = (!layout.scrolls()).then(|| self.activity_head(layout, window, cx));
        page.children(head)
            .child(
                list(
                    self.activity.list.clone(),
                    cx.processor(move |app: &mut Self, ix: usize, window, cx| {
                        app.activity_item(ix, layout, window, cx)
                    }),
                )
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .into_any_element()
    }

    fn activity_item(
        &self,
        ix: usize,
        layout: Layout,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let a = &self.activity;
        // Room under the last row.
        let end = if ix + 1 == a.items.len() { 24.0 } else { 0.0 };
        let item = match a.items.get(ix) {
            Some(Item::Head) => return self.activity_head(layout, window, cx),
            Some(Item::Heading(label)) => line::heading(&self.theme, label),
            Some(Item::Row { ix, first, last }) => {
                let Some(row) = a.rows.get(*ix) else {
                    return div().into_any_element();
                };
                let selected = a.at().is_some_and(|(_, r)| r.id == row.id);
                let place = line::Place {
                    first: *first,
                    last: *last,
                    selected,
                    open: a.open.contains(&row.id),
                    small: layout.small(),
                };
                self.activity_event(row, place, cx)
            }
            None => return div().into_any_element(),
        };
        layout.page().pb(px(end)).child(item).into_any_element()
    }
}
