//! Settings → Themes: a large preview of the theme you are on (or are looking at), how Tako
//! picks one (light, dark, or with the system), the accent colour, and every theme by family.
//! Moving onto a theme previews it without changing the app; Enter or a click uses it.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    ParentElement as _, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::json;

use super::model::{self, Scope};
use super::templates::{FIND_MAX, FindLook, card, tag};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::new_task::chips;
use crate::platform::named_accent;
use crate::theme::{Appearance, Choice, Theme, ink_on};

/// The `ui.accent` choices, in the order the swatches show them.
pub(crate) const ACCENTS: [&str; 6] = ["auto", "indigo", "violet", "blue", "teal", "coral"];
/// Below this width the preview sits over its controls, not beside them.
const NARROW: f32 = 700.0;
/// The heading for themes that are the only one of their family.
const MORE: &str = "More";

/// Which themes the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Every theme.
    #[default]
    All,
    /// Dark ones.
    Dark,
    /// Light ones.
    Light,
}

impl Kind {
    const EVERY: [Self; 3] = [Self::All, Self::Dark, Self::Light];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }

    fn fits(self, t: &Theme) -> bool {
        match self {
            Self::All => true,
            Self::Dark => t.appearance == Appearance::Dark,
            Self::Light => t.appearance == Appearance::Light,
        }
    }
}

/// How Tako picks its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// One light theme.
    Light,
    /// One dark theme.
    Dark,
    /// The light or the dark theme, with the system.
    System,
}

/// The themes under their family's heading: families with several themes in the order they
/// come, then the rest together.
pub(crate) fn families(all: &[Arc<Theme>]) -> Vec<(String, Vec<Arc<Theme>>)> {
    let mut out: Vec<(String, Vec<Arc<Theme>>)> = Vec::new();
    for t in all {
        match out.iter_mut().find(|(f, _)| *f == t.family) {
            Some((_, list)) => list.push(Arc::clone(t)),
            None => out.push((t.family.clone(), vec![Arc::clone(t)])),
        }
    }
    let (mut many, single): (Vec<_>, Vec<_>) = out.into_iter().partition(|(_, l)| l.len() > 1);
    let rest: Vec<Arc<Theme>> = single.into_iter().flat_map(|(_, l)| l).collect();
    if many.is_empty() {
        // Nothing to group by: one run, no heading worth showing.
        return vec![(String::new(), rest)];
    }
    if !rest.is_empty() {
        many.push((MORE.to_owned(), rest));
    }
    many
}

/// What the Appearance control shows for `choice` when `used` is the theme on screen.
pub(crate) fn mode_of(choice: &Choice, used: Option<&Theme>) -> Mode {
    if choice.follow_system {
        Mode::System
    } else if used.is_some_and(|t| t.appearance == Appearance::Light) {
        Mode::Light
    } else {
        Mode::Dark
    }
}

fn accent_label(name: &str) -> String {
    let mut s = name.to_owned();
    if let Some(f) = s.get(..1) {
        let up = f.to_uppercase();
        s.replace_range(..1, &up);
    }
    s
}

impl TakoApp {
    pub(super) fn look_choice(&self) -> Choice {
        self.store
            .look
            .as_ref()
            .map(|l| l.choice.clone())
            .unwrap_or_default()
    }

    fn accent_choice(&self) -> &str {
        self.store
            .look
            .as_ref()
            .map_or("auto", |l| l.native.accent.as_str())
    }

