//! Watch mode: what an agent did, to read in its pane of the Sessions screen, where its terminal
//! was. `w` there switches the agents on screen between their terminals and their pages, and `w`
//! on the Dashboard, Tasks or a task's detail opens the task's agents as pages (with several
//! running, `crate::picker` asks which). There is no other view of a transcript: a session that
//! is over opens the same way. It reads `transcript_entry` through takod's `transcript.query`,
//! never the worktree, so a finished session reads the same after its worktree is gone.
//!
//! The entries read as one page (`flow`), each kind in its own style. `pane` has the page's frame
//! and its keys, `filter` the popup that picks which kinds show.

mod filter;
mod flow;
pub(crate) mod model;
mod pane;
mod syntax;
mod text;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    AnyElement, ClipboardItem, Context, FollowMode, InteractiveElement as _, IntoElement as _,
    Keystroke, ListAlignment, ListOffset, ListState, SharedString, Styled as _, Window, div, list,
    px,
};
use tako_proto::transcript::{Item, QueryParams, QueryResult, SessionInfo};

use self::model::{Filters, Kinds, Row};
use self::text::Content;
use crate::app::TakoApp;
use crate::keys::{FIRST, LAST};
use crate::session_tabs;
use crate::shell::nav::Destination;

/// How far j and k scroll: three lines.
const STEP: f32 = 3.0 * flow::LINE;
/// Half a page, for [`TakoApp::watch_move`]; 1 is [`STEP`].
pub(crate) const HALF: isize = 8;
/// A page.
pub(crate) const PAGE: isize = 16;
/// How soon a scroll has mostly settled, in seconds.
const SETTLE: f32 = 0.045;
/// Drawn above and below what shows, so a scroll never reaches a row that isn't measured yet.
const OVERDRAW: f32 = 900.0;
/// Rows whose text is kept laid out as blocks; past it they are read again.
const PARSED: usize = 2000;

/// A pane's page.
#[derive(Debug, Clone)]
pub(crate) struct WatchState {
    /// The pane it is drawn in, by the pane's session.
    pub(crate) pane: SharedString,
    /// The sessions its agent had on this work, the pane's own among them, oldest first.
    pub(crate) sessions: Vec<SessionInfo>,
    /// The one on show.
    pub(crate) tab: usize,
    /// The pane showed its terminal until an earlier session's tab was picked: the current
    /// session's tab goes back to it.
    pub(crate) over_terminal: bool,
    /// The filters.
    pub(crate) filters: Filters,
    /// Keep the newest entry in view as more come.
    pub(crate) follow: bool,
    /// Keys go to the search box.
    pub(crate) typing: bool,
    /// The popup that picks the kinds, while open.
    pub(crate) menu: Option<filter::Menu>,
    /// The first key of a sequence (`g g`), and when it was pressed.
    prefix: Option<(String, Instant)>,
    /// The entries takod answered with, to lay out again without asking.
    items: Vec<Item>,
    /// How many entries there are of each kind.
    pub(crate) counts: model::Counts,
    /// Rows that came while the page wasn't following.
    pub(crate) unseen: usize,
    /// The answer being typed for the agent, with its caret.
    pub(crate) answer: Option<(String, crate::textedit::Caret)>,
    /// The rows on show, oldest first.
    rows: Vec<Row>,
    /// Whether the first answer came.
    pub(crate) loaded: bool,
    /// Why takod refused the query.
    pub(crate) error: Option<String>,
    /// The selected row.
    pub(crate) sel: usize,
    /// Entries shown open.
    pub(crate) open: HashSet<String>,
    /// The query the page waits on; other answers are stale.
    pub(crate) pending: Option<QueryParams>,
    /// The page, which measures and draws only the rows near what shows.
    list: ListState,
    /// The next answer is to another question, so the page starts at its top, or its end while
    /// it follows.
    fresh: bool,
    /// What is left to scroll of j's and k's moves, in pixels, and when it last moved.
    glide: Cell<(f32, Option<Instant>)>,
    /// The rows' blocks, by id and whether open, once drawn.
    parsed: RefCell<HashMap<(String, bool), Arc<Content>>>,
}

