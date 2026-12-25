//! Icons: Material Design glyphs from the bundled Nerd Font, with an ASCII fallback when the
//! font couldn't be loaded. The Tako mark is the one drawn icon (the design's octopus path).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{
    App, Image, ImageFormat, IntoElement, ParentElement as _, RenderOnce, Rgba, Styled as _,
    Window, div, img, px,
};

use crate::components::hsla;

/// The family name of the bundled font (JetBrains Mono, Nerd Font patched).
pub(crate) const NERD_FAMILY: &str = "JetBrainsMono Nerd Font";

/// Whether the bundled Nerd Font was loaded; icons fall back to ASCII when it wasn't.
static NERD_LOADED: AtomicBool = AtomicBool::new(false);

/// The bundled font files.
const FONT_FILES: [&[u8]; 2] = [
    include_bytes!("../../assets/fonts/JetBrainsMonoNerdFont-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMonoNerdFont-Bold.ttf"),
];

/// Loads the bundled Nerd Font into GPUI's text system; on failure icons use ASCII.
pub(crate) fn install_fonts(cx: &App) {
    let fonts = FONT_FILES
        .iter()
        .map(|b| std::borrow::Cow::Borrowed(*b))
        .collect();
    match cx.text_system().add_fonts(fonts) {
        Ok(()) => NERD_LOADED.store(true, Ordering::Relaxed),
        Err(e) => tracing::warn!(%e, "can't load the bundled Nerd Font; icons fall back to ASCII"),
    }
}

/// Whether Nerd Font glyphs can be drawn.
#[must_use]
pub(crate) fn nerd_loaded() -> bool {
    NERD_LOADED.load(Ordering::Relaxed)
}

/// One icon: a Nerd Font glyph, its ASCII stand-in, and for the Tako mark a drawn path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Glyph {
    /// The Nerd Font code point.
    pub(crate) nerd: char,
    /// Shown when the font isn't there.
    pub(crate) ascii: &'static str,
    /// A 16 x 16 stroked SVG path, drawn instead of the glyph.
    pub(crate) svg: Option<&'static str>,
}

const fn g(nerd: char, ascii: &'static str) -> Glyph {
    Glyph {
        nerd,
        ascii,
        svg: None,
    }
}

/// The icon set (Material Design names in comments).
pub(crate) mod path {
    use super::{Glyph, g};

