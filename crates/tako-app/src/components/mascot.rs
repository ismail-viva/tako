//! The drawn avatars: the built-in agents' six characters and twenty more any agent can have,
//! each in any colour.
//!
//! `assets/builtin/<name>.png` is the artwork over a clear background, and
//! `<name>.tint.png` says how much of each pixel follows the agent's colour (white all of it,
//! black none: faces, eyes, white parts and dark hardware stay as drawn). [`Mascot::source`] is
//! the colour it was drawn in, and in that colour the picture is the artwork itself. Any other
//! colour moves each tinted pixel's hue, strength and lightness (in OKLab) the way the agent's
//! colour differs from the drawn one, so the shading and highlights stay.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use gpui::RenderImage;
use image::{Frame, GrayImage, RgbImage, RgbaImage, imageops};

/// One character.
struct Mascot {
    name: &'static str,
    /// The colour it was drawn in.
    source: &'static str,
    /// The part a small avatar shows: centre and radius, as parts of the picture's side.
    face: (f32, f32, f32),
    art: &'static [u8],
    tint: &'static [u8],
}

macro_rules! mascot {
    ($name:literal, $source:literal, $face:expr) => {
        Mascot {
            name: concat!("tako-", $name),
            source: $source,
            face: $face,
            art: include_bytes!(concat!("../../assets/builtin/", $name, ".png")),
            tint: include_bytes!(concat!("../../assets/builtin/", $name, ".tint.png")),
        }
    };
}

/// These are heads: a small avatar shows nearly all of the picture.
const HEAD: (f32, f32, f32) = (0.5, 0.5, 0.47);

static MASCOTS: [Mascot; 26] = [
    mascot!("lead", "#FFB01F", (0.535, 0.385, 0.3)),
    mascot!("developer", "#2E93FF", (0.49, 0.37, 0.3)),
    mascot!("tester", "#7FDB35", (0.46, 0.375, 0.3)),
    mascot!("reviewer", "#FF9A2A", (0.515, 0.385, 0.3)),
    mascot!("planner", "#43DDF5", (0.455, 0.37, 0.3)),
    mascot!("writer", "#A55CF2", (0.475, 0.36, 0.3)),
    mascot!("octopus", "#B05CF0", HEAD),
    mascot!("robot", "#5E9BF2", HEAD),
    mascot!("alien", "#9BE03A", HEAD),
    mascot!("ninja", "#6C4FC0", HEAD),
    mascot!("cat", "#F7941E", HEAD),
    mascot!("penguin", "#FFB21E", HEAD),
    mascot!("fox", "#FA8A1E", HEAD),
    mascot!("ghost", "#7DBBFA", HEAD),
    mascot!("dragon", "#8A4FE0", HEAD),
    mascot!("slime", "#6FDB3C", HEAD),
    mascot!("panda", "#3E8BEF", HEAD),
    mascot!("bunny", "#6CA8F5", HEAD),
    mascot!("bear", "#D9731F", HEAD),
    mascot!("hedgehog", "#8A4E36", HEAD),
    mascot!("bee", "#FFC01E", HEAD),
    mascot!("astronaut", "#FF9A2A", HEAD),
    mascot!("wizard", "#7440D8", HEAD),
    mascot!("detective", "#8C5A3A", HEAD),
    mascot!("samurai", "#E0261F", HEAD),
    mascot!("sprout", "#6CCB2E", HEAD),
];

/// What the characters stand on: the artwork's own night blue, on every theme.
const GROUND: [u8; 3] = [8, 11, 22];
/// Avatars up to this many pixels show the face alone; the whole figure is unreadable there.
const FACE_UP_TO: f32 = 40.0;
/// Pictures kept. Trying colours makes new ones, so the cache starts over when it is full.
const KEEP: usize = 256;

/// The character a built-in agent (its `builtin` code) is drawn as.
#[must_use]
pub(crate) fn of_builtin(builtin: &str) -> Option<&'static str> {
    let name = match builtin {
        "lead" => "tako-lead",
        "developer" => "tako-developer",
        "tester" => "tako-tester",
        "reviewer" => "tako-reviewer",
        // The analyst plans what to ask and in what order; it wears the planner's design.
        "analyst" => "tako-planner",
        "writer" => "tako-writer",
        _ => return None,
    };
    Some(name)
}

