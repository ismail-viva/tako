//! Watch mode's controls around the transcript: the header, the filters with their menus, the
//! search field and the footer. Each does with a click what its key does; a filter's key picks
//! the next value, and its click opens the list of them.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, CursorStyle, Div, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, anchored, deferred, div, point, px,
};
use tako_proto::transcript::SessionInfo;

use super::WatchState;
use super::model::{self, Group, View};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::button::Button;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::segmented::Segmented;
use crate::components::tooltip::Tooltip;
use crate::components::{hsla, pop_shadow};
use crate::theme::Theme;

/// The filter whose list is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    /// Kinds of entry (f).
    Kind,
    /// Tools (t).
    Tool,
    /// Files (p).
    File,
}

impl Pick {
    const ALL: [Self; 3] = [Self::Kind, Self::Tool, Self::File];

    /// The button's id.
    fn id(self) -> &'static str {
        match self {
            Self::Kind => "watch-kinds",
            Self::Tool => "watch-tool",
            Self::File => "watch-file",
        }
    }

    /// Its key, by hint id, and what it is without one.
    fn key(self) -> (&'static str, &'static str) {
        match self {
            Self::Kind => ("watch.pick_kinds@watch", "f"),
            Self::Tool => ("watch.filter_tool@watch", "t"),
            Self::File => ("watch.filter_path@watch", "p"),
        }
    }

    /// Its list: every value first, then each one.
    fn options(self, w: &WatchState) -> Vec<String> {
        let (all, rest) = match self {
            Self::Kind => (
                "All kinds",
                Group::ALL.iter().map(|g| g.label().to_owned()).collect(),
            ),
            Self::Tool => ("Any tool", w.tools.clone()),
            Self::File => ("Any file", w.paths.clone()),
        };
        std::iter::once(all.to_owned()).chain(rest).collect()
    }

    /// The chosen row of [`Self::options`].
    fn chosen(self, w: &WatchState) -> usize {
        let at = |all: &[String], on: Option<&String>| {
            on.and_then(|x| all.iter().position(|o| o == x))
                .map_or(0, |i| i + 1)
        };
        match self {
            Self::Kind => w
                .filters
                .group
                .and_then(|g| Group::ALL.iter().position(|x| *x == g))
                .map_or(0, |i| i + 1),
            Self::Tool => at(&w.tools, w.filters.tool.as_ref()),
            Self::File => at(&w.paths, w.filters.path.as_ref()),
        }
    }

    /// The button's text.
    fn label(self, w: &WatchState) -> String {
        match self {
            Self::Kind => format!("Kinds: {}", w.filters.group.map_or("all", Group::label)),
            Self::Tool => format!("Tool: {}", w.filters.tool.as_deref().unwrap_or("any")),
            Self::File => format!(
                "File: {}",
                w.filters.path.as_deref().map_or("any", |p| split(p).1)
            ),
        }
    }

    /// Whether it narrows the transcript.
    fn set(self, w: &WatchState) -> bool {
        match self {
            Self::Kind => w.filters.group.is_some(),
            Self::Tool => w.filters.tool.is_some(),
            Self::File => w.filters.path.is_some(),
        }
    }
}

/// A path's directory and file name.
fn split(path: &str) -> (&str, &str) {
    match path.rfind(['/', '\\']) {
        Some(i) if i + 1 < path.len() => (&path[..i], &path[i + 1..]),
        _ => ("", path),
    }
}

impl TakoApp {
    /// A click in a filter's list.
    fn watch_choose(&mut self, pick: Pick, i: usize, cx: &mut Context<Self>) {
        self.watch_change(cx, |w| {
            let one = i.checked_sub(1);
            match pick {
                Pick::Kind => w
                    .filters
                    .set_group(one.and_then(|i| Group::ALL.get(i)).copied()),
                Pick::Tool => w.filters.tool = one.and_then(|i| w.tools.get(i)).cloned(),
                Pick::File => w.filters.path = one.and_then(|i| w.paths.get(i)).cloned(),
            }
        });
    }