    /// Dashboard (view-dashboard-outline).
    pub(crate) const DASHBOARD: Glyph = g('\u{f0a1d}', "#");
    /// Needs you (inbox-outline).
    pub(crate) const INBOX: Glyph = g('\u{f1274}', "!");
    /// Tasks (view-column-outline).
    pub(crate) const TASKS: Glyph = g('\u{f1487}', "=");
    /// Sessions (console-line).
    pub(crate) const SESSIONS: Glyph = g('\u{f07b7}', ">");
    /// Watch (eye-outline).
    pub(crate) const WATCH: Glyph = g('\u{f06d0}', "o");
    /// Activity (pulse).
    pub(crate) const ACTIVITY: Glyph = g('\u{f0430}', "~");
    /// Usage (chart-box-outline).
    pub(crate) const USAGE: Glyph = g('\u{f154e}', "%");
    /// Projects (folder-outline).
    pub(crate) const PROJECTS: Glyph = g('\u{f0256}', "/");
    /// Agents (account-multiple-outline).
    pub(crate) const AGENTS: Glyph = g('\u{f000f}', "@");
    /// Settings (tune-variant).
    pub(crate) const SETTINGS: Glyph = g('\u{f1542}', "*");
    /// Sidebar on the left (dock-left).
    pub(crate) const SIDE_LEFT: Glyph = g('\u{f10aa}', "[");
    /// Side panel on the right (dock-right).
    pub(crate) const SIDE_RIGHT: Glyph = g('\u{f10ab}', "]");
    /// A switcher (unfold-more-horizontal).
    pub(crate) const UPDOWN: Glyph = g('\u{f054f}', "^");
    /// Back (chevron-left).
    pub(crate) const BACK: Glyph = g('\u{f0141}', "<");
    /// Forward (chevron-right).
    pub(crate) const FORWARD: Glyph = g('\u{f0142}', ">");
    /// Down (chevron-down).
    pub(crate) const DOWN: Glyph = g('\u{f0140}', "v");
    /// Up (chevron-up).
    pub(crate) const UP: Glyph = g('\u{f0143}', "^");
    /// Tako: the octopus in the project switcher (drawn).
    pub(crate) const TAKO: Glyph = Glyph {
        nerd: '\u{f0f01}',
        ascii: "T",
        svg: Some(
            "M3.5 8a4.5 4.5 0 0 1 9 0v1.5M3.5 9.5c0 2-1 3-2 3.5M6 10c0 2-.5 3-1.2 3.6M10 10c0 2 .5 3 1.2 3.6M12.5 9.5c0 2 1 3 2 3.5",
        ),
    };
    /// Tick (check).
    pub(crate) const CHECK: Glyph = g('\u{f012c}', "v");
    /// Search (magnify).
    pub(crate) const SEARCH: Glyph = g('\u{f0349}', "?");
    /// A command (lightning-bolt).
    pub(crate) const COMMAND: Glyph = g('\u{f140b}', ">");
    /// Add (plus).
    pub(crate) const PLUS: Glyph = g('\u{f0415}', "+");
    /// Remove (minus).
    pub(crate) const MINUS: Glyph = g('\u{f0374}', "-");
    /// Close (close).
    pub(crate) const CLOSE: Glyph = g('\u{f0156}', "x");
    /// Light/dark (theme-light-dark).
    pub(crate) const THEME: Glyph = g('\u{f050e}', "*");
    /// Night (weather-night).
    pub(crate) const MOON: Glyph = g('\u{f0594}', "(");
    /// Day (white-balance-sunny).
    pub(crate) const SUN: Glyph = g('\u{f05a8}', "o");
    /// Window: minimise.
    pub(crate) const WIN_MIN: Glyph = g('\u{f05b0}', "_");
    /// Window: zoom.
    pub(crate) const WIN_MAX: Glyph = g('\u{f05af}', "+");
    /// Window: close.
    pub(crate) const WIN_CLOSE: Glyph = g('\u{f05ad}', "x");
    /// Keyboard (keyboard-outline).
    pub(crate) const KEYBOARD: Glyph = g('\u{f097b}', "k");
    /// Mouse (mouse-variant).
    pub(crate) const MOUSE: Glyph = g('\u{f037f}', "m");
    /// Goal (bullseye).
    pub(crate) const GOAL: Glyph = g('\u{f05dd}', "o");
    /// Scope (shape-outline).
    pub(crate) const SCOPE: Glyph = g('\u{f0832}', "[]");
    /// Criteria (format-list-checks).
    pub(crate) const CRITERIA: Glyph = g('\u{f0756}', "v");
    /// A list of things to do (format-list-checkbox).
    pub(crate) const ITEMS: Glyph = g('\u{f096a}', "-");
    /// Checks (progress-check).
    pub(crate) const CHECKS: Glyph = g('\u{f0995}', "v");
    /// Risks (alert-circle).
    pub(crate) const RISK: Glyph = g('\u{f0028}', "!");
    /// Warning (alert).
    pub(crate) const ALERT: Glyph = g('\u{f0026}', "!");
    /// Info (information).
    pub(crate) const INFO: Glyph = g('\u{f02fc}', "i");
    /// Timeline (history).
    pub(crate) const HISTORY: Glyph = g('\u{f02da}', "~");
    /// Time (clock-outline).
    pub(crate) const CLOCK: Glyph = g('\u{f0150}', "t");
    /// Branch (source-branch).
    pub(crate) const BRANCH: Glyph = g('\u{f062c}', "y");
    /// Commit (source-commit).
    pub(crate) const COMMIT: Glyph = g('\u{f0718}', "o");
    /// Merge (source-merge).
    pub(crate) const MERGE: Glyph = g('\u{f062d}', "y");
    /// Pull request (source-pull).
    pub(crate) const PULL: Glyph = g('\u{f04c2}', "y");
    /// Depends on (link-variant).
    pub(crate) const LINK: Glyph = g('\u{f0339}', "&");
    /// Agent (account).
    pub(crate) const PERSON: Glyph = g('\u{f0004}', "@");
    /// New agent (account-plus).
    pub(crate) const PERSON_ADD: Glyph = g('\u{f0014}', "+");
    /// Robot (robot).
    pub(crate) const ROBOT: Glyph = g('\u{f06a9}', "@");
    /// Model (head-cog = cube).
    pub(crate) const MODEL: Glyph = g('\u{f01a6}', "#");
    /// Rules (text-box-outline).
    pub(crate) const RULES: Glyph = g('\u{f09ed}', "=");
    /// Permissions (shield).
    pub(crate) const SHIELD: Glyph = g('\u{f0498}', "!");
    /// Key (key).
    pub(crate) const KEY: Glyph = g('\u{f0306}', "k");
    /// Folder plus.
    pub(crate) const FOLDER_ADD: Glyph = g('\u{f0b9d}', "+");
    /// Folder open.
    pub(crate) const FOLDER_OPEN: Glyph = g('\u{f0770}', "/");
    /// Play.
    pub(crate) const PLAY: Glyph = g('\u{f040a}', ">");
    /// Stop.
    pub(crate) const STOP: Glyph = g('\u{f04db}', "#");
    /// Pause.
    pub(crate) const PAUSE: Glyph = g('\u{f03e4}', "=");
    /// Refresh / resume.
    pub(crate) const REFRESH: Glyph = g('\u{f0450}', "@");
    /// Attach (gesture-tap).
    pub(crate) const ATTACH: Glyph = g('\u{f0741}', ">");
    /// Grid layout (view-grid).
    pub(crate) const GRID: Glyph = g('\u{f0570}', "#");
    /// Columns (view-split-vertical).
    pub(crate) const COLUMNS: Glyph = g('\u{f0bcc}', "|");
    /// Rows (view-split-horizontal).
    pub(crate) const ROWS: Glyph = g('\u{f0bcb}', "=");
    /// Main and stack (view-quilt = view-column).
    pub(crate) const MAIN: Glyph = g('\u{f056d}', "[");
    /// List (view-list).
    pub(crate) const LIST: Glyph = g('\u{f0572}', "=");
    /// Board (view-column).
    pub(crate) const BOARD: Glyph = g('\u{f056d}', "#");
    /// Equalize (equal).
    pub(crate) const EQUAL: Glyph = g('\u{f01fc}', "=");
    /// Zoom (fullscreen).
    pub(crate) const ZOOM: Glyph = g('\u{f0293}', "+");
    /// Follow (crosshairs-gps).
    pub(crate) const FOLLOW: Glyph = g('\u{f01a4}', "o");
    /// Filter.
    pub(crate) const FILTER: Glyph = g('\u{f0232}', "y");
    /// Sort.
    pub(crate) const SORT: Glyph = g('\u{f04ba}', "s");
    /// Edit (pencil).
    pub(crate) const EDIT: Glyph = g('\u{f03eb}', "e");
    /// Delete.
    pub(crate) const DELETE: Glyph = g('\u{f01b4}', "x");
    /// Archive.
    pub(crate) const ARCHIVE: Glyph = g('\u{f003c}', "a");
    /// The Inbox screen (tray-arrow-down).
    pub(crate) const INTAKE: Glyph = g('\u{f0120}', "v");
    /// AI, and the Feature type (creation: sparkles).
    pub(crate) const SPARKLES: Glyph = g('\u{f0674}', "*");
    /// Bug fix (bug).
    pub(crate) const BUG: Glyph = g('\u{f00e4}', "b");
    /// Refactor (wrench).
    pub(crate) const WRENCH: Glyph = g('\u{f05b7}', "w");
    /// Hotfix (fire).
    pub(crate) const FLAME: Glyph = g('\u{f0238}', "!");
    /// Code review (eye).
    pub(crate) const EYE: Glyph = g('\u{f0208}', "o");
    /// Documentation (book).
    pub(crate) const BOOK: Glyph = g('\u{f00ba}', "d");
    /// Test (flask).
    pub(crate) const FLASK: Glyph = g('\u{f0093}', "t");
    /// Chore (broom).
    pub(crate) const BROOM: Glyph = g('\u{f00e2}', "c");
    /// Research (lightbulb).
    pub(crate) const BULB: Glyph = g('\u{f0335}', "?");
    /// Waits for another task (lock).
    pub(crate) const LOCK: Glyph = g('\u{f033e}', "L");
    /// Needs an answer (help-circle).
    pub(crate) const QUESTION: Glyph = g('\u{f02d7}', "?");
    /// Inherited setting (arrow-down-left: from the level above).
    pub(crate) const INHERIT: Glyph = g('\u{f0042}', "^");
    /// Override (pencil).
    pub(crate) const PENCIL: Glyph = g('\u{f03eb}', "/");
    /// Reset to inherited (undo).
    pub(crate) const UNDO: Glyph = g('\u{f054c}', "<");
    /// More (dots-horizontal).
    pub(crate) const MORE: Glyph = g('\u{f01d8}', "...");
    /// Drag handle (drag-vertical).
    pub(crate) const GRIP: Glyph = g('\u{f01dd}', ":");
    /// Tokens and money (currency-usd).
    pub(crate) const MONEY: Glyph = g('\u{f01c1}', "$");
    /// Chart (chart-line).
    pub(crate) const CHART: Glyph = g('\u{f012a}', "~");
    /// Timer (timer-sand).
    pub(crate) const TIMER: Glyph = g('\u{f051f}', "t");
    /// Message (message-text).
    pub(crate) const MESSAGE: Glyph = g('\u{f0369}', "m");
    /// Bell.
    pub(crate) const BELL: Glyph = g('\u{f009a}', "!");
    /// Palette (palette).
    pub(crate) const PALETTE: Glyph = g('\u{f03d8}', "*");
    /// Font (format-font).
    pub(crate) const FONT: Glyph = g('\u{f06d6}', "A");
    /// Database.
    pub(crate) const DATABASE: Glyph = g('\u{f01bc}', "d");
    /// Server (the daemon).
    pub(crate) const SERVER: Glyph = g('\u{f048b}', "d");
    /// Lightbulb (ideas, plan).
    pub(crate) const PLAN: Glyph = g('\u{f0335}', "*");
    /// Test tube (testing).
    pub(crate) const TEST: Glyph = g('\u{f0668}', "t");
    /// Wrench (tools).
    pub(crate) const TOOLS: Glyph = g('\u{f05b7}', "w");
    /// Puzzle (capabilities).
    pub(crate) const PUZZLE: Glyph = g('\u{f0431}', "p");
    /// Layers (shared rule sets).
    pub(crate) const LAYERS: Glyph = g('\u{f0328}', "=");
    /// Tag.
    pub(crate) const TAG: Glyph = g('\u{f04f9}', "#");
    /// Flag (priority).
    pub(crate) const FLAG: Glyph = g('\u{f023b}', "!");
    /// Pin.
    pub(crate) const PIN: Glyph = g('\u{f0403}', "^");
    /// Document.
    pub(crate) const DOC: Glyph = g('\u{f0219}', "d");
    /// Rocket (launch).
    pub(crate) const ROCKET: Glyph = g('\u{f14de}', "^");
    /// Sitemap (reports to).
    pub(crate) const TREE: Glyph = g('\u{f0645}', "|");
    /// Monitor (system).
    pub(crate) const MONITOR: Glyph = g('\u{f0379}', "[]");
    /// Arrow right.
    pub(crate) const ARROW_RIGHT: Glyph = g('\u{f0054}', "->");
    /// Both ways (swap-horizontal): an edge both sides may use.
    pub(crate) const COLLABORATE: Glyph = g('\u{f04e1}', "<>");
    /// On to the next (chevron-double-right): the next stage of a group.
    pub(crate) const CONTINUE: Glyph = g('\u{f013e}', ">>");
    /// Asterisk: an Open stage.
    pub(crate) const ASTERISK: Glyph = g('\u{f06c4}', "*");
    /// Small filled circle.
    pub(crate) const DOT: Glyph = g('\u{f09de}', "*");
    /// Checkbox on.
    pub(crate) const BOX_ON: Glyph = g('\u{f0132}', "[x]");
    /// Checkbox off.
    pub(crate) const BOX_OFF: Glyph = g('\u{f0131}', "[ ]");
    /// Star.
    pub(crate) const STAR: Glyph = g('\u{f04ce}', "*");
}