fn find(name: &str) -> Option<&'static Mascot> {
    MASCOTS.iter().find(|m| m.name == name)
}

/// Every drawn character, the built-in agents' first.
pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    MASCOTS.iter().map(|m| m.name)
}

/// The colour `name` was drawn in.
#[must_use]
pub(crate) fn drawn_in(name: &str) -> Option<&'static str> {
    find(name).map(|m| m.source)
}

/// Whether `name` is one of the drawn characters.
#[must_use]
pub(crate) fn is(name: &str) -> bool {
    find(name).is_some()
}

/// `name` in `hex` for an avatar `size` pixels wide on a screen with `scale` device pixels each;
/// None when it isn't one of these characters.
#[must_use]
pub(crate) fn image(name: &str, hex: &str, size: f32, scale: f32) -> Option<Arc<RenderImage>> {
    type Key = (&'static str, String, u32, bool);
    static SIZED: OnceLock<Mutex<HashMap<Key, Arc<RenderImage>>>> = OnceLock::new();
    let m = find(name)?;
    let face = size <= FACE_UP_TO;
    // Clamped to 1..=1024 first, so the cast can't lose anything.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = (size * scale).round().clamp(1.0, 1024.0) as u32;
    let hex = hex.to_ascii_lowercase();
    let key = (m.name, hex.clone(), side, face);
    let sized = SIZED.get_or_init(Mutex::default);
    if let Some(i) = sized
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Some(Arc::clone(i));
    }
    let full = coloured(m, &hex)?;
    let picture = Arc::new(RenderImage::new(vec![Frame::new(fit(
        &full,
        face.then_some(m.face),
        side,
    ))]));
    let mut map = sized.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= KEEP {
        map.clear();
    }
    map.insert(key, Arc::clone(&picture));
    Some(picture)
}

/// The whole picture in `hex`, kept so each size is only a resize.
fn coloured(m: &'static Mascot, hex: &str) -> Option<Arc<RgbImage>> {
    type Key = (&'static str, String);
    static FULL: OnceLock<Mutex<HashMap<Key, Arc<RgbImage>>>> = OnceLock::new();
    let full = FULL.get_or_init(Mutex::default);
    let key = (m.name, hex.to_owned());
    if let Some(i) = full
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
    {
        return Some(Arc::clone(i));
    }
    let painted = match paint(m, hex) {
        Ok(p) => Arc::new(p),
        Err(e) => {
            tracing::error!(%e, name = m.name, "a built-in avatar doesn't read");
            return None;
        }
    };
    let mut map = full.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= KEEP / 4 {
        map.clear();
    }
    map.insert(key, Arc::clone(&painted));
    Some(painted)
}

/// Crops to `face` when given and resizes to `side`, as the BGRA the window draws.
fn fit(full: &RgbImage, face: Option<(f32, f32, f32)>, side: u32) -> RgbaImage {
    let small = match face {
        Some((x, y, r)) => {
            // Fractions of a small picture's side: whole pixels are close enough, and the
            // values are small and never negative.
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss
            )]
            let at = |v: f32| (v.max(0.0) * full.width() as f32).round() as u32;
            let part = imageops::crop_imm(full, at(x - r), at(y - r), at(2.0 * r), at(2.0 * r));
            imageops::resize(&*part, side, side, imageops::FilterType::Triangle)
        }
        None => imageops::resize(full, side, side, imageops::FilterType::Triangle),
    };
    RgbaImage::from_fn(side, side, |x, y| {
        let [r, g, b] = small.get_pixel(x, y).0;
        image::Rgba([b, g, r, 255])
    })
}

/// The artwork in `hex` over [`GROUND`].
fn paint(m: &Mascot, hex: &str) -> Result<RgbImage, image::ImageError> {
    let art: RgbaImage = image::load_from_memory(m.art)?.into_rgba8();
    let tint: GrayImage = image::load_from_memory(m.tint)?.into_luma8();
    // The drawn colour needs no work, and the avatar picker shows every character in it.
    let as_drawn = hex.eq_ignore_ascii_case(m.source);
    let recolour = Recolour::new(rgb(m.source), rgb(hex));
    let ground = GROUND.map(f32::from);
    Ok(RgbImage::from_fn(art.width(), art.height(), |x, y| {
        let [r, g, b, a] = art.get_pixel(x, y).0;
        if a == 0 {
            return image::Rgb(GROUND);
        }
        let follows = tint.get_pixel_checked(x, y).map_or(0, |p| p.0[0]);
        let drawn = [r, g, b].map(f32::from);
        let new = if follows == 0 || as_drawn {
            drawn
        } else {
            mix(drawn, recolour.apply([r, g, b]), f32::from(follows) / 255.0)
        };
        image::Rgb(mix(ground, new, f32::from(a) / 255.0).map(byte))
    }))
}

