//! The avatar popup: every character to pick from, or a picture of the person's own. A pick
//! applies at once, or on Save while a form is open.
//!
//! Keys: h/l or ←/→ and j/k or ↓/↑ move the pick, u uploads, Enter or Esc closes.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement as _,
    Keystroke, MouseButton, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use serde_json::json;

use super::model;
use crate::app::TakoApp;
use crate::components::avatar::{self, Avatar};
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::path;
use crate::components::{hsla, mascot, pop_shadow, upload};
use crate::keys::plain_key;
use crate::selection::SelectText as _;

/// Characters in a row, and a tile's width.
const COLUMNS: usize = 7;
const TILE: f32 = 76.0;

impl TakoApp {
    /// Whether the avatar popup shows.
    pub(crate) fn avatar_open(&self) -> bool {
        self.agents_ui.avatars && self.on_agents()
    }

    pub(super) fn avatar_show(&mut self, open: bool) {
        self.agents_ui.avatars = open;
        if open {
            self.agents_ui.avatar_reveal.follow(1);
        }
    }

    /// A key while the popup is open; it takes them all.
    pub(crate) fn avatar_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return true;
        };
        let by = match key.as_str() {
            "escape" | "enter" => {
                self.avatar_show(false);
                cx.notify();
                return true;
            }
            "u" => {
                self.avatar_browse(cx);
                return true;
            }
            "h" | "left" => -1,
            "l" | "right" => 1,
            "k" | "up" => -COLUMNS.cast_signed(),
            "j" | "down" => COLUMNS.cast_signed(),
            _ => return true,
        };
        let Some(d) = self.agents_shown() else {
            return true;
        };
        let all = model::characters();
        let to = match all.iter().position(|c| *c == d.character) {
            Some(at) => at.checked_add_signed(by).filter(|to| *to < all.len()),
            // From an upload, any move goes to the first character.
            None => Some(0),
        };
        if let Some(name) = to.and_then(|to| all.get(to)) {
            self.agents_set("icon", json!(name), cx);
            self.agents_ui.avatar_reveal.follow(by);
            cx.notify();
        }
        true
    }

    fn avatar_browse(&mut self, cx: &mut Context<Self>) {
        self.browse(true, "Use as avatar", cx, |app, path, cx| {
            app.avatar_upload(path.into(), cx);
        });
    }

    /// Keeps the picture at `from` off the UI thread, then gives it to the agent it was meant for.
    pub(super) fn avatar_upload(&mut self, from: PathBuf, cx: &mut Context<Self>) {
        let Some(id) = self.agents_shown().map(|d| d.id) else {
            return;
        };
        let editing = self.agents_ui.form.as_ref().map(|f| f.kind.clone());
        let kept = cx
            .background_executor()
            .spawn(async move { upload::keep(&from) });
        cx.spawn(async move |this, cx| {
            let kept = kept.await;
            let _gone = this.update(cx, |app, cx| {
                match kept {
                    Ok(icon) => match &editing {
                        None => {
                            app.projects_send(model::update(&id, "icon", json!(icon)), cx);
                        }
                        // A form cancelled meanwhile takes its picture with it.
                        Some(kind) => {
                            if let Some(form) = app.agents_ui.form.as_mut()
                                && form.kind == *kind
                                && !form.submitting
                            {
                                form.picks.insert("icon".into(), json!(icon));
                            }
                        }
                    },
                    Err(e) => app.toast_error(e, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The popup over the dimmed window, while open.
    pub(crate) fn avatar_view(&mut self, window: &Window) -> Option<AnyElement> {
        if !self.avatar_open() {
            return None;
        }
        let d = self.agents_shown()?;
        let t = &self.theme;
        let c = &t.c;
        let own = upload::is(&d.character);
        let mut grid = div().relative().flex().flex_row().flex_wrap();
        for (i, name) in model::characters().into_iter().enumerate() {
            let on = d.character == name;
            let color = if on {
                d.color.as_str()
            } else {
                mascot::drawn_in(name).unwrap_or(&d.color)
            };
            grid = grid.child(
                div()
                    .id(("character", i))
                    .debug_selector(|| format!("character-{name}"))
                    .relative()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.0))
                    .w(px(TILE))
                    .py(px(6.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(if on {
                        hsla(c.accent_ring)
                    } else {
                        gpui::transparent_black()
                    })
                    .when(on, |e| e.bg(hsla(c.accent_soft)))
                    .when(!on, |e| e.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(self.agents_set_click("icon", json!(name)))
                    .child(
                        Avatar::new(name, model::outfit(&d.role), color)
                            // The ring adds 4 px, so every tile is the same height.
                            .size(if on { 48.0 } else { 52.0 })
                            .ring(on),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(if on { c.fg } else { c.fg2 }))
                            .child(model::character_label(name)),
                    )
                    .children(self.agents_ui.avatar_reveal.mark(on)),
            );
        }
        let name = if d.name.is_empty() {
            "New agent".to_owned()
        } else {
            d.name.clone()
        };
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.0))
            .child(
                Avatar::new(&d.character, model::outfit(&d.role), &d.color)
                    .size(72.0)
                    .ring(true),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Choose an avatar"),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg2))
                            .truncate()
                            .child(if own {
                                format!("{name} · your own picture")
                            } else {
                                format!("{name} · {}", model::character_label(&d.character))
                            }),
                    ),
            )
            .child(
                Button::new(t, "avatar-upload", "Upload image")
                    .kind(ButtonKind::Secondary)
                    .icon(path::PLUS)
                    .shortcut("u")
                    .on_click(self.agents_click(|app, cx| app.avatar_browse(cx))),
            );
        let foot = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(t.sizes.small))
            .text_color(hsla(c.fg3))
            .child(
                div()
                    .flex_1()
                    .child("Or drop a PNG, JPEG or WebP here. The middle square is used."),
            )
            .child(Kbd::new(t, "h j k l"))
            .child(
                Button::new(t, "avatar-done", "Done")
                    .kind(ButtonKind::Primary)
                    .shortcut("⏎")
                    .on_click(self.agents_click(|app, _| app.avatar_show(false))),
            );
        let weak = self.agents_ui.weak.clone();
        // Short windows get a shorter grid, never a popup past the edges.
        let room = (window.viewport_size().height - px(240.0)).clamp(px(120.0), px(400.0));
        let sheet = div()
            .id("avatar-sheet")
            .debug_selector(|| "avatar-sheet".into())
            // Seven tiles, the paddings and the borders.
            .w(px(TILE * 7.0 + 42.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(14.0))
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .drag_over::<ExternalPaths>({
                let ring = hsla(c.accent);
                move |s, _, _, _| s.border_color(ring)
            })
            .on_drop(move |paths: &ExternalPaths, _, cx| {
                if let (Some(this), Some(from)) = (&weak, paths.paths().first().cloned()) {
                    let _gone = this.update(cx, |app, cx| app.avatar_upload(from, cx));
                }
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(head)
            .child(
                div()
                    .id("avatar-grid")
                    .max_h(room)
                    .overflow_y_scroll()
                    .track_scroll(self.agents_ui.avatar_reveal.handle())
                    .child(grid),
            )
            .when(avatar::dresses(&d.character), |e| {
                e.child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg3))
                        .child(format!(
                            "Dressed for the role: {}",
                            model::role_look(&d.role)
                        )),
                )
            })
            .child(foot);
        let close = self.agents_ui.weak.clone();
        Some(
            div()
                .id("avatar-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(c.scrim))
                .occlude()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    if let Some(this) = &close {
                        let _gone = this.update(cx, |app, cx| {
                            app.avatar_show(false);
                            cx.notify();
                        });
                    }
                })
                .child(sheet)
                .into_any_element(),
        )
    }
}