impl WatchState {
    /// The page of the pane that shows session `id`.
    fn new(id: &str, handle: &str) -> Self {
        Self {
            pane: id.to_owned().into(),
            sessions: vec![SessionInfo {
                id: id.to_owned(),
                handle: handle.to_owned(),
                seq: 1,
                status: String::new(),
            }],
            tab: 0,
            over_terminal: false,
            filters: Filters::default(),
            follow: true,
            typing: false,
            menu: None,
            prefix: None,
            items: Vec::new(),
            counts: model::Counts::default(),
            unseen: 0,
            answer: None,
            rows: Vec::new(),
            loaded: false,
            error: None,
            sel: 0,
            open: HashSet::new(),
            pending: None,
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            fresh: true,
            glide: Cell::new((0.0, None)),
            parsed: RefCell::new(HashMap::new()),
        }
    }

    /// The session on show.
    #[must_use]
    pub(crate) fn session(&self) -> Option<&SessionInfo> {
        self.sessions.get(self.tab)
    }

    /// Shows `entries`, keeping the page where it is, or at its end while following.
    fn show(&mut self, entries: &[Item]) {
        self.items = entries.to_vec();
        self.counts = model::Counts::of(entries);
        self.reshow();
    }

    /// Takes the sessions takod lists for the agent, keeping the one on show.
    fn known(&mut self, all: Vec<SessionInfo>) {
        if all == self.sessions {
            return;
        }
        let on = self.session().map(|s| s.id.clone());
        if let Some(at) = all.iter().position(|s| Some(&s.id) == on.as_ref()) {
            self.sessions = all;
            self.tab = at;
        }
    }

    /// Shows session `i` of [`Self::sessions`], from its newest entry.
    fn turn_to(&mut self, i: usize) {
        self.tab = i;
        self.items.clear();
        self.rows.clear();
        self.counts = model::Counts::default();
        self.open.clear();
        self.parsed.take();
        self.glide.take();
        self.list.reset(0);
        (self.sel, self.unseen) = (0, 0);
        (self.loaded, self.fresh, self.follow) = (false, true, true);
        (self.error, self.pending, self.menu) = (None, None, None);
    }

    /// Shows the session `s`, wherever the page is among its agent's.
    fn turn_to_session(&mut self, s: &SessionInfo) {
        let at = self.sessions.iter().position(|x| x.id == s.id);
        let at = at.unwrap_or_else(|| {
            self.sessions.insert(0, s.clone());
            self.tab += 1;
            0
        });
        if at != self.tab {
            self.turn_to(at);
        }
    }

