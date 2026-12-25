//! Settings → General: the fonts and size, the glass effect, and how Tako starts, beside a
//! sample that wears them. A setting that differs from its default says so and can be reset.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};

use super::font_choices;
use super::model::{self, Key, Kind};
use super::templates::{FindLook, card, tag};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::toggle::Toggle;
use crate::components::{hsla, wash};
use crate::connection::SetupCall;
use crate::glass::{GlassSettings, Mode};
use crate::theme::Theme;

/// Below this width the sample sits over the settings, not beside them.
const NARROW: f32 = 760.0;

/// The glass choices: the setting's value, its name, and what it does.
const GLASS: [(&str, &str, &str); 4] = [
    ("auto", "Auto", "Sidebar, where the system can blur"),
    ("off", "Off", "Solid everywhere"),
    ("sidebar", "Sidebar", "Blur behind the sidebar"),
    ("window", "Whole window", "Blur behind everything"),
];

fn default_of(k: &Key) -> Value {
    serde_json::from_str(k.default).unwrap_or(Value::Null)
}

impl TakoApp {
    fn general_keys() -> Vec<Key> {
        model::keys(model::GENERAL)
    }

    fn general_focused(&self) -> Option<Key> {
        let keys = Self::general_keys();
        keys.get(self.settings_ui.row.min(keys.len().saturating_sub(1)))
            .copied()
    }

    fn general_changed(&self, k: &Key) -> bool {
        self.settings_value(k).0 != default_of(k)
    }

    /// The settings on the page that differ from their defaults.
    pub(crate) fn general_changes(&self) -> Vec<Key> {
        Self::general_keys()
            .into_iter()
            .filter(|k| self.general_changed(k))
            .collect()
    }

    fn general_reset(&mut self, k: &Key, cx: &mut Context<Self>) {
        if self.general_changed(k) {
            self.settings_write(k, default_of(k), cx);
        } else {
            self.toast(format!("{} is at its default", k.title), cx);
        }
    }

