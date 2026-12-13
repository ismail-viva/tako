//! Light and dark palettes for the spike.
//!
//! The real palette comes from the design in step 6.2; these values only need
//! to be readable and to prove that a theme switch redraws everything.

use gpui::{Hsla, Rgba, rgb};

/// Which palette is active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Light,
    Dark,
}

impl Mode {
    pub(crate) fn toggled(self) -> Self {
        match self {
            Mode::Light => Mode::Dark,
            Mode::Dark => Mode::Light,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Mode::Light => "Light",
            Mode::Dark => "Dark",
        }
    }
}

/// Colors used by the spike's views and the terminal pane.
#[derive(Clone, Debug)]
pub(crate) struct Theme {
    pub(crate) mode: Mode,
    pub(crate) background: Rgba,
    pub(crate) sidebar: Rgba,
    pub(crate) surface_alt: Rgba,
    pub(crate) border: Rgba,
    pub(crate) text: Rgba,
    pub(crate) text_muted: Rgba,
    pub(crate) accent: Rgba,
    pub(crate) selection: Rgba,
    pub(crate) terminal_bg: Hsla,
    pub(crate) terminal_fg: Hsla,
    pub(crate) cursor: Hsla,
    /// The 16 ANSI colors: black, red, green, yellow, blue, magenta, cyan,
    /// white, then their bright versions.
    pub(crate) ansi: [Hsla; 16],
}

impl Theme {
    pub(crate) fn for_mode(mode: Mode) -> Self {
        match mode {
            Mode::Light => Self::light(),
            Mode::Dark => Self::dark(),
        }
    }

    fn light() -> Self {
        Self {
            mode: Mode::Light,
            background: rgb(0xffffff),
            sidebar: rgb(0xf4f4f5),
            surface_alt: rgb(0xfafafa),
            border: rgb(0xe4e4e7),
            text: rgb(0x18181b),
            text_muted: rgb(0x71717a),
            accent: rgb(0x2563eb),
            selection: rgb(0xdbeafe),
            terminal_bg: rgb(0xfbfbfb).into(),
            terminal_fg: rgb(0x1f2328).into(),
            cursor: rgb(0x2563eb).into(),
            ansi: ansi_from([
                0x24292f, 0xcf222e, 0x116329, 0x4d2d00, 0x0969da, 0x8250df, 0x1b7c83, 0x6e7781,
                0x57606a, 0xa40e26, 0x1a7f37, 0x633c01, 0x218bff, 0xa475f9, 0x3192aa, 0x8c959f,
            ]),
        }
    }

    fn dark() -> Self {
        Self {
            mode: Mode::Dark,
            background: rgb(0x18181b),
            sidebar: rgb(0x111113),
            surface_alt: rgb(0x1d1d21),
            border: rgb(0x2e2e33),
            text: rgb(0xe4e4e7),
            text_muted: rgb(0x8b8b94),
            accent: rgb(0x60a5fa),
            selection: rgb(0x1e3a5f),
            terminal_bg: rgb(0x0f0f12).into(),
            terminal_fg: rgb(0xd4d4d8).into(),
            cursor: rgb(0x60a5fa).into(),
            ansi: ansi_from([
                0x484f58, 0xff7b72, 0x3fb950, 0xd29922, 0x58a6ff, 0xbc8cff, 0x39c5cf, 0xb1bac4,
                0x6e7681, 0xffa198, 0x56d364, 0xe3b341, 0x79c0ff, 0xd2a8ff, 0x56d4dd, 0xf0f6fc,
            ]),
        }
    }
}

fn ansi_from(hex: [u32; 16]) -> [Hsla; 16] {
    hex.map(|value| rgb(value).into())
}
