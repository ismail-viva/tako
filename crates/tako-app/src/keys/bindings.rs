//! Key bindings: the keybinding table's rows (the active preset plus your own), checked for
//! conflicts, turned into GPUI bindings and leader sequences, and shown as key hints.
//!
//! Keys are written as in the table: modifiers joined with `-` (`cmd-k`), a space between the
//! keys of a sequence (`g t`), `<leader>` for the leader key. Off macOS `cmd` means Ctrl.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use gpui::{App, KeyBinding, KeyBindingContextPredicate};
use serde::Deserialize;
use serde_json::Value;

use super::registry::{self, Command};
use crate::terminal::layout::Direction;

/// The seeded presets, as shipped in the database's seed.
const SEED: &str = include_str!("../../../tako-db/seed/keybindings.toml");
/// The written form of the leader key in a sequence.
pub(crate) const LEADER: &str = "<leader>";

/// One binding row.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Binding {
    /// Where it applies (`global`, `dashboard`, ...).
    pub(crate) context: String,
    /// The keys as written in the table.
    pub(crate) keys: String,
    /// The command name.
    pub(crate) command: String,
    /// The command's arguments.
    #[serde(default)]
    pub(crate) args: Option<Value>,
}

impl Binding {
    /// The keys, one stroke per entry.
    #[must_use]
    pub(crate) fn strokes(&self) -> Vec<&str> {
        self.keys.split_whitespace().collect()
    }

    /// Whether the sequence starts with the leader.
    #[must_use]
    pub(crate) fn is_leader(&self) -> bool {
        self.strokes().first() == Some(&LEADER)
    }

    /// Whether it is the single stroke `ks`.
    fn is_stroke(&self, ks: &gpui::Keystroke) -> bool {
        if self.strokes().len() != 1 {
            return false;
        }
        let keys = platform_keys(&self.keys);
        // A capital or a sign is what the key types: `G` comes as `g` with Shift.
        if keys.chars().count() == 1 {
            return super::plain_key(ks).as_deref() == Some(keys.as_str());
        }
        let mut parts: Vec<&str> = keys.split('-').collect();
        let key = parts.pop().unwrap_or_default();
        let m = gpui::Modifiers {
            control: parts.contains(&"ctrl"),
            alt: parts.contains(&"alt"),
            shift: parts.contains(&"shift"),
            platform: parts.contains(&"cmd"),
            function: parts.contains(&"fn"),
        };
        key == ks.key && m == ks.modifiers
    }

    /// The registry entry it runs, if the app has that command yet.
    #[must_use]
    pub(crate) fn target(&self) -> Option<&'static Command> {
        registry::find_in(&self.command, self.args.as_ref(), &self.context)
    }
}

/// Why a binding can't be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum KeyError {
    /// The keys, or a sequence they start or extend, already run another command here.
    #[error("{keys} is already bound to {other} in {context}")]
    Conflict {
        /// The refused keys, as shown.
        keys: String,
        /// What they're bound to.
        other: String,
        /// The context.
        context: String,
    },
    /// The preset isn't one Tako ships.
    #[error("no keybinding preset named {0:?}")]
    UnknownPreset(String),
    /// The seed file didn't parse.
    #[error("the keybinding seed doesn't parse: {0}")]
    Seed(String),
}

#[derive(Deserialize)]
struct Seed {
    common: Vec<Binding>,
    preset: std::collections::BTreeMap<String, Vec<Binding>>,
}

fn seed() -> Result<Seed, KeyError> {
    toml::from_str(SEED).map_err(|e| KeyError::Seed(e.to_string()))
}

/// The names of the presets Tako ships (`mac`, `vim`).
///
/// # Errors
///
/// [`KeyError::Seed`] when the seed file doesn't parse.
#[cfg(test)]
pub(crate) fn preset_names() -> Result<Vec<String>, KeyError> {
    Ok(seed()?.preset.into_keys().collect())
}

/// A preset's rows: the shared bindings plus its own, as the daemon seeds them.
///
/// # Errors
///
/// [`KeyError::UnknownPreset`] or [`KeyError::Seed`].
pub(crate) fn preset(name: &str) -> Result<Vec<Binding>, KeyError> {
    let mut seed = seed()?;
    let own = seed
        .preset
        .remove(name)
        .ok_or_else(|| KeyError::UnknownPreset(name.to_owned()))?;
    let mut rows = seed.common;
    rows.extend(own);
    Ok(rows)
}

