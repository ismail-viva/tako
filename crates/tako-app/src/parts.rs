//! The parts of the window that ctrl-h, j, k and l move between: the sidebar, a screen's list and
//! what it shows, the session cards, buttons and panes, and the side panel. Each part marks where
//! it is drawn, so a move goes to what is on that side on screen, and on from the other edge.
//! The plain keys then work in the part they moved to.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    Bounds, Context, IntoElement, Keystroke, ParentElement, Pixels, ScrollHandle, Styled, canvas,
    div, point, px,
};

use crate::app::TakoApp;
use crate::components::hsla;
use crate::components::reveal::Reveal;
use crate::keys::{FIRST, LAST, list_step, plain_key, wrap};
use crate::refs::Picked;
use crate::shell::nav::{Destination, SECTIONS};
use crate::terminal::Scroll;
use crate::terminal::layout::{Direction, Rect, neighbor};
use crate::terminal::sessions::Zone;

/// How far j and k scroll a part that has no list.
const STEP: f32 = 60.0;

/// A part of the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    /// The sidebar's destinations.
    Sidebar,
    /// A screen with no parts of its own.
    Page,
    /// The list at a screen's left.
    List,
    /// What the list's selected item shows.
    Detail,
    /// Sessions: the cards.
    Strip,
    /// Sessions: Attach, Watch and Terminal.
    Modes,
    /// Sessions: an open pane.
    Pane(usize),
    /// The column at the right.
    Panel,
}

/// What the last frame drew, and where.
#[derive(Debug, Default)]
struct Seen {
    parts: Vec<(Part, Bounds<Pixels>)>,
    links: Vec<(Picked, Bounds<Pixels>)>,
}

/// Which part has the keys.
#[derive(Debug, Default)]
pub(crate) struct Parts {
    /// The part a key moved to; none until then, and after a click or on another screen.
    pub(crate) on: Option<Part>,
    /// The sidebar row Enter opens.
    pub(crate) row: usize,
    /// The scroll of a [`Part::Detail`] without a list.
    pub(crate) scroll: ScrollHandle,
    /// Keeps the selected link of a scrolling [`Part::Panel`] in view.
    pub(crate) panel: Reveal,
    seen: Rc<RefCell<Seen>>,
}

impl Parts {
    /// A new frame: what the last one drew is gone.
    pub(crate) fn begin(&self) {
        *self.seen.borrow_mut() = Seen::default();
    }

    /// Another screen shows.
    pub(crate) fn reset(&mut self) {
        self.on = None;
        self.scroll = ScrollHandle::new();
    }

    /// Notes where the element around it is drawn, unseen: each part takes its share of it.
    pub(crate) fn mark(&self, parts: Vec<(Part, Rect)>) -> impl IntoElement + use<> {
        let seen = Rc::clone(&self.seen);
        note(move |b| {
            seen.borrow_mut()
                .parts
                .extend(parts.into_iter().map(|(part, r)| {
                    let at = Bounds {
                        origin: point(
                            b.origin.x + b.size.width * r.x,
                            b.origin.y + b.size.height * r.y,
                        ),
                        size: gpui::size(b.size.width * r.w, b.size.height * r.h),
                    };
                    (part, at)
                }));
        })
    }

    /// Notes where the reference around it is drawn, while the side panel's keys need it: a board
    /// has hundreds.
    pub(crate) fn mark_link(&self, link: &Picked) -> Option<impl IntoElement + use<>> {
        (self.on == Some(Part::Panel)).then(|| {
            let (seen, link) = (Rc::clone(&self.seen), link.clone());
            note(move |b| seen.borrow_mut().links.push((link, b)))
        })
    }

    /// The parts on screen. A whole page counts only when the screen marks nothing inside it.
    fn seen(&self) -> Vec<(Part, Bounds<Pixels>)> {
        let mut all = self.seen.borrow().parts.clone();
        if all
            .iter()
            .any(|(p, _)| !matches!(p, Part::Sidebar | Part::Page | Part::Panel))
        {
            all.retain(|(p, _)| *p != Part::Page);
        }
        all
    }

    /// The references inside `area`'s width, top to bottom (some may be scrolled away).
    fn links_in(&self, area: Bounds<Pixels>) -> Vec<Picked> {
        let mut found: Vec<_> = self
            .seen
            .borrow()
            .links
            .iter()
            .filter(|(_, b)| (area.left()..area.right()).contains(&b.center().x))
            .cloned()
            .collect();
        found.sort_by_key(|(_, b)| (b.top(), b.left()));
        found.into_iter().map(|(l, _)| l).collect()
    }
}

