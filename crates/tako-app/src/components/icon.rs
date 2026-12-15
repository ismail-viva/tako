//! Line icons from the design: a 16 x 16 stroked SVG path in one colour.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use gpui::{App, Image, ImageFormat, IntoElement, RenderOnce, Rgba, Styled as _, Window, img, px};

/// The design's icon paths (its `ICON` and `IC` tables).
pub(crate) mod path {
    /// Dashboard: four squares.
    pub(crate) const DASHBOARD: &str =
        "M2.5 2.5h4.5v4.5h-4.5zM9 2.5h4.5v4.5H9zM2.5 9h4.5v4.5h-4.5zM9 9h4.5v4.5H9z";
    /// Needs you: an inbox tray.
    pub(crate) const INBOX: &str = "M2 9.5l1.6-5.8a1 1 0 0 1 1-.7h6.8a1 1 0 0 1 1 .7L14 9.5v3a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1zM2 9.5h3.5l1 1.5h3l1-1.5H14";
    /// Tasks: board columns.
    pub(crate) const TASKS: &str = "M2.5 2.5h3v11h-3zM6.5 2.5h3v7h-3zM10.5 2.5h3v9h-3z";
    /// Sessions: a terminal.
    pub(crate) const SESSIONS: &str = "M2.5 3h11a1 1 0 0 1 1 1v8a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1zM4.5 6.5l2 1.5-2 1.5M8 10h3";
    /// Activity: a pulse.
    pub(crate) const ACTIVITY: &str = "M1.5 8h3l1.5-4 3 8 1.5-4h4";
    /// Usage: bars.
    pub(crate) const USAGE: &str = "M2.5 13.5h11M4 11V8M7 11V4.5M10 11V6.5M13 11V9";
    /// Projects: a folder.
    pub(crate) const PROJECTS: &str =
        "M1.8 4.2a1 1 0 0 1 1-1h3.4l1.4 1.6h5.6a1 1 0 0 1 1 1v6.4a1 1 0 0 1-1 1H2.8a1 1 0 0 1-1-1z";
    /// Agents: a person with a plus.
    pub(crate) const AGENTS: &str = "M5.5 6.5a2 2 0 1 0 0-4 2 2 0 0 0 0 4zM1.8 12.5c0-2.2 1.6-3.5 3.7-3.5s3.7 1.3 3.7 3.5M11.5 4v4M9.5 6h4M10 13.5l1.5-2.5 1.5 2.5";
    /// Settings: sliders.
    pub(crate) const SETTINGS: &str = "M2 4.5h7.5M12.5 4.5H14M2 11.5h2M7 11.5h7M11 3v3M5.5 10v3";
    /// Sidebar on the left.
    pub(crate) const SIDE_LEFT: &str = "M2 3h12v10H2zM6 3v10";
    /// Side panel on the right.
    pub(crate) const SIDE_RIGHT: &str = "M2 3h12v10H2zM10 3v10";
    /// Up and down chevrons (a switcher).
    pub(crate) const UPDOWN: &str = "M3.5 6.5 8 2l4.5 4.5M3.5 9.5 8 14l4.5-4.5";
    /// Back.
    pub(crate) const BACK: &str = "M10 3 5 8l5 5";
    /// Forward.
    pub(crate) const FORWARD: &str = "m6 3 5 5-5 5";
    /// Tako: the octopus in the project switcher.
    pub(crate) const TAKO: &str = "M3.5 8a4.5 4.5 0 0 1 9 0v1.5M3.5 9.5c0 2-1 3-2 3.5M6 10c0 2-.5 3-1.2 3.6M10 10c0 2 .5 3 1.2 3.6M12.5 9.5c0 2 1 3 2 3.5";
    /// Tick.
    pub(crate) const CHECK: &str = "M3 8.5l3 3 7-7";
    /// Search (the palette).
    pub(crate) const SEARCH: &str = "M7 12a5 5 0 1 0 0-10 5 5 0 0 0 0 10zM14 14l-3.5-3.5";
    /// A command.
    pub(crate) const COMMAND: &str = "M9 1.5 3.5 9H8l-1 5.5L12.5 7H8z";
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
    d: &'static str,
    color: Rgba,
    size: f32,
}

impl Icon {
    /// `d` (one of [`path`]) in `color`, 16 px.
    pub(crate) fn new(d: &'static str, color: Rgba) -> Self {
        Self {
            d,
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

impl RenderOnce for Icon {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        img(image(self.d, self.color))
            .size(px(self.size))
            .flex_none()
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
        let s = svg(path::CHECK, red);
        assert!(s.contains("stroke=\"#ff0000\""));
        assert!(s.contains(path::CHECK));
    }
}
