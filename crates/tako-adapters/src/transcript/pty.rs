//! pty_only: CLIs with no transcript file. Each time the CLI goes idle, [`Cutter::cut`] takes
//! the terminal's text (scrollback and screen) and keeps what is new since the last cut as one
//! assistant_text entry, leaving out the prompt area at the bottom.
//!
//! "New" is found by an anchor: the last lines of the previous cut, looked for in the new text.
//! When the anchor scrolled away or the CLI redrew the screen, the whole text is taken, unless
//! it is the same as the previous cut. This is best effort: the CLI's own transcript, where it
//! has one, is the record.

use tako_core::status::TranscriptKind;

use super::Entry;

/// Lines of the previous cut looked for in the new text.
const ANCHOR: usize = 6;

/// Cuts a terminal's new text into entries.
#[derive(Debug, Default, Clone)]
pub struct Cutter {
    anchor: Vec<String>,
    last: Vec<String>,
}

impl Cutter {
    /// A cutter that starts from nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// What is new in `lines` (the terminal's text, oldest first) since the last cut. Lines from
    /// `prompt_at` on are the CLI's prompt and left out (see [`crate::Detector::prompt_at`]).
    pub fn cut(&mut self, lines: &[String], prompt_at: Option<usize>) -> Option<Entry> {
        let end = prompt_at.unwrap_or(lines.len()).min(lines.len());
        let mut text: Vec<String> = lines[..end]
            .iter()
            .map(|l| l.trim_end().to_owned())
            .collect();
        while text.last().is_some_and(String::is_empty) {
            text.pop();
        }
        let start = self.find_anchor(&text);
        let new: Vec<String> = text[start..].to_vec();
        self.anchor = text[text.len().saturating_sub(ANCHOR)..].to_vec();
        let skip = new.iter().take_while(|l| l.is_empty()).count();
        let new = new[skip..].to_vec();
        if new.is_empty() || new == self.last {
            return None;
        }
        self.last.clone_from(&new);
        Some(Entry::text(
            None,
            TranscriptKind::AssistantText,
            &new.join("\n"),
        ))
    }

    /// Where the new text starts: after the last place the anchor matches, else 0.
    fn find_anchor(&self, text: &[String]) -> usize {
        let n = self.anchor.len();
        if n == 0 || text.len() < n {
            return 0;
        }
        (0..=text.len() - n)
            .rev()
            .find(|&i| text[i..i + n] == self.anchor[..])
            .map_or(0, |i| i + n)
    }
}