    /// Puts the focused setting back.
    pub(super) fn general_reset_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(k) = self.general_focused() {
            self.general_reset(&k, cx);
        }
    }

    /// Puts every setting on the page back, once you confirm.
    pub(super) fn general_reset_all(&mut self, cx: &mut Context<Self>) {
        let changed = self.general_changes();
        if changed.is_empty() {
            self.toast("Everything here is at its default".into(), cx);
            return;
        }
        let names: Vec<&str> = changed.iter().map(|k| k.title).collect();
        let calls: Vec<SetupCall> = changed
            .iter()
            .map(|k| model::set(k.key, &model::Scope::Global, default_of(k)))
            .collect();
        self.ask(
            crate::confirm::Confirm {
                title: "Reset General to its defaults?".into(),
                body: format!("This puts back: {}.", names.join(", ")).into(),
                label: "Reset all".into(),
                danger: false,
                action: crate::confirm::ConfirmAction::Setups(calls),
            },
            cx,
        );
    }

    /// The fonts the open picker lists: what the find box leaves.
    pub(crate) fn general_fonts(&self) -> Vec<String> {
        let Some(key) = self.settings_ui.font_picker else {
            return Vec::new();
        };
        let query = self.settings_ui.font_find.query();
        font_choices(key, &self.settings_ui.fonts)
            .into_iter()
            .filter(|f| query.is_empty() || f.to_lowercase().contains(&query))
            .collect()
    }

    /// Opens the font list under `k`, on the font in use; closes it when it's open.
    fn general_pick_font(&mut self, k: &Key) {
        let ui = &mut self.settings_ui;
        if ui.font_picker == Some(k.key) {
            self.general_close_fonts();
            return;
        }
        ui.font_picker = Some(k.key);
        ui.font_find.clear();
        ui.font_find.on = true;
        let now = self.settings_value(k).0;
        let at = self
            .general_fonts()
            .iter()
            .position(|f| Some(f.as_str()) == now.as_str())
            .unwrap_or(0);
        self.settings_ui.font_at = at;
        self.settings_ui.font_scroll.scroll_to_item(at);
    }

    pub(super) fn general_close_fonts(&mut self) {
        self.settings_ui.font_picker = None;
        self.settings_ui.font_find.clear();
    }

    fn general_use_font(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(k) = self
            .settings_ui
            .font_picker
            .and_then(|key| Self::general_keys().into_iter().find(|k| k.key == key))
        else {
            return;
        };
        self.general_close_fonts();
        self.settings_write(&k, json!(name), cx);
    }

    /// A key while the font list is open: type to find, arrows move, Enter uses, Esc closes.
    pub(crate) fn general_font_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let fonts = self.general_fonts();
        let last = fonts.len().saturating_sub(1);
        let at = self.settings_ui.font_at.min(last);
        match ks.key.as_str() {
            "escape" => self.general_close_fonts(),
            "enter" => match fonts.get(at) {
                Some(name) => {
                    let name = name.clone();
                    self.general_use_font(&name, cx);
                }
                None => self.general_close_fonts(),
            },
            "down" | "tab" if !ks.modifiers.shift => {
                self.settings_ui.font_at = (at + 1).min(last);
            }
            "up" | "tab" => self.settings_ui.font_at = at.saturating_sub(1),
            _ => {
                let used = self.settings_find_key(|app| &mut app.settings_ui.font_find, ks, cx);
                self.settings_ui.font_find.on = true;
                self.settings_ui.font_at = 0;
                self.settings_ui.font_scroll.scroll_to_item(0);
                return used;
            }
        }
        self.settings_ui
            .font_scroll
            .scroll_to_item(self.settings_ui.font_at);
        cx.notify();
        true
    }

    /// A key on the page; true when it was used. The rest go on to the rows' own keys.
    pub(super) fn general_key(&mut self, key: &str) -> bool {
        let Some(k) = self.general_focused() else {
            return false;
        };
        match key {
            "enter" | "space" | " " if k.kind == Kind::Font => self.general_pick_font(&k),
            _ => return false,
        }
        true
    }

    /// General: the sample, then Text, Window, and Startup and notifications.
    pub(super) fn settings_general_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let wide = self.settings_ui.room >= NARROW;
        let changed = self.general_changes().len();
        let reset_all = self.settings_click(|app, cx| app.general_reset_all(cx));
        let hint = |keys: String, what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(Kbd::new(t, keys))
                .child(what)
        };
        let top = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .text_size(px(12.0))
            .text_color(hsla(c.fg2))
            .when(wide, |d| {
                d.child(hint("j k".into(), "move"))
                    .child(hint("h l".into(), "change"))
                    .child(hint("space".into(), "switch"))
                    .child(hint(
                        self.keys_of("settings.reset@settings"),
                        "reset this one",
                    ))
            })
            .child(div().flex_1())
            .child(match changed {
                0 => "All at their defaults".to_owned(),
                n => format!("{n} changed from the defaults"),
            })
            .when(changed > 0, |d| {
                d.child(
                    Button::new(t, "settings-reset-all", "Reset all to defaults")
                        .kind(ButtonKind::Secondary)
                        .icon(path::UNDO)
                        .shortcut(self.keys_of("settings.reset_all@settings"))
                        .on_click(move |e, w, cx| reset_all(e, w, cx)),
                )
            });

        let mut index = 0;
        let mut sections = div().flex().flex_col().gap(px(14.0));
        for (title, note, keys) in model::groups(model::GENERAL) {
            let glyph = match title {
                "Text" => path::FONT,
                "Window" => path::SIDE_LEFT,
                _ => path::ROCKET,
            };
            let mut section = card(t).overflow_hidden().child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .py(px(10.0))
                    .child(Icon::new(glyph, c.fg2).size(14.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child(note),
                    ),
            );
            for k in keys {
                section = section.child(self.general_row(t, k, index));
                index += 1;
            }
            sections = sections.child(section);
        }
        let sample = self.general_sample(t);
        let body = if wide {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(16.0))
                .child(div().flex_1().min_w_0().child(sections))
                .child(div().w(px(330.0)).flex_none().child(sample))
        } else {
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(sample)
                .child(sections)
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(top)
            .child(body)
            .into_any_element()
    }

    /// One setting: its name and help, a Changed tag with Reset, and its control.
    fn general_row(&self, t: &Arc<Theme>, k: &Key, index: usize) -> AnyElement {
        let c = &t.c;
        let focused = index == self.settings_ui.row;
        let (value, _) = self.settings_value(k);
        let changed = value != default_of(k);
        let key = *k;
        let glass = self.look_glass();
        let (control, below) = match k.key {
            "ui.font" | "ui.font_mono" => (
                Some(self.general_font_button(t, k, value.as_str().unwrap_or_default(), index)),
                (self.settings_ui.font_picker == Some(k.key))
                    .then(|| self.general_font_list(t, value.as_str().unwrap_or_default())),
            ),
            "ui.font_size" => (Some(self.general_sizes(t, k, &value)), None),
            "ui.glass" => (
                None,
                Some(self.general_glass(t, k, value.as_str().unwrap_or_default())),
            ),
            "ui.glass_opacity" => (
                Some(self.general_opacity(t, k, &value, glass.mode != Mode::Off)),
                None,
            ),
            _ => {
                let weak = self.settings_ui.weak.clone();
                let toggle = Toggle::new(
                    t,
                    ("settings-toggle", index),
                    value.as_bool().unwrap_or(false),
                )
                .on_toggle(move |on, _, cx| {
                    if let Some(this) = &weak {
                        let _gone = this.update(cx, |app, cx| {
                            app.settings_write(&key, json!(on), cx);
                        });
                    }
                });
                (Some(toggle.into_any_element()), None)
            }
        };
        let help: SharedString = if k.key == "ui.glass_opacity" && glass.mode == Mode::Off {
            "Glass is off, so this has no effect".into()
        } else {
            k.help.into()
        };
        let reset = self.settings_click(move |app, cx| app.general_reset(&key, cx));
        let focus = self.settings_click(move |app, _| app.settings_ui.row = index);
        div()
            .id(("settings-general-row", index))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(11.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .when(focused, |d| d.bg(hsla(c.accent_soft)))
            .on_click(focus)
            .children(self.settings_ui.reveal.mark(focused))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(14.0))
                    .gap_y(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(hsla(c.fg))
                                            .child(k.title),
                                    )
                                    .when(changed, |d| {
                                        d.child(tag(t, "Changed", c.orange, true)).child(
                                            Button::new(t, ("settings-reset", index), "Reset")
                                                .icon(path::UNDO)
                                                .on_click(move |e, w, cx| reset(e, w, cx)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(hsla(c.fg2))
                                    .child(help),
                            ),
                    )
                    .children(control),
            )
            .children(below)
            .into_any_element()
    }

    fn look_glass(&self) -> GlassSettings {
        self.store
            .look
            .as_ref()
            .map(|l| l.glass)
            .unwrap_or_default()
    }

    fn general_font_button(&self, t: &Arc<Theme>, k: &Key, now: &str, index: usize) -> AnyElement {
        let c = &t.c;
        let key = *k;
        let open = self.settings_ui.font_picker == Some(k.key);
        let click = self.settings_click(move |app, _| {
            app.settings_ui.row = index;
            app.general_pick_font(&key);
        });
        let family = if now == "System" {
            t.fonts.ui.clone()
        } else {
            gpui::font(now.to_owned())
        };
        div()
            .id(("settings-font", index))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(32.0))
            .w(px(220.0))
            .px(px(10.0))
            .rounded(px(t.radii.input))
            .bg(hsla(c.raised2))
            .border_1()
            .border_color(hsla(if open { c.accent } else { c.line2 }))
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(click)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font(family)
                    .text_color(hsla(c.fg))
                    .child(now.to_owned()),
            )
            .child(Icon::new(if open { path::UP } else { path::DOWN }, c.fg2).size(12.0))
            .into_any_element()
    }

    /// The open font list: a find box, then each font's name set in that font.
    fn general_font_list(&self, t: &Arc<Theme>, now: &str) -> AnyElement {
        let c = &t.c;
        let ui = &self.settings_ui;
        let fonts = self.general_fonts();
        let focus = ui.font_at.min(fonts.len().saturating_sub(1));
        let find = self.find_box(
            t,
            &ui.font_find,
            &FindLook {
                id: "settings-font-find",
                hint: "Find a font",
                keycap: "",
                place: |app, at, extend| {
                    let find = &mut app.settings_ui.font_find;
                    find.caret.place(&find.text, at, extend);
                },
            },
            self.settings_click(|app, _| app.settings_ui.font_find.on = true),
        );
        let mut list = div()
            .id("settings-font-list")
            .flex()
            .flex_col()
            .max_h(px(264.0))
            .overflow_y_scroll()
            .track_scroll(&ui.font_scroll);
        for (i, name) in fonts.iter().enumerate() {
            let on = name == now;
            let pick = name.clone();
            let click = self.settings_click(move |app, cx| app.general_use_font(&pick, cx));
            let family = if name == "System" {
                t.fonts.ui.clone()
            } else {
                gpui::font(name.clone())
            };
            list = list.child(
                div()
                    .id(("settings-font-item", i))
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(33.0))
                    .px(px(10.0))
                    .rounded(px(t.radii.control))
                    .cursor_pointer()
                    .when(i == focus, |d| d.bg(hsla(c.accent_soft)))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .on_click(click)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font(family)
                            .text_size(px(14.0))
                            .text_color(hsla(c.fg))
                            .child(name.clone()),
                    )
                    .when(name == "System", |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg2))
                                .child("the system font"),
                        )
                    })
                    .when(on, |d| {
                        d.child(Icon::new(path::CHECK, c.accent_fg).size(13.0))
                    }),
            );
        }
        if fonts.is_empty() {
            list = list.child(
                div()
                    .px(px(10.0))
                    .py(px(10.0))
                    .text_color(hsla(c.fg2))
                    .child("No font matches. Try fewer letters."),
            );
        }
        let count = match fonts.len() {
            1 => "1 font".to_owned(),
            n => format!("{n} fonts"),
        };
        div()
            .flex()
            .flex_row()
            .justify_end()
            .child(
                div()
                    .w_full()
                    .max_w(px(380.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(8.0))
                    .rounded(px(t.radii.panel))
                    .bg(hsla(c.raised))
                    .border_1()
                    .border_color(hsla(c.line2))
                    .child(find)
                    .child(list)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .px(px(4.0))
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(hsla(c.line))
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child(count)
                            .child(div().flex_1())
                            .child(Kbd::new(t, "↑ ↓"))
                            .child("move")
                            .child(Kbd::new(t, "⏎"))
                            .child("use")
                            .child(Kbd::new(t, "esc"))
                            .child("close"),
                    ),
            )
            .into_any_element()
    }

    /// The sizes as buttons, each number drawn at its own size.
    fn general_sizes(&self, t: &Arc<Theme>, k: &Key, value: &Value) -> AnyElement {
        let c = &t.c;
        let Kind::Int { min, max, .. } = k.kind else {
            return div().into_any_element();
        };
        let now = value.as_i64().unwrap_or(min);
        let key = *k;
        let mut row = div()
            .flex()
            .flex_row()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(t.radii.control))
            .bg(hsla(c.raised2));
        for size in min..=max {
            let on = size == now;
            let pick =
                self.settings_click(move |app, cx| app.settings_write(&key, json!(size), cx));
            #[allow(clippy::cast_precision_loss)]
            let points = size as f32;
            row = row.child(
                div()
                    .id(("settings-size", usize::try_from(size).unwrap_or_default()))
                    .w(px(34.0))
                    .h(px(30.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(t.radii.input))
                    .text_size(px(points))
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(hsla(if on { c.fg } else { c.fg2 }))
                    .when(on, |d| {
                        d.bg(hsla(c.raised)).border_1().border_color(hsla(c.line2))
                    })
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(size.to_string()),
            );
        }
        row.into_any_element()
    }

    /// The four glass choices as small pictures of a window over a desktop.
    fn general_glass(&self, t: &Arc<Theme>, k: &Key, now: &str) -> AnyElement {
        let c = &t.c;
        let key = *k;
        let blurs = GlassSettings {
            mode: Mode::Auto,
            opacity: 85,
        }
        .resolve()
        .on();
        let mut row = div().flex().flex_row().flex_wrap().gap(px(10.0));
        for (i, (value, name, help)) in GLASS.into_iter().enumerate() {
            let on = value == now;
            let pick =
                self.settings_click(move |app, cx| app.settings_write(&key, json!(value), cx));
            let (side_clear, body_clear) = match value {
                "off" => (false, false),
                "window" => (true, true),
                "auto" => (blurs, false),
                _ => (true, false),
            };
            let bar = |w: f32, color| div().h(px(3.0)).w(px(w)).rounded(px(2.0)).bg(hsla(color));
            let blob = |color| div().size(px(26.0)).rounded_full().bg(wash(color, 0.9));
            let picture = div()
                .relative()
                .h(px(64.0))
                .rounded(px(7.0))
                .overflow_hidden()
                .bg(wash(c.blue, 0.55))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_row()
                        .justify_between()
                        .items_center()
                        .px(px(4.0))
                        .child(blob(c.violet))
                        .child(blob(c.orange))
                        .child(blob(c.red)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(9.0))
                        .left(px(10.0))
                        .right(px(10.0))
                        .bottom_0()
                        .flex()
                        .flex_row()
                        .rounded_t(px(5.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(hsla(c.line2))
                        .child(
                            div()
                                .w(px(38.0))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .p(px(6.0))
                                .bg(wash(c.side, if side_clear { 0.5 } else { 1.0 }))
                                .child(bar(18.0, c.fg2))
                                .child(bar(14.0, c.fg2))
                                .child(bar(16.0, c.fg2)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .p(px(6.0))
                                .bg(wash(c.content, if body_clear { 0.62 } else { 1.0 }))
                                .child(bar(44.0, c.fg)),
                        ),
                );
            row = row.child(
                div()
                    .id(("settings-glass", i))
                    .flex_1()
                    .min_w(px(128.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(8.0))
                    .rounded(px(t.radii.panel))
                    .bg(hsla(c.content))
                    .border_2()
                    .border_color(hsla(if on { c.accent } else { c.line }))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(picture)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .child(name),
                            )
                            .when(on, |d| {
                                d.child(Icon::new(path::CHECK, c.accent_fg).size(13.0))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child(help),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(row)
            .when(
                !blurs && matches!(now, "auto" | "sidebar" | "window"),
                |d| {
                    d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg2))
                        .child(Icon::new(path::INFO, c.fg2).size(13.0))
                        .child(if now == "auto" {
                            "This desktop doesn't blur behind windows, so Auto keeps Tako solid."
                        } else {
                            "This desktop doesn't blur behind windows, so you will see through \
                             without the blur."
                        }),
                )
                },
            )
            .into_any_element()
    }

    /// Opacity as a bar of steps: click one to set it.
    fn general_opacity(&self, t: &Arc<Theme>, k: &Key, value: &Value, live: bool) -> AnyElement {
        let c = &t.c;
        let Kind::Int { min, max, by } = k.kind else {
            return div().into_any_element();
        };
        let now = value.as_i64().unwrap_or(max);
        let key = *k;
        let mut bar = div().flex().flex_row().items_center().gap(px(2.0));
        let mut step = min;
        while step <= max {
            let to = step;
            let pick = self.settings_click(move |app, cx| app.settings_write(&key, json!(to), cx));
            let filled = step <= now;
            bar = bar.child(
                div()
                    .id((
                        "settings-opacity",
                        usize::try_from(step).unwrap_or_default(),
                    ))
                    .w(px(12.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div()
                            .w_full()
                            .h(px(if step == now { 14.0 } else { 6.0 }))
                            .rounded(px(3.0))
                            .bg(hsla(if filled { c.accent } else { c.raised2 })),
                    ),
            );
            step += by.max(1);
        }
        let end = |n: i64| {
            div()
                .text_size(px(11.5))
                .text_color(hsla(c.fg2))
                .child(n.to_string())
        };
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .when(!live, |d| d.opacity(0.45))
            .child(end(min))
            .child(bar)
            .child(end(max))
            .child(
                div()
                    .w(px(40.0))
                    .flex()
                    .justify_end()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(c.fg))
                    .child(format!("{now}%")),
            )
            .into_any_element()
    }

    /// A little of Tako in the fonts and size in use, so a change shows without leaving.
    fn general_sample(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let text = self
            .store
            .look
            .as_ref()
            .map(|l| l.text.clone())
            .unwrap_or_default();
        let mono = |s: &'static str, color| {
            div()
                .font(t.fonts.mono.clone())
                .text_size(px(t.sizes.mono))
                .text_color(hsla(color))
                .child(s)
        };
        let themes = self.settings_click(|app, cx| app.open_themes(cx));
        let line = || div().flex().flex_row().gap(px(6.0));
        let glyph: Glyph = path::PALETTE;
        card(t)
            .px(px(16.0))
            .py(px(14.0))
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg2))
                            .child("SAMPLE"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child("updates as you change things"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .p(px(12.0))
                    .rounded(px(t.radii.panel))
                    .bg(hsla(c.content))
                    .border_1()
                    .border_color(hsla(c.line))
                    .child(
                        div()
                            .text_size(px(t.sizes.ui + 2.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Add CSV export to orders"),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.ui))
                            .text_color(hsla(c.fg2))
                            .child("Nova is writing the exporter and will ask before it merges."),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(tag(t, "running", c.green, true))
                            .child(mono("SHOP-42", c.fg2))
                            .child(mono("nova", c.fg2)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(t.radii.control))
                            .bg(hsla(c.raised2))
                            .child(
                                line()
                                    .child(mono("✓", c.green))
                                    .child(mono("cargo test", c.fg2))
                                    .child(mono("--workspace", c.blue)),
                            )
                            .child(mono("0O 1lI {} => != ~/src", c.fg2)),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(format!("{} {} pt · {}", text.ui, text.size, text.mono)),
            )
            .child(
                div()
                    .id("settings-to-themes")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(11.0))
                    .py(px(8.0))
                    .rounded(px(t.radii.control))
                    .border_1()
                    .border_color(hsla(c.line2))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(themes)
                    .child(Icon::new(glyph, c.fg2).size(14.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.5))
                            .text_color(hsla(c.fg))
                            .child("Colours and accent are in Themes"),
                    )
                    .child(Icon::new(path::ARROW_RIGHT, c.fg2).size(13.0)),
            )
            .into_any_element()
    }
}