    /// The themes on show, family by family: what the kind filter and the find box leave.
    pub(crate) fn themes_shown(&self) -> Vec<(String, Vec<Arc<Theme>>)> {
        let ui = &self.settings_ui;
        let query = ui.theme_find.query();
        let all: Vec<Arc<Theme>> = self
            .themes
            .all()
            .iter()
            .filter(|t| ui.theme_kind.fits(t))
            .filter(|t| {
                query.is_empty()
                    || t.display_name.to_lowercase().contains(&query)
                    || t.family.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        families(&all)
            .into_iter()
            .filter(|(_, l)| !l.is_empty())
            .collect()
    }

    fn themes_flat(&self) -> Vec<Arc<Theme>> {
        self.themes_shown()
            .into_iter()
            .flat_map(|(_, l)| l)
            .collect()
    }

    /// The theme the keys are on: the one last moved to, else the one in use, else the first.
    pub(crate) fn themes_focused(&self) -> Option<Arc<Theme>> {
        let flat = self.themes_flat();
        let ui = &self.settings_ui;
        let named = |n: &str| flat.iter().find(|t| t.name == n).cloned();
        ui.theme_focus
            .as_deref()
            .and_then(named)
            .or_else(|| named(&ui.theme_used))
            .or_else(|| flat.first().cloned())
    }

    /// Moves the focus `by` themes along the list on show.
    pub(super) fn themes_move(&mut self, by: isize) {
        let flat = self.themes_flat();
        let at = self
            .themes_focused()
            .and_then(|f| flat.iter().position(|t| t.name == f.name))
            .unwrap_or(0);
        let next = crate::keys::wrap(at, by, flat.len());
        self.settings_ui.theme_focus = flat.get(next).map(|t| t.name.clone());
        self.settings_ui.theme_hover = None;
    }

    /// Uses `name`: as the light or dark theme when following the system, else as the theme.
    pub(super) fn themes_use(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(theme) = self.themes.get(name).cloned() else {
            return;
        };
        let key = match (self.look_choice().follow_system, theme.appearance) {
            (true, Appearance::Light) => "ui.theme_light",
            (true, Appearance::Dark) => "ui.theme_dark",
            (false, _) => "ui.theme",
        };
        self.settings_ui.theme_focus = Some(name.to_owned());
        self.projects_send(model::set(key, &Scope::Global, json!(name)), cx);
    }

    fn themes_use_focused(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.themes_focused() {
            let name = t.name.clone();
            self.themes_use(&name, cx);
        }
    }

    fn themes_follow(&mut self, on: bool, cx: &mut Context<Self>) {
        self.projects_send(
            model::set("ui.follow_system", &Scope::Global, json!(on)),
            cx,
        );
    }

    /// Sets how Tako picks its theme. Light and Dark stop following the system and, when the
    /// theme in use is the other kind, switch to the theme kept for that mode.
    fn themes_set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let choice = self.look_choice();
        let want = match mode {
            Mode::System => {
                if !choice.follow_system {
                    self.themes_follow(true, cx);
                }
                return;
            }
            Mode::Light => Appearance::Light,
            Mode::Dark => Appearance::Dark,
        };
        if choice.follow_system {
            self.themes_follow(false, cx);
        }
        let fits = |n: &str| self.themes.get(n).is_some_and(|t| t.appearance == want);
        if fits(&choice.theme) {
            return;
        }
        let kept = match want {
            Appearance::Light => choice.theme_light,
            Appearance::Dark => choice.theme_dark,
        };
        let name = if fits(&kept) {
            Some(kept)
        } else {
            self.themes
                .all()
                .iter()
                .find(|t| t.appearance == want)
                .map(|t| t.name.clone())
        };
        if let Some(name) = name {
            self.settings_ui.theme_focus = Some(name.clone());
            self.projects_send(model::set("ui.theme", &Scope::Global, json!(name)), cx);
        }
    }

    fn themes_set_accent(&mut self, name: &str, cx: &mut Context<Self>) {
        self.projects_send(model::set("ui.accent", &Scope::Global, json!(name)), cx);
    }

    fn themes_next_accent(&mut self, cx: &mut Context<Self>) {
        let at = ACCENTS
            .iter()
            .position(|a| *a == self.accent_choice())
            .unwrap_or(0);
        self.themes_set_accent(ACCENTS[(at + 1) % ACCENTS.len()], cx);
    }

    fn themes_step_kind(&mut self) {
        let at = Kind::EVERY
            .iter()
            .position(|k| *k == self.settings_ui.theme_kind)
            .unwrap_or(0);
        self.settings_ui.theme_kind = Kind::EVERY[(at + 1) % Kind::EVERY.len()];
    }

    fn themes_find(&mut self) {
        let find = &mut self.settings_ui.theme_find;
        find.on = true;
        find.caret.place(&find.text, find.text.len(), false);
    }

    /// A key on the page while its find box is closed; true when it was used.
    pub(super) fn themes_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        match key {
            "enter" | "space" | " " => self.themes_use_focused(cx),
            "l" | "right" => self.themes_move(1),
            "h" | "left" => self.themes_move(-1),
            "s" => {
                let on = !self.look_choice().follow_system;
                self.themes_follow(on, cx);
            }
            "a" => self.themes_next_accent(cx),
            "f" => self.themes_step_kind(),
            "/" => self.themes_find(),
            "escape" if self.settings_ui.theme_focus.is_some() => {
                self.settings_ui.theme_focus = None;
                self.settings_ui.theme_hover = None;
            }
            _ => return false,
        }
        true
    }

