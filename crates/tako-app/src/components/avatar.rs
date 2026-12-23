//! Agent avatars: one of the design's characters, dressed for the agent's role (outfit,
//! headgear and expression change per role), in the agent's colour, with an optional role
//! badge.
//!
//! `assets/avatars.json` holds the design's SVG for every character and role with the colour
//! left as `{c}` and its shades as `{c<amount>}` (the design's `shade(c, amount)`), generated
//! from the design's `avatarSVG`; [`svg`] fills them in. The built-in agents have their own
//! drawn characters instead (see `mascot.rs`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, Image, ImageFormat, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div,
    img, px,
};
use serde::Deserialize;

/// The design's agent colours, by name.
pub(crate) const COLORS: &[(&str, &str)] = &[
    ("indigo", "#7D7BEA"),
    ("violet", "#9B7BEA"),
    ("blue", "#3D9BEA"),
    ("teal", "#22B3A6"),
    ("green", "#2FB079"),
    ("amber", "#E39A1E"),
    ("red", "#E8604F"),
    ("pink", "#E4648F"),
    ("gray", "#8E8E96"),
];

#[derive(Deserialize)]
struct Set {
    characters: Vec<String>,
    roles: Vec<String>,
    svg: BTreeMap<String, String>,
    badge: BTreeMap<String, String>,
}

fn set() -> &'static Set {
    static SET: OnceLock<Set> = OnceLock::new();
    SET.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/avatars.json")).unwrap_or_else(|e| {
            tracing::error!(%e, "the avatar set doesn't parse");
            Set {
                characters: Vec::new(),
                roles: Vec::new(),
                svg: BTreeMap::new(),
                badge: BTreeMap::new(),
            }
        })
    })
}

/// The characters, in the design's order (`tako` first, `human` last).
#[must_use]
pub(crate) fn characters() -> &'static [String] {
    &set().characters
}

/// The roles a character dresses for (`human` is everyday clothes).
#[must_use]
pub(crate) fn roles() -> &'static [String] {
    &set().roles
}

/// A colour by name from [`COLORS`], or a `#RRGGBB` as given; indigo otherwise.
#[must_use]
pub(crate) fn color_hex(name_or_hex: &str) -> String {
    if let Some((_, hex)) = COLORS.iter().find(|(n, _)| *n == name_or_hex) {
        return (*hex).to_owned();
    }
    let ok = name_or_hex.len() == 7
        && name_or_hex.starts_with('#')
        && name_or_hex[1..].chars().all(|c| c.is_ascii_hexdigit());
    if ok {
        name_or_hex.to_owned()
    } else {
        COLORS[0].1.to_owned()
    }
}

/// The design's `shade(hex, amount)`: towards white for a positive amount, black for negative.
#[must_use]
pub(crate) fn shade(hex: &str, amount: f64) -> String {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0x007D_7BEA);
    let target = if amount < 0.0 { 0.0 } else { 255.0 };
    let p = amount.abs();
    let ch = |v: u32| -> u32 {
        let v = f64::from(v & 0xFF);
        // Rounded and kept in 0..=255, so the cast can't lose anything.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let out = ((target - v) * p + v).round().clamp(0.0, 255.0) as u32;
        out
    };
    format!("#{:02x}{:02x}{:02x}", ch(n >> 16), ch(n >> 8), ch(n))
}

/// Fills the `{c}` and `{c<amount>}` slots of a template with `hex` and its shades.
fn fill(template: &str, hex: &str) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{c") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let amount = &after[..end];
        if amount.is_empty() {
            out.push_str(hex);
        } else {
            out.push_str(&shade(hex, amount.parse().unwrap_or(0.0)));
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// The SVG for `character` dressed for `role` in `color` (a name from [`COLORS`] or a hex), with
/// the role badge when `badge`. Unknown characters draw as `tako`, unknown roles as `human`.
#[must_use]
pub(crate) fn svg(character: &str, role: &str, color: &str, badge: bool) -> String {
    let s = set();
    let character = if s.characters.iter().any(|c| c == character) {
        character
    } else {
        "tako"
    };
    let role = if s.roles.iter().any(|r| r == role) {
        role
    } else {
        "human"
    };
    let hex = color_hex(color);
    let base = s
        .svg
        .get(&format!("{character}|{role}"))
        .map_or_else(String::new, |t| fill(t, &hex));
    if !badge {
        return base;
    }
    let mark = s
        .badge
        .get(role)
        .map_or_else(String::new, |t| fill(t, &hex));
    match base.rfind("</svg>") {
        Some(end) => format!("{}{mark}</svg>", &base[..end]),
        None => base,
    }
}

/// Whether `character` dresses for its role: the drawn ones and uploads look the same in all.
#[must_use]
pub(crate) fn dresses(character: &str) -> bool {
    !super::mascot::is(character) && !super::upload::is(character)
}

fn image(character: &str, role: &str, color: &str, badge: bool) -> Arc<Image> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Image>>>> = OnceLock::new();
    let key = format!("{character}|{role}|{color}|{badge}");
    let cache = CACHE.get_or_init(Mutex::default);
    let mut map = match cache.lock() {
        Ok(m) => m,
        Err(poisoned) => poisoned.into_inner(),
    };
    Arc::clone(map.entry(key).or_insert_with(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            svg(character, role, color, badge).into_bytes(),
        ))
    }))
}

