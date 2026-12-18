//! Windows: `reg.exe` (run with argv, never through a shell) writes the per-user Run value for
//! open at login and the `tako://` protocol keys, and reads the accent colour and whether
//! window animations are on. The taskbar has no count badge here; the jump list's Needs You
//! item carries the count instead.

use std::io;
use std::path::Path;

use gpui::Rgba;

use super::{Native, Prefs, run_out};

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const PROTOCOL_KEY: &str = r"HKCU\Software\Classes\tako";

/// Windows's [`Native`].
pub(crate) struct Windows;

impl Native for Windows {
    fn launch_at_login(&self, on: bool, exe: &Path) -> io::Result<()> {
        let args = if on {
            run_value_add(exe)
        } else {
            run_value_delete()
        };
        // Deleting a value that isn't there fails; that is the state wanted, so only adding
        // is checked.
        if reg(&args)? || !on {
            Ok(())
        } else {
            Err(io::Error::other("reg.exe couldn't write the Run value"))
        }
    }

    fn register_links(&self, exe: &Path) -> io::Result<()> {
        for args in protocol_keys(exe) {
            if !reg(&args)? {
                return Err(io::Error::other("reg.exe couldn't write the tako:// keys"));
            }
        }
        Ok(())
    }

    fn set_badge(&self, _count: u64) {}

    fn prefs(&self) -> Prefs {
        let query = |key: &str, value: &str| run_out("reg", &["query", key, "/v", value]);
        Prefs {
            accent: query(r"HKCU\Software\Microsoft\Windows\DWM", "AccentColor")
                .and_then(|out| accent(&out)),
            reduce_motion: query(r"HKCU\Control Panel\Desktop\WindowMetrics", "MinAnimate")
                .and_then(|out| reg_value(&out))
                .is_some_and(|v| v == "0"),
        }
    }
}

/// Runs `reg` with `args`; whether it succeeded.
fn reg(args: &[String]) -> io::Result<bool> {
    Ok(std::process::Command::new("reg")
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?
        .success())
}

fn quoted(exe: &Path) -> String {
    format!("\"{}\"", exe.display())
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|&a| a.to_owned()).collect()
}

/// `reg add` for the Run value that opens Tako at login.
pub(crate) fn run_value_add(exe: &Path) -> Vec<String> {
    let mut args = owned(&["add", RUN_KEY, "/v", "Tako", "/t", "REG_SZ", "/d"]);
    args.push(quoted(exe));
    args.push("/f".into());
    args
}

/// `reg delete` for the Run value.
pub(crate) fn run_value_delete() -> Vec<String> {
    owned(&["delete", RUN_KEY, "/v", "Tako", "/f"])
}

/// The `reg add` calls that make `tako://` links open `exe`.
pub(crate) fn protocol_keys(exe: &Path) -> Vec<Vec<String>> {
    let command = format!("{} \"%1\"", quoted(exe));
    vec![
        owned(&["add", PROTOCOL_KEY, "/ve", "/d", "URL:Tako", "/f"]),
        owned(&["add", PROTOCOL_KEY, "/v", "URL Protocol", "/d", "", "/f"]),
        {
            let mut a = owned(&[
                "add",
                &format!(r"{PROTOCOL_KEY}\shell\open\command"),
                "/ve",
                "/d",
            ]);
            a.push(command);
            a.push("/f".into());
            a
        },
    ]
}

/// The data of the one value `reg query` printed (`    Name    REG_SZ    data`).
pub(crate) fn reg_value(out: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let _name = words.next()?;
        let kind = words.next()?;
        kind.starts_with("REG_")
            .then(|| words.collect::<Vec<_>>().join(" "))
    })
}

/// DWM's `AccentColor` (`0xAABBGGRR`) as a colour.
pub(crate) fn accent(out: &str) -> Option<Rgba> {
    let value = reg_value(out)?;
    let n = u32::from_str_radix(value.trim().trim_start_matches("0x"), 16).ok()?;
    let [r, g, b, _a] = n.to_le_bytes();
    Some(Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{accent, protocol_keys, reg_value, run_value_add, run_value_delete};

    #[test]
    fn the_run_value_quotes_the_exe() {
        let add = run_value_add(Path::new(r"C:\Program Files\Tako\tako-app.exe"));
        assert_eq!(
            add[1],
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
        );
        assert_eq!(add[7], "\"C:\\Program Files\\Tako\\tako-app.exe\"");
        assert_eq!(add.last().map(String::as_str), Some("/f"));
        assert_eq!(run_value_delete()[0], "delete");
    }

    #[test]
    fn the_protocol_command_passes_the_link() {
        let keys = protocol_keys(Path::new(r"C:\Tako\tako-app.exe"));
        assert_eq!(keys.len(), 3);
        assert!(keys[1].contains(&"URL Protocol".to_owned()));
        assert_eq!(keys[2][1], r"HKCU\Software\Classes\tako\shell\open\command");
        assert_eq!(keys[2][4], "\"C:\\Tako\\tako-app.exe\" \"%1\"");
    }

    #[test]
    fn reg_query_output_is_read() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\DWM\r\n    AccentColor    REG_DWORD    0xffd77800\r\n\r\n";
        assert_eq!(reg_value(out).as_deref(), Some("0xffd77800"));
        let c = accent(out).unwrap();
        assert!(
            (c.r - 0.0).abs() < 1e-6 && (c.b - 215.0 / 255.0).abs() < 1e-6,
            "{c:?}"
        );
        let anim = "\r\nHKEY_CURRENT_USER\\Control Panel\\Desktop\\WindowMetrics\r\n    MinAnimate    REG_SZ    0\r\n";
        assert_eq!(reg_value(anim).as_deref(), Some("0"));
        assert_eq!(reg_value("ERROR: not found"), None);
    }
}
