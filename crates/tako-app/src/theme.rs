//! Theme tokens: the colours, fonts, sizes and radii every component reads.
//!
//! Themes come from takod's `theme` table (`setup.list`); the built-in ones are also compiled in
//! from tako-db's seed file, so the first frame needs no daemon. Which theme is
//! active follows the `ui.theme*` settings and, with `ui.follow_system`, the system appearance.
//!
//! [`Theme::contrast_failures`] is the WCAG AA check for text tokens; every built-in theme must
//! pass it (a test runs it on each).

use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{App, Font, FontFallbacks, FontFeatures, FontStyle, FontWeight, Global, Hsla, Rgba};
use serde::Deserialize;
use serde_json::Value;

/// The seed file takod loads into the `theme` table.
const BUILTIN_TOML: &str = include_str!("../../tako-db/seed/themes.toml");
/// The theme used when nothing else resolves.
pub(crate) const FALLBACK_DARK: &str = "tako-dark";
/// Its light partner.
pub(crate) const FALLBACK_LIGHT: &str = "tako-light";

/// WCAG AA for normal-size text.
pub(crate) const AA: f32 = 4.5;

/// Why a theme's tokens can't be used.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ThemeError {
    /// The JSON or TOML doesn't have the expected shape.
    #[error("theme {name}: {error}")]
    Shape {
        /// The theme.
        name: String,
        /// What's wrong.
        error: String,
    },
    /// A colour isn't `#RRGGBB`, `#RRGGBBAA` or `rgba(r,g,b,a)`.
    #[error("theme {name}: colour {token} = {value:?} isn't #RRGGBB or rgba()")]
    Color {
        /// The theme.
        name: String,
        /// The token.
        token: String,
        /// Its text.
        value: String,
    },
}

/// Light or dark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Appearance {
    /// Dark backgrounds.
    Dark,
    /// Light backgrounds.
    Light,
}

impl Appearance {
    fn parse(base: &str) -> Self {
        if base == "light" {
            Self::Light
        } else {
            Self::Dark
        }
    }

    /// The system's appearance, from GPUI's window appearance.
    #[must_use]
    pub(crate) fn of_window(a: gpui::WindowAppearance) -> Self {
        match a {
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight => Self::Light,
            gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => Self::Dark,
        }
    }
}

/// Parses `#RRGGBB`, `#RRGGBBAA` or `rgba(r, g, b, a)` (r, g, b 0..255, a 0..1).
#[must_use]
pub(crate) fn parse_color(text: &str) -> Option<Rgba> {
    let t = text.trim();
    if let Some(hex) = t.strip_prefix('#') {
        let byte = |i: usize| -> Option<f32> {
            Some(f32::from(u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()?) / 255.0)
        };
        return match hex.len() {
            6 => Some(Rgba {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: 1.0,
            }),
            8 => Some(Rgba {
                r: byte(0)?,
                g: byte(2)?,
                b: byte(4)?,
                a: byte(6)?,
            }),
            _ => None,
        };
    }
    let inner = t.strip_prefix("rgba(")?.strip_suffix(')')?;
    let parts: Vec<f32> = inner
        .split(',')
        .map(|p| p.trim().parse::<f32>().ok())
        .collect::<Option<_>>()?;
    let [r, g, b, a] = parts[..] else {
        return None;
    };
    let ok = |v: f32, max: f32| v.is_finite() && (0.0..=max).contains(&v);
    (ok(r, 255.0) && ok(g, 255.0) && ok(b, 255.0) && ok(a, 1.0)).then_some(Rgba {
        r: r / 255.0,
        g: g / 255.0,
        b: b / 255.0,
        a,
    })
}

/// `fg` painted over `bg` at `alpha` (bg is taken as opaque).
#[must_use]
pub(crate) fn over(fg: Rgba, bg: Rgba, alpha: f32) -> Rgba {
    let mix = |f: f32, b: f32| f * alpha + b * (1.0 - alpha);
    Rgba {
        r: mix(fg.r, bg.r),
        g: mix(fg.g, bg.g),
        b: mix(fg.b, bg.b),
        a: 1.0,
    }
}