    /// Lays the entries out under changed filters: the page stays on the entry it was at, or on
    /// the nearest one before it that still shows.
    fn refilter(&mut self) {
        let tail = self.rows.is_empty() || self.live();
        let read: Vec<String> = self
            .rows
            .iter()
            .take(self.sel + 1)
            .map(|r| r.id.clone())
            .collect();
        self.rows = model::rows_with(&self.items, &self.filters, &self.open);
        self.list.reset(self.rows.len());
        self.glide.take();
        if tail && self.follow {
            self.set_follow(true);
            self.list.scroll_to_end();
            return;
        }
        let at: HashMap<&str, usize> = self
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.id.as_str(), i))
            .collect();
        self.sel = read
            .iter()
            .rev()
            .find_map(|id| {
                // Folded now, it is in the line that starts with it; or it was that line.
                let other =
                    model::strip_first(id).map_or_else(|| model::strip_id(id), str::to_owned);
                at.get(id.as_str())
                    .or_else(|| at.get(other.as_str()))
                    .copied()
            })
            .unwrap_or(0);
        self.list.scroll_to(ListOffset {
            item_ix: self.sel,
            offset_in_item: px(0.0),
        });
    }

    /// Takes the answer to its query: the entries, or why there are none.
    fn take(&mut self, result: Result<QueryResult, String>) {
        self.loaded = true;
        match result {
            Ok(r) => {
                self.error = None;
                // The session's status and number come with every answer.
                for info in r.sessions {
                    if let Some(s) = self.sessions.iter_mut().find(|s| s.id == info.id) {
                        *s = info;
                    }
                }
                self.show(&r.entries);
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Lays the entries out again, after a strip was opened or shut or new ones came.
    fn reshow(&mut self) {
        let rows = model::rows_with(&self.items, &self.filters, &self.open);
        let before = self.rows.len();
        // A wheel that scrolled back has paused the list's own following: new entries then
        // wait below instead of pulling the page down.
        let following = self.follow && (before == 0 || self.fresh || self.list.is_following_tail());
        let (gone, same) = model::kept(&self.rows, &rows);
        self.list
            .splice(gone + same..self.rows.len(), rows.len() - same);
        self.list.splice(0..gone, 0);
        let last = rows.len().saturating_sub(1);
        let sel = self.rows.get(self.sel).map(|r| r.id.as_str());
        self.sel = if following {
            last
        } else if self.fresh {
            0
        } else {
            rows.iter()
                .position(|r| Some(r.id.as_str()) == sel)
                .unwrap_or(0)
        };
        if following {
            self.list.set_follow_mode(FollowMode::Tail);
        } else if self.fresh {
            self.list.scroll_to(ListOffset::default());
        }
        if following || self.fresh {
            self.unseen = 0;
        } else {
            self.unseen += rows.len().saturating_sub(before.max(gone + same));
        }
        self.fresh = false;
        self.rows = rows;
    }

    /// Whether the page is at the newest entry and stays there as more come.
    #[must_use]
    pub(crate) fn live(&self) -> bool {
        self.follow && self.list.is_following_tail()
    }

    /// The rows on show.
    #[must_use]
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The row after the selected one that failed, going round; none when nothing failed.
    fn next_failed(&self) -> Option<usize> {
        let n = self.rows.len();
        (1..=n).map(|d| (self.sel + d) % n).find(|i| {
            let r = &self.rows[*i];
            r.look == model::Look::Error
                || r.ok == Some(false)
                || r.folds.iter().any(|(k, _)| *k == model::Kind::Error)
        })
    }

    /// Follows the end of the page, or stays put.
    fn set_follow(&mut self, on: bool) {
        self.follow = on;
        self.glide.take();
        self.list.set_follow_mode(if on {
            self.unseen = 0;
            self.sel = self.rows.len().saturating_sub(1);
            FollowMode::Tail
        } else {
            FollowMode::Normal
        });
    }

    /// What to draw for `r`.
    fn content(&self, r: &Row, open: bool) -> Arc<Content> {
        let key = (r.id.clone(), open);
        let mut parsed = self.parsed.borrow_mut();
        if let Some(c) = parsed.get(&key) {
            return Arc::clone(c);
        }
        if parsed.len() >= PARSED {
            parsed.clear();
        }
        let c = Arc::new(text::content(r, open));
        parsed.insert(key, Arc::clone(&c));
        c
    }

    /// Scrolls three lines (`by` 1 or -1), half a page or a page, and moves the selection along.
    fn scroll(&mut self, by: isize, at_once: bool) {
        let view = self.list.viewport_bounds();
        let (left, last_frame) = self.glide.get();
        // Where a row will be once the scroll under way is done.
        let place = |ix: usize| {
            self.list.bounds_for_item(ix).map(|b| {
                (
                    f32::from(b.top() - view.top()) - left,
                    f32::from(b.bottom() - view.top()) - left,
                )
            })
        };
        let height = f32::from(view.size.height);
        let down = by > 0;
        let room = if down {
            place(self.rows.len().saturating_sub(1)).is_none_or(|(_, end)| end > height + 1.0)
        } else {
            place(0).is_none_or(|(top, _)| top < -1.0)
        };
        let last_row = self.rows.len().saturating_sub(1);
        if !room && self.sel == if down { last_row } else { 0 } {
            self.go_round(down);
            return;
        }
        let go = if room {
            let far = match by.abs() {
                PAGE => (height - 2.0 * flow::LINE).max(STEP),
                HALF => (height / 2.0).max(STEP),
                _ => STEP,
            };
            far.copysign(if down { 1.0 } else { -1.0 })
        } else {
            0.0
        };
        let (mut at, mut first, mut last) = (self.sel, None, self.sel);
        for ix in self.list.logical_scroll_top().item_ix.saturating_sub(40)..self.rows.len() {
            let Some((top, end)) = place(ix) else {
                if first.is_some() {
                    break;
                }
                continue;
            };
            let (top, end) = (top - go, end - go);
            if end <= 0.0 {
                continue;
            }
            if top >= height {
                break;
            }
            first.get_or_insert(ix);
            last = ix;
            if top <= height * 0.4 {
                at = ix;
            }
        }
        let seen = first.map_or((0, self.rows.len().saturating_sub(1)), |f| (f, last));
        self.sel = model::step(self.sel, down, room, at, seen);
        if at_once {
            self.list.scroll_by(px(go));
        } else {
            self.glide.set((
                (left + go).clamp(-height.max(STEP), height.max(STEP)),
                last_frame,
            ));
        }
    }

    /// From the last entry to the first (`down`), or from the first to the last.
    fn go_round(&mut self, down: bool) {
        self.set_follow(false);
        if down {
            self.sel = 0;
            self.list.scroll_to(ListOffset::default());
        } else {
            self.sel = self.rows.len().saturating_sub(1);
            self.list.scroll_to_end();
        }
    }

    /// Moves the page one frame closer to where j and k sent it.
    fn animate(&self, window: &Window) {
        let (left, last) = self.glide.get();
        if left == 0.0 {
            return;
        }
        let now = Instant::now();
        // The first frame moves as one frame at 60 Hz, so a key shows at once.
        let dt = last.map_or(1.0 / 60.0, |l| (now - l).as_secs_f32());
        let step = left * (1.0 - (-dt / SETTLE).exp());
        if (left - step).abs() < 0.5 {
            self.list.scroll_by(px(left));
            self.glide.take();
        } else {
            self.list.scroll_by(px(step));
            self.glide.set((left - step, Some(now)));
            window.request_animation_frame();
        }
    }

    /// The query for the entries of the session on show.
    fn query(&self) -> Option<QueryParams> {
        self.session().map(|s| self.filters.params(&s.id))
    }
}

impl TakoApp {
    /// w: on Sessions the panes switch between Attach and Watch where they are; elsewhere the
    /// selected task's agents open there in Watch mode.
    pub(crate) fn watch_key(&mut self, cx: &mut Context<Self>) {
        if self.shell.destination == Destination::Sessions {
            self.panes_watch_key(cx);
        } else if let Some(task) = self.current_task() {
            self.watch_task(&task, cx);
        } else {
            self.toast("Pick a task or a session to watch".into(), cx);
        }
    }

    /// Leader g w: the Sessions screen with its agents in Watch mode.
    pub(crate) fn go_watch(&mut self, cx: &mut Context<Self>) {
        let from = self.shell.destination;
        self.go(Destination::Sessions, cx);
        self.panes_watch(true, cx);
        self.sessions.from = (from != Destination::Sessions).then_some(from);
    }

    /// Escape on a page opened from another screen: back there.
    pub(crate) fn watch_back(&mut self, cx: &mut Context<Self>) -> bool {
        let from = self.sessions.from.filter(|_| self.pane_reading());
        if let Some(from) = from {
            self.go(from, cx);
        }
        from.is_some()
    }

    /// Opens the session `id` as a page: in its agent's pane when the agent goes on in a newer
    /// session, else in a pane of its own, without starting its program.
    pub(crate) fn open_page(&mut self, id: String, handle: String, cx: &mut Context<Self>) {
        let rows = &self.store.finder.rows;
        let now = rows
            .iter()
            .find(|r| r.id == id)
            .or_else(|| rows.iter().find(|r| r.handle == handle))
            .map(|r| r.id.clone());
        let over = now.is_none();
        self.open_pane_as(
            now.unwrap_or_else(|| id.clone()),
            handle.clone(),
            true,
            over,
        );
        let s = SessionInfo {
            id,
            handle,
            seq: 0,
            status: "closed".into(),
        };
        if let Some(i) = self.sessions.cur().map(|_| self.sessions.focus) {
            self.page_turn(i, &s);
        }
        let from = self.shell.destination;
        self.go(Destination::Sessions, cx);
        self.sessions.from = (from != Destination::Sessions).then_some(from);
    }

    /// Shows session `s` as pane `i`'s page.
    fn page_turn(&mut self, i: usize, s: &SessionInfo) {
        let work = self.store.work.as_deref();
        let Some(p) = self.sessions.panes.get_mut(i) else {
            return;
        };
        let terminal = !p.page;
        p.show_page(true);
        let all = session_tabs::lineage(work, &p.handle);
        let w = self
            .sessions
            .reads
            .entry(p.session.clone())
            .or_insert_with(|| WatchState::new(&p.session, &p.handle));
        w.known(all);
        w.over_terminal |= terminal;
        w.turn_to_session(s);
    }

    /// A click on `s`'s tab in the pane that shows `pane`: its page, or the pane's terminal when
    /// that is where an earlier session's tab was picked and `s` is the pane's own.
    pub(crate) fn pane_tab(&mut self, pane: &str, s: &SessionInfo, cx: &mut Context<Self>) {
        let Some(i) = self.sessions.find(pane) else {
            return;
        };
        self.focus_pane(i);
        let own = s.id == pane;
        if own && !self.sessions.panes[i].page {
            return;
        }
        self.page_turn(i, s);
        let back = own
            && self
                .sessions
                .reads
                .get_mut(pane)
                .is_some_and(|w| std::mem::take(&mut w.over_terminal));
        if back {
            self.sessions.panes[i].show_page(false);
        }
        self.sessions.save();
        cx.notify();
    }

    /// `g t` and `g T`: the agent's next or previous session, in the same pane.
    pub(crate) fn watch_tab_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(w) = self.wmut() else {
            return;
        };
        let n = w.sessions.len();
        if n < 2 {
            self.toast("This agent has one session on this work".into(), cx);
            return;
        }
        w.turn_to(crate::keys::wrap(w.tab, by, n));
        cx.notify();
    }

    /// The pane's agent goes on in session `next` (its conversation was cleared): a page that
    /// was following goes on there, and one that is being read stays.
    pub(crate) fn page_moved(&mut self, old: &str, next: &SessionInfo) {
        let Some(mut w) = self.sessions.reads.remove(old) else {
            return;
        };
        w.pane = next.id.clone().into();
        if !w.sessions.iter().any(|s| s.id == next.id) {
            w.sessions.push(next.clone());
        }
        let follows = w.session().is_some_and(|s| s.id == old) && (w.live() || !w.loaded);
        if follows && let Some(i) = w.sessions.iter().position(|s| s.id == next.id) {
            w.turn_to(i);
        }
        self.sessions.reads.insert(next.id.clone(), w);
    }

    /// takod's answer to a query; an answer to an older one is dropped.
    pub(crate) fn watch_result(
        &mut self,
        params: &QueryParams,
        result: Result<QueryResult, String>,
        cx: &mut Context<Self>,
    ) {
        let page = self
            .sessions
            .reads
            .values_mut()
            .find(|w| w.pending.as_ref() == Some(params));
        if let Some(w) = page {
            w.take(result);
            cx.notify();
        }
    }

    /// Changes which entries show with `f`. What is here is laid out again at once.
    pub(crate) fn watch_change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Filters)) {
        if let Some(w) = self.wmut() {
            f(&mut w.filters);
            w.menu = None;
            w.refilter();
        }
        cx.notify();
    }

    /// Changes the search with `f`. The matching is takod's: the page's query goes out when the
    /// page is next drawn, and its answer replaces what shows.
    pub(crate) fn watch_find(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut String)) {
        if let Some(w) = self.wmut() {
            f(&mut w.filters.search);
            w.fresh = true;
        }
        cx.notify();
    }

    /// The page the keys go to: the focused pane's, when that pane shows one.
    pub(crate) fn wref(&self) -> Option<&WatchState> {
        // Only while its pane is on screen: keys typed elsewhere are never its.
        if self.shell.destination != Destination::Sessions {
            return None;
        }
        let p = self.sessions.cur().filter(|p| p.page && !p.shell())?;
        self.sessions.reads.get(&p.session)
    }

    /// [`Self::wref`], to change.
    pub(crate) fn wmut(&mut self) -> Option<&mut WatchState> {
        if self.shell.destination != Destination::Sessions {
            return None;
        }
        let p = self.sessions.panes.get(self.sessions.focus)?;
        if !p.page || p.shell() {
            return None;
        }
        self.sessions.reads.get_mut(&p.session)
    }

    /// Whether the keys read the focused pane's page.
    pub(crate) fn pane_reading(&self) -> bool {
        self.sessions.zone == crate::terminal::sessions::Zone::Strip && self.wref().is_some()
    }

    /// j and k: scroll the page, and take the selection along.
    pub(crate) fn watch_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let still = self.prefs.reduce_motion;
        let Some(w) = self.wmut() else {
            return;
        };
        if w.rows.is_empty() {
            return;
        }
        if matches!(by, FIRST | LAST) {
            // Going round from the last entry shows the first, and the other way about.
            if by == FIRST || !w.follow {
                w.go_round(by == FIRST);
            }
            cx.notify();
            return;
        }
        // Moving up reads back, so it pauses following.
        if by < 0 && w.follow {
            w.set_follow(false);
        }
        w.scroll(by, still);
        cx.notify();
    }

    /// Selects row `ix` of the page in `pane` (its session): a click on it.
    pub(super) fn watch_select_in(
        &mut self,
        pane: &SharedString,
        ix: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(i) = self.sessions.find(pane) {
            self.focus_pane(i);
        }
        if let Some(w) = self.wmut() {
            w.sel = ix.min(w.rows.len().saturating_sub(1));
            // The search stays; its box gives the keys back.
            w.typing = false;
        }
        cx.notify();
    }

    /// e: the next entry that failed.
    pub(crate) fn watch_next_failed(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.wmut() else {
            return;
        };
        match w.next_failed() {
            Some(ix) => {
                w.set_follow(false);
                w.sel = ix;
                w.list.scroll_to_reveal_item(ix);
                cx.notify();
            }
            None => self.toast("Nothing failed in this session".into(), cx),
        }
    }

    /// The newest entry again, following.
    pub(crate) fn watch_latest(&mut self, cx: &mut Context<Self>) {
        if let Some(w) = self.wmut() {
            w.set_follow(true);
            w.list.scroll_to_end();
        }
        cx.notify();
    }

    fn watch_selected(&self) -> Option<Row> {
        let w = self.wref()?;
        w.rows.get(w.sel).cloned()
    }

    /// enter or z a: show or fold the selected entry's body.
    pub(crate) fn watch_fold(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.watch_selected() else {
            return;
        };
        let Some(w) = self.wmut() else {
            return;
        };
        let call = matches!(
            row.look,
            model::Look::Edit | model::Look::Command | model::Look::Tool | model::Look::Chip
        );
        let strip = row.look == model::Look::Strip;
        if !w.open.remove(&row.id) {
            if !call && !strip && w.content(&row, false).hidden == 0 {
                // It already shows all it has.
                return;
            }
            w.open.insert(row.id);
        }
        if strip {
            // What it folds comes and goes with it; the strip stays selected.
            let keep = w.follow;
            w.follow = false;
            let unseen = w.unseen;
            w.reshow();
            w.unseen = unseen;
            w.follow = keep;
            w.list.reset(w.rows.len());
            w.list.scroll_to_reveal_item(w.sel);
        } else {
            // A call's answer is the row below it.
            let end = (w.sel + 2).min(w.rows.len());
            w.list.remeasure_items(w.sel..end);
        }
        cx.notify();
    }

    /// g f: opens the selected entry's file with the system's app, while it is still there.
    pub(crate) fn watch_open_file(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.watch_selected() else {
            return;
        };
        let Some(file) = row.file else {
            self.toast("This entry has no file".into(), cx);
            return;
        };
        let path = std::path::Path::new(&file);
        if path.is_absolute() && path.exists() {
            cx.open_with_system(path);
            self.toast(format!("Opened {file}"), cx);
        } else if path.is_absolute() {
            self.toast(
                format!("{file} is gone (its worktree was removed); the entry keeps the edit"),
                cx,
            );
        } else {
            // It is relative to a worktree the entry doesn't name.
            self.toast(
                format!("The entry doesn't say which folder {file} is in"),
                cx,
            );
        }
    }

    /// y: copies the selected entry.
    pub(crate) fn watch_copy(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.watch_selected() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(row.body.unwrap_or(row.summary)));
        self.toast("Copied the entry".into(), cx);
    }

    /// A keystroke while typing a search; true when it was used.
    pub(crate) fn watch_search_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = crate::keys::plain_key(ks) else {
            return false;
        };
        if self.wref().is_none() {
            return false;
        }
        match key.as_str() {
            "escape" => {
                let empty = self.wmut().is_none_or(|w| {
                    w.typing = false;
                    w.filters.search.is_empty()
                });
                if empty {
                    cx.notify();
                } else {
                    self.watch_find(cx, String::clear);
                }
            }
            "enter" => {
                if let Some(w) = self.wmut() {
                    w.typing = false;
                }
                cx.notify();
            }
            "backspace" => self.watch_find(cx, |s| {
                s.pop();
            }),
            k if k.chars().count() == 1 || k == "space" => {
                let text = if k == "space" { " " } else { k }.to_owned();
                self.watch_find(cx, |s| s.push_str(&text));
            }
            _ => return false,
        }
        true
    }

    /// /: types in the search box.
    pub(crate) fn watch_search(&mut self, cx: &mut Context<Self>) {
        if let Some(w) = self.wmut() {
            w.menu = None;
            w.typing = true;
        }
        cx.notify();
    }

    /// Every entry of every kind, and no search.
    pub(crate) fn watch_clear(&mut self, cx: &mut Context<Self>) {
        self.watch_find(cx, String::clear);
        self.watch_change(cx, |f| {
            f.failed = false;
            f.kinds = Kinds::ALL;
        });
    }

    /// m: every kind, or the ones a page starts with.
    pub(crate) fn watch_toggle_view(&mut self, cx: &mut Context<Self>) {
        self.watch_change(cx, |f| {
            f.failed = false;
            f.kinds = if f.kinds == Kinds::ALL {
                Kinds::default()
            } else {
                Kinds::ALL
            };
        });
    }

    /// E: only what failed, or what showed before.
    pub(crate) fn watch_only_failed(&mut self, cx: &mut Context<Self>) {
        self.watch_change(cx, |f| f.failed = !f.failed);
    }

    /// F: follows new entries, or pauses.
    pub(crate) fn watch_toggle_follow(&mut self, cx: &mut Context<Self>) {
        let follow = self.wmut().map(|w| {
            w.typing = false;
            w.set_follow(!w.live());
            w.follow
        });
        let text = if follow == Some(true) {
            "Following new entries"
        } else {
            "Paused: new entries wait until you follow again (F)"
        };
        self.toast(text.into(), cx);
    }

    /// Watch mode's actions, for the palette and the leader's panel; the keys themselves are
    /// read by [`Self::pane_page_key`].
    pub(crate) fn watch_actions(
        &self,
        root: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use crate::shell::actions::{
            GoWatch, WatchAnswer, WatchCopy, WatchFold, WatchFollow, WatchKinds, WatchNextFailed,
            WatchNextTab, WatchOnlyFailed, WatchOpenFile, WatchPrevTab, WatchSearch,
            WatchToggleView,
        };
        macro_rules! act {
            ($root:expr, $action:ty, $run:expr) => {
                $root.on_action(cx.listener(|app, _: &$action, _, cx| {
                    if app.pane_reading() {
                        let run: fn(&mut TakoApp, &mut Context<TakoApp>) = $run;
                        run(app, cx);
                    }
                }))
            };
        }
        let root = root.on_action(cx.listener(|app, _: &GoWatch, _, cx| app.go_watch(cx)));
        let root = act!(root, WatchToggleView, |a, cx| a.watch_toggle_view(cx));
        let root = act!(root, WatchNextTab, |a, cx| a.watch_tab_step(1, cx));
        let root = act!(root, WatchPrevTab, |a, cx| a.watch_tab_step(-1, cx));
        let root = act!(root, WatchFold, |a, cx| a.watch_fold(cx));
        let root = act!(root, WatchFollow, |a, cx| a.watch_toggle_follow(cx));
        let root = act!(root, WatchSearch, |a, cx| a.watch_search(cx));
        let root = act!(root, WatchKinds, |a, cx| a.watch_pick_kinds(cx));
        let root = act!(root, WatchOpenFile, |a, cx| a.watch_open_file(cx));
        let root = act!(root, WatchCopy, |a, cx| a.watch_copy(cx));
        let root = act!(root, WatchNextFailed, |a, cx| a.watch_next_failed(cx));
        let root = act!(root, WatchOnlyFailed, |a, cx| a.watch_only_failed(cx));
        act!(root, WatchAnswer, |a, cx| a.pane_answer(cx))
    }

    /// The page of `w`'s rows, for the session `s`: only what is near the view is drawn.
    fn watch_list(&self, w: &WatchState, s: &SessionInfo, cx: &mut Context<Self>) -> AnyElement {
        let handle = s.handle.clone();
        // The status that came with the entries is as old as they are; the Sessions
        // screen's is live.
        let status = self.store.finder.rows.iter().find(|r| r.id == s.id);
        let working = matches!(
            status.map_or(s.status.as_str(), |r| r.status.as_str()),
            "starting" | "running" | "waiting_approval"
        );
        let pane = w.pane.clone();
        list(
            w.list.clone(),
            cx.processor(move |app: &mut Self, ix: usize, _, cx| {
                let w = app.sessions.reads.get(pane.as_ref());
                let Some((w, r)) = w.and_then(|w| Some((w, w.rows.get(ix)?))) else {
                    return div().into_any_element();
                };
                let open = w.open.contains(&r.id);
                let above = ix.checked_sub(1).and_then(|i| w.rows.get(i));
                let place = flow::Place {
                    ix,
                    above: above.map(|r| r.look),
                    last: ix + 1 == w.rows.len(),
                    selected: ix == w.sel,
                    open,
                    working,
                    // A call's answer shows when outputs are picked or its call is open. A
                    // failed one says why without being asked.
                    answered: w.filters.kinds.has(model::Kind::Result)
                        || r.look == model::Look::Error
                        || above.is_some_and(|a| w.open.contains(&a.id)),
                    pane: pane.clone(),
                };
                flow::row(app, r, &w.content(r, open), &place, &handle, cx)
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full()
        .into_any_element()
    }
}

#[cfg(test)]
mod tests;
