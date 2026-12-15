//! The sidebar: project switcher, destinations with the Needs you count, and the cycle button.
//! Full shows labels and keys (232 px); icons only shows icons, with a red dot for Needs you
//! (60 px).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use super::actions::{Activate, CycleSidebar, SwitchProject};
use super::nav::{Destination, SECTIONS};
use super::state::PanelMode;
use crate::app::TakoApp;
use crate::components::badge::{CountBadge, Kbd};
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::components::tooltip::Tooltip;
use crate::keys::registry;

/// Width with labels.
pub(crate) const FULL_WIDTH: f32 = 232.0;
/// Width with icons only.
pub(crate) const ICONS_WIDTH: f32 = 60.0;
/// The title bar's height, which the sidebar's top row matches.
pub(crate) const TOP: f32 = 52.0;

impl TakoApp {
    /// The Needs you count shown on the sidebar.
    #[must_use]
    pub(crate) fn needs_you(&self) -> u64 {
        self.store
            .counts
            .as_ref()
            .map_or(0, |c| c.pending_approvals)
    }

    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let icons = self.shell.sidebar == PanelMode::Icons;
        let mut nav = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .px(px(10.0))
            .py(px(4.0));
        let mut row = 0;
        for section in SECTIONS {
            nav = nav.child(if icons {
                div().h(px(1.0)).mx(px(4.0)).my(px(8.0)).bg(hsla(t.c.line))
            } else {
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(3.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg3))
                    .child(section.head)
            });
            for d in section.items {
                nav = nav.child(self.nav_row(*d, row, icons, cx));
                row += 1;
            }
        }
        div()
            .id("sidebar")
            .w(px(if icons { ICONS_WIDTH } else { FULL_WIDTH }))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(hsla(t.c.side))
            .border_r_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .h(px(TOP))
                    .flex_none()
                    .window_control_area(gpui::WindowControlArea::Drag),
            )
            .child(self.switcher_button(icons, cx))
            .child(nav)
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .when(icons, |d| d.justify_center())
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(hsla(t.c.line))
                    .child(
                        div()
                            .id("sidebar-cycle")
                            .p(px(4.0))
                            .rounded(px(t.radii.control))
                            .cursor_pointer()
                            .hover(|s| s.bg(hsla(t.c.hover)))
                            .tooltip(Tooltip::with_shortcut(
                                t,
                                format!("Sidebar: {}", self.shell.sidebar.next().label()),
                                self.key_hint("sidebar.cycle"),
                            ))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(CycleSidebar), cx);
                            })
                            .child(Icon::new(path::SIDE_LEFT, t.c.fg2).size(15.0)),
                    )
                    .when(!icons, |d| {
                        let pair = |key: Option<String>, what: &'static str| {
                            key.map(|k| {
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(4.0))
                                    .ml(px(8.0))
                                    .text_size(px(11.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(Kbd::new(t, k))
                                    .child(what)
                            })
                        };
                        let leader = (self.keymap.leader_bindings("global").next().is_some())
                            .then(|| self.keymap.show(crate::keys::bindings::LEADER));
                        d.children(pair(leader, "Leader"))
                            .children(pair(self.key_hint("palette.open"), "Commands"))
                    }),
            )
            .into_any_element()
    }

    fn switcher_button(&self, icons: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let (name, sub) = match self.current_project() {
            Some(p) => (
                p.name.clone(),
                format!(
                    "{} · {} {}",
                    p.key,
                    p.workspaces,
                    if p.workspaces == 1 {
                        "workspace"
                    } else {
                        "workspaces"
                    }
                ),
            ),
            None => (
                "No project".into(),
                "Create one with tako project create".into(),
            ),
        };
        let open = self.switcher_open;
        div().px(px(10.0)).pb(px(6.0)).child(
            div()
                .id("project-switcher")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .when(icons, |d| d.justify_center())
                .px(px(if icons { 0.0 } else { 8.0 }))
                .py(px(6.0))
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .when(open, |d| d.bg(hsla(t.c.hover)))
                .hover(|s| s.bg(hsla(t.c.hover)))
                .tooltip(crate::components::tooltip::Tooltip::text(
                    t,
                    format!("{name} · switch project"),
                ))
                .on_click(cx.listener(|app, _, window, cx| {
                    if app.switcher_open {
                        app.switcher_open = false;
                        cx.notify();
                    } else {
                        window.dispatch_action(Box::new(SwitchProject), cx);
                    }
                }))
                .child(
                    div()
                        .size(px(26.0))
                        .flex_none()
                        .rounded(px(7.0))
                        .bg(hsla(t.c.accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(
                            path::TAKO,
                            gpui::Rgba {
                                r: 1.0,
                                g: 1.0,
                                b: 1.0,
                                a: 1.0,
                            },
                        )),
                )
                .when(!icons, |d| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .flex_1()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.0))
                                    .text_color(hsla(t.c.fg2))
                                    .child(sub),
                            ),
                    )
                    .child(Icon::new(path::UPDOWN, t.c.fg3).size(12.0))
                }),
        )
    }

    /// The key hint for a destination, from the bindings.
    fn destination_hint(&self, d: Destination) -> Option<String> {
        registry::for_destination(d).and_then(|c| self.key_hint(&c.id()))
    }

    fn nav_row(
        &self,
        d: Destination,
        index: usize,
        icons: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = &self.theme;
        let hint = self.destination_hint(d);
        let on = self.shell.destination == d;
        let count = if d == Destination::NeedsYou {
            self.needs_you()
        } else {
            0
        };
        let icon = div()
            .relative()
            .flex()
            .child(Icon::new(
                d.icon(),
                if on { t.c.accent_fg } else { t.c.fg2 },
            ))
            .when(icons && count > 0, |el| {
                el.child(
                    div()
                        .absolute()
                        .top(px(-3.0))
                        .right(px(-3.0))
                        .size(px(7.0))
                        .rounded_full()
                        .bg(hsla(t.c.red)),
                )
            });
        div()
            .id(d.label())
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.0))
            .w_full()
            .when(icons, |el| el.justify_center())
            .px(px(if icons { 0.0 } else { 8.0 }))
            .py(px(5.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .when_some(self.nav_focus.get(index), |el, focus| el.track_focus(focus))
            .key_context("Focusable")
            .focus_visible(|s| s.border_color(hsla(t.c.accent_ring)))
            .when(on, |el| el.bg(hsla(t.c.sel)))
            .when(!on, |el| el.hover(|s| s.bg(hsla(t.c.hover))))
            .tooltip(Tooltip::with_shortcut(t, d.label(), hint.clone()))
            .on_click(cx.listener(move |app, _, _, cx| app.go(d, cx)))
            .on_action(cx.listener(move |app, _: &Activate, _, cx| app.go(d, cx)))
            .child(icon)
            .when(!icons, |el| {
                let el = el.child(div().flex_1().truncate().child(d.label()));
                if count > 0 {
                    el.child(CountBadge::new(t, count))
                } else {
                    el.children(hint.map(|h| Kbd::new(t, h)))
                }
            })
    }
}