/// A token as painted on `bg`: its own alpha composited.
#[must_use]
fn flatten(c: Rgba, bg: Rgba) -> Rgba {
    over(Rgba { a: 1.0, ..c }, bg, c.a)
}

/// WCAG relative luminance.
#[must_use]
pub(crate) fn luminance(c: Rgba) -> f32 {
    let lin = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

/// WCAG contrast ratio, 1 to 21.
#[must_use]
pub(crate) fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// The text colour for a fill of `bg`: white, or near-black where that reads better.
#[must_use]
pub(crate) fn ink_on(bg: Rgba) -> Rgba {
    let grey = |r: f32, g: f32, b: f32| Rgba { r, g, b, a: 1.0 };
    let (light, dark) = (grey(1.0, 1.0, 1.0), grey(0.063, 0.067, 0.094));
    if contrast(light, bg) >= contrast(dark, bg) {
        light
    } else {
        dark
    }
}

macro_rules! colors {
    ($($(#[$doc:meta])* $field:ident),* $(,)?) => {
        /// A theme's colours (the design's CSS variables).
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub(crate) struct Colors {
            $($(#[$doc])* pub(crate) $field: Rgba,)*
        }

        impl Colors {
            fn from_map(name: &str, map: &BTreeMap<String, String>) -> Result<Self, ThemeError> {
                let get = |token: &str| -> Result<Rgba, ThemeError> {
                    let text = map.get(token).ok_or_else(|| ThemeError::Shape {
                        name: name.to_owned(),
                        error: format!("no colour {token}"),
                    })?;
                    parse_color(text).ok_or_else(|| ThemeError::Color {
                        name: name.to_owned(),
                        token: token.to_owned(),
                        value: text.clone(),
                    })
                };
                Ok(Self { $($field: get(stringify!($field))?,)* })
            }
        }
    };
}

colors! {
    /// Behind the window.
    desk,
    /// Window chrome.
    win,
    /// Sidebar.
    side,
    /// Main content.
    content,
    /// Cards and panels on the content.
    raised,
    /// Controls on raised surfaces (chips, segmented controls, keycaps).
    raised2,
    /// Hover wash.
    hover,
    /// Selection wash.
    sel,
    /// Hairline.
    line,
    /// Stronger line (control outlines).
    line2,
    /// Body text.
    fg,
    /// Secondary text.
    fg2,
    /// Meta text.
    fg3,
    /// Terminal background.
    term,
    /// Behind a sheet.
    scrim,
    /// Done, passed.
    green,
    /// Failed, blocked.
    red,
    /// Needs you.
    orange,
    /// Interrupted.
    yellow,
    /// Running.
    blue,
    /// Planned, testing, review.
    violet,
    /// Idle, queued.
    gray,
    /// Back-end workspace.
    be,
    /// Front-end workspace.
    fe,
    /// Accent fill.
    accent,
    /// Accent wash (selected rows, chips).
    accent_soft,
    /// Accent outline and focus ring.
    accent_ring,
    /// Accent as text.
    accent_fg,
}

/// The terminal palette.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Terminal {
    /// Background.
    pub(crate) background: Rgba,
    /// Default text.
    pub(crate) foreground: Rgba,
    /// Cursor.
    pub(crate) cursor: Rgba,
    /// The 16 ANSI colours.
    pub(crate) ansi: [Rgba; 16],
}

/// Font families with the platform's fallbacks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fonts {
    /// The interface font.
    pub(crate) ui: Font,
    /// Code, keys and ids.
    pub(crate) mono: Font,
}

impl Fonts {
    /// The families a theme names (SF Pro, SF Mono), mapped to what this platform has.
    #[must_use]
    pub(crate) fn for_platform(ui: &str, mono: &str) -> Self {
        Self {
            ui: font(ui_family(ui), ui_fallbacks()),
            mono: font(mono_family(mono), mono_fallbacks()),
        }
    }
}

fn font(family: String, fallbacks: &[&str]) -> Font {
    Font {
        family: family.into(),
        features: FontFeatures::default(),
        fallbacks: Some(FontFallbacks::from_fonts(
            fallbacks.iter().map(|s| (*s).to_owned()).collect(),
        )),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    }
}

fn is_sf(name: &str) -> bool {
    name.starts_with("SF ") || name.is_empty() || name == "System"
}

/// SF Pro is the system font on macOS; elsewhere use the platform's own UI font.
fn ui_family(name: &str) -> String {
    if !is_sf(name) {
        return name.to_owned();
    }
    if cfg!(target_os = "macos") {
        ".SystemUIFont"
    } else if cfg!(windows) {
        "Segoe UI"
    } else {
        "Inter"
    }
    .to_owned()
}

fn ui_fallbacks() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["Helvetica Neue", "Helvetica"]
    } else if cfg!(windows) {
        &["Segoe UI", "Arial"]
    } else {
        &["Noto Sans", "DejaVu Sans", "Liberation Sans", "Ubuntu"]
    }
}

/// The bundled Nerd Font on every OS, so keys, ids and icons look the same everywhere; any
/// other installed family when the user picks one.
fn mono_family(name: &str) -> String {
    if !is_sf(name) {
        return name.to_owned();
    }
    crate::components::icon::NERD_FAMILY.to_owned()
}

fn mono_fallbacks() -> &'static [&'static str] {
    if cfg!(target_os = "macos") {
        &["JetBrainsMono Nerd Font", "SF Mono", "Menlo"]
    } else if cfg!(windows) {
        &["JetBrainsMono Nerd Font", "Cascadia Mono", "Consolas"]
    } else {
        &[
            "JetBrainsMono Nerd Font",
            "DejaVu Sans Mono",
            "Noto Sans Mono",
        ]
    }
}