/// An agent's avatar.
#[derive(IntoElement)]
pub(crate) struct Avatar {
    character: String,
    role: String,
    color: String,
    size: f32,
    ring: bool,
}

impl Avatar {
    /// `character` dressed for `role`, in `color`; 20 px, no badge.
    pub(crate) fn new(character: &str, role: &str, color: &str) -> Self {
        Self {
            character: character.to_owned(),
            role: role.to_owned(),
            color: color.to_owned(),
            size: 20.0,
            ring: false,
        }
    }

    /// Sets the size in pixels.
    #[must_use]
    pub(crate) fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// Circles it in its colour, as the design's lists show agents.
    #[must_use]
    pub(crate) fn ring(mut self, ring: bool) -> Self {
        self.ring = ring;
        self
    }
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        // What the picture itself takes: the ring leaves a 1 px gap around it.
        let side = if self.ring {
            self.size - 2.0
        } else {
            self.size
        };
        let drawn = super::mascot::image(
            &self.character,
            &color_hex(&self.color),
            side,
            window.scale_factor(),
        )
        .or_else(|| super::upload::image(&self.character, side, window.scale_factor()));
        let round = self.ring || drawn.is_some();
        let picture = match drawn {
            Some(i) => img(i),
            None => img(image(&self.character, &self.role, &self.color, false)),
        }
        .size(px(side))
        .when(round, gpui::Styled::rounded_full);
        let ring = self
            .ring
            .then(|| crate::theme::parse_color(&color_hex(&self.color)))
            .flatten();
        match ring {
            Some(c) => div()
                .flex_none()
                .size(px(self.size + 4.0))
                .rounded_full()
                .border_2()
                .border_color(super::hsla(c))
                .flex()
                .items_center()
                .justify_center()
                .child(picture),
            None => div().flex_none().size(px(self.size)).child(picture),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shade_matches_the_design() {
        // shade('#7D7BEA', 0.35) and (…, -0.25) in the design's JS.
        assert_eq!(shade("#7D7BEA", 0.35), "#aba9f1");
        assert_eq!(shade("#7D7BEA", -0.25), "#5e5cb0");
        assert_eq!(shade("#7D7BEA", 0.0), "#7d7bea");
    }

    #[test]
    fn every_character_has_every_role_with_no_slot_left() {
        assert_eq!(characters().len(), 13);
        assert!(roles().iter().any(|r| r == "tester"));
        for ch in characters() {
            for role in roles() {
                let s = svg(ch, role, "teal", true);
                assert!(
                    s.starts_with("<svg") && s.ends_with("</svg>"),
                    "{ch} {role}"
                );
                assert!(!s.contains("{c"), "{ch} {role} left a colour slot");
                assert!(
                    s.contains("#22b3a6") || s.contains("#22B3A6"),
                    "{ch} {role}"
                );
            }
        }
    }

    #[test]
    fn roles_dress_differently_and_unknowns_fall_back() {
        assert_ne!(
            svg("tako", "tester", "blue", false),
            svg("tako", "reviewer", "blue", false)
        );
        assert_eq!(
            svg("nobody", "astronaut", "blue", false),
            svg("tako", "human", "blue", false)
        );
        assert!(svg("tako", "lead", "blue", true).len() > svg("tako", "lead", "blue", false).len());
        assert_eq!(color_hex("nope"), "#7D7BEA");
        assert_eq!(color_hex("#123abc"), "#123abc");
    }
}
