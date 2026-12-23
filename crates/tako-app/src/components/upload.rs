//! Avatars uploaded by the person: a square PNG in takod's data directory, `avatars/<hash>.png`,
//! which an agent's `icon` names as `image:<hash>`.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::io::{BufReader, Cursor};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use gpui::RenderImage;
use image::{DynamicImage, Frame, ImageDecoder as _, ImageFormat, ImageReader, Limits, imageops};

const PREFIX: &str = "image:";
/// The kept picture's side: twice the largest avatar, for dense screens.
const SIDE: u32 = 256;
/// The widest or highest picture taken.
const MOST: u32 = 12_000;
/// Sizes kept before the cache starts over.
const KEEP: usize = 128;

/// The hash in `icon`, when it names an upload. Only hex digits pass, so a name from an imported
/// config can't point outside the avatars directory.
fn hash(icon: &str) -> Option<&str> {
    icon.strip_prefix(PREFIX)
        .filter(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether `icon` names an upload.
#[must_use]
pub(crate) fn is(icon: &str) -> bool {
    hash(icon).is_some()
}

fn dir() -> Option<PathBuf> {
    let paths = tako_client::paths::Paths::detect().ok()?;
    Some(paths.data_dir.join("avatars"))
}

/// Keeps the picture at `from` as an avatar and gives the `icon` that names it.
///
/// # Errors
///
/// What to tell the person: it isn't a picture Tako reads, or it can't be kept.
pub(crate) fn keep(from: &Path) -> Result<String, String> {
    let dir = dir().ok_or("Tako has no data directory")?;
    keep_in(&dir, from)
}

fn keep_in(dir: &Path, from: &Path) -> Result<String, String> {
    let png = square(from).map_err(|e| {
        tracing::warn!(%e, "an avatar picture doesn't read");
        "That file isn't a PNG, JPEG or WebP picture Tako can read".to_owned()
    })?;
    let mut h = DefaultHasher::new();
    png.hash(&mut h);
    let hash = format!("{:016x}", h.finish());
    // Written beside it first, so a full disk never leaves half a picture under the real name.
    let part = dir.join(format!("{hash}.part"));
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&part, &png))
        .and_then(|()| std::fs::rename(&part, dir.join(format!("{hash}.png"))))
        .map_err(|e| format!("The picture can't be saved: {e}"))?;
    Ok(format!("{PREFIX}{hash}"))
}

/// The middle square of the picture at `from`, upright, as a [`SIDE`]-pixel PNG.
fn square(from: &Path) -> image::ImageResult<Vec<u8>> {
    let mut reader = ImageReader::new(BufReader::new(std::fs::File::open(from)?));
    let mut limits = Limits::default();
    limits.max_image_width = Some(MOST);
    limits.max_image_height = Some(MOST);
    reader.limits(limits);
    let mut decoder = reader.with_guessed_format()?.into_decoder()?;
    let turned = decoder.orientation()?;
    let mut picture = DynamicImage::from_decoder(decoder)?;
    picture.apply_orientation(turned);
    let mut png = Vec::new();
    // To 8-bit RGBA first: some formats decode to pixels a PNG can't hold.
    DynamicImage::ImageRgba8(
        picture
            .resize_to_fill(SIDE, SIDE, imageops::FilterType::Triangle)
            .into_rgba8(),
    )
    .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
    Ok(png)
}

/// The upload `icon` names, `size` pixels wide on a screen with `scale` device pixels each; None
/// when it isn't an upload or its file is gone.
#[must_use]
pub(crate) fn image(icon: &str, size: f32, scale: f32) -> Option<Arc<RenderImage>> {
    type Sized = HashMap<(String, u32), Option<Arc<RenderImage>>>;
    static SIZED: OnceLock<Mutex<Sized>> = OnceLock::new();
    let hash = hash(icon)?;
    // Clamped to 1..=1024 first, so the cast can't lose anything.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let side = (size * scale).round().clamp(1.0, 1024.0) as u32;
    let mut map = SIZED
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if map.len() >= KEEP {
        map.clear();
    }
    // A missing file is remembered too: this runs every frame.
    map.entry((hash.to_owned(), side))
        .or_insert_with(|| {
            let bytes = std::fs::read(dir()?.join(format!("{hash}.png"))).ok()?;
            draw(&bytes, side)
        })
        .clone()
}

/// The kept PNG at `side`, as the BGRA the window draws.
fn draw(png: &[u8], side: u32) -> Option<Arc<RenderImage>> {
    let full = image::load_from_memory_with_format(png, ImageFormat::Png).ok()?;
    let mut small = full
        .resize_exact(side, side, imageops::FilterType::Triangle)
        .into_rgba8();
    for p in small.pixels_mut() {
        p.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(vec![Frame::new(small)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_kept_as_a_square_and_named_by_what_it_shows() {
        let home = tempfile::tempdir().unwrap();
        let from = home.path().join("wide.jpg");
        // Red sides that the crop drops, and a blue middle.
        image::RgbImage::from_fn(900, 300, |x, _| {
            image::Rgb(if (300..600).contains(&x) {
                [0, 0, 255]
            } else {
                [255, 0, 0]
            })
        })
        .save(&from)
        .unwrap();
        let dir = home.path().join("avatars");
        let icon = keep_in(&dir, &from).unwrap();
        assert!(is(&icon), "{icon}");
        assert_eq!(keep_in(&dir, &from).unwrap(), icon, "the same picture");
        let png = std::fs::read(dir.join(format!("{}.png", hash(&icon).unwrap()))).unwrap();
        let kept = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(kept.dimensions(), (SIDE, SIDE));
        let p = kept.get_pixel(20, 128).0;
        assert!(p[2] > 200 && p[0] < 60, "{p:?}");
        assert_eq!(draw(&png, 64).unwrap().size(0).width.0, 64);
    }

    #[test]
    fn what_is_no_picture_is_refused_and_names_stay_inside() {
        let home = tempfile::tempdir().unwrap();
        let from = home.path().join("notes.png");
        std::fs::write(&from, "not a picture").unwrap();
        assert!(keep_in(home.path(), &from).is_err());
        for bad in ["image:../../secret.png", "image:", "image:0123", "tako-fox"] {
            assert!(!is(bad), "{bad}");
        }
    }
}