/// Text sizes in points.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub(crate) struct Sizes {
    /// Body (13).
    pub(crate) ui: f32,
    /// Meta and pills (11.5).
    pub(crate) small: f32,
    /// Code (12).
    pub(crate) mono: f32,
}

/// Corner radii in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub(crate) struct Radii {
    /// Window.
    pub(crate) window: f32,
    /// Cards and menus.
    pub(crate) panel: f32,
    /// Buttons, rows, segmented controls.
    pub(crate) control: f32,
    /// Text fields.
    pub(crate) input: f32,
    /// Keycaps and small badges.
    pub(crate) chip: f32,
}

#[derive(Deserialize)]
struct Tokens {
    display_name: String,
    family: String,
    colors: BTreeMap<String, String>,
    terminal: TerminalTokens,
    fonts: FontTokens,
    sizes: Sizes,
    radii: Radii,
}

#[derive(Deserialize)]
struct TerminalTokens {
    background: String,
    foreground: String,
    cursor: String,
    ansi: Vec<String>,
}

#[derive(Deserialize)]
struct FontTokens {
    ui: String,
    mono: String,
}

/// One theme, ready to draw with.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Theme {
    /// Unique name (`tako-dark`).
    pub(crate) name: String,
    /// Shown in pickers (`Tako Dark`).
    pub(crate) display_name: String,
    /// Family it belongs to (`Tako`, `Tokyo Night`).
    pub(crate) family: String,
    /// Light or dark.
    pub(crate) appearance: Appearance,
    /// Colours.
    pub(crate) c: Colors,
    /// Terminal palette.
    pub(crate) terminal: Terminal,
    /// Fonts.
    pub(crate) fonts: Fonts,
    /// Text sizes.
    pub(crate) sizes: Sizes,
    /// Corner radii.
    pub(crate) radii: Radii,
    /// How see-through the window's surfaces are (`ui.glass`).
    pub(crate) glass: crate::glass::Glass,
}