    /// A key while the find box has them.
    pub(crate) fn themes_find_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let find = &mut self.settings_ui.theme_find;
        let m = ks.modifiers;
        if find.caret.key(&mut find.text, ks, false).is_some() {
            // An editing key: the caret did it.
        } else if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let text = crate::keys::paste_text(&text, false);
                find.caret.insert(&mut find.text, &text, Some(FIND_MAX));
            }
        } else {
            match ks.key.as_str() {
                "escape" => find.clear(),
                "enter" | "tab" | "down" => find.on = false,
                "space" => find.caret.insert(&mut find.text, " ", Some(FIND_MAX)),
                k => match crate::keys::typed(ks) {
                    Some(c) => find.caret.insert(&mut find.text, c, Some(FIND_MAX)),
                    // Quit and close-window go on to their bindings; other shortcuts wait.
                    None if m.platform || m.control || m.alt => return matches!(k, "q" | "w"),
                    None => {}
                },
            }
        }
        cx.notify();
        true
    }

    /// The accent a preview of `th` wears: the named one when chosen, else the theme's own.
    fn preview_accent(&self, th: &Theme) -> Rgba {
        named_accent(self.accent_choice()).unwrap_or(th.c.accent)
    }

    /// Themes: the preview with its controls, then every theme by family.
    pub(super) fn settings_themes_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let ui = &self.settings_ui;
        let choice = self.look_choice();
        let used = self.themes.get(&ui.theme_used).cloned();
        let focused = self.themes_focused();
        let hovered = ui
            .theme_hover
            .as_deref()
            .and_then(|n| self.themes.get(n))
            .cloned();
        let looked = hovered.or_else(|| focused.clone()).or_else(|| used.clone());
        let previewing = match (&looked, &used) {
            (Some(l), Some(u)) => l.name != u.name,
            _ => false,
        };
        let wide = ui.room >= NARROW;

        let hero = looked.as_ref().map(|shown| {
            let side = self.themes_controls(t, shown, used.as_deref(), &choice, previewing);
            let big = self.big_preview(t, shown);
            let hero = card(t).p(px(14.0)).gap(px(16.0));
            if wide {
                hero.flex_row()
                    .child(div().flex_1().min_w_0().child(big))
                    .child(div().w(px(330.0)).flex_none().child(side))
            } else {
                hero.child(big).child(side)
            }
        });

        let find = self.find_box(
            t,
            &ui.theme_find,
            &FindLook {
                id: "settings-theme-find",
                hint: "Find a theme",
                keycap: "/",
                place: |app, at, extend| {
                    let find = &mut app.settings_ui.theme_find;
                    find.caret.place(&find.text, at, extend);
                },
            },
            self.settings_click(|app, _| app.themes_find()),
        );
        let count = |k: Kind| self.themes.all().iter().filter(|th| k.fits(th)).count();
        let kinds = chips(
            t,
            Kind::EVERY.into_iter().map(|k| {
                let pick = self.settings_click(move |app, _| app.settings_ui.theme_kind = k);
                let label: SharedString = format!("{} {}", k.label(), count(k)).into();
                (label, ui.theme_kind == k, false, pick)
            }),
        );
        let hint = |keys: &'static str, what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(Kbd::new(t, keys))
                .child(what)
        };
        let tools = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .pr(px(4.0))
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child("Themes"),
            )
            .child(find.w(px(230.0)).flex_none())
            .child(kinds)
            .child(Kbd::new(t, "f"))
            .child(div().flex_1())
            .when(wide, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(hint("h j k l", "move"))
                        .child(hint("⏎", "use")),
                )
            });

        let shown = self.themes_shown();
        let mut list = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap_x(px(22.0))
            .gap_y(px(16.0));
        for (family, themes) in &shown {
            let mut row = div().flex().flex_row().flex_wrap().gap(px(12.0));
            for th in themes {
                let state = Self::theme_state(t, th, used.as_deref(), &choice);
                let on = focused.as_ref().is_some_and(|f| f.name == th.name);
                row = row.child(self.theme_card(t, th, state, on, on && previewing));
            }
            list = list.child(
                div()
                    .flex()
                    .flex_col()
                    .max_w_full()
                    .gap(px(8.0))
                    .when(!family.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(c.fg2))
                                .child(family.to_uppercase()),
                        )
                    })
                    .child(row),
            );
        }
        if shown.is_empty() {
            list = list.child(
                div()
                    .py(px(14.0))
                    .text_color(hsla(c.fg2))
                    .child("No theme matches. Try fewer letters, or All."),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .children(hero)
            .child(tools)
            .child(list)
            .into_any_element()
    }

    /// What a card says about its theme: in use, or kept for light or dark mode.
    fn theme_state(
        t: &Theme,
        th: &Theme,
        used: Option<&Theme>,
        choice: &Choice,
    ) -> Option<(&'static str, Rgba)> {
        if !choice.follow_system {
            return used
                .is_some_and(|u| u.name == th.name)
                .then_some(("In use", t.c.green));
        }
        if th.name == choice.theme_light {
            Some(("Light mode", t.c.orange))
        } else if th.name == choice.theme_dark {
            Some(("Dark mode", t.c.blue))
        } else {
            None
        }
    }

    /// The name of the theme on show with how Tako picks one, and the accent.
    fn themes_controls(
        &self,
        t: &Arc<Theme>,
        shown: &Theme,
        used: Option<&Theme>,
        choice: &Choice,
        previewing: bool,
    ) -> AnyElement {
        let c = &t.c;
        let label = |text: &'static str| {
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg2))
                .child(text)
        };
        let note = if previewing {
            let name = used.map_or("Another theme", |u| u.display_name.as_str());
            format!("{name} is in use. Enter switches, Esc goes back.")
        } else if choice.follow_system {
            let mode = match shown.appearance {
                Appearance::Light => "light",
                Appearance::Dark => "dark",
            };
            format!("Following the system, which is in {mode} mode.")
        } else {
            let accent = self.accent_choice();
            let kind = if shown.appearance == Appearance::Light {
                "Light"
            } else {
                "Dark"
            };
            if accent == "auto" {
                format!("{kind}, with its own accent.")
            } else {
                format!("{kind}, with the {accent} accent.")
            }
        };
        let head = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(label(if previewing {
                "PREVIEWING"
            } else {
                "NOW USING"
            }))
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(hsla(c.fg))
                    .child(shown.display_name.clone()),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg2))
                    .child(note),
            );

        let mode = mode_of(choice, used);
        let seg = |id: &'static str, m: Mode, glyph: Glyph, text: &'static str| {
            let on = mode == m;
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(t.radii.input))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .when(on, |d| {
                    d.bg(hsla(c.raised)).border_1().border_color(hsla(c.line2))
                })
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .cursor_pointer()
                .on_click(self.settings_click(move |app, cx| app.themes_set_mode(m, cx)))
                .child(Icon::new(glyph, if on { c.fg } else { c.fg2 }).size(13.0))
                .child(text)
        };
        let appearance = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(label("APPEARANCE"))
                    .child(Kbd::new(t, "s"))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg3))
                            .child("follows the system"),
                    ),
            )
            .child(
                div().flex().child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(2.0))
                        .p(px(2.0))
                        .rounded(px(t.radii.control))
                        .bg(hsla(c.raised2))
                        .child(seg("settings-theme-light", Mode::Light, path::SUN, "Light"))
                        .child(seg("settings-theme-dark", Mode::Dark, path::MOON, "Dark"))
                        .child(seg(
                            "settings-theme-system",
                            Mode::System,
                            path::MONITOR,
                            "Follow system",
                        )),
                ),
            );

        let slots = choice.follow_system.then(|| {
            let slot =
                |id: &'static str, kind: Kind, glyph: Glyph, mode: &'static str, name: &str| {
                    let th = self.themes.get(name);
                    let now = used.is_some_and(|u| u.name == name);
                    let focus = name.to_owned();
                    div()
                        .id(id)
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(t.radii.control))
                        .bg(hsla(c.content))
                        .border_1()
                        .border_color(hsla(if now { c.accent_ring } else { c.line2 }))
                        .hover(|s| s.bg(hsla(c.hover)))
                        .cursor_pointer()
                        .on_click(self.settings_click(move |app, _| {
                            app.settings_ui.theme_kind = kind;
                            app.settings_ui.theme_focus = Some(focus.clone());
                            app.settings_ui.reveal.follow(0);
                        }))
                        .children(th.map(|th| {
                            div()
                                .size(px(24.0))
                                .flex_none()
                                .rounded(px(6.0))
                                .bg(hsla(th.c.side))
                                .border_1()
                                .border_color(hsla(c.line2))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(div().size(px(10.0)).rounded_full().bg(hsla(th.c.accent)))
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(4.0))
                                        .text_size(px(11.0))
                                        .text_color(hsla(c.fg2))
                                        .child(Icon::new(glyph, c.fg2).size(11.0))
                                        .child(if now {
                                            format!("{mode} · now")
                                        } else {
                                            mode.to_owned()
                                        }),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(c.fg))
                                        .child(th.map_or_else(
                                            || name.to_owned(),
                                            |t| t.display_name.clone(),
                                        )),
                                ),
                        )
                };
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(label("THEME FOR EACH MODE"))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg3))
                                .child("click one to change it"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(slot(
                            "settings-slot-light",
                            Kind::Light,
                            path::SUN,
                            "Light mode",
                            &choice.theme_light,
                        ))
                        .child(slot(
                            "settings-slot-dark",
                            Kind::Dark,
                            path::MOON,
                            "Dark mode",
                            &choice.theme_dark,
                        )),
                )
        });

        let chosen = self.accent_choice().to_owned();
        let mut swatches = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0));
        for (i, name) in ACCENTS.into_iter().enumerate() {
            let on = chosen == name;
            let color = named_accent(name);
            let ring = if on { c.fg } else { c.line2 };
            let pick = self.settings_click(move |app, cx| app.themes_set_accent(name, cx));
            let swatch = div()
                .id(("settings-accent", i))
                .h(px(26.0))
                .rounded_full()
                .border_2()
                .border_color(hsla(ring))
                .cursor_pointer()
                .on_click(pick);
            swatches = swatches.child(match color {
                Some(color) => swatch.w(px(26.0)).bg(hsla(color)),
                // Auto has no colour of its own: the system's accent, else the theme's.
                None => swatch
                    .px(px(9.0))
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c.fg))
                    .bg(hsla(c.raised2))
                    .child("Auto"),
            });
        }
        let accent = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(label("ACCENT"))
                    .child(Kbd::new(t, "a"))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg3))
                            .child("next colour"),
                    ),
            )
            .child(
                swatches.child(div().text_size(px(12.0)).text_color(hsla(c.fg2)).child(
                    if chosen == "auto" {
                        "The system's accent, else the theme's".to_owned()
                    } else {
                        accent_label(&chosen)
                    },
                )),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(head)
            .child(appearance)
            .children(slots)
            .child(accent)
            .into_any_element()
    }

    /// A small Tako window in `th`'s colours: the sidebar, a few tasks and a terminal.
    fn big_preview(&self, t: &Arc<Theme>, th: &Theme) -> AnyElement {
        let p = &th.c;
        let accent = self.preview_accent(th);
        let nav = |text: &'static str, on: bool| {
            div()
                .px(px(7.0))
                .py(px(3.0))
                .rounded(px(5.0))
                .text_size(px(11.0))
                .text_color(hsla(if on { p.fg } else { p.fg2 }))
                .when(on, |d| d.bg(hsla(p.raised2)))
                .child(text)
        };
        let task = |title: &'static str, state: &'static str, color: Rgba| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(9.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .bg(hsla(p.raised))
                .border_1()
                .border_color(hsla(p.line))
                .child(
                    div()
                        .size(px(7.0))
                        .flex_none()
                        .rounded_full()
                        .bg(hsla(color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(hsla(p.fg))
                        .child(title),
                )
                .child(
                    div()
                        .flex_none()
                        .font(t.fonts.mono.clone())
                        .text_size(px(10.0))
                        .text_color(hsla(p.fg2))
                        .child(state),
                )
        };
        let word = |text: &'static str, color: Rgba| div().text_color(hsla(color)).child(text);
        let line = || div().flex().flex_row().gap(px(6.0));
        div()
            .flex()
            .flex_row()
            .min_h(px(214.0))
            .rounded(px(10.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(p.line2))
            .bg(hsla(p.content))
            .child(
                div()
                    .w(px(112.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .px(px(8.0))
                    .py(px(10.0))
                    .bg(hsla(p.side))
                    .child(
                        div()
                            .px(px(7.0))
                            .pb(px(5.0))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.fg))
                            .child("Shop"),
                    )
                    .child(nav("Dashboard", false))
                    .child(nav("Tasks", true))
                    .child(nav("Sessions", false))
                    .child(nav("Activity", false)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .p(px(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(p.fg))
                                    .child("Tasks"),
                            )
                            .child(
                                div()
                                    .px(px(9.0))
                                    .py(px(3.0))
                                    .rounded(px(6.0))
                                    .bg(hsla(accent))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(ink_on(accent)))
                                    .child("New task"),
                            ),
                    )
                    .child(task("SHOP-42 Add CSV export", "running", p.green))
                    .child(task("SHOP-43 Fix login redirect", "needs you", p.orange))
                    .child(task("SHOP-44 Flaky cart test", "failed", p.red))
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .px(px(10.0))
                            .py(px(8.0))
                            .rounded(px(7.0))
                            .bg(hsla(p.term))
                            .font(t.fonts.mono.clone())
                            .text_size(px(10.5))
                            .child(
                                line()
                                    .child(word("✓", p.green))
                                    .child(word("cargo test", p.fg2))
                                    .child(word("--workspace", p.blue)),
                            )
                            .child(
                                line()
                                    .child(word("nova", p.violet))
                                    .child(word("wrote", p.fg2))
                                    .child(word("export.rs", p.fg)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// A theme's card: a small window in its colours, its name, light or dark, and its state.
    fn theme_card(
        &self,
        t: &Arc<Theme>,
        th: &Arc<Theme>,
        state: Option<(&'static str, Rgba)>,
        focused: bool,
        previewing: bool,
    ) -> AnyElement {
        let c = &t.c;
        let p = &th.c;
        let bar =
            |w: f32, h: f32, color: Rgba| div().h(px(h)).w(px(w)).rounded(px(2.0)).bg(hsla(color));
        let dot = |color: Rgba| div().size(px(7.0)).rounded_full().bg(hsla(color));
        let preview = div()
            .flex()
            .flex_row()
            .h(px(104.0))
            .rounded(px(8.0))
            .overflow_hidden()
            .border_1()
            .border_color(hsla(p.line2))
            .bg(hsla(p.content))
            .child(
                div()
                    .w(px(46.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .p(px(7.0))
                    .bg(hsla(p.side))
                    .child(bar(26.0, 4.0, self.preview_accent(th)))
                    .child(bar(30.0, 4.0, p.fg3))
                    .child(bar(22.0, 4.0, p.fg3))
                    .child(bar(28.0, 4.0, p.fg3)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .p(px(8.0))
                    .child(bar(74.0, 4.0, p.fg))
                    .child(bar(52.0, 4.0, p.fg2))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(4.0))
                            .p(px(6.0))
                            .rounded(px(5.0))
                            .bg(hsla(p.raised))
                            .border_1()
                            .border_color(hsla(p.line))
                            .child(dot(p.green))
                            .child(dot(p.orange))
                            .child(dot(p.red))
                            .child(dot(p.blue))
                            .child(dot(p.violet)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .p(px(6.0))
                            .rounded(px(5.0))
                            .bg(hsla(p.term))
                            .child(bar(60.0, 3.0, p.green))
                            .child(bar(42.0, 3.0, p.fg2)),
                    ),
            );
        let light = th.appearance == Appearance::Light;
        let name = th.name.clone();
        let hover = th.name.clone();
        let weak = self.settings_ui.weak.clone();
        let ring = focused || state.is_some();
        div()
            .id(SharedString::from(format!("settings-theme-{}", th.name)))
            .w(px(196.0))
            .flex()
            .flex_col()
            .gap(px(7.0))
            .p(px(8.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_2()
            .border_color(hsla(if focused {
                c.accent
            } else if ring {
                c.accent_ring
            } else {
                c.raised
            }))
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(self.settings_click(move |app, cx| app.themes_use(&name, cx)))
            .on_hover(move |over, _, cx| {
                let Some(this) = &weak else {
                    return;
                };
                let _gone = this.update(cx, |app, cx| {
                    let ui = &mut app.settings_ui;
                    if *over {
                        ui.theme_hover = Some(hover.clone());
                    } else if ui.theme_hover.as_deref() == Some(hover.as_str()) {
                        ui.theme_hover = None;
                    }
                    cx.notify();
                });
            })
            .children(self.settings_ui.reveal.mark(focused))
            .child(
                div()
                    .relative()
                    .child(preview)
                    .children(state.map(|(text, color)| {
                        // On the card's own surface, so it reads over any theme's preview.
                        div()
                            .absolute()
                            .top(px(6.0))
                            .right(px(6.0))
                            .rounded(px(t.radii.chip))
                            .bg(hsla(c.raised))
                            .child(tag(t, text, color, true))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .min_h(px(22.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(th.display_name.clone()),
                    )
                    .child(Icon::new(if light { path::SUN } else { path::MOON }, c.fg3).size(13.0)),
            )
            .when(previewing, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg2))
                        .child(Icon::new(path::EYE, c.fg2).size(12.0))
                        .child("Previewing")
                        .child(div().flex_1())
                        .child(Kbd::new(t, "⏎"))
                        .child("use"),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Themes;

    #[test]
    fn themes_group_by_family_and_lone_ones_go_last() {
        let all = Themes::builtin();
        let groups = families(all.all());
        let names: Vec<&str> = groups.iter().map(|(f, _)| f.as_str()).collect();
        assert_eq!(names.first(), Some(&"Tako"));
        assert_eq!(names.last(), Some(&MORE));
        let total: usize = groups.iter().map(|(_, l)| l.len()).sum();
        assert_eq!(total, all.all().len(), "every theme has a place");
        assert!(groups.iter().all(|(f, l)| f == MORE || l.len() > 1));
    }

    #[test]
    fn the_appearance_control_reads_the_choice() {
        let all = Themes::builtin();
        let light = all.all().iter().find(|t| t.appearance == Appearance::Light);
        let dark = all.all().iter().find(|t| t.appearance == Appearance::Dark);
        let mut choice = Choice::default();
        assert_eq!(mode_of(&choice, dark.map(Arc::as_ref)), Mode::Dark);
        assert_eq!(mode_of(&choice, light.map(Arc::as_ref)), Mode::Light);
        choice.follow_system = true;
        assert_eq!(mode_of(&choice, light.map(Arc::as_ref)), Mode::System);
    }
}
