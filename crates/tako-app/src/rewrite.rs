//! The Rewrite popup: hands a task that hasn't started to the Writer, or to the Analyst, who asks
//! you about it first. Opened with ⇧W on the Inbox or a task's detail; it sends `task.rewrite`.
//!
//! Keys while open: type what to change, Tab switches between Rewrite and Goal, Enter sends,
//! Shift+Enter starts a line and Esc closes.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    MouseButton, Styled as _, div, px,
};
use tako_proto::setup::TaskRewriteParams;

use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::segmented::Segmented;
use crate::components::{hsla, pop_shadow};
use crate::connection::Request;
use crate::new_task::{MODES, mode_note, text_box};
use crate::selection::SelectText as _;

/// The open popup.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Rewrite {
    /// The task's key.
    pub(crate) key: String,
    /// What to change, in your words.
    pub(crate) note: String,
    /// Ask about the goal first.
    pub(crate) goal: bool,
}

impl crate::keys::TextForm for Rewrite {
    fn type_text(&mut self, text: &str) {
        self.note.push_str(text);
    }

    fn field_text(&self) -> Option<String> {
        Some(self.note.clone())
    }

    fn clear_field(&mut self) {
        self.note.clear();
    }

    fn multiline(&self) -> bool {
        true
    }
}

/// Whether a task in this lifecycle state can still be rewritten.
pub(crate) fn can_rewrite(lifecycle: &str) -> bool {
    matches!(lifecycle, "inbox" | "backlog" | "ready")
}

impl TakoApp {
    /// Opens the popup for the task on show (the detail's, else the Inbox's selected one).
    pub(crate) fn rewrite_open(&mut self, cx: &mut Context<Self>) {
        let key = if self.on_detail() {
            let Some(Ok(d)) = self.store.detail.as_ref() else {
                return;
            };
            if !can_rewrite(&d.task.status) {
                let text = format!("{} has started; it can't be rewritten now", d.task.key);
                self.toast(text, cx);
                return;
            }
            d.task.key.clone()
        } else {
            let Some((_, item)) = self.inbox_selected() else {
                return;
            };
            item.key
        };
        self.rewrite = Some(Rewrite {
            key,
            ..Rewrite::default()
        });
        cx.notify();
    }

    fn rewrite_send(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.rewrite.as_ref() else {
            return;
        };
        let note = r.note.trim();
        let request = Request::Rewrite(TaskRewriteParams {
            id: r.key.clone(),
            note: (!note.is_empty()).then(|| note.to_owned()),
            mode: Some(MODES[usize::from(r.goal)].0.to_owned()),
        });
        if self.control.as_ref().is_some_and(|c| c.send(request)) {
            self.rewrite = None;
        } else {
            self.toast_error("Can't reach takod".into(), cx);
        }
        cx.notify();
    }

    /// A key while the popup is open; it takes nearly all of them.
    pub(crate) fn rewrite_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let Some(form) = self.rewrite.as_mut() else {
            return false;
        };
        if crate::keys::form_clipboard(form, ks, cx) {
            cx.notify();
            return true;
        }
        let typed = crate::keys::typed(ks);
        match ks.key.as_str() {
            "escape" => self.rewrite = None,
            "enter" if m.shift => form.note.push('\n'),
            "enter" => {
                self.rewrite_send(cx);
                return true;
            }
            "tab" => form.goal = !form.goal,
            "backspace" => {
                form.note.pop();
            }
            "space" => form.note.push(' '),
            k if typed.is_none() && (m.platform || m.control || m.alt) => {
                return matches!(k, "q" | "w");
            }
            _ => form.note.push_str(typed.unwrap_or_default()),
        }
        cx.notify();
        true
    }

    /// The popup, while open.
    pub(crate) fn rewrite_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.rewrite.as_ref()?;
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let weak = cx.entity().downgrade();
        let modes = Segmented::new(
            &t,
            "rewrite-mode",
            MODES.map(|(_, label)| label),
            usize::from(form.goal),
        )
        .on_select(move |i, _, cx| {
            let _gone = weak.update(cx, |app, cx| {
                if let Some(r) = app.rewrite.as_mut() {
                    r.goal = i == 1;
                    cx.notify();
                }
            });
        });
        let sheet = div()
            .id("rewrite-sheet")
            .w(px(480.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(20.0))
            .rounded(px(14.0))
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .text_size(px(14.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(format!("Rewrite {}", form.key)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(modes)
                    .child(Kbd::new(&t, "tab")),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(hsla(c.fg2))
                    .child(mode_note(form.goal)),
            )
            .child(text_box(
                &t,
                &form.note,
                "What should change? Leave it empty to go over the whole task.",
                true,
                true,
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        Button::new(&t, "rewrite-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.rewrite = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new(&t, "rewrite-send", "Rewrite")
                            .kind(ButtonKind::Primary)
                            .shortcut("⏎")
                            .on_click(cx.listener(|app, _, _, cx| app.rewrite_send(cx))),
                    ),
            );
        Some(
            div()
                .id("rewrite-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(c.scrim))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.rewrite = None;
                        cx.notify();
                    }),
                )
                .child(sheet)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::TestAppContext;

    use super::*;
    use crate::detail::model;
    use crate::store::Update;

    /// ⇧W on a task's detail opens the popup; Tab picks Goal and Enter sends it. A task that
    /// has started says why it can't.
    #[gpui::test]
    fn a_task_is_handed_to_the_writer(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let mut d = model::tests::full();
        d.task.status = "in_progress".into();
        view.update(cx, |app, cx| {
            cx.notify();
            app.store.apply(Update::Detail(Ok(Box::new(d.clone()))));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("shift-w");
        view.read_with(cx, |app, _| {
            assert!(app.rewrite.is_none());
            assert!(app.toast.as_deref().unwrap().contains("has started"));
        });
        d.task.status = "backlog".into();
        let key = d.task.key.clone();
        view.update(cx, |app, cx| {
            cx.notify();
            app.store.apply(Update::Detail(Ok(Box::new(d))));
        });
        cx.simulate_keystrokes("shift-w w e b space o n l y tab");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        while asked.try_recv().is_ok() {}
        cx.simulate_keystrokes("enter");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Rewrite(TaskRewriteParams {
                id: key,
                note: Some("web only".into()),
                mode: Some("goal".into()),
            })
        );
        view.read_with(cx, |app, _| assert!(app.rewrite.is_none()));
    }
}
