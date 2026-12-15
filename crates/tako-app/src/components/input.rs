//! A single-line text field (the design's `.field` and `.srch`): placeholder, focus ring, typing,
//! backspace and Enter. Selection, the clipboard and IME arrive with the screens that need them.

use std::sync::Arc;

use gpui::{
    App, Context, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, prelude::*, px,
};

use super::hsla;
use crate::theme::Theme;

/// What a field reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum InputEvent {
    /// The text changed.
    Changed(String),
    /// Enter was pressed.
    Submitted(String),
}

/// How a field looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputKind {
    /// A form field (content background, line outline).
    Field,
    /// A search box (raised, with a magnifier).
    Search,
}

/// A text field entity.
pub(crate) struct TextInput {
    theme: Arc<Theme>,
    focus: FocusHandle,
    kind: InputKind,
    text: String,
    placeholder: SharedString,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    /// An empty field.
    pub(crate) fn new(
        theme: &Arc<Theme>,
        kind: InputKind,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            theme: Arc::clone(theme),
            focus: cx.focus_handle(),
            kind,
            text: String::new(),
            placeholder: placeholder.into(),
        }
    }

    /// The text.
    #[must_use]
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    /// Replaces the text.
    pub(crate) fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        cx.emit(InputEvent::Changed(self.text.clone()));
        cx.notify();
    }

    /// Follows a theme change.
    pub(crate) fn set_theme(&mut self, theme: &Arc<Theme>, cx: &mut Context<Self>) {
        self.theme = Arc::clone(theme);
        cx.notify();
    }

    /// Applies a key press: printable text is appended, Backspace removes the last character,
    /// Enter submits. Answers whether the key was used.
    pub(crate) fn key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let ks = &event.keystroke;
        if ks.modifiers.control || ks.modifiers.platform || ks.modifiers.function {
            return false;
        }
        match ks.key.as_str() {
            "backspace" => {
                if self.text.pop().is_some() {
                    cx.emit(InputEvent::Changed(self.text.clone()));
                    cx.notify();
                }
                true
            }
            "enter" => {
                cx.emit(InputEvent::Submitted(self.text.clone()));
                true
            }
            _ => match ks.key_char.as_deref() {
                Some(ch) if !ch.chars().any(char::is_control) => {
                    self.text.push_str(ch);
                    cx.emit(InputEvent::Changed(self.text.clone()));
                    cx.notify();
                    true
                }
                _ => false,
            },
        }
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let c = &t.c;
        let focused = self.focus.is_focused(window);
        let (bg, height) = match self.kind {
            InputKind::Field => (c.content, 30.0),
            InputKind::Search => (c.raised2, 28.0),
        };
        let value = if self.text.is_empty() {
            div()
                .text_color(hsla(c.fg3))
                .child(self.placeholder.clone())
        } else {
            div().text_color(hsla(c.fg)).child(self.text.clone())
        };
        let caret = focused.then(|| div().w(px(1.5)).h(px(15.0)).bg(hsla(c.accent_fg)));
        div()
            .id("text-input")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if this.key(e, cx) {
                    cx.stop_propagation();
                }
            }))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .w_full()
            .h(px(height))
            .px(px(10.0))
            .rounded(px(t.radii.control))
            .bg(hsla(bg))
            .border_1()
            .border_color(hsla(if focused { c.accent_ring } else { c.line2 }))
            .text_size(px(if self.kind == InputKind::Search {
                12.0
            } else {
                t.sizes.ui
            }))
            .when(self.kind == InputKind::Search, |d| {
                d.child(div().text_color(hsla(c.fg2)).child("⌕"))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(value)
                    .children(caret),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Keystroke, TestAppContext};

    use super::*;
    use crate::theme::ThemeExt as _;

    fn key(k: &'static str) -> KeyDownEvent {
        let mut keystroke = Keystroke::parse(k).unwrap();
        if keystroke.key.chars().count() == 1 && !keystroke.modifiers.platform {
            keystroke.key_char = Some(keystroke.key.clone());
        }
        KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        }
    }

    #[gpui::test]
    fn typing_backspace_and_enter(cx: &mut TestAppContext) {
        let field = cx.new(|cx| {
            let theme = cx.theme();
            TextInput::new(&theme, InputKind::Field, "Name", cx)
        });
        let events = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seen = events.clone();
        cx.update(|cx| {
            cx.subscribe(&field, move |_, e: &InputEvent, _| {
                seen.borrow_mut().push(e.clone())
            })
            .detach();
        });
        field.update(cx, |f, cx| {
            for k in ["h", "i", "x"] {
                assert!(f.key(&key(k), cx));
            }
            assert!(f.key(&key("backspace"), cx));
            assert!(!f.key(&key("cmd-a"), cx), "shortcuts pass through");
            assert!(f.key(&key("enter"), cx));
            assert_eq!(f.text(), "hi");
        });
        cx.run_until_parked();
        assert_eq!(
            events.borrow().last(),
            Some(&InputEvent::Submitted("hi".into()))
        );
    }
}
