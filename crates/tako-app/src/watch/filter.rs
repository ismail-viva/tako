//! The popup that picks which kinds of entry a page shows (`f`, or a click on the filter in the
//! page's bar): a list with a tick on each, taken by the keyboard (j/k move, Space picks, `a`
//! all or none, `d` the ones a page starts with, Enter applies, Escape leaves it as it was) and
//! by the mouse. Nothing changes until it is applied.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    MouseButton, Rgba, StatefulInteractiveElement as _, Styled as _, anchored, deferred, div, px,
};

use super::WatchState;
use super::model::{Kind, Kinds};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, look, pop_shadow};
use crate::keys::{FIRST, LAST};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The popup's state: what is ticked and where the keys are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Menu {
    /// The ticked kinds.
    pub(crate) picked: Kinds,
    /// The row the keys are on, of [`Kind::ALL`].
    pub(crate) cursor: usize,
    /// `g` was pressed: another goes to the first row.
    g: bool,
}

impl Menu {
    fn new(picked: Kinds) -> Self {
        Self {
            picked,
            cursor: 0,
            g: false,
        }
    }

    fn step(&mut self, by: isize) {
        self.cursor = crate::keys::wrap(self.cursor, by, Kind::ALL.len());
    }

    /// Every kind, or none when all are ticked.
    fn toggle_all(&mut self) {
        self.picked = if self.picked == Kinds::ALL {
            Kinds::NONE
        } else {
            Kinds::ALL
        };
    }

    /// A key that only changes the popup; whether it did.
    fn key(&mut self, key: &str, ks: &Keystroke) -> bool {
        let g = std::mem::take(&mut self.g);
        if let Some(by) = crate::keys::list_step(ks) {
            self.step(by);
            return true;
        }
        match key {
            "g" if g => self.step(FIRST),
            "g" => self.g = true,
            "G" => self.step(LAST),
            "tab" => self.step(if ks.modifiers.shift { -1 } else { 1 }),
            "space" | "x" => self.picked.toggle(Kind::ALL[self.cursor]),
            "a" => self.toggle_all(),
            "d" => self.picked = Kinds::default(),
            _ => return false,
        }
        true
    }
}

/// A kind's icon and colour, in the popup, on the page and in the line of what is folded.
pub(super) fn look_of(t: &Theme, kind: Kind) -> (Glyph, Rgba) {
    match kind {
        Kind::Prompt => (path::PERSON, t.c.accent_fg),
        Kind::Output => (path::ROBOT, t.c.fg),
        Kind::Summary => (path::CHECK, t.c.green),
        Kind::Thinking => (path::BULB, t.c.yellow),
        Kind::Tool => (path::TOOLS, t.c.violet),
        Kind::Edit => (path::EDIT, t.c.orange),
        Kind::Command => (path::SESSIONS, t.c.green),
        Kind::Result => (path::INTAKE, t.c.fg2),
        Kind::Error => (path::RISK, t.c.red),
        Kind::Message => (path::MESSAGE, t.c.blue),
        Kind::System => (path::INFO, t.c.gray),
    }
}

impl TakoApp {
    /// f: opens the popup on the focused page.
    pub(crate) fn watch_pick_kinds(&mut self, cx: &mut Context<Self>) {
        if let Some(w) = self.wmut() {
            w.typing = false;
            w.menu = Some(Menu::new(w.filters.kinds));
        }
        cx.notify();
    }