/// The bindings in use, conflict-free.
#[derive(Debug, Clone, Default)]
pub(crate) struct Keymap {
    bindings: Vec<Binding>,
    /// The leader key (`space`).
    pub(crate) leader: String,
    /// Rows refused when loading, with the reason.
    pub(crate) refused: Vec<String>,
    /// The key hints by registry entry, made when one is first asked for: every frame shows many.
    hints: OnceCell<HashMap<String, String>>,
}

impl Keymap {
    /// A keymap from rows in order (built-ins first, then yours); a row that conflicts with an
    /// earlier one is refused and its reason kept in [`Self::refused`].
    #[must_use]
    pub(crate) fn load(rows: Vec<Binding>, leader: &str) -> Self {
        let mut map = Self {
            bindings: Vec::new(),
            leader: leader.to_owned(),
            refused: Vec::new(),
            hints: OnceCell::new(),
        };
        for row in rows {
            if let Err(e) = map.add(row) {
                map.refused.push(e.to_string());
            }
        }
        // Off a Mac `cmd-k` is Ctrl+K too: a global row written with `ctrl` has the key there.
        if !cfg!(target_os = "macos") {
            let taken: Vec<String> = map
                .bindings
                .iter()
                .filter(|b| b.context == "global" && b.keys.starts_with("ctrl-"))
                .map(|b| b.keys.clone())
                .collect();
            map.bindings.retain(|b| {
                !b.keys.starts_with("cmd-") || !taken.contains(&platform_keys(&b.keys))
            });
        }
        map
    }

    /// The built-in preset, used until takod sends the rows.
    #[must_use]
    pub(crate) fn builtin(name: &str) -> Self {
        match preset(name) {
            Ok(rows) => Self::load(rows, "space"),
            Err(e) => {
                tracing::warn!(%e, "can't load the built-in keybindings");
                Self::load(Vec::new(), "space")
            }
        }
    }

    /// Adds a binding, refusing one whose keys (or a sequence they start or extend) already run
    /// another command in the same context. The same binding again is a no-op.
    ///
    /// # Errors
    ///
    /// [`KeyError::Conflict`] with a message naming the other command.
    pub(crate) fn add(&mut self, row: Binding) -> Result<(), KeyError> {
        let strokes = row.strokes();
        for b in self.bindings.iter().filter(|b| b.context == row.context) {
            let other = b.strokes();
            let n = strokes.len().min(other.len());
            if strokes[..n] != other[..n] {
                continue;
            }
            if strokes.len() == other.len() && b.command == row.command && b.args == row.args {
                return Ok(());
            }
            return Err(KeyError::Conflict {
                keys: self.show(&row.keys),
                other: b
                    .target()
                    .map_or_else(|| b.command.clone(), |c| c.title.to_owned()),
                context: row.context.clone(),
            });
        }
        self.bindings.push(row);
        self.hints.take();
        Ok(())
    }

