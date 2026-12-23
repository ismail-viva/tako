//! Editing a text field: where its caret is, what is selected, and what the editing keys do.
//!
//! The forms keep their fields as plain `String`s and take the keys themselves. A [`Caret`] beside
//! a field gives it what every text box has: the arrows, Home and End, moving and deleting by
//! word, Shift to select, select all, and typing or pasting over a selection. A caret that was
//! never moved is at the end, so a field whose text is set from elsewhere keeps working.

use std::ops::Range;

use gpui::Keystroke;

/// A field's caret and selection, as bytes into its text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Caret {
    /// Where the caret is; `None` is the end, wherever that moves to.
    at: Option<usize>,
    /// Where the selection began, when there is one.
    anchor: Option<usize>,
}

/// How far a key moves or deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Char,
    Word,
    Line,
}

impl Caret {
    /// The caret's place in `text`, on a character boundary.
    #[must_use]
    pub(crate) fn at(&self, text: &str) -> usize {
        clamp(text, self.at.unwrap_or(text.len()))
    }

    /// The selected bytes of `text`, when some are.
    #[must_use]
    pub(crate) fn selection(&self, text: &str) -> Option<Range<usize>> {
        let (a, b) = (clamp(text, self.anchor?), self.at(text));
        (a != b).then(|| a.min(b)..a.max(b))
    }

    /// The selected text.
    #[must_use]
    pub(crate) fn selected<'a>(&self, text: &'a str) -> Option<&'a str> {
        self.selection(text).map(|r| &text[r])
    }

    /// Puts the caret back at the end, with nothing selected.
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Puts the caret at byte `at` of `text` (a click); `extend` keeps the selection's start.
    pub(crate) fn place(&mut self, text: &str, at: usize, extend: bool) {
        let from = self.anchor.unwrap_or_else(|| self.at(text));
        self.anchor = extend.then_some(from);
        self.set(text, clamp(text, at));
    }

    fn set(&mut self, text: &str, at: usize) {
        self.at = (at < text.len()).then_some(at);
    }

    /// Types `s` at the caret, over the selection if there is one. With `max`, no more
    /// characters go in than keep `text` within it.
    pub(crate) fn insert(&mut self, text: &mut String, s: &str, max: Option<usize>) {
        self.delete_selection(text);
        let room = max.map_or(usize::MAX, |m| m.saturating_sub(text.chars().count()));
        let s: String = s.chars().take(room).collect();
        let at = self.at(text);
        text.insert_str(at, &s);
        self.set(text, at + s.len());
    }

    /// Removes the selection; whether there was one.
    pub(crate) fn delete_selection(&mut self, text: &mut String) -> bool {
        let Some(range) = self.selection(text) else {
            self.anchor = None;
            return false;
        };
        let start = range.start;
        text.replace_range(range, "");
        self.anchor = None;
        self.set(text, start);
        true
    }

    /// An editing key: `None` when `ks` isn't one (the form handles it), else whether it
    /// changed the text. `multiline` fields move between lines with Up and Down.
    pub(crate) fn key(
        &mut self,
        text: &mut String,
        ks: &Keystroke,
        multiline: bool,
    ) -> Option<bool> {
        let m = ks.modifiers;
        let mac = cfg!(target_os = "macos");
        // By word: Option on macOS, Ctrl elsewhere. By line: ⌘ on macOS.
        let word = if mac { m.alt } else { m.control };
        let line = mac && m.platform;
        let step = if line {
            Step::Line
        } else if word {
            Step::Word
        } else {
            Step::Char
        };
        let command = if mac { m.platform } else { m.control };
        match ks.key.as_str() {
            "left" | "right" => {
                let forward = ks.key == "right";
                let to = match self
                    .selection(text)
                    .filter(|_| !m.shift && step == Step::Char)
                {
                    // A plain arrow leaves a selection at that end of it.
                    Some(r) if forward => r.end,
                    Some(r) => r.start,
                    None => target(text, self.at(text), forward, step),
                };
                self.move_to(text, to, m.shift);
                Some(false)
            }
            "home" | "end" => {
                let to = target(text, self.at(text), ks.key == "end", Step::Line);
                self.move_to(text, to, m.shift);
                Some(false)
            }
            "up" | "down" if multiline => {
                let to = vertical(text, self.at(text), ks.key == "down");
                self.move_to(text, to, m.shift);
                Some(false)
            }
            "a" if command && !m.shift && !m.alt => {
                self.anchor = Some(0);
                self.at = None;
                Some(false)
            }
            "backspace" | "delete" => {
                if self.delete_selection(text) {
                    return Some(true);
                }
                let at = self.at(text);
                let to = target(text, at, ks.key == "delete", step);
                if to == at {
                    return Some(false);
                }
                let range = at.min(to)..at.max(to);
                let start = range.start;
                text.replace_range(range, "");
                self.set(text, start);
                Some(true)
            }
            _ => None,
        }
    }

    fn move_to(&mut self, text: &str, to: usize, extend: bool) {
        let from = self.at(text);
        self.anchor = extend.then(|| self.anchor.unwrap_or(from));
        self.set(text, to);
    }
}