/// `#rrggbb` (alpha dropped: icons take the colour solid).
fn hex(c: Rgba) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// The SVG for `d` stroked in `color`.
#[must_use]
pub(crate) fn svg(d: &str, color: Rgba) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\" viewBox=\"0 0 16 16\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.35\" stroke-linecap=\"round\" stroke-linejoin=\"round\"><path d=\"{d}\"/></svg>",
        hex(color)
    )
}

/// Drawn icons by path and colour.
type Images = HashMap<(&'static str, String), Arc<Image>>;

fn image(d: &'static str, color: Rgba) -> Arc<Image> {
    static CACHE: OnceLock<Mutex<Images>> = OnceLock::new();
    let cache = CACHE.get_or_init(Mutex::default);
    let mut map = match cache.lock() {
        Ok(m) => m,
        Err(poisoned) => poisoned.into_inner(),
    };
    Arc::clone(map.entry((d, hex(color))).or_insert_with(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            svg(d, color).into_bytes(),
        ))
    }))
}

/// One icon.
#[derive(IntoElement)]
pub(crate) struct Icon {
    glyph: Glyph,
    color: Rgba,
    size: f32,
}

impl Icon {
    /// `glyph` (one of [`path`]) in `color`, 16 px.
    pub(crate) fn new(glyph: Glyph, color: Rgba) -> Self {
        Self {
            glyph,
            color,
            size: 16.0,
        }
    }

