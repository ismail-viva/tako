//! The Sessions screen's chrome, drawn like the design: the filter chips and session cards
//! (avatar, handle, task, checkbox, a three-line mini terminal, status), the toolbar (Attach or
//! Watch, layout, zoom, details) and each pane's frame (grip, number, avatar, handle, status,
//! zoom and detach, a ring in its workspace colour, the orange "Waiting for you" bar and a
//! footer).

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Rgba, StatefulInteractiveElement as _, Styled as _, Window, div, px,
    relative,
};

use super::TermPane;
use super::layout::Layout;
use super::model;
use super::sessions::Filter;
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::components::look;
use crate::components::tooltip::Tooltip;
use crate::store::SessionRow;
use crate::theme::Theme;

/// Lines a card's mini terminal shows.
const PREVIEW_LINES: usize = 3;

/// `c` at `a` opacity.
fn alpha(c: Rgba, a: f32) -> Hsla {
    let mut h = hsla(c);
    h.a = a;
    h
}

/// The status a session waits on you in.
pub(crate) fn waiting(status: &str) -> bool {
    matches!(status, "waiting_approval" | "awaiting_approval")
}

/// What a pane is doing, for its card and footer.
pub(crate) fn mode_label(p: &TermPane) -> &'static str {
    if p.watch_only {
        "Watch only"
    } else if p.watch || p.subscription.is_none() {
        "Watching"
    } else if p.insert {
        "Typing"
    } else {
        "Attached"
    }
}

/// The layout segment's icon.
fn layout_icon(l: Layout) -> crate::components::icon::Glyph {
    match l {
        Layout::Auto => path::GRID,
        Layout::Columns => path::COLUMNS,
        Layout::Rows => path::ROWS,
        Layout::Main => path::MAIN,
    }
}