impl Theme {
    /// A theme from its row: name, base (`dark` or `light`) and tokens JSON.
    ///
    /// # Errors
    ///
    /// [`ThemeError`] when the tokens miss a field or a colour doesn't parse.
    pub(crate) fn from_tokens(name: &str, base: &str, tokens: &Value) -> Result<Self, ThemeError> {
        let shape = |e: serde_json::Error| ThemeError::Shape {
            name: name.to_owned(),
            error: e.to_string(),
        };
        let t: Tokens = serde_json::from_value(tokens.clone()).map_err(shape)?;
        let color = |token: &str, text: &str| {
            parse_color(text).ok_or_else(|| ThemeError::Color {
                name: name.to_owned(),
                token: token.to_owned(),
                value: text.to_owned(),
            })
        };
        let ansi: Vec<Rgba> = t
            .terminal
            .ansi
            .iter()
            .map(|a| color("terminal.ansi", a))
            .collect::<Result<_, _>>()?;
        let ansi: [Rgba; 16] = ansi.try_into().map_err(|_| ThemeError::Shape {
            name: name.to_owned(),
            error: "terminal.ansi needs 16 colours".into(),
        })?;
        Ok(Self {
            name: name.to_owned(),
            display_name: t.display_name,
            family: t.family,
            appearance: Appearance::parse(base),
            c: Colors::from_map(name, &t.colors)?,
            terminal: Terminal {
                background: color("terminal.background", &t.terminal.background)?,
                foreground: color("terminal.foreground", &t.terminal.foreground)?,
                cursor: color("terminal.cursor", &t.terminal.cursor)?,
                ansi,
            },
            fonts: Fonts::for_platform(&t.fonts.ui, &t.fonts.mono),
            sizes: t.sizes,
            radii: t.radii,
            glass: crate::glass::Glass::OFF,
        })
    }

    /// The theme with the user's fonts and interface size (`ui.font`, `ui.font_mono`,
    /// `ui.font_size`); sizes scale from the design's 13 pt body.
    #[must_use]
    pub(crate) fn with_text(mut self, ui: &str, mono: &str, size: f32) -> Self {
        self.fonts = Fonts::for_platform(ui, mono);
        let scale = size.clamp(11.0, 16.0) / 13.0;
        self.sizes = Sizes {
            ui: 13.0 * scale,
            small: 11.5 * scale,
            mono: 12.0 * scale,
        };
        self
    }

    /// Whether the theme is dark.
    #[must_use]
    pub(crate) fn is_dark(&self) -> bool {
        self.appearance == Appearance::Dark
    }

    /// A colour as GPUI's Hsla.
    #[must_use]
    pub(crate) fn hsla(c: Rgba) -> Hsla {
        c.into()
    }

    /// The colour of a status (task, work item, session, check, message), as the design's
    /// `.s-*` classes give it; unknown statuses are gray.
    #[must_use]
    pub(crate) fn status_color(&self, status: &str) -> Rgba {
        let c = &self.c;
        match status {
            "awaiting_approval" | "clarifying" | "waiting_approval" | "needs" | "feedback" => {
                c.orange
            }
            "in_progress" | "running" | "merging" => c.blue,
            "testing" | "in_review" | "planned" | "decision" | "starting" => c.violet,
            "blocked" | "failed" | "error" | "urgent" | "crash" => c.red,
            "done" | "passed" | "completed" | "met" | "ready" | "delivered" | "clean" => c.green,
            "interrupted" => c.yellow,
            _ => c.gray,
        }
    }

    /// A colour somebody picked (a task type's), moved toward the text colour until it can be
    /// read on a pill of its own colour.
    #[must_use]
    pub(crate) fn readable(&self, color: Rgba) -> Rgba {
        (0_u8..=10)
            .map(|n| over(self.c.fg, color, f32::from(n) / 10.0))
            .find(|c| contrast(*c, over(*c, self.c.content, 0.15)) >= AA)
            .unwrap_or(self.c.fg)
    }

    /// The colour of a lifecycle state (a board column).
    #[must_use]
    pub(crate) fn lifecycle_color(&self, state: &str) -> Rgba {
        let c = &self.c;
        match state {
            "backlog" => c.violet,
            "ready" => c.accent,
            "in_progress" => c.blue,
            "awaiting_approval" => c.orange,
            "blocked" => c.red,
            "done" => c.green,
            _ => c.gray,
        }
    }

    /// The colour of a priority, 0 (highest) to 4.
    #[must_use]
    pub(crate) fn priority_color(&self, priority: u8) -> Rgba {
        match priority {
            0 => self.c.red,
            1 => self.c.orange,
            2 => self.c.blue,
            _ => self.c.gray,
        }
    }