    /// Sets the size in pixels.
    #[must_use]
    pub(crate) fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

/// The text an icon shows: the glyph when the font is there, else its ASCII stand-in.
#[must_use]
pub(crate) fn text_of(glyph: Glyph, nerd: bool) -> String {
    if nerd {
        glyph.nerd.to_string()
    } else {
        glyph.ascii.to_owned()
    }
}

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let box_ = div()
            .size(px(self.size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center();
        if let Some(d) = self.glyph.svg {
            return box_.child(img(image(d, self.color)).size(px(self.size)));
        }
        let nerd = nerd_loaded();
        let text = text_of(self.glyph, nerd);
        let size = if nerd || text.chars().count() == 1 {
            self.size
        } else {
            self.size * 0.7
        };
        let label = div()
            .text_color(hsla(self.color))
            .text_size(px(size))
            .line_height(px(self.size))
            .child(text);
        box_.child(if nerd {
            label.font_family(NERD_FAMILY)
        } else {
            label
        })
    }
}

/// A task type's icon by its stored name (`sparkles`, `bug`...); unknown names get the task icon.
#[must_use]
pub(crate) fn type_glyph(name: &str) -> Glyph {
    match name {
        "sparkles" => path::SPARKLES,
        "bug" => path::BUG,
        "search" => path::SEARCH,
        "wrench" => path::WRENCH,
        "flame" => path::FLAME,
        "eye" => path::EYE,
        "book" => path::BOOK,
        "flask" => path::FLASK,
        "broom" => path::BROOM,
        "lightbulb" => path::BULB,
        _ => path::TASKS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_svg_strokes_the_path_in_the_colour() {
        let red = Rgba {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let d = path::TAKO.svg.unwrap_or_default();
        let s = svg(d, red);
        assert!(s.contains("stroke=\"#ff0000\""));
        assert!(s.contains(d));
    }

    #[test]
    fn icons_fall_back_to_ascii_without_the_font() {
        assert_eq!(text_of(path::SEARCH, false), "?");
        assert_eq!(text_of(path::SEARCH, true), "\u{f0349}");
    }
}
