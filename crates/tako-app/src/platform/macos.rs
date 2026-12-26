//! macOS: a LaunchAgent for open at login (until the signed bundle of step 8.5 can use
//! `SMAppService`), the Dock tile's badge, and the accent colour and Reduce motion from the
//! user's defaults. `tako://` links come through GPUI's URL handler; the bundle's Info.plist
//! declares the scheme in step 8.5.

use std::io;
use std::path::{Path, PathBuf};

use gpui::Rgba;

use super::{Native, Prefs, hex, run_out, write_if_changed};

/// The LaunchAgent's label and file name.
pub(crate) const LABEL: &str = "dev.tako.app";

/// macOS's [`Native`].
pub(crate) struct MacOs;

impl Native for MacOs {
    fn launch_at_login(&self, on: bool, exe: &Path) -> io::Result<()> {
        let path = agent_path()?;
        if on {
            write_if_changed(&path, launch_agent(exe).as_bytes()).map(|_| ())
        } else {
            super::remove_if_there(&path)
        }
    }

    fn register_links(&self, _exe: &Path) -> io::Result<()> {
        // GPUI's register_url_scheme does it for a bundled app (see `platform::start`).
        Ok(())
    }

    fn set_badge(&self, count: u64) {
        badge(count);
    }

    fn prefs(&self) -> Prefs {
        Prefs {
            accent: run_out("defaults", &["read", "-g", "AppleAccentColor"])
                .and_then(|v| accent(&v)),
            reduce_motion: run_out(
                "defaults",
                &["read", "com.apple.universalaccess", "reduceMotion"],
            )
            .is_some_and(|v| v.trim() == "1"),
        }
    }
}

fn agent_path() -> io::Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| io::Error::other("no home directory"))?;
    Ok(home
        .join("Library/LaunchAgents")
        .join(format!("{LABEL}.plist")))
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The LaunchAgent that opens Tako at login.
pub(crate) fn launch_agent(exe: &Path) -> String {
    let exe = xml_escape(&exe.display().to_string());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{LABEL}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         \t\t<string>{exe}</string>\n\
         \t</array>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>ProcessType</key>\n\
         \t<string>Interactive</string>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// `AppleAccentColor` as a colour; absent (the default blue or multicolour) is `None`, so the
/// theme keeps its own.
pub(crate) fn accent(value: &str) -> Option<Rgba> {
    let code = match value.trim() {
        "-1" => "#8C8C8C",
        "0" => "#FF5257",
        "1" => "#F7821B",
        "2" => "#FFC600",
        "3" => "#62BA46",
        "4" => "#007AFF",
        "5" => "#A550A7",
        "6" => "#F74F9E",
        _ => return None,
    };
    hex(code)
}

#[cfg(target_os = "macos")]
fn badge(count: u64) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

#[cfg(not(target_os = "macos"))]
fn badge(_count: u64) {}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{accent, launch_agent};

    #[test]
    fn the_launch_agent_runs_the_app_at_load() {
        let plist = launch_agent(Path::new(
            "/Applications/Tako & Co.app/Contents/MacOS/tako-app",
        ));
        assert!(plist.contains("<string>dev.tako.app</string>"));
        assert!(
            plist.contains(
                "<string>/Applications/Tako &amp; Co.app/Contents/MacOS/tako-app</string>"
            ),
            "{plist}"
        );
        assert!(plist.contains("<key>RunAtLoad</key>\n\t<true/>"));
    }

    #[test]
    fn accent_numbers_map_to_colours() {
        assert!(accent("5\n").is_some());
        assert!(accent("-1").is_some());
        assert_eq!(accent(""), None);
        assert_eq!(accent("9"), None);
    }
}
