//! The glass effect: which of the window's surfaces let the blurred desktop through, and how
//! much. The OS blurs what is behind the window; Tako only tints it, so glass costs no extra
//! drawing. Cards, menus, sheets and popups stay solid on every setting.

use gpui::{Hsla, Rgba, WindowBackgroundAppearance};

use crate::components::{hsla, wash};

/// How much of the content's see-through part panels and terminals drawn on it keep.
const PANE: f32 = 0.55;

/// The `ui.glass` setting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The sidebar where the system is known to blur, else off.
    #[default]
    Auto,
    /// Every surface is solid.
    Off,
    /// Behind the sidebar.
    Sidebar,
    /// Behind the sidebar, the screens and the status bar.
    Window,
}

impl Mode {
    /// The setting's value; an unknown one counts as auto.
    #[must_use]
    pub(crate) fn parse(text: &str) -> Self {
        match text {
            "off" => Self::Off,
            "sidebar" => Self::Sidebar,
            "window" => Self::Window,
            _ => Self::Auto,
        }
    }
}

/// `ui.glass` and `ui.glass_opacity`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GlassSettings {
    /// Where the glass is.
    pub(crate) mode: Mode,
    /// How solid it is, in percent.
    pub(crate) opacity: u8,
}

impl Default for GlassSettings {
    /// The settings' seeded defaults.
    fn default() -> Self {
        Self {
            mode: Mode::Auto,
            opacity: 85,
        }
    }
}

impl GlassSettings {
    /// The glass to draw with on this computer.
    #[must_use]
    pub(crate) fn resolve(self) -> Glass {
        self.resolve_with(system_blurs(|key| std::env::var(key).ok()))
    }

    fn resolve_with(self, blurs: bool) -> Glass {
        let area = match self.mode {
            Mode::Auto if blurs => Area::Sidebar,
            Mode::Auto | Mode::Off => Area::Off,
            Mode::Sidebar => Area::Sidebar,
            Mode::Window => Area::Window,
        };
        Glass {
            area,
            opacity: f32::from(self.opacity.min(100)) / 100.0,
        }
    }
}

/// Whether the desktop blurs behind see-through windows: macOS and Windows do. On Linux it is up
/// to the compositor, and Hyprland and KDE's are the ones known to; elsewhere glass would show
/// the desktop sharp.
fn system_blurs(env: impl Fn(&str) -> Option<String>) -> bool {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        return true;
    }
    let set = |key: &str| env(key).is_some_and(|v| !v.is_empty());
    set("WAYLAND_DISPLAY")
        && (set("HYPRLAND_INSTANCE_SIGNATURE")
            || env("XDG_CURRENT_DESKTOP").is_some_and(|v| v.split(':').any(|d| d == "KDE")))
}

/// The surfaces that are see-through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Area {
    /// None.
    Off,
    /// The sidebar.
    Sidebar,
    /// The sidebar, the screens and the status bar.
    Window,
}

/// The glass a theme draws with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Glass {
    /// Where it is.
    pub(crate) area: Area,
    /// How solid the sidebar's tint is, 0 to 1. Screens are half as see-through, for reading.
    pub(crate) opacity: f32,
}

impl Glass {
    /// Every surface solid.
    pub(crate) const OFF: Self = Self {
        area: Area::Off,
        opacity: 1.0,
    };

    /// Whether any surface is see-through.
    #[must_use]
    pub(crate) fn on(self) -> bool {
        self.area != Area::Off
    }

    /// Whether the screens are see-through too.
    #[must_use]
    pub(crate) fn window(self) -> bool {
        self.area == Area::Window
    }

    /// What the window asks of the OS.
    #[must_use]
    pub(crate) fn background(self) -> WindowBackgroundAppearance {
        if !self.on() {
            WindowBackgroundAppearance::Opaque
        } else if cfg!(target_os = "windows") {
            WindowBackgroundAppearance::MicaBackdrop
        } else {
            WindowBackgroundAppearance::Blurred
        }
    }

