//! Watch mode in a pane of the Sessions screen: `w` swaps each agent's terminal for its
//! session read as a page, in the same pane, with the layout, the agents and the sessions as
//! they were. `w` again brings the terminals back, and each page stays as it was left: its
//! view, its filters and where it was scrolled to.
//!
//! While the focused pane is a page it takes the Watch keys of Settings, Keybindings, the ones
//! the transcript screen has too ([`PAGE_KEYS`]): moving through the entries, opening or
//! folding one, copying it, the view, following, searching, the next failure, answering the
//! agent. Every other key is the Sessions screen's.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};

use super::model::{Group, View};
use super::{Target, WatchState};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::feedback::StateView;
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::connection::{Request, WatchQuery};
use crate::shell::nav::Destination;
use crate::terminal::TermRequest;
use crate::theme::Theme;

/// The most an answer can be.
const ANSWER_MAX: usize = 4000;

impl TakoApp {
    /// Keeps a page for each pane in Watch mode, and asks takod for their entries whenever
    /// what they ask changes (a pane joins or leaves, a filter or a search changes).
    pub(crate) fn pane_pages_sync(&mut self) {
        let shown: Vec<(String, String)> = self
            .sessions
            .panes
            .iter()
            .filter(|p| p.page && !p.shell())
            .map(|p| (p.session.clone(), p.handle.clone()))
            .collect();
        let mut queries = Vec::new();
        for (session, handle) in shown {
            let w = self
                .sessions
                .reads
                .entry(session.clone())
                .or_insert_with(|| {
                    let target = Target::Session {
                        id: session.clone(),
                        handle,
                    };
                    let mut w =
                        WatchState::new(target, Vec::new(), Destination::Sessions, Vec::new());
                    w.inline = Some(session.clone().into());
                    // A pane reads the gist first; `m` shows every entry.
                    w.filters.view = View::Minimal;
                    w
                });
            // Back at the newest entry, nothing is unseen.
            if w.unseen > 0 && w.live() {
                w.unseen = 0;
            }
            if let Some(params) = w.query() {
                w.pending = Some(params.clone());
                queries.push(WatchQuery {
                    params,
                    follow: true,
                });
            }
        }
        // A closed pane's page goes with it.
        let open: Vec<String> = self
            .sessions
            .panes
            .iter()
            .map(|p| p.session.clone())
            .collect();
        self.sessions
            .reads
            .retain(|session, _| open.contains(session));
        if queries != self.sessions.asked {
            if let Some(c) = &self.control {
                c.send(Request::PaneWatch(queries.clone()));
            }
            self.sessions.asked = queries;
        }
    }