fn mix(from: [f32; 3], to: [f32; 3], part: f32) -> [f32; 3] {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * part)
}

/// Rounded and kept in 0..=255, so the cast can't lose anything.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn byte(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

fn rgb(hex: &str) -> [u8; 3] {
    let n = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    let [_, r, g, b] = n.to_be_bytes();
    [r, g, b]
}

/// How a pixel changes when the character goes from one colour to another.
struct Recolour {
    /// The power that takes the drawn colour's lightness to the new one's, leaving black and
    /// white where they are.
    lightness: f32,
    /// How much stronger or weaker the new colour is.
    strength: f32,
    /// The drawn colour's hue, and the new one's.
    from: f32,
    to: f32,
    /// How much of a shade's own hue shift stays. All of it near the drawn colour; far from it,
    /// gold's shift to orange would turn blue to purple, so most of it goes.
    shift: f32,
}

impl Recolour {
    fn new(drawn: [u8; 3], new: [u8; 3]) -> Self {
        let (l0, c0, h0) = polar(oklab(drawn));
        let (l1, c1, h1) = polar(oklab(new));
        let apart = turn(h1 - h0).abs().to_degrees();
        Self {
            // Neither black nor white may flatten the shading away.
            lightness: l1.clamp(0.35, 0.9).ln() / l0.ln(),
            strength: c1 / c0,
            from: h0,
            to: h1,
            shift: 1.0 - 0.65 * (apart / 60.0).min(1.0),
        }
    }

    fn apply(&self, pixel: [u8; 3]) -> [f32; 3] {
        let (l, c, h) = polar(oklab(pixel));
        let l = l.clamp(0.0, 1.0).powf(self.lightness);
        let c = c * self.strength;
        let h = self.to + turn(h - self.from) * self.shift;
        let at = |c: f32| linear_rgb([l, c * h.cos(), c * h.sin()]);
        let fits = |p: &[f32; 3]| p.iter().all(|v| (-0.002..=1.002).contains(v));
        let mut out = at(c);
        if !fits(&out) {
            // Too strong for the screen at this lightness: the strongest that fits.
            let (mut low, mut high) = (0.0, c);
            for _ in 0..8 {
                let mid = f32::midpoint(low, high);
                if fits(&at(mid)) {
                    low = mid;
                } else {
                    high = mid;
                }
            }
            out = at(low);
        }
        out.map(encode)
    }
}

/// An angle brought into half a turn either way.
fn turn(a: f32) -> f32 {
    let full = std::f32::consts::TAU;
    (a + full / 2.0).rem_euclid(full) - full / 2.0
}

fn polar([l, a, b]: [f32; 3]) -> (f32, f32, f32) {
    (l, a.hypot(b), b.atan2(a))
}

fn decode(v: u8) -> f32 {
    static LINEAR: OnceLock<[f32; 256]> = OnceLock::new();
    LINEAR.get_or_init(|| {
        let mut out = [0.0; 256];
        for (v, o) in (0u8..=255).zip(out.iter_mut()) {
            let v = f32::from(v) / 255.0;
            *o = if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            };
        }
        out
    })[usize::from(v)]
}

