//! Linux: a freedesktop launcher entry (`tako.desktop`, which also claims `tako://` links and
//! offers New Task and Needs You as quick actions), an XDG autostart entry for open at login,
//! the Unity launcher count (GNOME's Dash to Dock, KDE and others show it) and GNOME's accent
//! colour and animation settings.

use std::io;
use std::path::{Path, PathBuf};

use gpui::Rgba;

use super::{Native, Prefs, fire, hex, run_out, write_if_changed};

/// The launcher entry's file name; also the app id the count is sent for.
pub(crate) const DESKTOP_FILE: &str = "tako.desktop";

/// The icon the entries name, for a Tako no installer put there.
const ICON: &[u8] = include_bytes!("../../../../packaging/icons/tako.png");

/// Linux's [`Native`].
pub(crate) struct Linux;

impl Native for Linux {
    fn launch_at_login(&self, on: bool, exe: &Path) -> io::Result<()> {
        let path = config_home()?.join("autostart").join(DESKTOP_FILE);
        if on {
            write_if_changed(&path, autostart_entry(exe).as_bytes()).map(|_| ())
        } else {
            super::remove_if_there(&path)
        }
    }

    fn register_links(&self, exe: &Path) -> io::Result<()> {
        let data = data_home()?;
        write_if_changed(&data.join("icons/hicolor/512x512/apps/tako.png"), ICON)?;
        let dir = data.join("applications");
        if write_if_changed(&dir.join(DESKTOP_FILE), desktop_entry(exe).as_bytes())? {
            fire(
                "xdg-mime",
                &["default", DESKTOP_FILE, "x-scheme-handler/tako"],
            );
            fire("update-desktop-database", &[&dir.display().to_string()]);
        }
        Ok(())
    }

    fn set_badge(&self, count: u64) {
        let props = badge_props(count);
        fire(
            "gdbus",
            &[
                "emit",
                "--session",
                "--object-path",
                "/dev/tako/app",
                "--signal",
                "com.canonical.Unity.LauncherEntry.Update",
                &format!("application://{DESKTOP_FILE}"),
                &props,
            ],
        );
    }

    fn prefs(&self) -> Prefs {
        let get = |key: &str| run_out("gsettings", &["get", "org.gnome.desktop.interface", key]);
        Prefs {
            accent: get("accent-color").and_then(|v| accent(&v)),
            reduce_motion: get("enable-animations").is_some_and(|v| v.trim() == "false"),
        }
    }
}

fn data_home() -> io::Result<PathBuf> {
    dirs::data_dir().ok_or_else(|| io::Error::other("no XDG data directory"))
}

fn config_home() -> io::Result<PathBuf> {
    dirs::config_dir().ok_or_else(|| io::Error::other("no XDG config directory"))
}

/// An Exec argument, quoted as the Desktop Entry spec asks.
pub(crate) fn exec_quote(arg: &str) -> String {
    let mut out = String::from("\"");
    for ch in arg.chars() {
        match ch {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// The launcher entry: opens Tako, takes `tako://` links and offers two quick actions.
pub(crate) fn desktop_entry(exe: &Path) -> String {
    let exe = exec_quote(&exe.display().to_string());
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Tako\n\
         Comment=Run a team of coding agents on your tasks\n\
         Exec={exe} %u\n\
         Icon=tako\n\
         Terminal=false\n\
         Categories=Development;\n\
         MimeType=x-scheme-handler/tako;\n\
         StartupWMClass=tako\n\
         Actions=new-task;needs-you;\n\
         \n\
         [Desktop Action new-task]\n\
         Name=New Task\n\
         Exec={exe} tako://new\n\
         \n\
         [Desktop Action needs-you]\n\
         Name=Needs You\n\
         Exec={exe} tako://needs\n"
    )
}

/// The autostart entry for open at login.
pub(crate) fn autostart_entry(exe: &Path) -> String {
    let exe = exec_quote(&exe.display().to_string());
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Tako\n\
         Exec={exe}\n\
         Icon=tako\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// The Unity launcher properties for `count` (hidden at 0).
pub(crate) fn badge_props(count: u64) -> String {
    format!(
        "{{'count': <int64 {count}>, 'count-visible': <{}>}}",
        count > 0
    )
}

/// GNOME's `accent-color` (`'blue'`) as a colour, GNOME's own swatches.
pub(crate) fn accent(value: &str) -> Option<Rgba> {
    let name = value.trim().trim_matches('\'');
    let code = match name {
        "blue" => "#3584E4",
        "teal" => "#2190A4",
        "green" => "#3A944A",
        "yellow" => "#C88800",
        "orange" => "#ED5B00",
        "red" => "#E62D42",
        "pink" => "#D56199",
        "purple" => "#9141AC",
        "slate" => "#6F8396",
        _ => return None,
    };
    hex(code)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{accent, autostart_entry, badge_props, desktop_entry, exec_quote};

    #[test]
    fn exec_arguments_are_quoted_for_the_spec() {
        assert_eq!(exec_quote("/opt/tako/tako-app"), "\"/opt/tako/tako-app\"");
        assert_eq!(exec_quote("/a b/$x\"%"), "\"/a b/\\$x\\\"%%\"");
    }

    #[test]
    fn the_launcher_entry_takes_links_and_offers_quick_actions() {
        let entry = desktop_entry(Path::new("/opt/My Tako/tako-app"));
        assert!(
            entry.contains("Exec=\"/opt/My Tako/tako-app\" %u\n"),
            "{entry}"
        );
        assert!(entry.contains("MimeType=x-scheme-handler/tako;\n"));
        assert!(entry.contains("Exec=\"/opt/My Tako/tako-app\" tako://new\n"));
        assert!(entry.contains("Exec=\"/opt/My Tako/tako-app\" tako://needs\n"));
        let auto = autostart_entry(Path::new("/usr/bin/tako-app"));
        assert!(auto.contains("Exec=\"/usr/bin/tako-app\"\n"), "{auto}");
        assert!(!auto.contains("%u"));
    }

    #[test]
    fn the_count_hides_at_zero() {
        assert_eq!(
            badge_props(3),
            "{'count': <int64 3>, 'count-visible': <true>}"
        );
        assert!(badge_props(0).ends_with("<false>}"));
    }

    #[test]
    fn gnome_accents_map_to_colours() {
        assert!(accent("'blue'\n").is_some());
        assert!(accent("'slate'").is_some());
        assert_eq!(accent("'chartreuse'"), None);
        assert_eq!(accent(""), None);
    }
}