    /// A click in pane `session`'s page: the pane takes the focus, then `f` runs.
    fn page_click(
        &self,
        session: &SharedString,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static {
        let session = session.clone();
        cx.listener(move |app, _, _, cx| {
            cx.stop_propagation();
            if let Some(i) = app.sessions.find(&session) {
                app.sessions.focus = i;
            }
            f(app, cx);
        })
    }

    /// Pane `i`'s session as a page: its bar, the entries, and what waits below them.
    pub(crate) fn pane_page(
        &self,
        i: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let Some(w) = self
            .sessions
            .panes
            .get(i)
            .and_then(|p| self.sessions.reads.get(&p.session))
        else {
            return StateView::loading(&t, "Reading the session…").into_any_element();
        };
        let Some((key, s)) = w.inline.clone().zip(w.session()) else {
            return div().into_any_element();
        };
        w.animate(window);
        let body = if !w.loaded {
            StateView::loading(&t, "Reading the session…").into_any_element()
        } else if let Some(e) = &w.error {
            StateView::error(&t, "Can't read this session", format!("{e}.")).into_any_element()
        } else if w.rows().is_empty() && w.filters.any() {
            StateView::empty(&t, "No entries match", "Change the filters or the search.")
                .into_any_element()
        } else if w.rows().is_empty() {
            StateView::empty(&t, "No entries yet", "They show here as the agent works.")
                .into_any_element()
        } else {
            self.watch_list(w, s, cx)
        };
        // Away from the newest entry, a pill says what came and goes back there.
        let away = w.loaded && !w.rows().is_empty() && !(w.live());
        let pill = away.then(|| {
            let words = match w.unseen {
                0 => "Newest".to_owned(),
                1 => "1 new entry".to_owned(),
                n => format!("{n} new entries"),
            };
            div()
                .absolute()
                .bottom(px(10.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id(SharedString::from(format!("page-latest-{key}")))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(28.0))
                        .px(px(12.0))
                        .rounded_full()
                        .bg(hsla(c.accent))
                        .shadow_md()
                        .text_size(px(t.sizes.small))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui::white())
                        .cursor_pointer()
                        .on_click(self.page_click(&key, cx, |app, cx| app.watch_latest(cx)))
                        .child(Icon::new(path::DOWN, gpui::white().into()).size(13.0))
                        .child(words)
                        .child(
                            div()
                                .px(px(4.0))
                                .rounded(px(3.0))
                                .bg(gpui::black().opacity(0.28))
                                .font(t.fonts.mono.clone())
                                .text_size(px(10.5))
                                .child(self.page_hint("list.last", "$")),
                        ),
                )
        });
        div()
            .id(SharedString::from(format!("page-{key}")))
            .size_full()
            .flex()
            .flex_col()
            .bg(hsla(c.content))
            .text_color(hsla(c.fg))
            .child(self.page_bar(&t, w, &key, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .pt(px(6.0))
                    .child(body)
                    .children(pill),
            )
            .children(self.page_answer(&t, w, &key, cx))
            .into_any_element()
    }

    /// The page's bar: the view, the kinds with how many of each, the search and Follow.
    fn page_bar(
        &self,
        t: &Arc<Theme>,
        w: &WatchState,
        key: &SharedString,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let c = &t.c;
        let minimal = w.filters.view == View::Minimal;
        let mut half = |label: &'static str, on: bool, view: View| {
            div()
                .id(SharedString::from(format!("page-view-{label}-{key}")))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(9.0))
                .text_size(px(t.sizes.small))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .when(on, |d| d.bg(wash(c.accent, 0.22)))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .cursor_pointer()
                .on_click(self.page_click(key, cx, move |app, cx| app.watch_set_view(view, cx)))
                .child(label)
        };
        let view = div()
            .flex()
            .flex_none()
            .overflow_hidden()
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(c.line2))
            .child(half("Minimal", minimal, View::Minimal))
            .child(div().w(px(1.0)).bg(hsla(c.line2)))
            .child(half("Everything", !minimal, View::Everything));
        let chip = |id: &str, on: bool| {
            div()
                .id(SharedString::from(format!("page-{id}-{key}")))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .h(px(24.0))
                .px(px(8.0))
                .rounded_full()
                .border_1()
                .border_color(hsla(if on { c.accent } else { c.line2 }))
                .when(on, |d| d.bg(wash(c.accent, 0.16)))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .text_size(px(t.sizes.small - 0.5))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .cursor_pointer()
        };
        let count = |n: usize| {
            div()
                .font(t.fonts.mono.clone())
                .text_size(px(10.5))
                .child(n.to_string())
        };
        let dot = |color| div().size(px(7.0)).rounded_full().bg(hsla(color));
        let kinds = [
            (Group::Message, "Messages", c.gray),
            (Group::ToolCall, "Tools", c.blue),
            (Group::Edit, "Edits", c.orange),
            (Group::Command, "Commands", c.green),
        ];
        let mut bar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_x(px(6.0))
            .gap_y(px(5.0))
            .px(px(8.0))
            .py(px(6.0))
            .border_b_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .child(view)
            .child(Kbd::new(t, self.page_hint("watch.toggle_view", "m")));
        // The kinds are the detail view's: the minimal one stays quiet until something failed.
        if !minimal {
            for (group, label, color) in kinds {
                let on = w.filters.group == Some(group);
                bar = bar.child(
                    chip(label, on)
                        .on_click(self.page_click(key, cx, move |app, cx| {
                            app.watch_change(cx, |w| {
                                let next = (w.filters.group != Some(group)).then_some(group);
                                w.filters.set_group(next);
                            });
                        }))
                        .child(dot(color))
                        .child(label)
                        .child(count(w.counts.get(group))),
                );
            }
        }
        if w.counts.errors > 0 || w.filters.failed {
            bar = bar.child(
                chip("errors", w.filters.failed)
                    .on_click(self.page_click(key, cx, |app, cx| app.watch_only_failed(cx)))
                    .child(Icon::new(path::CLOSE, c.red).size(11.0))
                    .child(div().text_color(hsla(c.red)).child("Failed"))
                    .child(count(w.counts.errors))
                    .child(Kbd::new(t, self.page_hint("watch.next_failed", "e"))),
            );
        }
        let searching = w.typing || !w.filters.search.is_empty();
        let search = chip("search", w.typing)
            .when(searching, |d| d.min_w(px(120.0)))
            .on_click(self.page_click(key, cx, |app, cx| app.watch_search(cx)))
            .child(Icon::new(path::SEARCH, c.fg3).size(12.0))
            .map(|d| {
                if searching {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .text_color(hsla(c.fg))
                            .child(w.filters.search.clone())
                            .when(w.typing, |d| {
                                d.child(div().w(px(1.5)).h(px(13.0)).bg(hsla(c.accent_fg)))
                            }),
                    )
                } else {
                    d.child("Search")
                        .child(Kbd::new(t, self.page_hint("watch.search", "/")))
                }
            });
        let following = w.follow;
        let follow = chip("follow", false)
            .border_color(hsla(if following { c.green } else { c.line2 }))
            .on_click(self.page_click(key, cx, |app, cx| app.watch_toggle_follow(cx)))
            .child(if following {
                dot(c.green)
            } else {
                div()
                    .size(px(7.0))
                    .rounded_full()
                    .border_1()
                    .border_color(hsla(c.fg3))
            })
            .child(if following { "Follow" } else { "Paused" })
            .child(Kbd::new(t, self.page_hint("watch.follow_live", "F")));
        bar.child(div().flex_1()).child(search).child(follow)
    }

    /// The answer box, while one is being written for the agent.
    fn page_answer(
        &self,
        t: &Arc<Theme>,
        w: &WatchState,
        key: &SharedString,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        let c = &t.c;
        let (text, caret) = w.answer.as_ref()?;
        let who = w
            .session()
            .map_or_else(|| key.to_string(), |s| s.handle.clone());
        let weak = cx.entity().downgrade();
        let edit = crate::new_task::Editing::of(*caret, Some(weak), |app, at, extend| {
            if let Some((text, caret)) = app.wmut().and_then(|w| w.answer.as_mut()) {
                caret.place(text, at, extend);
            }
        });
        let words = if text.is_empty() {
            div()
                .flex()
                .items_center()
                .text_color(hsla(c.fg3))
                .child(div().w(px(1.5)).h(px(14.0)).bg(hsla(c.accent_fg)))
                .child("Type an answer for the agent")
                .into_any_element()
        } else {
            crate::new_task::edited_text(t, text, edit)
        };
        Some(
            div()
                .flex()
                .flex_none()
                .flex_col()
                .gap(px(4.0))
                .px(px(10.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(hsla(c.accent_ring))
                .bg(hsla(c.raised))
                .child(
                    div()
                        .min_h(px(30.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(t.radii.input))
                        .border_1()
                        .border_color(hsla(c.accent_ring))
                        .bg(hsla(c.content))
                        .child(words),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(10.0))
                        .text_size(px(t.sizes.small - 0.5))
                        .text_color(hsla(c.fg2))
                        .child(format!("Goes to {who} as if typed in its terminal"))
                        .child(div().flex_1())
                        .child(Kbd::new(t, "enter"))
                        .child("send")
                        .child(Kbd::new(t, "esc"))
                        .child("cancel"),
                ),
        )
    }

    /// `a`: opens the answer box of the focused pane's page.
    pub(crate) fn pane_answer(&mut self, cx: &mut Context<Self>) {
        let live = self
            .sessions
            .cur()
            .is_some_and(|p| p.subscription.is_some() && !p.watch_only);
        if !live {
            let text = self.why_read_only();
            self.toast(text, cx);
            return;
        }
        if let Some(w) = self.wmut() {
            w.typing = false;
            w.answer
                .get_or_insert_with(|| (String::new(), crate::textedit::Caret::default()));
        }
        cx.notify();
    }

    /// A keystroke while an answer is being written; true when used.
    pub(crate) fn pane_answer_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some((text, caret)) = self.wmut().and_then(|w| w.answer.as_mut()) else {
            return false;
        };
        if caret.key(text, ks, false).is_some() {
            cx.notify();
            return true;
        }
        if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(pasted) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let pasted = crate::keys::paste_text(&pasted, false);
                caret.insert(text, &pasted, Some(ANSWER_MAX));
            }
            cx.notify();
            return true;
        }
        let m = ks.modifiers;
        match ks.key.as_str() {
            "escape" => {
                if let Some(w) = self.wmut() {
                    w.answer = None;
                }
            }
            "enter" => {
                let answer = text.trim().to_owned();
                if answer.is_empty() {
                    return true;
                }
                let session = self.sessions.cur().map(|p| p.session.clone());
                if let Some(w) = self.wmut() {
                    w.answer = None;
                    w.set_follow(true);
                }
                if let Some(session) = session {
                    // The words, then Enter on its own: a program reading keys takes a pasted
                    // line break as part of the text.
                    for (text, paste) in [(answer, true), ("\r".to_owned(), false)] {
                        self.term_send(TermRequest::Input {
                            session: session.clone(),
                            text,
                            paste,
                            quiet: false,
                        });
                    }
                    self.toast("Sent to the agent".into(), cx);
                }
            }
            "space" => caret.insert(text, " ", Some(ANSWER_MAX)),
            key => match crate::keys::typed(ks) {
                Some(typed) => caret.insert(text, typed, Some(ANSWER_MAX)),
                // Quit and close-window go on to their bindings; other shortcuts wait.
                None if m.platform || m.control || m.alt => return matches!(key, "q" | "w"),
                None => {}
            },
        }
        cx.notify();
        true
    }

    /// A key for the focused pane's page; false for the Sessions screen's own keys.
    pub(crate) fn pane_page_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        // Half a page, as the terminal scrolls.
        if ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
            match ks.key.as_str() {
                "u" => self.watch_move(-8, cx),
                "d" => self.watch_move(8, cx),
                _ => return false,
            }
            return true;
        }
        // The Watch keys of Settings, Keybindings: the ones the transcript screen has too.
        let Some(run) = PAGE_KEYS
            .iter()
            .find(|(command, _)| self.keymap.is_bound(ks, "watch", command))
            .map(|(_, run)| *run)
        else {
            return false;
        };
        run(self, cx);
        true
    }
}

