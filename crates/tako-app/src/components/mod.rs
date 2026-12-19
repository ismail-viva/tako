//! The component kit: every screen builds from these, so the app looks one way in every theme.
//!
//! Components take the theme explicitly (an `Arc<Theme>`, usually `cx.theme()`), so the gallery
//! can draw the same component in every theme side by side. Stateless ones are `RenderOnce`
//! builders with callbacks; the few with their own state (text input, split pane) are entities.

pub(crate) mod avatar;
pub(crate) mod badge;
pub(crate) mod button;
pub(crate) mod card;
pub(crate) mod confirm;
pub(crate) mod feedback;
pub(crate) mod icon;
pub(crate) mod input;
pub(crate) mod list_row;
pub(crate) mod look;
pub(crate) mod menu;
pub(crate) mod origin;
pub(crate) mod segmented;
pub(crate) mod split;
pub(crate) mod toast;
pub(crate) mod toggle;
pub(crate) mod tooltip;

use gpui::{BoxShadow, Hsla, Rgba, point, px};

/// A token as GPUI's colour.
#[must_use]
pub(crate) fn hsla(c: Rgba) -> Hsla {
    c.into()
}

/// `c` at `alpha` (the design's `color-mix(c N%, transparent)`).
#[must_use]
pub(crate) fn wash(c: Rgba, alpha: f32) -> Hsla {
    hsla(Rgba {
        a: c.a * alpha,
        ..c
    })
}

/// The design's `--pop` shadow for menus, toasts and sheets.
#[must_use]
pub(crate) fn pop_shadow(dark: bool) -> Vec<BoxShadow> {
    let (shadow, ring) = if dark { (0.6, 0.12) } else { (0.22, 0.10) };
    vec![
        BoxShadow {
            color: hsla(Rgba {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: shadow,
            }),
            offset: point(px(0.0), px(24.0)),
            blur_radius: px(70.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: hsla(Rgba {
                r: if dark { 1.0 } else { 0.0 },
                g: if dark { 1.0 } else { 0.0 },
                b: if dark { 1.0 } else { 0.0 },
                a: ring,
            }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: false,
        },
    ]
}
