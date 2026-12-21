//! No title bar: screens start at the window's top edge. The sidebar's top holds the window
//! buttons and is the drag area. With the sidebar hidden, a slim strip takes its place, so the
//! window buttons stay and the window can still be moved.

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div, px,
};

use super::state::PanelMode;
use crate::app::TakoApp;
use crate::components::hsla;

/// The strip's height: room for macOS's own window buttons.
const STRIP: f32 = 36.0;

impl TakoApp {
    /// The drag strip with the window buttons, only while the sidebar is hidden.
    pub(crate) fn window_strip(&self) -> Option<AnyElement> {
        if self.shell.sidebar != PanelMode::Hidden {
            return None;
        }
        let t = &self.theme;
        Some(
            super::chrome::drag(div().id("window-strip"))
                .debug_selector(|| "window-strip".to_owned())
                .h(px(STRIP))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .px(px(18.0))
                .bg(super::chrome::glass(t.c.win, 0.72))
                .border_b_1()
                .border_color(hsla(t.c.line))
                .children(super::chrome::traffic_lights("strip-lights"))
                .into_any_element(),
        )
    }
}