    /// The sidebar's fill.
    #[must_use]
    pub(crate) fn sidebar(self, c: Rgba) -> Hsla {
        if self.on() {
            wash(c, self.opacity)
        } else {
            hsla(c)
        }
    }

    /// The status bar's fill.
    #[must_use]
    pub(crate) fn bar(self, c: Rgba) -> Hsla {
        self.in_window(c, self.opacity)
    }

    /// The fill under every screen.
    #[must_use]
    pub(crate) fn content(self, c: Rgba) -> Hsla {
        self.in_window(c, f32::midpoint(self.opacity, 1.0))
    }

    /// The fill of a side panel, list or terminal, which lies over [`Self::content`].
    #[must_use]
    pub(crate) fn pane(self, c: Rgba) -> Hsla {
        self.in_window(c, PANE)
    }

    fn in_window(self, c: Rgba, alpha: f32) -> Hsla {
        if self.window() {
            wash(c, alpha)
        } else {
            hsla(c)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{AA, Themes, contrast, over};

    fn glass(mode: &str, opacity: u8) -> Glass {
        GlassSettings {
            mode: Mode::parse(mode),
            opacity,
        }
        .resolve_with(false)
    }

    #[test]
    fn each_mode_makes_only_its_surfaces_see_through() {
        let c = gpui::rgb(0x0020_2020);
        let alphas = |g: Glass| [g.sidebar(c).a, g.bar(c).a, g.content(c).a, g.pane(c).a];
        let solid = [1.0; 4];
        assert_eq!(alphas(glass("off", 40)), solid);
        assert_eq!(alphas(glass("sidebar", 50)), [0.5, 1.0, 1.0, 1.0]);
        assert_eq!(alphas(glass("window", 50)), [0.5, 0.5, 0.75, PANE]);
        assert_eq!(
            glass("off", 40).background(),
            WindowBackgroundAppearance::Opaque
        );
        assert_ne!(
            glass("window", 40).background(),
            WindowBackgroundAppearance::Opaque
        );
    }

    #[test]
    fn auto_is_the_sidebar_only_where_the_system_blurs() {
        let auto = GlassSettings::default();
        assert_eq!(auto.resolve_with(true).area, Area::Sidebar);
        assert_eq!(auto.resolve_with(false).area, Area::Off);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_blurs_on_hyprland_and_kde_wayland() {
        let blurs = |vars: &[(&str, &str)]| {
            system_blurs(|key| {
                vars.iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| (*v).to_owned())
            })
        };
        let wayland = ("WAYLAND_DISPLAY", "wayland-1");
        assert!(blurs(&[wayland, ("HYPRLAND_INSTANCE_SIGNATURE", "x")]));
        assert!(blurs(&[wayland, ("XDG_CURRENT_DESKTOP", "KDE")]));
        assert!(!blurs(&[wayland, ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")]));
        assert!(!blurs(&[("XDG_CURRENT_DESKTOP", "KDE")]), "X11");
        assert!(!blurs(&[]));
    }

    /// Body text keeps AA contrast on the default glass over a near-black or near-white
    /// desktop (a blurred one is never pure black or white for long).
    #[test]
    fn body_text_reads_on_the_default_glass_over_dark_and_light_desktops() {
        let g = glass("window", GlassSettings::default().opacity);
        for t in Themes::builtin().all() {
            for desktop in [gpui::rgb(0x0010_1010), gpui::rgb(0x00F0_F0F0)] {
                let side = over(t.c.side, desktop, g.sidebar(t.c.side).a);
                let content = over(t.c.content, desktop, g.content(t.c.content).a);
                for (name, bg) in [("sidebar", side), ("content", content)] {
                    let r = contrast(t.c.fg, bg);
                    assert!(r >= AA, "{}: fg on {name} glass = {r:.2}", t.name);
                }
            }
        }
    }
}