    /// Every pair of text token and background that falls below WCAG AA (4.5:1), as
    /// `token on background = ratio`. Body text (fg, fg2) is checked on every surface; meta
    /// text (fg3) on every surface but raised2 (controls carry fg2); status, accent and
    /// workspace colours as pill text (their 15% wash over the content) and on raised panels.
    #[must_use]
    pub(crate) fn contrast_failures(&self) -> Vec<String> {
        let c = &self.c;
        let all = [
            ("content", c.content),
            ("win", c.win),
            ("side", c.side),
            ("raised", c.raised),
            ("raised2", c.raised2),
        ];
        let mut pairs: Vec<(&str, Rgba, &str, Rgba)> = Vec::new();
        for (name, fg) in [("fg", c.fg), ("fg2", c.fg2)] {
            for (bg_name, bg) in all {
                pairs.push((name, fg, bg_name, bg));
            }
        }
        for (bg_name, bg) in &all[..4] {
            pairs.push(("fg3", c.fg3, bg_name, *bg));
        }
        let tinted = [
            ("green", c.green),
            ("red", c.red),
            ("orange", c.orange),
            ("yellow", c.yellow),
            ("blue", c.blue),
            ("violet", c.violet),
            ("gray", c.gray),
            ("accent_fg", c.accent_fg),
            ("be", c.be),
            ("fe", c.fe),
        ];
        let mut out = Vec::new();
        for (name, fg) in tinted {
            let pill = over(fg, c.content, 0.15);
            let r = contrast(fg, pill);
            if r < AA {
                out.push(format!("{name} on its pill = {r:.2}"));
            }
            pairs.push((name, fg, "raised", c.raised));
        }
        for (name, fg, bg_name, bg) in pairs {
            let bg = flatten(bg, c.content);
            let r = contrast(flatten(fg, bg), bg);
            if r < AA {
                out.push(format!("{name} on {bg_name} = {r:.2}"));
            }
        }
        out
    }
}

/// Every theme the app knows, by name.
#[derive(Debug, Clone)]
pub(crate) struct Themes {
    all: Vec<Arc<Theme>>,
}

#[derive(Deserialize)]
struct SeedFile {
    theme: Vec<SeedTheme>,
    common: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
struct SeedTheme {
    name: String,
    display_name: String,
    family: String,
    base: String,
    colors: serde_json::Map<String, Value>,
    terminal: serde_json::Map<String, Value>,
}

impl Themes {
    /// The built-in themes, compiled in from the seed file takod loads.
    #[must_use]
    pub(crate) fn builtin() -> Self {
        let file: SeedFile = match toml::from_str(BUILTIN_TOML) {
            Ok(f) => f,
            Err(e) => {
                tracing::error!(%e, "the built-in themes don't parse");
                return Self { all: Vec::new() };
            }
        };
        let mut all = Vec::new();
        for t in file.theme {
            let mut tokens = file.common.clone();
            tokens.insert("display_name".into(), Value::String(t.display_name));
            tokens.insert("family".into(), Value::String(t.family));
            tokens.insert("colors".into(), Value::Object(t.colors));
            tokens.insert("terminal".into(), Value::Object(t.terminal));
            match Theme::from_tokens(&t.name, &t.base, &Value::Object(tokens)) {
                Ok(theme) => all.push(Arc::new(theme)),
                Err(e) => tracing::error!(%e, "a built-in theme doesn't load"),
            }
        }
        Self { all }
    }

    /// The built-ins, with the `theme` table's rows (from `setup.list`) laid over them: a row
    /// replaces the built-in of the same name, and a new name is added. A row that doesn't
    /// load is skipped.
    #[must_use]
    pub(crate) fn with_rows(rows: &[Value]) -> Self {
        let mut themes = Self::builtin();
        for row in rows {
            let field = |k: &str| row.get(k).and_then(Value::as_str);
            let (Some(name), Some(base), Some(text)) =
                (field("name"), field("base"), field("tokens_json"))
            else {
                continue;
            };
            let loaded = serde_json::from_str::<Value>(text)
                .map_err(|e| ThemeError::Shape {
                    name: name.to_owned(),
                    error: e.to_string(),
                })
                .and_then(|tokens| Theme::from_tokens(name, base, &tokens));
            match loaded {
                Ok(t) => {
                    let t = Arc::new(t);
                    match themes.all.iter_mut().find(|x| x.name == name) {
                        Some(slot) => *slot = t,
                        None => themes.all.push(t),
                    }
                }
                Err(e) => tracing::warn!(%e, "skipping a theme"),
            }
        }
        themes
    }

