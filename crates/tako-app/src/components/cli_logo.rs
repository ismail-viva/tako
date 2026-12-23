//! An agent CLI's logo: the icon Tako draws for it, or an image of your own.
//!
//! Each built-in CLI has its own icon and colour, and a CLI you add gets its first letter. An
//! image you pick is copied into the app's `logos` folder beside takod's data, so the original
//! can move or go; takod only stores the copy's file name.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, FontWeight, Image, ImageFormat, IntoElement, ObjectFit, ParentElement as _, RenderOnce,
    Rgba, Styled as _, StyledImage as _, Window, div, img, px,
};

use super::icon::{Glyph, Icon, path};

/// The largest image a logo can be.
pub(crate) const MAX_BYTES: u64 = 1024 * 1024;

/// The icon and colour Tako draws for a built-in CLI.
#[must_use]
pub(crate) fn builtin(code: &str) -> Option<(Glyph, u32)> {
    Some(match code {
        "claude" => (path::SPARKLES, 0x00C9_6442),
        "codex" => (path::PUZZLE, 0x001F_7A5C),
        "gemini" => (path::STAR, 0x002F_6FD6),
        "omp" => (path::ROCKET, 0x008A_4FD1),
        "opencode" => (path::LAYERS, 0x004A_4A56),
        "pi" => (path::FLASK, 0x00B0_527A),
        _ => return None,
    })
}

/// The image type of a file name, by its extension.
fn format(name: &str) -> Option<ImageFormat> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => ImageFormat::Png,
        "jpg" | "jpeg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::Webp,
        "svg" => ImageFormat::Svg,
        _ => return None,
    })
}

/// Where the copies are kept: `<data>/app/logos`.
fn dir() -> Option<&'static Path> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        tako_client::paths::Paths::detect()
            .ok()
            .map(|p| p.data_dir.join("app").join("logos"))
    })
    .as_deref()
}

/// Copies the image at `from` into the logos folder for the CLI `code`, and gives the copy's
/// file name (what takod stores).
///
/// # Errors
///
/// Why it can't be a logo, as the person reads it: not an image type Tako draws, too large, or
/// unreadable.
pub(crate) fn import(code: &str, from: &Path) -> Result<String, String> {
    let dir = dir().ok_or("Tako's data folder isn't known")?;
    import_into(dir, code, from)
}

fn import_into(dir: &Path, code: &str, from: &Path) -> Result<String, String> {
    let shown = from.file_name().map_or_else(
        || from.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let ext = from
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .filter(|e| format(&format!("x.{e}")).is_some())
        .ok_or_else(|| format!("{shown} isn't a PNG, JPG, WebP or SVG image"))?;
    let meta = std::fs::metadata(from).map_err(|e| format!("Can't read {shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{shown} isn't a file"));
    }
    if meta.len() > MAX_BYTES {
        return Err(format!("{shown} is larger than 1 MB"));
    }
    let bytes = std::fs::read(from).map_err(|e| format!("Can't read {shown}: {e}"))?;
    // A file that only has a picture's name would show as an empty square.
    let reads = if ext == "svg" {
        std::str::from_utf8(&bytes).is_ok_and(|s| s.contains("<svg"))
    } else {
        image::load_from_memory(&bytes).is_ok()
    };
    if !reads {
        return Err(format!("{shown} isn't a picture Tako can read"));
    }
    // The name carries the content, so a new image never shows an old one's cached picture.
    let hash = bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    });
    let stem: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(40)
        .collect();
    let stem = if stem.is_empty() {
        "cli".to_owned()
    } else {
        stem
    };
    let name = format!("{stem}-{hash:016x}.{ext}");
    std::fs::create_dir_all(dir).map_err(|e| format!("Can't keep the logo: {e}"))?;
    std::fs::write(dir.join(&name), bytes).map_err(|e| format!("Can't keep the logo: {e}"))?;
    Ok(name)
}

/// The image kept under `name`, read once.
fn image(name: &str) -> Option<Arc<Image>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Image>>>>> = OnceLock::new();
    let mut map = match CACHE.get_or_init(Mutex::default).lock() {
        Ok(m) => m,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(known) = map.get(name) {
        return known.clone();
    }
    // A plain file name only: nothing in the database can point outside the folder.
    let plain = !name.contains(['/', '\\']) && !name.starts_with('.');
    let read = plain
        .then(|| dir().zip(format(name)))
        .flatten()
        .and_then(|(dir, format)| {
            let file = dir.join(name);
            let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= MAX_BYTES);
            let bytes = small.then(|| std::fs::read(&file).ok()).flatten()?;
            Some(Arc::new(Image::from_bytes(format, bytes)))
        });
    map.insert(name.to_owned(), read.clone());
    read
}

/// One CLI's logo, a rounded square.
#[derive(IntoElement)]
pub(crate) struct CliLogo {
    code: String,
    name: String,
    file: Option<String>,
    size: f32,
}

