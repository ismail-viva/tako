//! What keys and the mouse send to a session's program, the way a terminal does: xterm's codes,
//! the application cursor form, the kitty keyboard protocol when the program asked for it, and
//! mouse reports. No drawing and no state.

use gpui::{Keystroke, Modifiers};
use tako_pty::{Modes, Mouse};

/// The kitty keyboard protocol's flags Tako answers to. Key releases and repeats are not
/// reported; a program takes a press without them.
mod kitty {
    /// Keys that share a code in the old form get their own.
    pub(super) const DISAMBIGUATE: u8 = 1;
    /// The shifted key goes with the base one.
    pub(super) const ALTERNATE: u8 = 4;
    /// Plain text is reported as keys too.
    pub(super) const ALL: u8 = 8;
    /// Those keys carry the text they type.
    pub(super) const TEXT: u8 = 16;
}

/// A key with its own code.
enum Named {
    /// `CSI n u`: Enter, Tab, Backspace, Escape, Space.
    Code(u32),
    /// `CSI X`, or `ESC O X` in the application form: arrows, Home, End.
    Cursor(char),
    /// `ESC O X`: F1 to F4.
    Function(char),
    /// `CSI n ~`.
    Tilde(u32),
}

fn named(key: &str) -> Option<Named> {
    Some(match key {
        "enter" => Named::Code(13),
        "tab" => Named::Code(9),
        "backspace" => Named::Code(127),
        "escape" => Named::Code(27),
        "space" => Named::Code(32),
        "up" => Named::Cursor('A'),
        "down" => Named::Cursor('B'),
        "right" => Named::Cursor('C'),
        "left" => Named::Cursor('D'),
        "home" => Named::Cursor('H'),
        "end" => Named::Cursor('F'),
        "f1" => Named::Function('P'),
        "f2" => Named::Function('Q'),
        "f3" => Named::Function('R'),
        "f4" => Named::Function('S'),
        "insert" => Named::Tilde(2),
        "delete" => Named::Tilde(3),
        "pageup" => Named::Tilde(5),
        "pagedown" => Named::Tilde(6),
        _ => {
            const TILDE: [u32; 16] = [
                15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34,
            ];
            let n: usize = key.strip_prefix('f')?.parse().ok()?;
            Named::Tilde(*TILDE.get(n.checked_sub(5)?)?)
        }
    })
}

/// xterm's modifier number: 1 plus shift 1, alt 2, ctrl 4.
fn modifier(m: &Modifiers) -> u32 {
    1 + u32::from(m.shift) + 2 * u32::from(m.alt) + 4 * u32::from(m.control)
}

fn csi_u(code: &str, mods: u32) -> String {
    if mods == 1 {
        format!("\x1b[{code}u")
    } else {
        format!("\x1b[{code};{mods}u")
    }
}

/// The one character of a key's name (`a`, `/`).
fn single(key: &str) -> Option<char> {
    let mut chars = key.chars();
    chars.next().filter(|_| chars.next().is_none())
}

/// The C0 code Ctrl makes of a character.
fn control(ch: char) -> Option<char> {
    let code = match ch.to_ascii_uppercase() {
        c @ '@'..='_' => u32::from(c) & 0x1f,
        ' ' | '2' => 0,
        '3' => 0x1b,
        '4' => 0x1c,
        '5' => 0x1d,
        '6' => 0x1e,
        '7' | '/' => 0x1f,
        '8' | '?' => 0x7f,
        _ => return None,
    };
    char::from_u32(code)
}

/// Whether a key is plain text (letters, digits, space and symbols, with or without shift),
/// which the platform's input method may compose first. Option or `AltGr` still types where a
/// keyboard layout needs it for `@`, `[` or `|`.
#[must_use]
pub(crate) fn is_text(ks: &Keystroke) -> bool {
    let m = &ks.modifiers;
    if m.platform {
        return false;
    }
    let Some(text) = ks
        .key_char
        .as_deref()
        .filter(|c| !c.is_empty() && !c.chars().any(char::is_control))
    else {
        return false;
    };
    match (m.control, m.alt) {
        (false, false) => true,
        // Windows says AltGr this way.
        (true, true) => true,
        // Option typed another ASCII character than the key's own: a layout's symbol. Anything
        // else (Option+B's integral sign) is Alt and the key.
        (false, true) => {
            cfg!(target_os = "macos")
                && single(text).is_some_and(|c| c.is_ascii_graphic())
                && !text.eq_ignore_ascii_case(&ks.key)
        }
        (true, false) => false,
    }
}