    /// Every theme, in seed order.
    #[must_use]
    pub(crate) fn all(&self) -> &[Arc<Theme>] {
        &self.all
    }

    /// A theme by name.
    #[must_use]
    pub(crate) fn get(&self, name: &str) -> Option<&Arc<Theme>> {
        self.all.iter().find(|t| t.name == name)
    }

    /// The theme `choice` picks for `system`; Tako Dark or Light when the named one is gone.
    #[must_use]
    pub(crate) fn resolve(&self, choice: &Choice, system: Appearance) -> Arc<Theme> {
        let (wanted, fallback) = if choice.follow_system {
            match system {
                Appearance::Dark => (choice.theme_dark.as_str(), FALLBACK_DARK),
                Appearance::Light => (choice.theme_light.as_str(), FALLBACK_LIGHT),
            }
        } else {
            (choice.theme.as_str(), FALLBACK_DARK)
        };
        self.get(wanted)
            .or_else(|| self.get(fallback))
            .or_else(|| self.all.first())
            .cloned()
            .unwrap_or_else(|| Arc::new(emergency()))
    }
}

/// Which theme to use: the `ui.theme`, `ui.theme_light`, `ui.theme_dark` and
/// `ui.follow_system` settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    /// The theme when not following the system.
    pub(crate) theme: String,
    /// The theme in light mode.
    pub(crate) theme_light: String,
    /// The theme in dark mode.
    pub(crate) theme_dark: String,
    /// Follow the system's light or dark mode.
    pub(crate) follow_system: bool,
}

impl Default for Choice {
    /// The settings' seeded defaults.
    fn default() -> Self {
        Self {
            theme: FALLBACK_DARK.into(),
            theme_light: FALLBACK_LIGHT.into(),
            theme_dark: FALLBACK_DARK.into(),
            follow_system: false,
        }
    }
}

/// A plain dark theme for the case where no theme loads at all (a build bug the tests catch).
pub(crate) fn emergency() -> Theme {
    let g = |v: f32| Rgba {
        r: v,
        g: v,
        b: v,
        a: 1.0,
    };
    let c = Colors {
        desk: g(0.04),
        win: g(0.11),
        side: g(0.14),
        content: g(0.09),
        raised: g(0.12),
        raised2: g(0.17),
        hover: g(0.15),
        sel: g(0.18),
        line: g(0.2),
        line2: g(0.28),
        fg: g(0.95),
        fg2: g(0.75),
        fg3: g(0.65),
        term: g(0.07),
        scrim: Rgba { a: 0.45, ..g(0.0) },
        green: g(0.8),
        red: g(0.8),
        orange: g(0.8),
        yellow: g(0.8),
        blue: g(0.8),
        violet: g(0.8),
        gray: g(0.65),
        be: g(0.8),
        fe: g(0.8),
        accent: g(0.4),
        accent_soft: g(0.2),
        accent_ring: g(0.5),
        accent_fg: g(0.85),
    };
    Theme {
        name: "emergency".into(),
        display_name: "Fallback".into(),
        family: "Tako".into(),
        appearance: Appearance::Dark,
        c,
        terminal: Terminal {
            background: g(0.07),
            foreground: g(0.9),
            cursor: g(0.9),
            ansi: [g(0.8); 16],
        },
        fonts: Fonts::for_platform("SF Pro", "SF Mono"),
        sizes: Sizes {
            ui: 13.0,
            small: 11.5,
            mono: 12.0,
        },
        radii: Radii {
            window: 10.0,
            panel: 8.0,
            control: 7.0,
            input: 6.0,
            chip: 4.0,
        },
        glass: crate::glass::Glass::OFF,
    }
}

/// The theme the window draws with, as a GPUI global.
pub(crate) struct ActiveTheme(pub(crate) Arc<Theme>);

impl Global for ActiveTheme {}

/// Reads the active theme.
pub(crate) trait ThemeExt {
    /// The active theme (Tako Dark until one is set).
    fn theme(&self) -> Arc<Theme>;
}