/// One option of a segmented control with an icon (the design's `.seg .btn`).
fn seg_option(
    t: &Theme,
    id: &'static str,
    on: bool,
    glyph: Option<crate::components::icon::Glyph>,
    label: &str,
) -> gpui::Stateful<gpui::Div> {
    let c = &t.c;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.0))
        .h(px(22.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .text_color(hsla(if on { c.fg } else { c.fg2 }))
        .when(on, |d| d.bg(hsla(c.content)).shadow_sm())
        .when(!on, |d| d.hover(|s| s.text_color(hsla(c.fg))))
        .children(glyph.map(|g| Icon::new(g, if on { c.fg } else { c.fg2 }).size(13.0)))
        .child(label.to_owned())
}

/// The segmented control's track.
fn seg_track(t: &Theme) -> gpui::Div {
    let c = &t.c;
    div()
        .flex()
        .flex_none()
        .items_center()
        .p(px(2.0))
        .gap(px(2.0))
        .rounded(px(7.0))
        .bg(hsla(c.raised2))
        .border(px(0.5))
        .border_color(hsla(c.line2))
}

/// A small raised button (the design's `.btn.btn-s`) with an optional icon and key.
fn small_button(
    t: &Arc<Theme>,
    id: &'static str,
    on: bool,
    glyph: Option<crate::components::icon::Glyph>,
    label: &str,
    keys: String,
) -> gpui::Stateful<gpui::Div> {
    let c = &t.c;
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .text_color(hsla(c.fg))
        .bg(hsla(if on { c.accent_soft } else { c.raised2 }))
        .border(px(0.5))
        .border_color(hsla(if on { c.accent } else { c.line2 }))
        .hover(|s| s.bg(hsla(c.hover)))
        .children(glyph.map(|g| Icon::new(g, c.fg2).size(13.0)))
        .child(label.to_owned())
        .child(Kbd::new(t, keys))
}

impl TakoApp {
    /// The workspace colour of a handle (`nova@SHOP-1.be`), else the accent.
    pub(crate) fn handle_color(&self, handle: &str) -> Rgba {
        handle
            .rsplit_once('.')
            .and_then(|(_, code)| self.ws_color_of(code))
            .unwrap_or(self.theme.c.accent)
    }

    /// A key's hint, or `fallback` when it isn't bound.
    pub(crate) fn hint_or(&self, id: &str, fallback: &str) -> String {
        self.key_hint(id).unwrap_or_else(|| fallback.into())
    }

    /// The strip: filter chips over a card per session, by task then agent.
    pub(crate) fn session_strip(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let all = &self.store.finder.rows;
        let rows: Vec<&SessionRow> = all
            .iter()
            .filter(|r| self.sessions.filter.passes(&r.status))
            .collect();
        let cursor = self.sessions.cursor.min(rows.len().saturating_sub(1));
        let filter = self.sessions.filter;
        let chips = Filter::ALL.iter().enumerate().map(|(i, f)| {
            let f = *f;
            let count = all.iter().filter(|r| f.passes(&r.status)).count();
            let on = f == filter;
            let dot = match f {
                Filter::All => c.gray,
                Filter::Running => c.blue,
                Filter::NeedsYou => c.orange,
                Filter::Stopped => c.gray,
            };
            div()
                .id(("session-filter", i))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(12.0))
                .text_size(px(12.0))
                .bg(hsla(if on { c.accent_soft } else { c.raised2 }))
                .border(px(if on { 1.0 } else { 0.5 }))
                .border_color(hsla(if on { c.accent } else { c.line2 }))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.sessions.filter = f;
                    app.sessions.cursor = 0;
                    app.sessions.strip.scroll_to_item(0);
                    cx.notify();
                }))
                .child(div().size(px(8.0)).rounded_full().bg(hsla(dot)))
                .child(f.label())
                .child(div().text_color(hsla(c.fg3)).child(count.to_string()))
                .into_any_element()
        });
        let chips: Vec<AnyElement> = chips.collect();
        let cards: Vec<AnyElement> = rows
            .iter()
            .enumerate()
            .map(|(i, r)| self.session_card(i, r, i == cursor, cx))
            .collect();
        let count = format!("{} of {} sessions", rows.len(), all.len());
        let body = if cards.is_empty() {
            div()
                .px(px(18.0))
                .py(px(20.0))
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg3))
                .child(if all.is_empty() {
                    "No sessions yet. They start with a task's agents."
                } else {
                    "No sessions match this filter."
                })
                .into_any_element()
        } else {
            div()
                .id("session-strip")
                .track_scroll(&self.sessions.strip)
                .flex()
                .gap(px(10.0))
                .px(px(18.0))
                .pt(px(4.0))
                .pb(px(12.0))
                .overflow_x_scroll()
                .children(cards)
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(18.0))
                    .pt(px(12.0))
                    .pb(px(8.0))
                    .children(chips)
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg3))
                            .child(count),
                    ),
            )
            .child(body)
            .into_any_element()
    }

    /// One session's card (the design's `.scard`).
    fn session_card(
        &self,
        i: usize,
        r: &SessionRow,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let pane = self
            .sessions
            .find(&r.id)
            .and_then(|at| self.sessions.panes.get(at));
        let open = pane.is_some();
        let ws = self.handle_color(&r.handle);
        let task = if r.task.is_empty() {
            r.task_key.clone()
        } else {
            format!("{} · {}", r.task_key, r.task)
        };
        let preview = pane
            .and_then(|p| p.term.as_ref())
            .map(|term| model::preview(term, PREVIEW_LINES))
            .unwrap_or_default();
        let check = div()
            .flex_none()
            .size(px(15.0))
            .rounded(px(4.0))
            .flex()
            .items_center()
            .justify_center()
            .when(open, |d| d.bg(hsla(c.accent)))
            .when(!open, |d| {
                d.bg(hsla(c.content))
                    .border(px(1.3))
                    .border_color(hsla(c.line2))
            })
            .when(open, |d| {
                d.child(Icon::new(path::CHECK, c.accent_fg).size(11.0))
            });
        let mini = div()
            .flex()
            .flex_col()
            .h(px(52.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(hsla(c.term))
            .font(t.fonts.mono.clone())
            .text_size(px(10.5))
            .line_height(px(15.0))
            .text_color(hsla(self.theme.terminal.foreground))
            .children(preview.into_iter().map(|l| div().truncate().child(l)));
        let foot = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_size(px(11.5))
            .child(StatusBadge::new(&t, r.status.clone()))
            .when(pane.is_some_and(|p| p.watch_only), |d| {
                d.child(StatusBadge::new(&t, "closed").label("No worktree"))
            })
            .child(div().flex_1())
            .children(pane.map(|p| {
                div()
                    .text_color(hsla(c.fg2))
                    .font_weight(FontWeight::MEDIUM)
                    .child(mode_label(p))
            }));
        div()
            .id(("session-card", i))
            .flex_none()
            .w(px(236.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(9.0))
            .rounded(px(10.0))
            .bg(hsla(c.raised))
            .hover(|s| s.bg(hsla(c.hover)))
            .map(|d| match (on, open) {
                (true, _) => d.border(px(2.0)).border_color(hsla(c.accent)),
                (false, true) => d.border(px(1.0)).border_color(alpha(ws, 0.55)),
                (false, false) => d.border(px(0.5)).border_color(hsla(c.line2)),
            })
            .when(open, |d| {
                d.border_l(px(3.0)).when(!on, |d| d.border_color(hsla(ws)))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &gpui::MouseDownEvent, _, cx| {
                    app.sessions.cursor = i;
                    if e.click_count >= 2 {
                        app.session_only(cx);
                    } else {
                        app.session_toggle(cx);
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .w_full()
                    .child(self.agent_avatar(&r.agent, 24.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(look::handle(self, &r.handle)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(hsla(c.fg2))
                                    .child(task),
                            ),
                    )
                    .child(check),
            )
            .child(mini)
            .child(foot)
            .into_any_element()
    }

    /// The toolbar under the strip: Attach or Watch, the layout, zoom and the details panel.
    pub(crate) fn sessions_toolbar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let current = self.sessions.layout;
        let zoom = self.sessions.zoom;
        let n = self.sessions.panes.len();
        let watching = self.sessions.cur().is_some_and(|p| p.watch);
        let attach = seg_track(&t)
            .child(
                seg_option(&t, "mode-attach", !watching, Some(path::SESSIONS), "Attach").on_click(
                    cx.listener(|app, _, _, cx| {
                        if app.sessions.cur().is_some_and(|p| p.watch) {
                            app.term_toggle_watch(cx);
                        }
                        cx.notify();
                    }),
                ),
            )
            .child(
                seg_option(&t, "mode-watch", watching, Some(path::WATCH), "Watch")
                    .on_click(cx.listener(|app, _, _, cx| app.go_watch(cx))),
            );
        let layouts = seg_track(&t).children(Layout::ALL.iter().map(|l| {
            let l = *l;
            let id: &'static str = match l {
                Layout::Auto => "layout-auto",
                Layout::Columns => "layout-columns",
                Layout::Rows => "layout-rows",
                Layout::Main => "layout-main",
            };
            seg_option(
                &t,
                id,
                l == current && !zoom,
                Some(layout_icon(l)),
                l.label(),
            )
            .on_click(cx.listener(move |app, _, _, cx| app.set_layout(l, cx)))
        }));
        let label = match (n, zoom) {
            (0, _) => "No panes open".to_owned(),
            (_, true) => "Zoomed on one pane".to_owned(),
            (1, false) => "1 pane".to_owned(),
            (n, false) => format!("{n} panes · {}", current.label()),
        };
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(18.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .child(attach)
            .child(Kbd::new(&t, self.hint_or("session.watch@terminal", "w")))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child(label),
            )
            .child(div().flex_1())
            .child(layouts)
            .child(Kbd::new(&t, self.hint_or("layout.cycle@terminal", "L")))
            .child(
                small_button(
                    &t,
                    "toolbar-zoom",
                    zoom,
                    Some(path::ZOOM),
                    if zoom { "Back to split" } else { "Zoom" },
                    self.hint_or("pane.zoom@terminal", "Z"),
                )
                .on_click(cx.listener(|app, _, _, cx| app.pane_zoom(cx))),
            )
            .child(
                small_button(
                    &t,
                    "toolbar-details",
                    false,
                    Some(path::SIDE_RIGHT),
                    "Details",
                    self.hint_or("inspector.cycle@global", "I"),
                )
                .on_click(cx.listener(|app, _, _, cx| app.cycle_side_panel(cx))),
            )
            .into_any_element()
    }

    /// The open panes in their layout, each in its frame.
    pub(crate) fn panes_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rects = self.sessions.rects();
        let mut out = Vec::new();
        for (i, r) in rects {
            let grid = self.terminal_grid(i, window, cx);
            let Some(frame) = self.pane_frame(i, grid, cx) else {
                continue;
            };
            out.push(
                div()
                    .absolute()
                    .left(relative(r.x))
                    .top(relative(r.y))
                    .w(relative(r.w))
                    .h(relative(r.h))
                    .p(px(4.0))
                    .child(frame),
            );
        }
        div()
            .relative()
            .size_full()
            .children(out)
            .into_any_element()
    }

    /// Pane `i`'s status, from the strip's rows when it has one.
    fn pane_status(&self, p: &TermPane) -> String {
        self.store
            .finder
            .rows
            .iter()
            .find(|row| row.id == p.session)
            .map_or_else(|| p.status.clone(), |row| row.status.clone())
    }

    /// Pane `i` with its header, grid, waiting bar and footer, ringed in its workspace colour.
    fn pane_frame(&self, i: usize, grid: AnyElement, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let p = self.sessions.panes.get(i)?;
        let on = i == self.sessions.focus;
        let ws = self.handle_color(&p.handle);
        let status = self.pane_status(p);
        let wait = waiting(&status).then(|| self.wait_bar(i, cx));
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(px(10.0))
                .bg(hsla(c.term))
                .map(|d| {
                    if on {
                        d.border(px(2.0)).border_color(hsla(ws)).shadow_lg()
                    } else {
                        d.border(px(1.0))
                            .border_color(alpha(ws, 0.35))
                            .opacity(0.82)
                    }
                })
                .child(self.pane_head(i, p, &status, cx))
                .child(div().flex_1().min_h_0().child(grid))
                .children(wait)
                .child(self.pane_foot(p))
                .into_any_element(),
        )
    }

    /// A pane's header (the design's `.phead`).
    fn pane_head(
        &self,
        i: usize,
        p: &TermPane,
        status: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let icon_button = |id: (&'static str, usize), glyph, tip: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.0))
                .rounded(px(5.0))
                .hover(|s| s.bg(hsla(c.hover)))
                .child(Icon::new(glyph, c.fg3).size(13.0))
                .tooltip(Tooltip::text(&t, tip))
        };
        let zoom_tip = if self.sessions.zoom {
            "Back to the split"
        } else {
            "Zoom this pane"
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(7.0))
            .h(px(32.0))
            .pl(px(4.0))
            .pr(px(6.0))
            .border_b_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .child(Icon::new(path::GRIP, c.fg3).size(12.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .min_w(px(16.0))
                    .h(px(16.0))
                    .px(px(3.0))
                    .rounded(px(4.0))
                    .bg(hsla(c.raised2))
                    .font(t.fonts.mono.clone())
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg2))
                    .child((i + 1).to_string()),
            )
            .child(self.agent_avatar(&p.handle, 16.0))
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(look::handle(self, &p.handle)),
            )
            .when(!status.is_empty(), |d| {
                d.child(StatusBadge::new(&t, status.to_owned()))
            })
            .when(p.watch || p.watch_only, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(5.0))
                        .h(px(20.0))
                        .px(px(8.0))
                        .rounded(px(10.0))
                        .bg(alpha(c.gray, 0.15))
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg2))
                        .child(Icon::new(path::WATCH, c.fg2).size(11.0))
                        .child(if p.watch_only {
                            "Watch only"
                        } else {
                            "Read-only"
                        }),
                )
            })
            .child(div().flex_1())
            .child(
                icon_button(("pane-zoom", i), path::ZOOM, zoom_tip).on_click(cx.listener(
                    move |app, _, _, cx| {
                        app.focus_pane(i);
                        app.pane_zoom(cx);
                    },
                )),
            )
            .child(
                icon_button(("pane-close", i), path::CLOSE, "Detach this pane").on_click(
                    cx.listener(move |app, _, _, cx| {
                        app.close_pane(i);
                        cx.notify();
                    }),
                ),
            )
            .into_any_element()
    }

    /// The orange bar of a pane whose session waits on you.
    fn wait_bar(&self, i: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let mut wash = hsla(c.orange);
        wash.a = 0.14;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .bg(hsla(c.raised))
            .border_t_1()
            .border_color(hsla(c.line))
            .text_size(px(12.0))
            .child(div().absolute().inset_0().bg(wash))
            .relative()
            .child(div().size(px(8.0)).rounded_full().bg(hsla(c.orange)))
            .child(
                div()
                    .flex_1()
                    .text_color(hsla(c.fg))
                    .child("Waiting for you"),
            )
            .child(
                small_button(
                    &t,
                    "pane-answer",
                    false,
                    None,
                    "Answer",
                    self.hint_or("terminal.insert@terminal", "i"),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.focus_pane(i);
                    app.term_insert(cx);
                })),
            )
            .into_any_element()
    }

    /// A pane's footer: what it does, the program's title and the grid's size.
    fn pane_foot(&self, p: &TermPane) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let title = p
            .term
            .as_ref()
            .and_then(|term| term.title.clone())
            .unwrap_or_default();
        let size = p
            .term
            .as_ref()
            .map(|term| format!("{}×{}", term.cols, term.rows))
            .unwrap_or_default();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .py(px(5.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .text_size(px(11.0))
            .text_color(hsla(c.fg2))
            .font(t.fonts.mono.clone())
            .child(mode_label(p))
            .child(div().min_w_0().flex_1().truncate().child(title))
            .child(size)
            .into_any_element()
    }
}
