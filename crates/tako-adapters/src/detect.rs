//! Reads the terminal the way a person would: is the agent idle, asking for permission, or did
//! it clear its conversation? And what is its own session id?
//!
//! The detector only reads the visible screen; the daemon decides when to look (once output
//! settles) and what a [`Detection`] means for the session's status.

use regex::{Regex, RegexBuilder};
use tako_core::status::ResumeStrategy;
use tako_db::repo::cli_adapter::CliAdapter;

use crate::AdapterError;
use crate::render::check_token;

/// Compiled patterns stay under this size, so a pattern can't eat memory.
const PATTERN_LIMIT: usize = 1 << 20;
/// The idle prompt is looked for in this many last non-blank lines: the prompt sits at the
/// bottom, and an old one higher up says nothing about now.
const IDLE_TAIL: usize = 8;
/// The longest prompt line kept for an approval's title.
const PROMPT_CHARS: usize = 160;

/// What the screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detection {
    /// The conversation was cleared (`clear_pattern`): this session closes, the next opens.
    Clear,
    /// A new permission prompt (`permission_pattern`); `prompt` is the line it matched.
    Permission {
        /// The matched line, trimmed.
        prompt: String,
    },
    /// The idle prompt is at the bottom (`idle_pattern`).
    Idle,
}

/// What earlier looks saw, so a prompt still on screen isn't reported twice.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    clears: usize,
    permissions: usize,
}

/// An adapter's patterns.
#[derive(Debug)]
pub struct Detector {
    idle: Regex,
    permission: Option<Regex>,
    clear: Option<Regex>,
    resume: Option<Regex>,
}

fn compile(pattern: &str, field: &'static str) -> Result<Regex, AdapterError> {
    RegexBuilder::new(pattern)
        .size_limit(PATTERN_LIMIT)
        .dfa_size_limit(PATTERN_LIMIT)
        .build()
        .map_err(|e| AdapterError::Pattern {
            field,
            source: Box::new(e),
        })
}

impl Detector {
    /// Compiles a row's patterns. The capture strategy needs a `resume_pattern` with a group.
    ///
    /// # Errors
    ///
    /// When a pattern doesn't compile or the capture pattern has no group.
    pub fn new(row: &CliAdapter) -> Result<Self, AdapterError> {
        let opt = |p: &Option<String>, field| p.as_deref().map(|p| compile(p, field)).transpose();
        let resume = opt(&row.resume_pattern, "resume_pattern")?;
        if row.resume_strategy == ResumeStrategy::Capture
            && resume.as_ref().is_none_or(|r| r.captures_len() < 2)
        {
            return Err(AdapterError::NoCaptureGroup);
        }
        Ok(Self {
            idle: compile(&row.idle_pattern, "idle_pattern")?,
            permission: opt(&row.permission_pattern, "permission_pattern")?,
            clear: opt(&row.clear_pattern, "clear_pattern")?,
            resume,
        })
    }

    /// Looks at the visible screen. A clear or permission prompt counts only when there are
    /// more of them on screen than last time; idle needs the prompt in the last lines.
    pub fn look(&self, lines: &[String], seen: &mut Seen) -> Option<Detection> {
        let text = lines.join("\n");
        let clears = self
            .clear
            .as_ref()
            .map_or(0, |r| r.find_iter(&text).count());
        let new_clear = clears > seen.clears;
        seen.clears = clears;
        let mut prompt = None;
        let permissions = self.permission.as_ref().map_or(0, |r| {
            let mut n = 0;
            for m in r.find_iter(&text) {
                n += 1;
                prompt = Some(line_at(&text, m.start()));
            }
            n
        });
        let new_permission = permissions > seen.permissions;
        seen.permissions = permissions;
        if new_clear {
            return Some(Detection::Clear);
        }
        if let (true, Some(prompt)) = (new_permission, prompt) {
            return Some(Detection::Permission { prompt });
        }
        let tail: Vec<&str> = lines
            .iter()
            .map(|l| l.trim_end())
            .filter(|l| !l.trim().is_empty())
            .collect();
        let tail = tail[tail.len().saturating_sub(IDLE_TAIL)..].join("\n");
        self.idle.is_match(&tail).then_some(Detection::Idle)
    }

    /// The last line where the idle prompt shows: the cut point for CLIs with no transcript.
    #[must_use]
    pub fn prompt_at(&self, lines: &[String]) -> Option<usize> {
        lines
            .iter()
            .rposition(|l| self.idle.is_match(&format!("{}\n", l.trim_end())))
    }

    /// Whether pasted text still sits in the CLI's input box: at or below the last idle prompt
    /// the screen shows `tail`, the paste's last line, or the placeholder CLIs fold a long
    /// paste into, and under it only what stood under the prompt `before` the paste. Anything
    /// more there is the CLI's answer, maybe a question an Enter would say yes to.
    #[must_use]
    pub fn holds(&self, before: &[String], lines: &[String], tail: &str) -> bool {
        let (Some(was), Some(row)) = (self.prompt_at(before), self.prompt_at(lines)) else {
            return false;
        };
        // The end of the line is enough, and all that a narrow box may show.
        let end: String = {
            let chars: Vec<char> = tail.trim().chars().collect();
            chars[chars.len().saturating_sub(20)..].iter().collect()
        };
        let end = end.trim();
        let Some(at) = lines[row..]
            .iter()
            .rposition(|l| l.contains("[Pasted ") || (!end.is_empty() && l.contains(end)))
        else {
            return false;
        };
        let (had, has) = (filled(&before[was + 1..]), filled(&lines[row + at + 1..]));
        has.len() <= had.len() && has.first().is_none_or(|l| had.first() == Some(l))
    }

    /// The CLI's own session id, from the last `resume_pattern` match on screen, if it is a
    /// safe value. `None` when the adapter has no resume pattern.
    #[must_use]
    pub fn capture(&self, lines: &[String]) -> Option<String> {
        let text = lines.join("\n");
        let id = self
            .resume
            .as_ref()?
            .captures_iter(&text)
            .last()?
            .get(1)?
            .as_str()
            .to_owned();
        check_token(&id).is_ok().then_some(id)
    }
}

/// The lines with something on them, trimmed.
fn filled(lines: &[String]) -> Vec<&str> {
    lines
        .iter()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect()
}

/// The line holding byte `at`, trimmed and cut to [`PROMPT_CHARS`].
fn line_at(text: &str, at: usize) -> String {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    text[start..end].trim().chars().take(PROMPT_CHARS).collect()
}
