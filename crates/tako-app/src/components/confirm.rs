//! The confirmation popup for actions that are hard to undo (archive, cancel, remove, restore):
//! a sheet over a dimmed window, Enter to confirm, Esc to cancel. The app routes those keys to
//! it while it is open (`crate::confirm`).

use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, MouseButton, RenderOnce,
    SharedString, Styled as _, Window, div, px,
};

use super::badge::Kbd;
use super::button::{Button, ButtonKind};
use super::icon::{Icon, path};
use super::{hsla, pop_shadow, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

type Callback = Rc<dyn Fn(&mut Window, &mut App)>;

/// The popup.
#[derive(IntoElement)]
pub(crate) struct ConfirmDialog {
    theme: Arc<Theme>,
    title: SharedString,
    body: SharedString,
    confirm: SharedString,
    keep: SharedString,
    danger: bool,
    on_confirm: Option<Callback>,
    on_cancel: Option<Callback>,
    other: Option<(SharedString, SharedString, Callback)>,
}

impl ConfirmDialog {
    /// Asks `title`, explaining `body`; the confirm button says `confirm`.
    pub(crate) fn new(
        theme: &Arc<Theme>,
        title: impl Into<SharedString>,
        body: impl Into<SharedString>,
        confirm: impl Into<SharedString>,
    ) -> Self {
        Self {
            theme: Arc::clone(theme),
            title: title.into(),
            body: body.into(),
            confirm: confirm.into(),
            keep: "Cancel".into(),
            danger: true,
            on_confirm: None,
            on_cancel: None,
            other: None,
        }
    }

    /// A safe action (accent button) rather than a destructive one (red).
    #[must_use]
    pub(crate) fn safe(mut self) -> Self {
        self.danger = false;
        self
    }

    /// What the way out says when "Cancel" would read as the act itself.
    #[must_use]
    pub(crate) fn keep(mut self, label: impl Into<SharedString>) -> Self {
        self.keep = label.into();
        self
    }

    /// A third way out, which loses something: its words, its key and what it does.
    #[must_use]
    pub(crate) fn other(
        mut self,
        label: impl Into<SharedString>,
        key: impl Into<SharedString>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.other = Some((label.into(), key.into(), Rc::new(f)));
        self
    }

    /// Runs on the confirm button.
    #[must_use]
    pub(crate) fn on_confirm(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_confirm = Some(Rc::new(f));
        self
    }

    /// Runs on Cancel and a click outside.
    #[must_use]
    pub(crate) fn on_cancel(mut self, f: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for ConfirmDialog {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let tone = if self.danger { c.red } else { c.accent };
        let (ok, cancel) = (self.on_confirm.clone(), self.on_cancel.clone());
        let key = |label: SharedString, k: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(label)
                .child(Kbd::new(t, k))
        };
        let sheet = div()
            .id("confirm-sheet")
            // Three buttons in a row need more room than two.
            .w(px(if self.other.is_some() { 530.0 } else { 420.0 }))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(14.0))
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(34.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(wash(tone, 0.16))
                            .child(
                                Icon::new(if self.danger { path::ALERT } else { path::INFO }, tone)
                                    .size(18.0),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .child(self.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(18.0))
                                    .text_color(hsla(c.fg2))
                                    .child(self.body.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_row()
                            .gap(px(12.0))
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg3))
                            .when(self.other.is_none(), |d| {
                                d.child(key(self.keep.clone(), "esc"))
                                    .child(key("Confirm".into(), "↩"))
                            }),
                    )
                    .child(
                        Button::new(t, "confirm-cancel", self.keep.clone())
                            .kind(ButtonKind::Secondary)
                            .when(self.other.is_some(), |b| b.shortcut("esc"))
                            .when_some(cancel.clone(), |b, f| {
                                b.on_click(move |_: &ClickEvent, w, cx| f(w, cx))
                            }),
                    )
                    .children(self.other.clone().map(|(label, key, f)| {
                        Button::new(t, "confirm-other", label)
                            .kind(ButtonKind::Danger)
                            .shortcut(key)
                            .on_click(move |_: &ClickEvent, w, cx| f(w, cx))
                    }))
                    .child(
                        Button::new(t, "confirm-ok", self.confirm.clone())
                            .when(self.other.is_some(), |b| b.shortcut("↩"))
                            .kind(if self.danger {
                                ButtonKind::Danger
                            } else {
                                ButtonKind::Primary
                            })
                            .when_some(ok, |b, f| {
                                b.on_click(move |_: &ClickEvent, w, cx| f(w, cx))
                            }),
                    ),
            );
        div()
            .id("confirm-scrim")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(hsla(c.scrim))
            .occlude()
            .when_some(cancel, |d, f| {
                d.on_mouse_down(MouseButton::Left, move |_, w, cx| f(w, cx))
            })
            .child(sheet)
            .into_any_element()
    }
}