    /// Every binding.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn bindings(&self) -> &[Binding] {
        &self.bindings
    }

    /// GPUI bindings for the rows without a leader whose command the app has. `global` applies
    /// everywhere in the window; other contexts apply inside a view with that key context.
    #[must_use]
    pub(crate) fn gpui_bindings(&self, cx: &App) -> Vec<KeyBinding> {
        self.bindings
            .iter()
            .filter(|b| !b.is_leader())
            .filter_map(|b| {
                let target = b.target()?;
                let context = (b.context != "global")
                    .then(|| {
                        KeyBindingContextPredicate::parse(&b.context)
                            .ok()
                            .map(Rc::new)
                    })
                    .flatten();
                let keys = platform_keys(&b.keys);
                KeyBinding::load(&keys, (target.action)(), context, false, None, cx)
                    .inspect_err(|e| tracing::warn!(keys = %b.keys, %e, "can't bind"))
                    .ok()
            })
            .collect()
    }

    /// What the sequence `strokes` (`g g`) runs in `context`.
    #[must_use]
    pub(crate) fn sequence(&self, context: &str, strokes: &[&str]) -> Option<&Binding> {
        self.bindings
            .iter()
            .find(|b| b.context == context && b.strokes() == strokes)
    }

    /// Whether a sequence in `context` starts with `key`.
    #[must_use]
    pub(crate) fn starts_sequence(&self, context: &str, key: &str) -> bool {
        self.bindings.iter().any(|b| {
            let own = b.strokes();
            b.context == context && own.len() > 1 && own[0] == key
        })
    }

    /// Whether the single stroke `ks` runs `command` in `context`.
    #[must_use]
    pub(crate) fn is_bound(&self, ks: &gpui::Keystroke, context: &str, command: &str) -> bool {
        self.bindings
            .iter()
            .any(|b| b.context == context && b.command == command && b.is_stroke(ks))
    }

    /// The command the single stroke `ks` runs in `context`, if the app has it.
    #[must_use]
    pub(crate) fn stroke(&self, ks: &gpui::Keystroke, context: &str) -> Option<&'static Command> {
        self.bindings
            .iter()
            .filter(|b| b.context == context && b.is_stroke(ks))
            .find_map(Binding::target)
    }

    /// Where the single stroke `ks` moves the keys to, on every screen (`pane.focus`).
    #[must_use]
    pub(crate) fn part_direction(&self, ks: &gpui::Keystroke) -> Option<Direction> {
        let b = self
            .bindings
            .iter()
            .find(|b| b.context == "global" && b.command == "pane.focus" && b.is_stroke(ks))?;
        match b.args.as_ref()?.get("direction")?.as_str()? {
            "left" => Some(Direction::Left),
            "down" => Some(Direction::Down),
            "up" => Some(Direction::Up),
            "right" => Some(Direction::Right),
            _ => None,
        }
    }

    /// The leader bindings in `context` whose command the app has, with the strokes after the
    /// leader.
    pub(crate) fn leader_bindings<'a>(
        &'a self,
        context: &'a str,
    ) -> impl Iterator<Item = (Vec<&'a str>, &'static Command)> + 'a {
        self.bindings
            .iter()
            .filter(move |b| b.context == context && b.is_leader())
            .filter_map(|b| Some((b.strokes()[1..].to_vec(), b.target()?)))
    }

    /// The bindings in `context` without a leader whose command the app has, with their keys.
    pub(crate) fn direct_bindings<'a>(
        &'a self,
        context: &'a str,
    ) -> impl Iterator<Item = (&'a str, &'static Command)> + 'a {
        self.bindings
            .iter()
            .filter(move |b| b.context == context && !b.is_leader())
            .filter_map(|b| Some((b.keys.as_str(), b.target()?)))
    }

    /// The shortest key hint for a registry entry: a direct binding before a leader sequence, and
    /// a key of its own before Enter, which means something on every screen.
    #[must_use]
    pub(crate) fn hint(&self, id: &str) -> Option<String> {
        let hints = self.hints.get_or_init(|| {
            let mut found: Vec<&Binding> = self.bindings.iter().collect();
            // Stable, so of two as short the first wins.
            found.sort_by_key(|b| (b.is_leader(), b.strokes().len(), b.keys == "enter"));
            let mut hints = HashMap::new();
            for b in found {
                if let Some(c) = b.target() {
                    hints.entry(c.id()).or_insert_with(|| self.show(&b.keys));
                }
            }
            hints
        });
        hints.get(id).cloned()
    }

    /// Keys as the app shows them: `⌘K`, `␣ g t` on macOS, `⌃K` elsewhere.
    #[must_use]
    pub(crate) fn show(&self, keys: &str) -> String {
        Shown {
            keys,
            leader: &self.leader,
            mac: cfg!(target_os = "macos"),
        }
        .to_string()
    }
}