    /// A key while the popup is open: it takes them all, but for the shortcuts that quit or
    /// close the window.
    pub(crate) fn watch_menu_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = crate::keys::plain_key(ks) else {
            return !matches!(ks.key.as_str(), "q" | "w");
        };
        match key.as_str() {
            "enter" => self.watch_menu_apply(cx),
            "escape" => self.watch_menu_close(cx),
            key => {
                if let Some(m) = self.wmut().and_then(|w| w.menu.as_mut()) {
                    m.key(key, ks);
                }
            }
        }
        cx.notify();
        true
    }

    /// Shows what is ticked. With nothing ticked there would be nothing to read, so it waits.
    fn watch_menu_apply(&mut self, cx: &mut Context<Self>) {
        let picked = self.wref().and_then(|w| w.menu).map(|m| m.picked);
        if let Some(picked) = picked.filter(|p| *p != Kinds::NONE) {
            self.watch_change(cx, |f| {
                f.failed = false;
                f.kinds = picked;
            });
        }
    }

    fn watch_menu_close(&mut self, cx: &mut Context<Self>) {
        for w in self.sessions.reads.values_mut() {
            w.menu = None;
        }
        cx.notify();
    }

    /// The popup under the bar's filter, while `w` has it open.
    pub(super) fn watch_menu(&self, w: &WatchState, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = w.menu?;
        let t = &self.theme;
        let c = &t.c;
        let rows: Vec<_> = Kind::ALL
            .into_iter()
            .enumerate()
            .map(|(i, kind)| self.watch_menu_row(i, kind, &m, w, cx))
            .collect();
        let none = m.picked == Kinds::NONE;
        let key = |k: &'static str, what: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(Kbd::new(t, k))
                .child(what)
        };
        let quick = |id: &'static str, k: &'static str, what: &'static str| {
            div()
                .id(id)
                .debug_selector(move || id.into())
                .flex()
                .items_center()
                .gap(px(5.0))
                .px(px(6.0))
                .py(px(3.0))
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.hover)))
                .child(what)
                .child(Kbd::new(t, k))
        };
        let menu = div()
            .id("watch-menu")
            .debug_selector(|| "watch-menu".into())
            .occlude()
            .w(px(372.0))
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .text_color(hsla(c.fg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|app, _, _, cx| app.watch_menu_close(cx)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .pl(px(14.0))
                    .pr(px(8.0))
                    .pt(px(11.0))
                    .pb(px(7.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg2))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(t.sizes.ui))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Show"),
                    )
                    .child(quick("watch-menu-all", "a", "All").on_click(cx.listener(
                        |app, _, _, cx| {
                            if let Some(m) = app.wmut().and_then(|w| w.menu.as_mut()) {
                                m.toggle_all();
                            }
                            cx.notify();
                        },
                    )))
                    .child(
                        quick("watch-menu-default", "d", "Default").on_click(cx.listener(
                            |app, _, _, cx| {
                                if let Some(m) = app.wmut().and_then(|w| w.menu.as_mut()) {
                                    m.picked = Kinds::default();
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .px(px(6.0))
                    .pb(px(6.0))
                    .children(rows),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(9.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .bg(hsla(c.raised))
                    .text_size(px(t.sizes.small - 0.5))
                    .text_color(hsla(c.fg2))
                    .map(|d| {
                        if none {
                            d.child("Pick at least one")
                        } else {
                            d.child(key("j k", "move")).child(key("␣", "pick"))
                        }
                    })
                    .child(div().flex_1())
                    .child(key("esc", "cancel"))
                    .child(
                        div().debug_selector(|| "watch-menu-apply".into()).child(
                            Button::new(t, "watch-menu-apply", "Apply")
                                .kind(ButtonKind::Primary)
                                .shortcut("⏎")
                                .disabled(none)
                                .on_click(cx.listener(|app, _, _, cx| app.watch_menu_apply(cx))),
                        ),
                    ),
            );
        Some(
            div()
                .absolute()
                .top(px(30.0))
                .left_0()
                .child(
                    deferred(anchored().snap_to_window_with_margin(px(8.0)).child(menu))
                        .with_priority(2),
                )
                .into_any_element(),
        )
    }

    fn watch_menu_row(
        &self,
        i: usize,
        kind: Kind,
        m: &Menu,
        w: &WatchState,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let t: &Arc<Theme> = &self.theme;
        let c = &t.c;
        let on = m.picked.has(kind);
        let here = i == m.cursor;
        let (icon, color) = look_of(t, kind);
        let count = w.counts.get(kind);
        div()
            .id(("watch-kind", i))
            .debug_selector(move || format!("watch-kind-{i}"))
            .flex()
            .items_center()
            .gap(px(9.0))
            .h(px(30.0))
            .px(px(8.0))
            .rounded(px(7.0))
            .border_1()
            .border_color(if here {
                hsla(c.accent_ring)
            } else {
                gpui::transparent_black()
            })
            .when(here, |d| d.bg(hsla(c.accent_soft)))
            .when(!here, |d| d.hover(|s| s.bg(hsla(c.hover))))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(m) = app.wmut().and_then(|w| w.menu.as_mut()) {
                    m.cursor = i;
                    m.picked.toggle(kind);
                }
                cx.notify();
            }))
            .child(look::check(t, on))
            .child(Icon::new(icon, color).size(14.0))
            .child(
                div()
                    .flex_none()
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(hsla(if on { c.fg } else { c.fg2 }))
                    .child(kind.label()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(t.sizes.small - 0.5))
                    .text_color(hsla(c.fg3))
                    .child(kind.about()),
            )
            .child(
                div()
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .text_size(px(t.sizes.small - 0.5))
                    .text_color(hsla(if count == 0 { c.fg3 } else { c.fg2 }))
                    .child(count.to_string()),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_popup_moves_and_picks_with_the_keyboard() {
        let mut m = Menu::new(Kinds::default());
        let mut press = |keys: &'static str| {
            for k in keys.split(' ') {
                let ks = Keystroke::parse(k).unwrap().with_simulated_ime();
                let key = crate::keys::plain_key(&ks).unwrap();
                m.key(&key, &ks);
            }
            m
        };
        assert_eq!(press("j j").cursor, 2);
        assert!(!press("space").picked.has(Kind::Summary));
        assert_eq!(press("shift-g").cursor, Kind::ALL.len() - 1);
        assert_eq!(press("g g").cursor, 0);
        assert_eq!(press("g j").cursor, 1, "a lone g does nothing");
        assert_eq!(press("k k").cursor, Kind::ALL.len() - 1, "it goes round");
        assert_eq!(press("a").picked, Kinds::ALL);
        assert_eq!(press("a").picked, Kinds::NONE);
        assert_eq!(press("d").picked, Kinds::default());
    }
}
