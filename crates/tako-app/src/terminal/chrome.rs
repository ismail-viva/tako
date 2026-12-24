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
use super::sessions::{Filter, Mode, Zone};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::components::look;
use crate::components::tooltip::Tooltip;
use crate::parts::Part;
use crate::session_tabs::lineage;
use crate::store::SessionRow;
use crate::theme::Theme;

/// The window width from which the Sessions screen shows its side panel.
pub(crate) const PANEL_ROOM: f32 = 1000.0;

/// How much of the chrome a window has room for: the terminals come first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fit {
    /// Session cards are one line, without their mini terminal.
    pub(crate) low: bool,
    /// Only the cards stay above the panes: no filter chips and no toolbar.
    pub(crate) tiny: bool,
    /// The toolbar's buttons are icons.
    pub(crate) narrow: bool,
    /// The layouts are icons, with no count of the panes beside them.
    pub(crate) snug: bool,
}

/// The toolbar's width with every label.
const TOOLBAR: f32 = 1140.0;

impl Fit {
    /// For a window of this size, with `sides` of its width taken by the sidebar and the panel.
    #[must_use]
    pub(crate) fn of(width: f32, height: f32, sides: f32) -> Self {
        Self {
            low: height < 760.0,
            tiny: height < 480.0,
            narrow: width < PANEL_ROOM,
            snug: width - sides < TOOLBAR,
        }
    }
}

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