/// What a key runs on the page.
type Run = fn(&mut TakoApp, &mut Context<TakoApp>);

/// What a pane's page does for each Watch command, by the command's name. A command bound to
/// a sequence of keys (`z a`) works on the transcript screen only: here one key at a time is
/// read, so the Sessions screen's own keys still work around the page.
const PAGE_KEYS: [(&str, Run); 13] = [
    ("list.next", |a, cx| a.watch_move(1, cx)),
    ("list.prev", |a, cx| a.watch_move(-1, cx)),
    ("list.first", |a, cx| a.watch_move(crate::keys::FIRST, cx)),
    ("list.last", |a, cx| a.watch_latest(cx)),
    ("watch.toggle_fold", |a, cx| a.watch_fold(cx)),
    ("watch.copy_entry", |a, cx| a.watch_copy(cx)),
    ("watch.toggle_view", |a, cx| a.watch_toggle_view(cx)),
    ("watch.follow_live", |a, cx| a.watch_toggle_follow(cx)),
    ("watch.search", |a, cx| a.watch_search(cx)),
    ("watch.pick_kinds", |a, cx| {
        a.watch_change(cx, |w| w.filters.cycle_group());
    }),
    ("watch.next_failed", |a, cx| a.watch_next_failed(cx)),
    ("watch.only_failed", |a, cx| a.watch_only_failed(cx)),
    ("watch.answer", |a, cx| a.pane_answer(cx)),
];

impl TakoApp {
    /// The key that runs Watch command `command`, as Settings has it, or `or`.
    pub(crate) fn page_hint(&self, command: &str, or: &str) -> String {
        self.hint_or(&format!("{command}@watch"), or)
    }
}