impl ThemeExt for App {
    fn theme(&self) -> Arc<Theme> {
        self.try_global::<ActiveTheme>().map_or_else(
            || Themes::builtin().resolve(&Choice::default(), Appearance::Dark),
            |t| Arc::clone(&t.0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_on_an_accent_reads_in_every_theme() {
        for t in Themes::builtin().all() {
            let ratio = contrast(ink_on(t.c.accent), t.c.accent);
            assert!(ratio >= 4.5, "{}: {ratio}", t.name);
        }
        let hex = |s| ink_on(parse_color(s).unwrap()).r > 0.5;
        assert!(hex("#5856D6"), "white on indigo");
        assert!(!hex("#7AA2F7"), "dark on a light blue");
    }

    #[test]
    fn colours_parse_hex_and_rgba_and_reject_junk() {
        let c = parse_color("#5856D6").unwrap();
        assert!((c.r - 88.0 / 255.0).abs() < 1e-6 && c.a == 1.0);
        let c = parse_color("rgba(255,255,255,.075)").unwrap();
        assert!((c.a - 0.075).abs() < 1e-6 && c.r == 1.0);
        assert!(parse_color("#12345").is_none());
        assert!(parse_color("rgba(1,2,3)").is_none());
        assert!(parse_color("rgba(300,0,0,1)").is_none());
        assert!(parse_color("red").is_none());
    }

    #[test]
    fn contrast_matches_wcag_reference_values() {
        let black = parse_color("#000000").unwrap();
        let white = parse_color("#FFFFFF").unwrap();
        assert!((contrast(black, white) - 21.0).abs() < 0.01);
        assert!((contrast(white, white) - 1.0).abs() < 1e-6);
        // #767676 on white is the classic 4.54:1.
        let gray = parse_color("#767676").unwrap();
        assert!((contrast(gray, white) - 4.54).abs() < 0.01);
    }

    #[test]
    fn every_builtin_theme_loads() {
        let themes = Themes::builtin();
        let names: Vec<&str> = themes.all().iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names.len(), 19, "{names:?}");
        for family in [
            "Tako",
            "Tokyo Night",
            "Catppuccin",
            "Dracula",
            "Nord",
            "Gruvbox",
            "GitHub",
        ] {
            assert!(
                themes.all().iter().any(|t| t.family == family),
                "no {family} theme"
            );
        }
        let light = themes.all().iter().filter(|t| !t.is_dark()).count();
        assert!(light >= 5, "light themes: {light}");
    }

    #[test]
    fn a_picked_colour_can_be_read_in_every_theme() {
        for t in Themes::builtin().all() {
            for hex in ["#22D3EE", "#FDE047", "#1E1B4B", "#000000", "#FFFFFF"] {
                let c = t.readable(parse_color(hex).unwrap());
                let r = contrast(c, over(c, t.c.content, 0.15));
                assert!(r >= AA, "{hex} in {}: {r:.2}", t.name);
            }
        }
    }

    /// The step's gate: every built-in theme meets WCAG AA for its text tokens.
    #[test]
    fn every_builtin_theme_passes_the_contrast_check() {
        let mut failures = Vec::new();
        for t in Themes::builtin().all() {
            for f in t.contrast_failures() {
                failures.push(format!("{}: {f}", t.name));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// Terminal text stays readable on the terminal background and on the selection highlight
    /// (`ansi[12]` at 42% over the background, as the terminal pane paints it).
    #[test]
    fn terminal_text_reads_on_its_background_and_selection() {
        let mut failures = Vec::new();
        for t in Themes::builtin().all() {
            let p = &t.terminal;
            let on_bg = contrast(p.foreground, p.background);
            if on_bg < AA {
                failures.push(format!("{}: text on terminal = {on_bg:.2}", t.name));
            }
            let sel = over(p.ansi[12], p.background, 0.42);
            let on_sel = contrast(p.foreground, sel);
            if on_sel < 3.0 {
                failures.push(format!("{}: text on selection = {on_sel:.2}", t.name));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn the_check_catches_low_contrast() {
        let mut t = (*Themes::builtin().resolve(&Choice::default(), Appearance::Dark)).clone();
        t.c.fg3 = t.c.raised;
        let f = t.contrast_failures();
        assert!(f.iter().any(|x| x.starts_with("fg3 on")), "{f:?}");
    }

    /// The `theme` table's rows, as `setup.list` answers them.
    fn seeded_rows() -> Vec<Value> {
        let dir = tempfile::tempdir().unwrap();
        let conn = tako_db::open(&dir.path().join("tako.db")).unwrap();
        tako_db::seed::seed_builtins(&conn).unwrap();
        let mut stmt = conn
            .prepare("SELECT name, base, tokens_json FROM theme ORDER BY rowid")
            .unwrap();
        stmt.query_map([], |r| {
            Ok(serde_json::json!({
                "name": r.get::<_, String>(0)?,
                "base": r.get::<_, String>(1)?,
                "tokens_json": r.get::<_, String>(2)?,
            }))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    /// The compiled-in themes are exactly what takod seeds into the table.
    #[test]
    fn builtins_match_the_seeded_table() {
        let from_rows = Themes::with_rows(&seeded_rows());
        let builtin = Themes::builtin();
        assert_eq!(from_rows.all().len(), builtin.all().len());
        for (a, b) in from_rows.all().iter().zip(builtin.all()) {
            assert_eq!(a, b, "{}", a.name);
        }
    }

    #[test]
    fn rows_replace_builtins_add_new_names_and_skip_bad_rows() {
        let rows = seeded_rows();
        let mut tokens: Value =
            serde_json::from_str(rows[0]["tokens_json"].as_str().unwrap()).unwrap();
        tokens["display_name"] = Value::String("Mine".into());
        let text = tokens.to_string();
        let themes = Themes::with_rows(&[
            serde_json::json!({"name": "tako-dark", "base": "dark", "tokens_json": text}),
            serde_json::json!({"name": "midnight", "base": "dark", "tokens_json": text}),
            serde_json::json!({"name": "junk", "base": "dark", "tokens_json": "not json"}),
            serde_json::json!({"name": "partial", "base": "dark", "tokens_json": "{}"}),
        ]);
        assert_eq!(themes.all().len(), Themes::builtin().all().len() + 1);
        assert_eq!(themes.get("tako-dark").unwrap().display_name, "Mine");
        assert!(themes.get("midnight").is_some());
        assert!(themes.get("junk").is_none() && themes.get("partial").is_none());
    }

    #[test]
    fn choice_follows_the_system_only_when_asked() {
        let themes = Themes::builtin();
        let mut choice = Choice {
            theme: "nord".into(),
            ..Choice::default()
        };
        assert_eq!(themes.resolve(&choice, Appearance::Light).name, "nord");
        choice.follow_system = true;
        assert_eq!(
            themes.resolve(&choice, Appearance::Light).name,
            "tako-light"
        );
        assert_eq!(themes.resolve(&choice, Appearance::Dark).name, "tako-dark");
        choice.theme_dark = "gone".into();
        assert_eq!(
            themes.resolve(&choice, Appearance::Dark).name,
            "tako-dark",
            "a missing theme falls back"
        );
    }

    #[test]
    fn status_and_priority_colours_follow_the_design() {
        let t = Themes::builtin().resolve(&Choice::default(), Appearance::Dark);
        assert_eq!(t.status_color("in_progress"), t.c.blue);
        assert_eq!(t.status_color("awaiting_approval"), t.c.orange);
        assert_eq!(t.status_color("blocked"), t.c.red);
        assert_eq!(t.status_color("done"), t.c.green);
        assert_eq!(t.status_color("interrupted"), t.c.yellow);
        assert_eq!(t.status_color("whatever"), t.c.gray);
        assert_eq!(t.priority_color(0), t.c.red);
        assert_eq!(t.priority_color(4), t.c.gray);
    }

    #[test]
    fn sf_fonts_map_to_the_platform() {
        let f = Fonts::for_platform("SF Pro", "SF Mono");
        assert!(f.ui.fallbacks.is_some() && f.mono.fallbacks.is_some());
        if cfg!(target_os = "linux") {
            assert_eq!(f.ui.family.as_ref(), "Inter");
        }
        let custom = Fonts::for_platform("Iosevka Aile", "Iosevka");
        assert_eq!(custom.mono.family.as_ref(), "Iosevka");
    }
}