impl Caret {
    /// What copy and cut take: the selection, or all of `text` with nothing selected.
    #[must_use]
    pub(crate) fn copied(&self, text: &str) -> String {
        self.selected(text).unwrap_or(text).to_owned()
    }

    /// Cut: removes the selection, or all of `text` with nothing selected.
    pub(crate) fn cut(&mut self, text: &mut String) {
        if !self.delete_selection(text) {
            text.clear();
            self.reset();
        }
    }
}

/// The key named `key` with no modifier, for tests of the forms.
#[cfg(test)]
pub(crate) fn plain(key: &str) -> Keystroke {
    Keystroke {
        key: key.into(),
        ..Keystroke::default()
    }
}

/// The Backspace key, for tests of the forms.
#[cfg(test)]
pub(crate) fn backspace() -> Keystroke {
    plain("backspace")
}

/// `at`, moved back onto a character boundary of `text`.
fn clamp(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Where a move of `step` from `at` ends.
fn target(text: &str, at: usize, forward: bool, step: Step) -> usize {
    match (step, forward) {
        (Step::Char, true) => text[at..].chars().next().map_or(at, |c| at + c.len_utf8()),
        (Step::Char, false) => text[..at]
            .chars()
            .next_back()
            .map_or(at, |c| at - c.len_utf8()),
        (Step::Line, true) => text[at..].find('\n').map_or(text.len(), |i| at + i),
        (Step::Line, false) => text[..at].rfind('\n').map_or(0, |i| i + 1),
        // Past the gap, then to the end of the word: what editors do.
        (Step::Word, true) => {
            let mut seen = false;
            for (i, c) in text[at..].char_indices() {
                if is_word(c) {
                    seen = true;
                } else if seen {
                    return at + i;
                }
            }
            text.len()
        }
        (Step::Word, false) => {
            let mut seen = false;
            for (i, c) in text[..at].char_indices().rev() {
                if is_word(c) {
                    seen = true;
                } else if seen {
                    return i + c.len_utf8();
                }
            }
            0
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The same column on the line above or below; the text's start or end from its first or last
/// line.
fn vertical(text: &str, at: usize, down: bool) -> usize {
    let start = target(text, at, false, Step::Line);
    let column = text[start..at].chars().count();
    let line = if down {
        match text[at..].find('\n') {
            Some(i) => at + i + 1,
            None => return text.len(),
        }
    } else {
        if start == 0 {
            return 0;
        }
        target(text, start - 1, false, Step::Line)
    };
    let end = target(text, line, true, Step::Line);
    text[line..end]
        .char_indices()
        .nth(column)
        .map_or(end, |(i, _)| line + i)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn key(s: &'static str) -> Keystroke {
        Keystroke::parse(s).unwrap()
    }

    /// `k` with the word key held: Option on macOS, Ctrl elsewhere.
    fn word(k: &'static str) -> Keystroke {
        let mut ks = key(k);
        if cfg!(target_os = "macos") {
            ks.modifiers.alt = true;
        } else {
            ks.modifiers.control = true;
        }
        ks
    }

    fn press(text: &mut String, caret: &mut Caret, keys: &[Keystroke]) {
        for k in keys {
            assert!(
                caret.key(text, k, true).is_some(),
                "{k:?} is an editing key"
            );
        }
    }

    #[test]
    fn typing_goes_in_at_the_caret() {
        let mut text = String::from("fix cart");
        let mut caret = Caret::default();
        press(
            &mut text,
            &mut caret,
            &[key("left"), key("left"), key("left"), key("left")],
        );
        caret.insert(&mut text, "the ", None);
        assert_eq!(text, "fix the cart");
        assert_eq!(caret.at(&text), 8);
        // A caret never moved stays at the end, whatever is appended.
        let mut end = Caret::default();
        text.push('!');
        assert_eq!(end.at(&text), text.len());
        end.insert(&mut text, "?", None);
        assert_eq!(text, "fix the cart!?");
    }

    #[test]
    fn a_limit_holds_wherever_the_caret_is() {
        let mut text = String::from("abcd");
        let mut caret = Caret::default();
        press(&mut text, &mut caret, &[key("home")]);
        caret.insert(&mut text, "xyz", Some(6));
        assert_eq!(text, "xyabcd");
    }

    #[test]
    fn backspace_and_delete_take_a_character_or_a_word() {
        let mut text = String::from("add csv export");
        let mut caret = Caret::default();
        press(&mut text, &mut caret, &[word("backspace")]);
        assert_eq!(text, "add csv ");
        press(&mut text, &mut caret, &[key("home"), key("delete")]);
        assert_eq!(text, "dd csv ");
        press(&mut text, &mut caret, &[word("delete")]);
        assert_eq!(text, " csv ");
        // Nothing to delete at the start: still an editing key, and nothing changes.
        assert_eq!(caret.key(&mut text, &key("backspace"), false), Some(false));
        // Whole characters, never half of one.
        let mut text = String::from("naïve é");
        let mut caret = Caret::default();
        press(
            &mut text,
            &mut caret,
            &[key("backspace"), key("backspace"), key("backspace")],
        );
        assert_eq!(text, "naïv");
    }

    #[test]
    fn shift_selects_and_typing_replaces_the_selection() {
        let mut text = String::from("fix the flaky test");
        let mut caret = Caret::default();
        let mut shift_word = word("left");
        shift_word.modifiers.shift = true;
        press(&mut text, &mut caret, &[shift_word.clone(), shift_word]);
        assert_eq!(caret.selected(&text), Some("flaky test"));
        caret.insert(&mut text, "cart", None);
        assert_eq!(text, "fix the cart");
        assert_eq!(caret.selection(&text), None);
        // Select all, then a plain arrow goes to that end of it.
        let all = key(if cfg!(target_os = "macos") {
            "cmd-a"
        } else {
            "ctrl-a"
        });
        press(&mut text, &mut caret, std::slice::from_ref(&all));
        assert_eq!(caret.selected(&text), Some("fix the cart"));
        press(&mut text, &mut caret, &[key("left")]);
        assert_eq!((caret.at(&text), caret.selection(&text)), (0, None));
        press(&mut text, &mut caret, &[all, key("backspace")]);
        assert_eq!(text, "");
    }

    #[test]
    fn up_and_down_keep_the_column() {
        let mut text = String::from("first line\nab\nthird line");
        let mut caret = Caret::default();
        caret.place(&text, 8, false);
        press(&mut text, &mut caret, &[key("down")]);
        assert_eq!(caret.at(&text), 13, "the short line's end");
        press(&mut text, &mut caret, &[key("down")]);
        assert_eq!(&text[..caret.at(&text)], "first line\nab\nth");
        press(&mut text, &mut caret, &[key("down")]);
        assert_eq!(caret.at(&text), text.len());
        press(&mut text, &mut caret, &[key("up"), key("up"), key("up")]);
        assert_eq!(caret.at(&text), 0);
        // A one-line field leaves Up and Down to its form.
        assert_eq!(caret.key(&mut text, &key("up"), false), None);
        assert_eq!(caret.key(&mut text, &key("tab"), true), None);
    }

    #[test]
    fn home_and_end_stay_on_the_line() {
        let mut text = String::from("one\ntwo three");
        let mut caret = Caret::default();
        press(&mut text, &mut caret, &[key("home")]);
        assert_eq!(caret.at(&text), 4);
        press(&mut text, &mut caret, &[word("right")]);
        assert_eq!(caret.at(&text), 7);
        press(&mut text, &mut caret, &[key("end")]);
        assert_eq!(caret.at(&text), text.len());
    }
}
