//! The title bar: sidebar button, the screen's icon, title and breadcrumb, and the side panel
//! button on screens that have one. It is also the window's drag area.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::actions::{CycleSidePanel, CycleSidebar, OpenPalette};
use super::sidebar::TOP;
use super::state::PanelMode;
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::components::tooltip::Tooltip;

/// Room for macOS's traffic lights when the sidebar is hidden.
const TRAFFIC_LIGHTS: f32 = 64.0;

impl TakoApp {
    /// The breadcrumb under the title.
    #[must_use]
    pub(crate) fn breadcrumb(&self) -> String {
        self.shell
            .destination
            .subtitle(self.current_project().map(|p| p.name.as_str()))
    }

    pub(crate) fn titlebar(&self, _: &mut Window, _: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let to = self.shell.destination;
        let hidden = self.shell.sidebar == PanelMode::Hidden;
        let button = |id: &'static str, d: &'static str, on: bool| {
            div()
                .id(id)
                .w(px(30.0))
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(t.c.hover)))
                .child(Icon::new(d, if on { t.c.accent_fg } else { t.c.fg2 }))
        };
        div()
            .id("titlebar")
            .h(px(TOP))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .pl(px(if hidden && cfg!(target_os = "macos") {
                18.0 + TRAFFIC_LIGHTS
            } else {
                18.0
            }))
            .pr(px(14.0))
            .window_control_area(gpui::WindowControlArea::Drag)
            .child(
                button("titlebar-sidebar", path::SIDE_LEFT, false)
                    .tooltip(Tooltip::with_shortcut(
                        t,
                        format!("Sidebar: {} next", self.shell.sidebar.next().label()),
                        self.key_hint("sidebar.cycle"),
                    ))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(CycleSidebar), cx)),
            )
            .child(
                div()
                    .size(px(28.0))
                    .flex_none()
                    .rounded(px(7.0))
                    .bg(hsla(t.c.accent_soft))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(Icon::new(to.icon(), t.c.accent_fg)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(to.label()),
                    )
                    .child(
                        div()
                            .id("breadcrumb")
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(hsla(t.c.fg2))
                            .child(self.breadcrumb()),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("titlebar-search")
                    .w(px(300.0))
                    .h(px(28.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .pl(px(10.0))
                    .pr(px(8.0))
                    .rounded(px(7.0))
                    .bg(hsla(t.c.raised2))
                    .border_1()
                    .border_color(hsla(t.c.line2))
                    .text_color(hsla(t.c.fg2))
                    .cursor_pointer()
                    .tooltip(Tooltip::with_shortcut(
                        t,
                        "Command palette",
                        self.key_hint("palette.open"),
                    ))
                    .on_click(|_, window, cx| window.dispatch_action(Box::new(OpenPalette), cx))
                    .child(Icon::new(path::SEARCH, t.c.fg2).size(14.0))
                    .child(div().flex_1().child("Search or run a command"))
                    .children(self.key_hint("palette.open").map(|k| Kbd::new(t, k))),
            )
            .when(to.has_side_panel(), |d| {
                d.child(
                    button(
                        "titlebar-side-panel",
                        path::SIDE_RIGHT,
                        self.shell.side_panel != PanelMode::Hidden,
                    )
                    .tooltip(Tooltip::with_shortcut(
                        t,
                        "Side panel: full, icons or hidden",
                        self.key_hint("inspector.cycle"),
                    ))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(CycleSidePanel), cx);
                    }),
                )
            })
            .into_any_element()
    }
}