    /// Who is on show and how: following or not, minimal or everything.
    pub(super) fn watch_header(
        &self,
        w: &WatchState,
        s: &SessionInfo,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let this = cx.entity().downgrade();
        let view = Segmented::new(
            t,
            "watch-view",
            ["Everything", "Minimal"],
            usize::from(w.filters.view == View::Minimal),
        )
        .on_select(move |i, _, cx| {
            let view = if i == 0 {
                View::Everything
            } else {
                View::Minimal
            };
            let _gone = this.update(cx, |app, cx| app.watch_set_view(view, cx));
        });
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(s.handle.clone()),
            )
            .children(self.agent_cli_logo(&s.handle, 16.0))
            .when(!s.status.is_empty(), |d| {
                d.child(StatusBadge::new(t, s.status.clone()))
            })
            .child(
                div()
                    .px(px(8.0))
                    .py(px(1.0))
                    .rounded(px(8.0))
                    .bg(hsla(c.raised2))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg2))
                    .child("Read-only"),
            )
            .child(div().flex_1())
            .child(
                chip(
                    t,
                    "watch-follow",
                    Some(if w.follow { path::FOLLOW } else { path::PAUSE }),
                    if w.follow { "Following" } else { "Paused" },
                    w.follow,
                )
                .child(Kbd::new(t, self.hint_or("watch.follow_live@watch", "F")))
                .tooltip(Tooltip::text(
                    t,
                    if w.follow {
                        "Pause: stay here while new entries come"
                    } else {
                        "Follow new entries"
                    },
                ))
                .on_click(cx.listener(|app, _, _, cx| app.watch_toggle_follow(cx))),
            )
            .child(view)
            .child(
                div()
                    .id("watch-view-key")
                    .cursor_pointer()
                    .tooltip(Tooltip::text(t, "Everything or minimal"))
                    .on_click(cx.listener(|app, _, _, cx| app.watch_toggle_view(cx)))
                    .child(Kbd::new(t, self.hint_or("watch.toggle_view@watch", "m"))),
            )
            .into_any_element()
    }

    /// The filters, the search field and how many entries match.
    pub(super) fn watch_filters(
        &self,
        w: &WatchState,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let picks = Pick::ALL.map(|p| {
            let (id, or) = p.key();
            div()
                .relative()
                .flex_none()
                .child(
                    chip(t, p.id(), None, &p.label(w), p.set(w) || w.menu == Some(p))
                        .child(Icon::new(path::DOWN, c.fg3).size(11.0))
                        .child(Kbd::new(t, self.hint_or(id, or)))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            if let Some(w) = app.watch.as_mut() {
                                w.typing = false;
                                w.menu = Some(p);
                            }
                            cx.notify();
                        })),
                )
                .when(w.menu == Some(p), |d| {
                    d.child(self.watch_menu(w, p, window, cx))
                })
        });
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .children(picks)
            .child(self.watch_search_field(w, cx))
            .when(w.filters.any(), |d| {
                d.child(
                    chip(t, "watch-clear", Some(path::CLOSE), "Clear", false)
                        .tooltip(Tooltip::text(t, "Show every entry"))
                        .on_click(cx.listener(|app, _, _, cx| app.watch_clear(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(model::count_line(w.rows.len(), w.answered, w.filters.any())),
            )
            .into_any_element()
    }

    fn watch_search_field(&self, w: &WatchState, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let text = &w.filters.search;
        let shown: SharedString = match (w.typing, text.is_empty()) {
            (true, _) => format!("{text}▏").into(),
            (false, true) => "Search".into(),
            (false, false) => text.clone().into(),
        };
        div()
            .id("watch-search")
            .debug_selector(|| "watch-search".into())
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .min_w(px(170.0))
            .max_w(px(320.0))
            .h(px(26.0))
            .px(px(9.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(hsla(if w.typing || !text.is_empty() {
                c.accent_ring
            } else {
                c.line2
            }))
            .bg(hsla(c.raised))
            .cursor(CursorStyle::IBeam)
            .text_size(px(t.sizes.small))
            .on_click(cx.listener(|app, _, _, cx| app.watch_search(cx)))
            .child(Icon::new(path::SEARCH, c.fg3).size(13.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(hsla(if text.is_empty() && !w.typing {
                        c.fg3
                    } else {
                        c.fg
                    }))
                    .child(shown),
            )
            .map(|d| {
                if text.is_empty() {
                    d.child(Kbd::new(t, self.hint_or("watch.search@watch", "/")))
                } else {
                    d.child(
                        div()
                            .id("watch-search-clear")
                            .debug_selector(|| "watch-search-clear".into())
                            .flex()
                            .flex_none()
                            .items_center()
                            .justify_center()
                            .size(px(18.0))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(hsla(c.hover)))
                            .child(Icon::new(path::CLOSE, c.fg3).size(12.0))
                            .on_click(cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.watch_change(cx, |w| {
                                    w.typing = false;
                                    w.filters.search.clear();
                                });
                            })),
                    )
                }
            })
            .into_any_element()
    }

    /// `pick`'s list, under its button. A press anywhere else only closes it.
    fn watch_menu(
        &self,
        w: &WatchState,
        pick: Pick,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = &self.theme;
        let c = t.c;
        let chosen = pick.chosen(w);
        let rows = pick.options(w).into_iter().enumerate().map(|(i, option)| {
            let (dir, name) = if pick == Pick::File && i > 0 {
                split(&option)
            } else {
                ("", option.as_str())
            };
            let on = i == chosen;
            div()
                .id(("watch-option", i))
                .debug_selector(move || format!("watch-option-{i}"))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(7.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(5.0))
                .text_color(hsla(c.fg))
                .hover(move |s| s.bg(hsla(c.accent)).text_color(gpui::white()))
                .child(
                    div()
                        .flex_none()
                        .w(px(13.0))
                        .when(on, |d| d.child(Icon::new(path::CHECK, c.fg2).size(13.0))),
                )
                .child(div().flex_none().child(name.to_owned()))
                .when(!dir.is_empty(), |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .opacity(0.65)
                            .child(dir.to_owned()),
                    )
                })
                .on_click(cx.listener(move |app, _, _, cx| app.watch_choose(pick, i, cx)))
        });
        let list = div()
            .id("watch-menu")
            .occlude()
            .flex()
            .flex_col()
            .min_w(px(200.0))
            .max_w(px(460.0))
            .max_h(px(340.0))
            .overflow_y_scroll()
            .p(px(5.0))
            .rounded(px(t.radii.panel + 1.0))
            .bg(hsla(c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .children(rows);
        let close = cx.listener(|app: &mut Self, _: &gpui::MouseDownEvent, _, cx| {
            cx.stop_propagation();
            if let Some(w) = app.watch.as_mut() {
                w.menu = None;
            }
            cx.notify();
        });
        let room = window.viewport_size();
        let shade = div()
            .id("watch-menu-shade")
            .occlude()
            .w(room.width)
            .h(room.height)
            .on_any_mouse_down(close);
        div()
            .absolute()
            .top(px(30.0))
            .left_0()
            .child(
                deferred(anchored().position(point(px(0.0), px(0.0))).child(shade))
                    .with_priority(1),
            )
            .child(deferred(anchored().snap_to_window().child(list)).with_priority(2))
    }

    /// What acts on the selected entry, and the ways out.
    pub(super) fn watch_footer(&self, w: &WatchState, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let row = w.rows.get(w.sel);
        let open = row.is_some_and(|r| w.open.contains(&r.id));
        let act = |id: &'static str, key: String, label: &'static str, off: bool| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .px(px(5.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .text_color(hsla(c.fg3))
                .child(Kbd::new(t, key))
                .child(label)
                .map(|d| {
                    if off {
                        d.opacity(0.45)
                    } else {
                        d.cursor_pointer()
                            .hover(|s| s.bg(hsla(c.hover)).text_color(hsla(c.fg)))
                    }
                })
        };
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(6.0))
            .text_size(px(t.sizes.small))
            .child(
                act(
                    "watch-fold",
                    self.hint_or("watch.toggle_fold@watch", "z a"),
                    if open { "show less" } else { "show more" },
                    row.is_none_or(|r| !open && w.content(r, false).hidden == 0),
                )
                .on_click(cx.listener(|app, _, _, cx| app.watch_fold(cx))),
            )
            .child(
                act(
                    "watch-open-file",
                    self.hint_or("watch.open_file@watch", "o"),
                    "open the file",
                    row.is_none_or(|r| r.file.is_none()),
                )
                .on_click(cx.listener(|app, _, _, cx| app.watch_open_file(cx))),
            )
            .child(
                act(
                    "watch-copy",
                    self.hint_or("watch.copy_entry@watch", "y"),
                    "copy",
                    row.is_none(),
                )
                .on_click(cx.listener(|app, _, _, cx| app.watch_copy(cx))),
            )
            .child(div().flex_1())
            .child(
                act(
                    "watch-terminals",
                    self.hint_or("session.attach@watch", "w"),
                    "terminals",
                    false,
                )
                .on_click(cx.listener(|app, _, _, cx| app.watch_attach_key(cx))),
            )
            .child(
                act("watch-back", "esc".into(), "back", false)
                    .on_click(cx.listener(|app, _, _, cx| app.close_watch(cx))),
            )
            .into_any_element()
    }

    /// Back, for a screen with nothing else on it.
    pub(super) fn watch_back_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new(&self.theme, "watch-back", "Back")
            .shortcut("esc")
            .on_click(cx.listener(|app, _, _, cx| app.close_watch(cx)))
    }
}

/// A button of the bar, pressed in while `on`.
fn chip(
    t: &Arc<Theme>,
    id: &'static str,
    glyph: Option<Glyph>,
    label: &str,
    on: bool,
) -> Stateful<Div> {
    let c = &t.c;
    let color = if on { c.accent_fg } else { c.fg2 };
    div()
        .id(id)
        .debug_selector(move || id.into())
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(26.0))
        .px(px(9.0))
        .rounded(px(7.0))
        .border_1()
        .border_color(hsla(if on { c.accent_ring } else { c.line2 }))
        .cursor_pointer()
        .map(|d| {
            if on {
                d.bg(hsla(c.accent_soft)).hover(|s| s.opacity(0.85))
            } else {
                d.bg(hsla(c.raised)).hover(|s| s.bg(hsla(c.hover)))
            }
        })
        .text_size(px(t.sizes.small))
        .text_color(hsla(color))
        .children(glyph.map(|g| Icon::new(g, color).size(13.0)))
        .child(div().max_w(px(260.0)).truncate().child(label.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn a_path_splits_into_its_directory_and_name() {
        assert_eq!(split("src/a/export.rs"), ("src/a", "export.rs"));
        assert_eq!(split(r"C:\shop\export.rs"), (r"C:\shop", "export.rs"));
        assert_eq!(split("export.rs"), ("", "export.rs"));
        assert_eq!(split("src/"), ("", "src/"));
    }
}
