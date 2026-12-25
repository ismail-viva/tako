//! The status bar along the window's foot: the key mode, the keys that work here, then
//! mouse support, the daemon's state, live sessions and the version.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, div, px, rgb,
};

use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::keys::page::Shown;
use crate::store::Link;

/// The bar's height.
pub(crate) const HEIGHT: f32 = 28.0;

/// The key mode the pill shows, and its colour.
fn mode(app: &TakoApp) -> (&'static str, Option<u32>) {
    if app.embedded().is_some() {
        ("EDITOR", Some(0x001F_8A3B))
    } else if app.task_form().is_some() {
        ("NEW TASK", Some(0x006B_55D0))
    } else if app.picker.is_some() {
        ("PICK", Some(0x006B_55D0))
    } else if app.palette.is_some() {
        ("COMMAND", Some(0x006B_55D0))
    } else if app.leader.is_some() {
        ("LEADER", Some(0x00B0_6A00))
    } else if app.term_typing() {
        ("INSERT", Some(0x001F_8A3B))
    } else {
        ("NORMAL", None)
    }
}

/// The height of the hints' one line.
const HINT_LINE: f32 = 20.0;

/// The keys that work where the person is, as the keymap has them.
pub(crate) fn hints(app: &TakoApp) -> Vec<Shown> {
    crate::keys::page::shown(app.hint_table(), &app.keymap)
}

impl TakoApp {
    pub(crate) fn status_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let (label, fill) = mode(self);
        let pill = div()
            .px(px(7.0))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(fill.map_or(hsla(c.accent), |f| rgb(f).into()))
            .text_color(gpui::white())
            .font(t.fonts.mono.clone())
            .text_size(px(10.5))
            .font_weight(FontWeight::BOLD)
            .child(label);
        let mut row = div()
            .h(px(HEIGHT))
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .px(px(12.0))
            .bg(t.glass.bar(c.win))
            .border_t_1()
            .border_color(hsla(c.line))
            .text_size(px(11.5))
            .text_color(hsla(c.fg2))
            .child(pill);
        // The leader works in none of these.
        let taken = self.field_edit.is_some()
            || self.task_form().is_some()
            || self.start.path.is_some()
            || self.palette.is_some()
            || self.picker.is_some()
            || self.term_typing();
        if !taken {
            row = row.children(self.leader_button("status-leader", cx));
        }
        // The hints take the room that is left: in a narrow window they pushed the daemon's
        // state and the session count off the edge. One that doesn't fit whole wraps to a
        // second line, which is out of sight, so no hint is ever cut in half.
        let mut shown = div()
            .flex_1()
            .min_w_0()
            .h(px(HINT_LINE))
            .overflow_hidden()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(12.0))
            .gap_y(px(HINT_LINE));
        for Shown { keys, what, .. } in hints(self) {
            shown = shown.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .flex_none()
                    .h(px(HINT_LINE))
                    .child(Kbd::new(t, keys))
                    .child(what),
            );
        }
        let (dot, daemon) = match &self.store.link {
            Link::Live { .. } => (c.green, "daemon"),
            Link::Connecting => (c.orange, "connecting"),
            _ => (c.red, "daemon offline"),
        };
        let live = self
            .store
            .finder
            .rows
            .iter()
            .filter(|r| crate::store::session_is_live(&r.status))
            .count();
        row.child(shown)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .flex_none()
                    .child(Icon::new(path::MOUSE, c.fg3).size(13.0))
                    .child("Mouse and keys"),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .flex_none()
                    .child(div().size(px(7.0)).rounded_full().bg(hsla(dot)))
                    .child(daemon),
            )
            .child(div().flex_none().child(if live == 1 {
                "1 live session".to_owned()
            } else {
                format!("{live} live sessions")
            }))
            .child(
                div()
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(c.fg3))
                    .child(format!("tako {}", env!("CARGO_PKG_VERSION"))),
            )
            .into_any_element()
    }
}