fn encode(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    255.0
        * if v <= 0.003_130_8 {
            v * 12.92
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
}

fn times(m: [[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
}

/// sRGB to OKLab (Björn Ottosson's matrices).
fn oklab(p: [u8; 3]) -> [f32; 3] {
    let lms = times(
        [
            [0.412_221_46, 0.536_332_55, 0.051_445_995],
            [0.211_903_5, 0.680_699_5, 0.107_396_96],
            [0.088_302_46, 0.281_718_85, 0.629_978_7],
        ],
        p.map(decode),
    );
    times(
        [
            [0.210_454_26, 0.793_617_8, -0.004_072_047],
            [1.977_998_5, -2.428_592_2, 0.450_593_7],
            [0.025_904_037, 0.782_771_77, -0.808_675_77],
        ],
        lms.map(f32::cbrt),
    )
}

fn linear_rgb(lab: [f32; 3]) -> [f32; 3] {
    let lms = times(
        [
            [1.0, 0.396_337_78, 0.215_803_76],
            [1.0, -0.105_561_346, -0.063_854_17],
            [1.0, -0.089_484_18, -1.291_485_5],
        ],
        lab,
    );
    times(
        [
            [4.076_741_7, -3.307_711_6, 0.230_969_94],
            [-1.268_438, 2.609_757_4, -0.341_319_4],
            [-0.004_196_086_3, -0.703_418_6, 1.707_614_7],
        ],
        lms.map(|v| v * v * v),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far two pictures are apart: the largest difference in any channel.
    fn apart(a: &RgbImage, b: &RgbImage) -> u8 {
        a.as_raw()
            .iter()
            .zip(b.as_raw())
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap()
    }

    fn untinted(m: &Mascot) -> RgbImage {
        let art = image::load_from_memory(m.art).unwrap().into_rgba8();
        RgbImage::from_fn(art.width(), art.height(), |x, y| {
            let [r, g, b, a] = art.get_pixel(x, y).0;
            let over = mix(
                GROUND.map(f32::from),
                [r, g, b].map(f32::from),
                f32::from(a) / 255.0,
            );
            image::Rgb(over.map(byte))
        })
    }

    #[test]
    fn its_own_colour_is_the_artwork_as_drawn() {
        for m in &MASCOTS {
            assert_eq!(apart(&paint(m, m.source).unwrap(), &untinted(m)), 0);
            // The recolouring itself agrees, without the shortcut for the drawn colour.
            let same = Recolour::new(rgb(m.source), rgb(m.source));
            let art = image::load_from_memory(m.art).unwrap().into_rgba8();
            for p in art.pixels().filter(|p| p.0[3] > 0).step_by(7) {
                let [r, g, b, _] = p.0;
                let got = same.apply([r, g, b]).map(byte);
                for (g, want) in got.iter().zip([r, g, b]) {
                    assert!(g.abs_diff(want) <= 2, "{} {p:?} gave {got:?}", m.name);
                }
            }
        }
    }

    #[test]
    fn any_colour_changes_the_tinted_parts_and_nothing_else() {
        for m in &MASCOTS {
            let tint = image::load_from_memory(m.tint).unwrap().into_luma8();
            let drawn = untinted(m);
            for hex in ["#e8604f", "#123abc", "#ffffff", "#000000", "#808080"] {
                let now = paint(m, hex).unwrap();
                assert!(apart(&now, &drawn) > 60, "{} in {hex}", m.name);
                for ((n, d), t) in now.pixels().zip(drawn.pixels()).zip(tint.pixels()) {
                    if t.0[0] == 0 {
                        assert_eq!(n, d, "{} in {hex} changed a fixed part", m.name);
                    }
                }
            }
        }
    }

    #[test]
    fn the_drawn_colour_becomes_the_picked_one() {
        for pick in ["#e8604f", "#22b3a6", "#7d7bea", "#8e8e96"] {
            for m in &MASCOTS {
                let r = Recolour::new(rgb(m.source), rgb(pick));
                let got = r.apply(rgb(m.source)).map(byte);
                for (g, want) in got.iter().zip(rgb(pick)) {
                    assert!(g.abs_diff(want) <= 2, "{} to {pick} gave {got:?}", m.name);
                }
            }
        }
    }

    #[test]
    fn pictures_come_at_the_screens_size_and_are_kept() {
        let a = image("tako-lead", "#FFB01F", 32.0, 2.0).unwrap();
        assert_eq!(a.size(0).width.0, 64);
        let b = image("tako-lead", "#ffb01f", 32.0, 2.0).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(image("ika", "#ffb01f", 32.0, 2.0).is_none());
    }

    /// Every built-in agent has a character, and ships in the colour it was drawn in.
    #[test]
    fn the_shipped_team_wears_the_artwork_as_drawn() {
        let seed: toml::Table =
            toml::from_str(include_str!("../../../tako-db/seed/agents.toml")).unwrap();
        for a in seed["agent"].as_array().unwrap() {
            let code = a["builtin"].as_str().unwrap();
            let m = find(of_builtin(code).unwrap()).unwrap();
            assert_eq!(a["color"].as_str(), Some(m.source), "{code}");
        }
    }
}