/// Whether the program wants even plain text as key reports, which only [`encode`] can send.
#[must_use]
pub(crate) fn reports_text(modes: &Modes) -> bool {
    modes.keyboard & kitty::ALL != 0
}

/// What a key sends to the program, or `None` for keys a terminal doesn't send.
#[must_use]
pub(crate) fn encode(ks: &Keystroke, modes: &Modes) -> Option<String> {
    let m = &ks.modifiers;
    if m.platform {
        // The line editing keys Mac terminals send for ⌘.
        return match ks.key.as_str() {
            _ if !cfg!(target_os = "macos") => None,
            "left" => Some("\x01".into()),
            "right" => Some("\x05".into()),
            "backspace" => Some("\x15".into()),
            _ => None,
        };
    }
    let mods = modifier(m);
    let all = reports_text(modes);
    let apart = all || modes.keyboard & kitty::DISAMBIGUATE != 0;
    match named(&ks.key) {
        Some(Named::Cursor(x)) => {
            return Some(match (mods, modes.app_cursor) {
                (1, true) => format!("\x1bO{x}"),
                (1, false) => format!("\x1b[{x}"),
                _ => format!("\x1b[1;{mods}{x}"),
            });
        }
        // F3's plain form is a cursor report's too, so the kitty protocol renames it.
        Some(Named::Function('R')) if apart => {
            return Some(if mods == 1 {
                "\x1b[13~".into()
            } else {
                format!("\x1b[13;{mods}~")
            });
        }
        Some(Named::Function(x)) => {
            return Some(if mods == 1 {
                format!("\x1bO{x}")
            } else {
                format!("\x1b[1;{mods}{x}")
            });
        }
        Some(Named::Tilde(n)) => {
            return Some(if mods == 1 {
                format!("\x1b[{n}~")
            } else {
                format!("\x1b[{n};{mods}~")
            });
        }
        Some(Named::Code(code)) if code != 32 || mods > 2 => {
            // Enter, Tab and Backspace keep their old codes until every key is reported, so a
            // crashed program leaves a usable shell.
            if all || (apart && (mods > 1 || code == 27)) {
                return Some(csi_u(&code.to_string(), mods));
            }
            return Some(match code {
                // Agent CLIs read Alt+Enter as a new line; the old form has no Shift+Enter.
                13 if m.shift || m.alt => "\x1b\r".into(),
                13 => "\r".into(),
                9 if m.shift => "\x1b[Z".into(),
                _ => {
                    let c = match (code, m.control) {
                        (127, true) => '\x08',
                        (32, true) => '\0',
                        (code, _) => char::from_u32(code)?,
                    };
                    let esc = if m.alt { "\x1b" } else { "" };
                    format!("{esc}{c}")
                }
            });
        }
        _ => {}
    }
    let text = is_text(ks).then(|| ks.key_char.clone()).flatten();
    if let Some(text) = text
        .clone()
        .or_else(|| (ks.key == "space").then(|| " ".into()))
        && !all
    {
        return Some(text);
    }
    let ch = if ks.key == "space" {
        ' '
    } else {
        single(&ks.key)?
    };
    let base = ch.to_ascii_lowercase();
    if apart {
        let mut code = u32::from(base).to_string();
        let upper = base.to_ascii_uppercase();
        if modes.keyboard & kitty::ALTERNATE != 0 && m.shift && upper != base {
            code = format!("{code}:{}", u32::from(upper));
        }
        return Some(
            match text.filter(|_| all && modes.keyboard & kitty::TEXT != 0) {
                Some(text) => {
                    let points: Vec<String> =
                        text.chars().map(|c| u32::from(c).to_string()).collect();
                    let mods = if mods == 1 {
                        String::new()
                    } else {
                        mods.to_string()
                    };
                    format!("\x1b[{code};{mods};{}u", points.join(":"))
                }
                None => csi_u(&code, mods),
            },
        );
    }
    let shown = if m.shift {
        base.to_ascii_uppercase()
    } else {
        base
    };
    let c = if m.control {
        control(base).unwrap_or(shown)
    } else {
        shown
    };
    Some(if m.alt {
        format!("\x1b{c}")
    } else {
        c.to_string()
    })
}

/// What the mouse did, for a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MouseAct {
    /// A button went down (0 left, 1 middle, 2 right).
    Press(u8),
    /// It went up.
    Release(u8),
    /// The pointer moved, with a button down or not.
    Move(Option<u8>),
    /// The wheel turned one line up (`true`) or down.
    Wheel(bool),
}