/// The table's keys for GPUI on this platform (`cmd` becomes `ctrl` off macOS).
#[must_use]
pub(crate) fn platform_keys(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        keys.to_owned()
    } else {
        keys.split_whitespace()
            .map(|s| {
                s.split('-')
                    .map(|p| if p == "cmd" { "ctrl" } else { p })
                    .collect::<Vec<_>>()
                    .join("-")
            })
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Formats keys for display.
pub(crate) struct Shown<'a> {
    pub(crate) keys: &'a str,
    pub(crate) leader: &'a str,
    pub(crate) mac: bool,
}

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, stroke) in self.keys.split_whitespace().enumerate() {
            if i > 0 {
                f.write_str(" ")?;
            }
            let stroke = if stroke == LEADER {
                self.leader
            } else {
                stroke
            };
            // `-` alone (or as the last part) is a key, not a separator.
            let (mods, key) = match stroke.rsplit_once('-') {
                Some((m, "")) => (m.trim_end_matches('-'), "-"),
                Some((m, k)) => (m, k),
                None => ("", stroke),
            };
            for m in mods.split('-').filter(|m| !m.is_empty()) {
                let s = match (m, self.mac) {
                    ("cmd", true) => "⌘",
                    ("alt", true) => "⌥",
                    ("shift", true) => "⇧",
                    ("ctrl", true) => "⌃",
                    // Off macOS ⌘ is Ctrl, drawn the Mac way so every OS looks alike.
                    ("cmd" | "ctrl", false) => "⌃",
                    ("alt", false) => "⌥",
                    ("shift", false) => "⇧",
                    (other, _) => other,
                };
                f.write_str(s)?;
            }
            let key = match key {
                "space" => "␣".to_owned(),
                "enter" => "⏎".to_owned(),
                "escape" => "esc".to_owned(),
                "backspace" => "⌫".to_owned(),
                "tab" => "⇥".to_owned(),
                "up" => "↑".to_owned(),
                "down" => "↓".to_owned(),
                "left" => "←".to_owned(),
                "right" => "→".to_owned(),
                k if k.chars().count() == 1 && !mods.is_empty() => k.to_uppercase(),
                k => k.to_owned(),
            };
            f.write_str(&key)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(context: &str, keys: &str, command: &str) -> Binding {
        Binding {
            context: context.into(),
            keys: keys.into(),
            command: command.into(),
            args: None,
        }
    }

    #[test]
    fn both_presets_load_without_conflicts() {
        assert_eq!(preset_names().unwrap(), ["mac", "vim"]);
        for name in ["vim", "mac"] {
            let map = Keymap::load(preset(name).unwrap(), "space");
            assert!(map.refused.is_empty(), "{name}: {:?}", map.refused);
            assert_eq!(
                map.hint("palette.open").as_deref(),
                Some(
                    map.show(crate::shell::actions::key("cmd-k", "cmd-p"))
                        .as_str()
                )
            );
            assert_eq!(map.hint("nav.go:tasks"), Some(map.show("cmd-3")));
            assert_ne!(map.hint("session.attach"), Some(map.show("enter")));
        }
        let vim = Keymap::builtin("vim");
        assert!(
            vim.leader_bindings("global")
                .any(|(k, c)| k == ["g", "t"] && c.id() == "nav.go:tasks")
        );
        let mac = Keymap::builtin("mac");
        assert_eq!(
            mac.leader_bindings("global").count(),
            0,
            "mac has no leader keys"
        );
        assert!(matches!(preset("emacs"), Err(KeyError::UnknownPreset(_))));
    }

    #[test]
    fn a_conflicting_binding_is_refused_with_a_message() {
        let mut map = Keymap::builtin("vim");
        let err = map
            .add(row("global", "cmd-p", "sidebar.cycle"))
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            format!(
                "{} is already bound to Open the command palette in global",
                map.show("cmd-p")
            )
        );
        // A prefix of an existing sequence, or a sequence through an existing key, clashes too.
        assert!(
            map.add(row("global", "<leader> g", "sidebar.cycle"))
                .is_err()
        );
        assert!(
            map.add(row("global", "<leader> k x", "sidebar.cycle"))
                .is_err()
        );
        // The same binding again, or the same keys in another context, are fine.
        map.add(row("global", "cmd-b", "sidebar.cycle")).unwrap();
        map.add(row("terminal", "cmd-k", "sidebar.cycle")).unwrap();
        // Loading keeps the first and reports the rest.
        let loaded = Keymap::load(
            vec![
                row("global", "cmd-j", "sidebar.cycle"),
                row("global", "cmd-j", "app.quit"),
            ],
            "space",
        );
        assert_eq!(loaded.bindings().len(), 1);
        assert_eq!(loaded.refused.len(), 1);
    }

    #[test]
    fn keys_show_per_platform() {
        let show = |keys, mac| {
            Shown {
                keys,
                leader: "space",
                mac,
            }
            .to_string()
        };
        assert_eq!(show("cmd-k", true), "⌘K");
        assert_eq!(show("alt-cmd-b", true), "⌥⌘B");
        assert_eq!(show("cmd-,", true), "⌘,");
        assert_eq!(show("<leader> g t", true), "␣ g t");
        assert_eq!(show("<leader> T", true), "␣ T");
        assert_eq!(show("cmd-k", false), "⌃K");
        assert_eq!(show("alt-cmd-b", false), "⌥⌃B");
        assert_eq!(show("cmd--", true), "⌘-");
        assert_eq!(
            platform_keys("alt-cmd-b"),
            if cfg!(target_os = "macos") {
                "alt-cmd-b"
            } else {
                "alt-ctrl-b"
            }
        );
    }
}