/// What a pane's keys do, for its card and footer.
pub(crate) fn mode_label(p: &TermPane) -> &'static str {
    if p.typing() {
        "Insert"
    } else if p.attached() {
        "Normal"
    } else if p.subscription.is_none() && p.live {
        "Attaching"
    } else if p.subscription.is_none() {
        "Not running"
    } else {
        "Watch"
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
        .debug_selector(move || id.into())
        .flex()
        .flex_none()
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
        .when(!label.is_empty(), |d| d.child(label.to_owned()))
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
        .debug_selector(move || id.into())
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
        .when(!label.is_empty(), |d| d.child(label.to_owned()))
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
    pub(crate) fn session_strip(&mut self, fit: Fit, cx: &mut Context<Self>) -> AnyElement {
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
                .flex_none()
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
            .map(|(i, r)| self.session_card(i, r, i == cursor, fit, cx))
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
                .gap(px(if fit.low { 6.0 } else { 10.0 }))
                .px(px(if fit.low { 12.0 } else { 18.0 }))
                .pt(px(if fit.tiny { 6.0 } else { 4.0 }))
                .pb(px(if fit.low { 6.0 } else { 12.0 }))
                .overflow_x_scroll()
                .children(cards)
                .into_any_element()
        };
        let strip = div()
            .flex()
            .flex_none()
            .flex_col()
            .when(!fit.tiny, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(if fit.low { 12.0 } else { 18.0 }))
                        .pt(px(if fit.low { 8.0 } else { 12.0 }))
                        .pb(px(if fit.low { 6.0 } else { 8.0 }))
                        .overflow_hidden()
                        .children(chips)
                        .child(div().flex_1())
                        .when(!fit.narrow, |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.0))
                                    .text_color(hsla(c.fg3))
                                    .child(count),
                            )
                        }),
                )
            })
            .child(body);
        self.part(Part::Strip, strip).into_any_element()
    }

    /// One session's card (the design's `.scard`).
    fn session_card(
        &self,
        i: usize,
        r: &SessionRow,
        on: bool,
        fit: Fit,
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
        let check = look::check(&t, open);
        let mini = div()
            .flex()
            .flex_col()
            .h(px(52.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(hsla(self.theme.terminal.background))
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
            .debug_selector(|| format!("session-card-{}", r.id))
            .flex_none()
            .w(px(if fit.low { 212.0 } else { 236.0 }))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(if fit.low { 5.0 } else { 9.0 }))
            .rounded(px(if fit.low { 8.0 } else { 10.0 }))
            .bg(hsla(c.raised))
            .hover(|s| s.bg(hsla(c.hover)))
            .map(|d| match (on, open) {
                // Still the one Attach, Watch and Terminal act on, with the keys over there.
                (true, _) if self.sessions.zone == Zone::Modes => {
                    d.border(px(2.0)).border_color(alpha(c.accent, 0.5))
                }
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
                    app.sessions.zone = Zone::Strip;
                    if let Some((id, _)) = app.selected_row()
                        && let Some(at) = app.sessions.find(&id)
                    {
                        app.focus_pane(at);
                    }
                    if e.click_count >= 2 {
                        app.session_only(cx);
                    }
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .w_full()
                    .child(self.agent_avatar(&r.agent, if fit.low { 18.0 } else { 24.0 }))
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
                            .when(!fit.low, |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.5))
                                        .text_color(hsla(c.fg2))
                                        .child(task),
                                )
                            }),
                    )
                    .when(fit.low, |d| d.child(StatusBadge::new(&t, r.status.clone())))
                    .child(
                        div()
                            .id(("session-check", i))
                            .debug_selector(|| format!("session-check-{}", r.id))
                            .p(px(4.0))
                            .m(px(-4.0))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.sessions.cursor = i;
                                    app.sessions.zone = Zone::Strip;
                                    app.session_toggle(cx);
                                }),
                            )
                            .child(check),
                    ),
            )
            .when(!fit.low, |d| d.child(mini).child(foot))
            .into_any_element()
    }

    /// The toolbar under the strip: Attach or Watch, the layout, zoom and the details panel.
    pub(crate) fn sessions_toolbar(&mut self, fit: Fit, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let current = self.sessions.layout;
        let zoom = self.sessions.zoom;
        let n = self.sessions.panes.len();
        let now = self.pane_mode();
        // The button the keys are on has a ring; its room is always there.
        let keyed = (self.sessions.zone == Zone::Modes).then_some(self.sessions.mode);
        let ring = |m: Mode| {
            if keyed == Some(m) {
                hsla(c.accent)
            } else {
                gpui::transparent_black()
            }
        };
        let tip = |what: &str, id: &str, or: &str| {
            Tooltip::text(&t, format!("{what} ({})", self.hint_or(id, or)))
        };
        let attach = seg_track(&t)
            .child(
                seg_option(
                    &t,
                    "mode-attach",
                    now == Mode::Attach,
                    Some(path::ATTACH),
                    "Attach",
                )
                .border_1()
                .border_color(ring(Mode::Attach))
                .tooltip(tip("The task's agents", "session.attach@terminal", "a"))
                .on_click(cx.listener(|app, _, _, cx| {
                    if app.sessions.cur().is_some_and(TermPane::shell) {
                        app.attach_key(cx);
                    } else if !app.sessions.panes.is_empty() {
                        app.panes_watch(false, cx);
                    }
                    cx.notify();
                })),
            )
            .child(
                seg_option(
                    &t,
                    "mode-watch",
                    now == Mode::Watch,
                    Some(path::WATCH),
                    "Watch",
                )
                .border_1()
                .border_color(ring(Mode::Watch))
                .tooltip(tip(
                    "Watch these agents here, read-only",
                    "session.watch@terminal",
                    "w",
                ))
                .on_click(cx.listener(|app, _, _, cx| app.panes_watch(true, cx))),
            )
            .child(
                seg_option(
                    &t,
                    "mode-terminal",
                    now == Mode::Terminal,
                    Some(path::SESSIONS),
                    "Terminal",
                )
                .border_1()
                .border_color(ring(Mode::Terminal))
                .tooltip(tip(
                    "Your shell in its workspaces",
                    "session.shell@terminal",
                    "t",
                ))
                .on_click(cx.listener(|app, _, _, cx| app.terminal_key_task(cx))),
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
                if fit.snug { "" } else { l.label() },
            )
            .tooltip(Tooltip::text(&t, l.label()))
            .on_click(cx.listener(move |app, _, _, cx| app.set_layout(l, cx)))
        }));
        let label = match (n, zoom) {
            (0, _) => "No panes open".to_owned(),
            (_, true) => "Zoomed on one pane".to_owned(),
            (1, false) => "1 pane".to_owned(),
            (n, false) => format!("{n} panes · {}", current.label()),
        };
        let bar = div()
            .flex()
            .items_center()
            .flex_none()
            .gap(px(10.0))
            .px(px(if fit.low { 12.0 } else { 18.0 }))
            .py(px(if fit.low { 5.0 } else { 8.0 }))
            .border_t_1()
            .border_color(hsla(c.line))
            .child(attach)
            .when(!fit.snug, |d| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child(label),
                )
            })
            .child(div().flex_1())
            .child(layouts)
            .child(Kbd::new(&t, self.hint_or("layout.cycle@terminal", "L")))
            .child(
                small_button(
                    &t,
                    "toolbar-zoom",
                    zoom,
                    Some(path::ZOOM),
                    match (fit.narrow, zoom) {
                        (true, _) => "",
                        (_, true) => "Back to split",
                        (_, false) => "Zoom",
                    },
                    self.hint_or("pane.zoom@terminal", "Z"),
                )
                .on_click(cx.listener(|app, _, _, cx| app.pane_zoom(cx))),
            )
            .when(!fit.narrow, |d| {
                d.child(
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
            });
        self.part(Part::Modes, bar).into_any_element()
    }

    /// The open panes in their layout, each in its frame.
    pub(crate) fn panes_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.pane_pages_sync();
        let rects = self.sessions.rects();
        let mut out = Vec::new();
        for (i, r) in rects {
            // Watch mode reads the session as a page where its terminal was.
            let page = self
                .sessions
                .panes
                .get(i)
                .is_some_and(|p| p.page && !p.shell());
            let grid = if page {
                self.pane_page(i, window, cx)
            } else {
                self.terminal_grid(i, window, cx)
            };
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
        // Zoomed, the others keep their places: a move goes to them as in the split.
        let places = self.sessions.split().into_iter().enumerate();
        let places = places.map(|(i, r)| (Part::Pane(i), r)).collect();
        div()
            .relative()
            .size_full()
            .children(out)
            .child(self.parts.mark(places))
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
        let tabs = (!p.shell())
            .then(|| lineage(self.store.work.as_deref(), &p.handle))
            .and_then(|all| {
                // A page may read an earlier session than the pane's own.
                let read = self.sessions.reads.get(&p.session).filter(|_| p.page);
                let on = read.and_then(crate::watch::WatchState::session);
                let on = on.map_or(p.session.as_str(), |s| s.id.as_str());
                let pane = p.session.clone();
                self.session_tabs(&format!("pane-{i}"), &all, on, move |app, s, cx| {
                    app.pane_tab(&pane, s, cx);
                })
            });
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .rounded(px(10.0))
                // On window glass the grid's own tint is the only one, and a shadow would show
                // through the pane.
                .when(!t.glass.window(), |d| d.bg(hsla(c.term)))
                .map(|d| {
                    if on {
                        d.border(px(2.0))
                            .border_color(hsla(ws))
                            .when(!t.glass.window(), gpui::Styled::shadow_lg)
                    } else {
                        // The padding makes up for the thinner border: moving the focus must
                        // not resize the grids, or every program would draw itself again.
                        d.border(px(1.0))
                            .p(px(1.0))
                            .border_color(alpha(ws, 0.35))
                    }
                })
                .child(self.pane_head(i, p, &status, cx))
                .children(tabs)
                // Only the text fades, over the terminal's (or the page's) own color: a light
                // theme must not wash the whole pane out.
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .bg(t.glass.pane(if p.page {
                            c.content
                        } else {
                            t.terminal.background
                        }))
                        .child(
                            div()
                                .size_full()
                                .opacity(if on { 1.0 } else { 0.82 })
                                .child(grid),
                        ),
                )
                .children(wait)
                .child(self.pane_foot(i, p, cx))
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
        // A pane too narrow for it all keeps the agent's name; the status is a dot.
        let tight = p.term.as_ref().is_some_and(|t| t.cols < 44);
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
            .when(!tight, |d| d.child(Icon::new(path::GRIP, c.fg3).size(12.0)))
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
            .map(|d| {
                if p.shell() {
                    d.child(Icon::new(path::SESSIONS, self.handle_color(&p.handle)).size(14.0))
                } else {
                    d.child(self.agent_avatar(&p.handle, 16.0))
                }
            })
            .child(
                div()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(look::handle(self, &p.handle)),
            )
            .when(!tight && !p.shell(), |d| {
                d.children(self.agent_cli_logo(&p.handle, 15.0))
            })
            .when(!status.is_empty() && !tight, |d| {
                d.child(StatusBadge::new(&t, status.to_owned()))
            })
            .when(!status.is_empty() && tight, |d| {
                d.child(
                    div()
                        .id(("pane-status", i))
                        .flex_none()
                        .size(px(8.0))
                        .rounded_full()
                        .bg(hsla(t.status_color(status)))
                        .tooltip(Tooltip::text(
                            &t,
                            crate::components::badge::status_label(status),
                        )),
                )
            })
            .when(
                !tight && ((p.watch && p.subscription.is_some()) || p.watch_only),
                |d| {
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
                            .child(if p.watch_only { "Watch only" } else { "Watch" }),
                    )
                },
            )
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

    /// Pane `i`'s mode as a chip: green in Insert mode. A click switches between Insert and
    /// Normal, or says why the pane takes no typing.
    fn mode_chip(&self, i: usize, p: &TermPane, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.theme.c;
        let typing = p.typing();
        let tone = if typing {
            c.green
        } else if p.attached() {
            c.accent
        } else {
            c.gray
        };
        div()
            .id(("pane-mode", i))
            .flex()
            .flex_none()
            .items_center()
            .h(px(18.0))
            .px(px(7.0))
            .rounded(px(5.0))
            .bg(if typing {
                hsla(tone)
            } else {
                alpha(tone, 0.18)
            })
            .text_size(px(10.0))
            .font_weight(FontWeight::BOLD)
            .text_color(if typing { hsla(c.win) } else { hsla(c.fg2) })
            .cursor_pointer()
            .hover(|s| s.opacity(0.85))
            .on_click(cx.listener(move |app, _, window, cx| {
                window.focus(&app.focus, cx);
                app.focus_pane(i);
                if app.term_typing() {
                    app.term_leave(cx);
                } else {
                    app.term_insert(cx);
                }
            }))
            .child(mode_label(p).to_uppercase())
            .into_any_element()
    }

    /// A pane's footer: its mode, the program's title (or how far it is scrolled back, with the
    /// way down) and the grid's size.
    fn pane_foot(&self, i: usize, p: &TermPane, cx: &mut Context<Self>) -> AnyElement {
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
            .map(|term| {
                // Wider than the pane: say how to see the rest.
                if p.overflow() > 0.0 {
                    format!("{}×{} · scroll sideways for the rest", term.cols, term.rows)
                } else {
                    format!("{}×{}", term.cols, term.rows)
                }
            })
            .unwrap_or_default();
        if let Some(w) = self.sessions.reads.get(&p.session).filter(|_| p.page) {
            // Watch mode: what the page is doing, and the keys that read it.
            let live = w.live();
            let state = match (live, w.unseen) {
                (true, _) => "Live · following the newest entry".to_owned(),
                (false, 0) => "Paused".to_owned(),
                (false, 1) => "Paused · 1 new entry".to_owned(),
                (false, n) => format!("Paused · {n} new entries"),
            };
            let keys = format!(
                "{} attach · {} filter · {} {} scroll · {} expand · {} answer",
                self.hint_or("session.watch@terminal", "w"),
                self.page_hint("watch.pick_kinds", "f"),
                self.page_hint("list.next", "j"),
                self.page_hint("list.prev", "k"),
                self.page_hint("watch.toggle_fold", "⏎"),
                self.page_hint("watch.answer", "a"),
            );
            return div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(hsla(c.line))
                .bg(hsla(c.raised))
                .text_size(px(11.0))
                .text_color(hsla(c.fg2))
                .font(t.fonts.mono.clone())
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .h(px(18.0))
                        .px(px(7.0))
                        .rounded(px(5.0))
                        .bg(alpha(c.accent, 0.18))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::BOLD)
                        .child("WATCHING"),
                )
                .child(
                    div()
                        .size(px(6.0))
                        .flex_none()
                        .rounded_full()
                        .bg(hsla(if live { c.green } else { c.orange })),
                )
                .child(div().flex_none().child(state))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_right()
                        .text_color(hsla(c.fg3))
                        .child(keys),
                )
                .into_any_element();
        }
        let back = (p.scroll > 0).then(|| {
            div()
                .id(("pane-bottom", i))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .text_color(hsla(c.fg))
                .hover(|s| s.bg(hsla(c.hover)))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(p) = app.sessions.panes.get_mut(i) {
                        p.scroll = 0;
                    }
                    cx.notify();
                }))
                .child(format!("↓ {} lines", p.scroll))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .px(px(8.0))
            .py(px(4.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .text_size(px(11.0))
            .text_color(hsla(c.fg2))
            .font(t.fonts.mono.clone())
            .child(self.mode_chip(i, p, cx))
            .child(div().min_w_0().flex_1().truncate().child(title))
            .children(back)
            .child(div().flex_none().child(size))
            .into_any_element()
    }
}