impl CliLogo {
    /// The logo of the CLI `code`, called `name`; `file` is your own image, when one is set.
    pub(crate) fn new(code: &str, name: &str, file: Option<&str>) -> Self {
        Self {
            code: code.to_owned(),
            name: name.to_owned(),
            file: file.filter(|f| !f.is_empty()).map(str::to_owned),
            size: 36.0,
        }
    }

    /// Sets the side in pixels.
    #[must_use]
    pub(crate) fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }
}

/// The letter a CLI without an icon shows.
fn letter(name: &str, code: &str) -> String {
    name.chars()
        .chain(code.chars())
        .find(|c| c.is_alphanumeric())
        .map_or_else(|| "?".to_owned(), |c| c.to_uppercase().to_string())
}

impl RenderOnce for CliLogo {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let side = px(self.size);
        let radius = px((self.size * 0.26).round());
        let tile = div()
            .flex_none()
            .size(side)
            .rounded(radius)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        if let Some(picture) = self.file.as_deref().and_then(image) {
            return tile.child(
                img(picture)
                    .size(side)
                    .rounded(radius)
                    .object_fit(ObjectFit::Contain),
            );
        }
        let white = Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        };
        match builtin(&self.code) {
            Some((glyph, colour)) => tile
                .bg(gpui::rgb(colour))
                .child(Icon::new(glyph, white).size((self.size * 0.56).round())),
            None => tile
                .bg(gpui::rgb(0x007A_7A86))
                .text_color(gpui::white())
                .text_size(px((self.size * 0.44).round()))
                .font_weight(FontWeight::BOLD)
                .when(self.size < 20.0, |d| d.font_weight(FontWeight::SEMIBOLD))
                .child(letter(&self.name, &self.code)),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn every_built_in_cli_has_its_own_icon() {
        let codes = ["claude", "codex", "gemini", "omp", "opencode", "pi"];
        let mut seen = Vec::new();
        for code in codes {
            let (glyph, colour) = builtin(code).unwrap();
            assert!(!seen.contains(&(glyph, colour)), "{code} repeats an icon");
            assert!(!seen.iter().any(|(g, _)| *g == glyph), "{code}'s glyph");
            seen.push((glyph, colour));
        }
        assert_eq!(builtin("mine"), None);
        assert_eq!(letter("my cli", "mine"), "M");
        assert_eq!(letter("", "x9"), "X");
        assert_eq!(letter("", ""), "?");
    }

    #[test]
    fn an_image_is_copied_and_anything_else_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let logos = dir.path().join("logos");
        let png = dir.path().join("Mark.PNG");
        image::RgbImage::from_pixel(8, 8, image::Rgb([200, 40, 40]))
            .save_with_format(&png, image::ImageFormat::Png)
            .unwrap();
        let name = import_into(&logos, "claude", &png).unwrap();
        assert!(
            name.starts_with("claude-") && name.ends_with(".png"),
            "{name}"
        );
        assert_eq!(
            std::fs::read(logos.join(&name)).unwrap(),
            std::fs::read(&png).unwrap()
        );
        // The same picture keeps its name; another gets its own.
        assert_eq!(import_into(&logos, "claude", &png).unwrap(), name);
        image::RgbImage::from_pixel(8, 8, image::Rgb([40, 40, 200]))
            .save_with_format(&png, image::ImageFormat::Png)
            .unwrap();
        assert_ne!(import_into(&logos, "claude", &png).unwrap(), name);
        let svg = dir.path().join("mark.svg");
        std::fs::write(&svg, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();
        assert!(import_into(&logos, "mine", &svg).unwrap().ends_with(".svg"));
        // A picture's name alone isn't enough.
        let fake = dir.path().join("fake.png");
        std::fs::write(&fake, b"not really a png").unwrap();
        assert!(
            import_into(&logos, "claude", &fake)
                .unwrap_err()
                .contains("can read")
        );
        // A code can't steer the copy out of the folder.
        let odd = import_into(&logos, "../../x", &png).unwrap();
        assert!(odd.starts_with("x-") && !odd.contains('/'), "{odd}");

        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"hello").unwrap();
        assert!(
            import_into(&logos, "claude", &text)
                .unwrap_err()
                .contains("isn't a PNG")
        );
        let big = dir.path().join("big.png");
        std::fs::write(&big, vec![0_u8; usize::try_from(MAX_BYTES).unwrap() + 1]).unwrap();
        assert!(
            import_into(&logos, "claude", &big)
                .unwrap_err()
                .contains("larger")
        );
        let gone = dir.path().join("gone.svg");
        assert!(
            import_into(&logos, "claude", &gone)
                .unwrap_err()
                .contains("Can't read")
        );
        assert!(import_into(&logos, "claude", dir.path()).is_err());
    }
}