/// The report of `act` at a cell (from 0), or `None` when the program didn't ask for it or the
/// old form can't say it.
#[must_use]
pub(crate) fn mouse(
    act: MouseAct,
    (col, row): (usize, usize),
    m: &Modifiers,
    modes: &Modes,
) -> Option<String> {
    let wanted = match act {
        _ if modes.mouse == Mouse::Off => false,
        MouseAct::Press(_) | MouseAct::Release(_) | MouseAct::Wheel(_) => true,
        MouseAct::Move(Some(_)) => modes.mouse != Mouse::Click,
        MouseAct::Move(None) => modes.mouse == Mouse::Motion,
    };
    if !wanted {
        return None;
    }
    let button = match act {
        MouseAct::Press(b) => b,
        MouseAct::Release(b) if modes.sgr_mouse => b,
        MouseAct::Release(_) => 3,
        MouseAct::Move(b) => 32 + b.unwrap_or(3),
        MouseAct::Wheel(up) => 64 + u8::from(!up),
    };
    let button = button + 4 * u8::from(m.shift) + 8 * u8::from(m.alt) + 16 * u8::from(m.control);
    let (x, y) = (col + 1, row + 1);
    if modes.sgr_mouse {
        let end = if matches!(act, MouseAct::Release(_)) {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{button};{x};{y}{end}"));
    }
    // One byte each, offset by 32; past column 95 it would no longer be ASCII.
    let byte = |n: usize| {
        u8::try_from(n + 32)
            .ok()
            .filter(u8::is_ascii)
            .map(char::from)
    };
    Some(format!(
        "\x1b[M{}{}{}",
        byte(usize::from(button))?,
        byte(x)?,
        byte(y)?
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    fn typed(s: &'static str, text: &str) -> Keystroke {
        Keystroke {
            key_char: Some(text.into()),
            ..key(s)
        }
    }

    fn sent(s: &'static str, modes: &Modes) -> String {
        encode(&key(s), modes).unwrap_or_default()
    }

    #[test]
    fn keys_encode_like_xterm() {
        let m = Modes::default();
        for (keys, want) in [
            ("enter", "\r"),
            ("backspace", "\x7f"),
            ("alt-backspace", "\x1b\x7f"),
            ("ctrl-backspace", "\x08"),
            ("escape", "\x1b"),
            ("tab", "\t"),
            ("shift-tab", "\x1b[Z"),
            ("up", "\x1b[A"),
            ("alt-left", "\x1b[1;3D"),
            ("ctrl-right", "\x1b[1;5C"),
            ("shift-home", "\x1b[1;2H"),
            ("pageup", "\x1b[5~"),
            ("ctrl-delete", "\x1b[3;5~"),
            ("f1", "\x1bOP"),
            ("f5", "\x1b[15~"),
            ("shift-f12", "\x1b[24;2~"),
            ("ctrl-c", "\x03"),
            ("ctrl-g", "\x07"),
            ("ctrl-k", "\x0b"),
            ("ctrl-[", "\x1b"),
            ("ctrl-/", "\x1f"),
            ("ctrl-1", "1"),
            ("alt-b", "\x1bb"),
            ("alt-shift-b", "\x1bB"),
            ("ctrl-alt-c", "\x1b\x03"),
            // No Shift+Enter in the old form: agent CLIs take Alt+Enter as a new line.
            ("shift-enter", "\x1b\r"),
            ("alt-enter", "\x1b\r"),
        ] {
            assert_eq!(sent(keys, &m), want, "{keys}");
        }
        assert_eq!(encode(&key("cmd-k"), &m), None);
        assert_eq!(encode(&key("f35"), &m), None);
        assert_eq!(encode(&typed("a", "a"), &m).as_deref(), Some("a"));
        assert_eq!(encode(&typed("alt-a", "a"), &m).as_deref(), Some("\x1ba"));
        assert_eq!(encode(&typed("space", " "), &m).as_deref(), Some(" "));
    }

    #[test]
    fn arrows_take_the_application_form_when_asked() {
        let m = Modes {
            app_cursor: true,
            ..Modes::default()
        };
        assert_eq!(sent("up", &m), "\x1bOA");
        assert_eq!(sent("end", &m), "\x1bOF");
        assert_eq!(sent("ctrl-up", &m), "\x1b[1;5A", "modified keys never do");
        assert_eq!(sent("pageup", &m), "\x1b[5~");
    }

    #[test]
    fn the_kitty_protocol_tells_keys_apart() {
        let m = Modes {
            keyboard: 1,
            ..Modes::default()
        };
        for (keys, want) in [
            ("enter", "\r"),
            ("shift-enter", "\x1b[13;2u"),
            ("ctrl-enter", "\x1b[13;5u"),
            ("tab", "\t"),
            ("shift-tab", "\x1b[9;2u"),
            ("escape", "\x1b[27u"),
            ("backspace", "\x7f"),
            ("ctrl-c", "\x1b[99;5u"),
            ("ctrl-shift-p", "\x1b[112;6u"),
            ("alt-b", "\x1b[98;3u"),
            ("up", "\x1b[A"),
            ("f3", "\x1b[13~"),
        ] {
            assert_eq!(sent(keys, &m), want, "{keys}");
        }
        assert_eq!(encode(&typed("a", "a"), &m).as_deref(), Some("a"));
        let alternate = Modes { keyboard: 5, ..m };
        assert_eq!(sent("ctrl-shift-p", &alternate), "\x1b[112:80;6u");
        let all = Modes { keyboard: 9, ..m };
        assert_eq!(encode(&typed("a", "a"), &all).as_deref(), Some("\x1b[97u"));
        assert_eq!(sent("enter", &all), "\x1b[13u");
        let text = Modes { keyboard: 25, ..m };
        assert_eq!(
            encode(&typed("shift-a", "A"), &text).as_deref(),
            Some("\x1b[97;2;65u")
        );
        assert_eq!(
            encode(&typed("a", "a"), &text).as_deref(),
            Some("\x1b[97;;97u")
        );
    }

    #[test]
    fn plain_text_is_left_to_the_input_method() {
        assert!(is_text(&typed("a", "a")));
        assert!(is_text(&typed("shift-a", "A")));
        assert!(is_text(&typed("space", " ")));
        assert!(is_text(&typed("ctrl-alt-q", "@")), "AltGr on Windows");
        assert!(!is_text(&typed("alt-a", "a")));
        assert!(!is_text(&typed("alt-b", "∫")));
        assert!(!is_text(&key("ctrl-a")));
        assert!(!is_text(&key("enter")));
        assert_eq!(is_text(&typed("alt-l", "@")), cfg!(target_os = "macos"));
    }

    #[test]
    fn the_mouse_reports_only_what_was_asked_for() {
        let none = Modifiers::default();
        let sgr = |mouse| Modes {
            mouse,
            sgr_mouse: true,
            ..Modes::default()
        };
        let report = |act, modes: &Modes| mouse(act, (4, 9), &none, modes);
        assert_eq!(report(MouseAct::Press(0), &Modes::default()), None);
        let click = sgr(Mouse::Click);
        assert_eq!(
            report(MouseAct::Press(0), &click).as_deref(),
            Some("\x1b[<0;5;10M")
        );
        assert_eq!(
            report(MouseAct::Release(0), &click).as_deref(),
            Some("\x1b[<0;5;10m")
        );
        assert_eq!(
            report(MouseAct::Wheel(true), &click).as_deref(),
            Some("\x1b[<64;5;10M")
        );
        assert_eq!(
            report(MouseAct::Wheel(false), &click).as_deref(),
            Some("\x1b[<65;5;10M")
        );
        assert_eq!(report(MouseAct::Move(Some(0)), &click), None);
        let drag = sgr(Mouse::Drag);
        assert_eq!(
            report(MouseAct::Move(Some(0)), &drag).as_deref(),
            Some("\x1b[<32;5;10M")
        );
        assert_eq!(report(MouseAct::Move(None), &drag), None);
        assert_eq!(
            report(MouseAct::Move(None), &sgr(Mouse::Motion)).as_deref(),
            Some("\x1b[<35;5;10M")
        );
        // The old form.
        let old = Modes {
            mouse: Mouse::Click,
            ..Modes::default()
        };
        assert_eq!(
            report(MouseAct::Press(0), &old).as_deref(),
            Some("\x1b[M %*")
        );
        assert_eq!(mouse(MouseAct::Press(0), (120, 1), &none, &old), None);
        let ctrl = Modifiers {
            control: true,
            ..none
        };
        assert_eq!(
            mouse(MouseAct::Press(2), (0, 0), &ctrl, &click).as_deref(),
            Some("\x1b[<18;1;1M")
        );
    }
}