/// An unseen layer over the element around it that tells `f` where it is.
fn note(f: impl FnOnce(Bounds<Pixels>) + 'static) -> impl IntoElement {
    canvas(move |b, _, _| f(b), |_, (), _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

impl TakoApp {
    /// `el` as the part `part`, with a ring while the keys are there. `el` must not scroll itself.
    pub(crate) fn part<E: Styled + ParentElement>(&self, part: Part, el: E) -> E {
        let ring = (self.parts.on == Some(part)).then(|| {
            div()
                .absolute()
                .inset_0()
                .border_2()
                .border_color(hsla(self.theme.c.accent))
        });
        el.relative()
            .child(self.parts.mark(vec![(part, Rect::FULL)]))
            .children(ring)
    }

    /// The part the keys are in, of those on screen.
    fn part_at(&self, seen: &[(Part, Bounds<Pixels>)]) -> Option<Part> {
        // Without a move so far: where the screen's plain keys act.
        let own = if self.on_terminal() && !self.sessions.panes.is_empty() {
            Part::Pane(self.sessions.focus)
        } else if self.on_terminal() {
            Part::Strip
        } else if self.on_settings()
            || self.on_detail()
            || (self.on_projects() && !self.on_projects_overview())
        {
            Part::Detail
        } else {
            Part::List
        };
        [self.parts.on, Some(own), Some(Part::Page)]
            .into_iter()
            .flatten()
            .find(|p| seen.iter().any(|(s, _)| s == p))
    }

    /// Whether something over the screen has the keys.
    fn covered(&self) -> bool {
        self.confirm.is_some()
            || self.field_edit.is_some()
            || self.avatar_open()
            || self.picker.is_some()
            || self.new_task.is_some()
            || self.palette.is_some()
            || self.leader.is_some()
            || (self.inbox_edit.is_some() && self.on_inbox())
    }

    /// ctrl-h, j, k and l (and the leader's `w h/j/k/l`): the keys move to the part on that side,
    /// or past the edge to the one at the other end.
    pub(crate) fn part_move(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if self.covered() {
            return;
        }
        let seen = self.parts.seen();
        let Some(from) = self
            .part_at(&seen)
            .and_then(|at| seen.iter().position(|(p, _)| *p == at))
        else {
            return;
        };
        let (w, h) = seen.iter().fold((1.0_f32, 1.0_f32), |(w, h), (_, b)| {
            (w.max(b.right().into()), h.max(b.bottom().into()))
        });
        let rects: Vec<Rect> = seen
            .iter()
            .map(|(_, b)| Rect {
                x: f32::from(b.left()) / w,
                y: f32::from(b.top()) / h,
                w: f32::from(b.size.width) / w,
                h: f32::from(b.size.height) / h,
            })
            .collect();
        let Some(to) = neighbor(&rects, from, direction).map(|i| seen[i].0) else {
            return;
        };
        match to {
            Part::Sidebar => {
                self.parts.row = destinations()
                    .position(|d| d == self.shell.destination)
                    .unwrap_or(0);
            }
            Part::Strip => self.sessions.zone = Zone::Strip,
            Part::Modes => {
                self.sessions.mode = self.pane_mode();
                self.sessions.zone = Zone::Modes;
            }
            Part::Pane(i) => self.focus_pane(i),
            Part::Page | Part::List | Part::Detail | Part::Panel => {}
        }
        self.picked = None;
        self.parts.on = Some(to);
        cx.notify();
    }

    /// A key in the part the keys moved to; false leaves it to the screen.
    pub(crate) fn part_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let seen = self.parts.seen();
        let Some(on) = self.parts.on.filter(|p| self.part_at(&seen) == Some(*p)) else {
            return false;
        };
        let Some(key) = plain_key(ks).filter(|k| k != "tab") else {
            return false;
        };
        if key == "escape" && !matches!(on, Part::Sidebar | Part::Panel) {
            // The ring goes; the key is still the screen's.
            self.parts.on = None;
            cx.notify();
            return false;
        }
        let step = list_step(ks);
        match on {
            Part::Sidebar | Part::Panel => {
                self.side_key(on, &key, step, &seen, ks, cx);
                true
            }
            Part::List => step.is_some_and(|by| self.part_list(by, cx)),
            Part::Pane(_) => self.pane_key(&key, step, cx),
            Part::Detail => step.is_some_and(|by| self.part_scroll(by, cx)),
            Part::Page | Part::Strip | Part::Modes => false,
        }
    }

    /// A key in the sidebar or the side panel. The screen's own keys do nothing there, so none
    /// acts on what you aren't looking at.
    fn side_key(
        &mut self,
        on: Part,
        key: &str,
        step: Option<isize>,
        seen: &[(Part, Bounds<Pixels>)],
        ks: &Keystroke,
        cx: &mut Context<Self>,
    ) {
        match (key, step) {
            ("escape", _) => {
                self.parts.on = None;
                self.picked = None;
            }
            (k, _) if k == self.keymap.leader => self.open_leader(cx),
            ("enter", _) if on == Part::Sidebar => {
                if let Some(to) = destinations().nth(self.parts.row) {
                    self.go_main(to, cx);
                }
            }
            ("enter", _) => {
                self.ref_key(ks, cx);
            }
            (_, Some(by)) if on == Part::Sidebar => {
                self.parts.row = wrap(self.parts.row, by, destinations().count());
            }
            (_, Some(by)) => {
                let links = seen
                    .iter()
                    .find(|(p, _)| *p == Part::Panel)
                    .map(|(_, b)| self.parts.links_in(*b))
                    .unwrap_or_default();
                let at = links.iter().position(|l| Some(l) == self.picked.as_ref());
                let to = match at {
                    Some(at) => wrap(at, by, links.len()),
                    None if by < 0 && by != FIRST => links.len().saturating_sub(1),
                    None => wrap(0, if by == LAST { LAST } else { FIRST }, links.len()),
                };
                self.picked = links.get(to).cloned();
                self.parts.panel.follow(by);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Moves in the list at the screen's left.
    fn part_list(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        if self.on_needs() {
            self.needs_move(by, cx);
        } else if self.on_inbox() {
            self.inbox_move(by, cx);
        } else if self.on_projects() {
            self.projects_move(by);
        } else if self.on_agents() {
            self.agents_move(by);
        } else if self.on_settings() {
            self.settings_section(by);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    /// A key in the focused pane: j and k scroll it and Enter types into it.
    fn pane_key(&mut self, key: &str, step: Option<isize>, cx: &mut Context<Self>) -> bool {
        // The search box, and what you still type to a session that just ended, come first.
        if self
            .sessions
            .cur()
            .is_none_or(|p| p.search.is_some() || p.lost())
            || self.term_typing()
            || self.sessions.menu.is_some()
        {
            return false;
        }
        match (key, step) {
            // The arrows have their own scroll keys.
            ("up" | "down" | "home" | "end", _) => return false,
            ("enter", _) => self.term_insert(cx),
            (_, Some(FIRST)) => self.term_scroll_key(Scroll::End(true), cx),
            (_, Some(LAST)) => self.term_scroll_key(Scroll::End(false), cx),
            (_, Some(by)) => self.term_scroll_key(Scroll::Line(by < 0), cx),
            _ => return false,
        }
        true
    }

    /// Scrolls what the screen shows beside its list; false where j and k have a list there, or a
    /// form is being filled in.
    fn part_scroll(&mut self, by: isize, cx: &mut Context<Self>) -> bool {
        let handle = if let Some(d) = self.detail.as_ref().filter(|_| self.on_detail()) {
            if d.tab == crate::detail::runs::Tab::Progress {
                return false;
            }
            d.reveal.handle().clone()
        } else if (self.on_needs() && !self.needs.typing)
            || self.on_inbox()
            || (self.on_projects_overview() && self.projects_ui.form.is_none())
        {
            self.parts.scroll.clone()
        } else if self.on_agents() && self.agents_ui.form.is_none() {
            self.agents_ui.page.handle().clone()
        } else {
            return false;
        };
        scroll_by(&handle, by);
        cx.notify();
        true
    }
}

/// Scrolls `handle` by a step up or down, or to an end.
pub(crate) fn scroll_by(handle: &ScrollHandle, by: isize) {
    let most = handle.max_offset().y;
    let at = handle.offset();
    let y = match by {
        FIRST => px(0.0),
        LAST => -most,
        _ => (at.y - px(STEP) * by.signum() as f32).clamp(-most, px(0.0)),
    };
    handle.set_offset(point(at.x, y));
}

/// The sidebar's rows, top to bottom.
fn destinations() -> impl Iterator<Item = Destination> {
    SECTIONS.iter().flat_map(|s| s.items.iter().copied())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::{Entity, TestAppContext, VisualTestContext};

    use super::*;
    use crate::connection::Request;
    use crate::terminal::TermRequest;
    use crate::terminal::layout::Layout;

    fn press(cx: &mut VisualTestContext, keys: &str) {
        cx.simulate_keystrokes(keys);
        cx.update(|window, cx| window.draw(cx).clear(cx));
    }

    fn at(view: &Entity<TakoApp>, cx: &VisualTestContext) -> Part {
        view.read_with(cx, |app, _| app.part_at(&app.parts.seen()).unwrap())
    }

    /// On every screen ctrl-l and ctrl-h go round, by way of the sidebar and the screen's parts.
    #[gpui::test]
    fn every_screen_goes_round_with_the_sidebar(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(20, cx);
        for to in Destination::ALL {
            for key in ["ctrl-l", "ctrl-h"] {
                view.update(cx, |app, cx| {
                    app.go_main(to, cx);
                    app.parts.on = None;
                });
                cx.update(|window, cx| window.draw(cx).clear(cx));
                let mut round = vec![at(&view, cx)];
                loop {
                    press(cx, key);
                    let next = at(&view, cx);
                    if round.contains(&next) {
                        break;
                    }
                    round.push(next);
                }
                assert!(round.contains(&Part::Sidebar), "{to:?} {round:?}");
                assert!(round.len() > 1, "{to:?} {round:?}");
            }
        }
    }

    /// In Sessions the moves go from pane to pane, on to the cards, buttons, sidebar and side
    /// panel, also with one pane zoomed; in Insert mode the keys are the program's.
    #[gpui::test]
    fn sessions_move_between_panes_and_past_them(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(1, cx);
        view.update(cx, |app, cx| {
            let picked: Vec<_> = (1..=2)
                .map(|i| (format!("s{i}"), format!("agent{i}@SHOP-1")))
                .collect();
            app.attach_sessions(&picked, false, cx);
            app.sessions.layout = Layout::Columns;
        });
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        press(cx, "ctrl-l");
        let focus = |cx: &VisualTestContext| view.read_with(cx, |app, _| app.sessions.focus);
        assert_eq!((at(&view, cx), focus(cx)), (Part::Pane(1), 1));
        for part in [Part::Panel, Part::Sidebar, Part::Pane(0), Part::Pane(1)] {
            press(cx, "ctrl-l");
            assert_eq!(at(&view, cx), part);
        }
        for part in [Part::Modes, Part::Strip, Part::Pane(0)] {
            press(cx, "ctrl-k");
            assert!(
                at(&view, cx) == part
                    || matches!((at(&view, cx), part), (Part::Pane(_), Part::Pane(_))),
                "{part:?}"
            );
        }
        // j goes from the cards to the buttons and the part goes along.
        press(cx, "ctrl-j j");
        assert_eq!(at(&view, cx), Part::Modes);
        press(cx, "ctrl-j");
        view.update(cx, |app, _| {
            app.focus_pane(0);
            app.parts.on = None;
            app.sessions.zoom = true;
        });
        press(cx, "ctrl-l");
        assert_eq!((at(&view, cx), focus(cx)), (Part::Pane(1), 1), "zoomed");

        view.update(cx, |app, _| {
            for (i, p) in app.sessions.panes.iter_mut().enumerate() {
                p.subscription = Some(i as u64);
                p.insert = i == 1;
            }
        });
        while asked.try_recv().is_ok() {}
        press(cx, "ctrl-l");
        assert_eq!(at(&view, cx), Part::Pane(1));
        let typed = std::iter::from_fn(|| asked.try_recv().ok())
            .any(|r| matches!(r, Request::Term(TermRequest::Input { text, .. }) if text == "\x0c"));
        assert!(typed, "ctrl-l went to the program");
    }

    /// The plain keys work in the part they moved to, and only there.
    #[gpui::test]
    fn plain_keys_act_in_their_part(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(20, cx);
        view.update(cx, |app, cx| app.go_main(Destination::Settings, cx));
        press(cx, "ctrl-h");
        assert_eq!(at(&view, cx), Part::List);
        let section = |cx: &VisualTestContext| view.read_with(cx, |app, _| app.settings_ui.section);
        let first = section(cx);
        press(cx, "j");
        assert_eq!(section(cx), first + 1);

        // The sidebar: the screen's keys rest, and Enter opens the row.
        press(cx, "ctrl-h 5");
        assert_eq!((at(&view, cx), section(cx)), (Part::Sidebar, first + 1));
        press(cx, "j enter");
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.shell.destination,
                Destination::Dashboard,
                "past the last row"
            );
            assert_eq!(app.parts.on, None);
        });
        press(cx, "ctrl-h");
        press(cx, "escape");
        assert_eq!(at(&view, cx), Part::Page);
        press(cx, "ctrl-h");
        let row = cx.debug_bounds("sidebar-top").unwrap().center();
        cx.simulate_click(row, gpui::Modifiers::none());
        assert_eq!(
            view.read_with(cx, |app, _| app.parts.on),
            None,
            "a click ends it"
        );
    }

    /// In the side panel j and k pick what it names and Enter opens it.
    #[gpui::test]
    fn the_side_panel_opens_what_it_names(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(20, cx);
        view.update(cx, |app, cx| {
            app.store.finder.rows = vec![crate::store::SessionRow {
                id: "s1".into(),
                handle: "nova@SHOP-1".into(),
                task_key: "SHOP-1".into(),
                status: "running".into(),
                ..Default::default()
            }];
            app.go_main(Destination::Sessions, cx);
        });
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        press(cx, "ctrl-l");
        assert_eq!(at(&view, cx), Part::Panel);
        press(cx, "j");
        assert!(view.read_with(cx, |app, _| app.picked.is_some()));
        press(cx, "enter");
        assert!(view.read_with(cx, |app, _| app.on_detail()));
    }
}
