//! Tako agent CLI adapters: one model for claude, codex, gemini, opencode, omp and pi.
//!
//! An [`Adapter`] is a `cli_adapter` row made ready to use: its commands render into argv with
//! no shell ([`render`]), its patterns watch the terminal ([`detect`]), and its resume strategy
//! decides how a stopped session comes back ([`resume`]). [`transcript`] turns its transcript into Watch mode's entries.

pub mod detect;
pub mod render;
pub mod resume;
pub mod transcript;

use tako_core::status::{ResumeStrategy, TranscriptFormat};
use tako_db::repo::cli_adapter::CliAdapter;

pub use detect::{Detection, Detector};
pub use render::{AgentArgs, Env, Values};
pub use resume::Which;

/// The keys that answer a permission prompt of the CLI `code`, allowing or denying it, as
/// you would type them (step 4.5). Claude's prompt is a numbered menu (1 is yes, 3 is no); the
/// others take y or n. Only claude's menu was checked against the real CLI's screen.
#[must_use]
pub fn permission_reply(code: &str, allow: bool) -> &'static str {
    match (code, allow) {
        ("claude", true) => "1\r",
        ("claude", false) => "3\r",
        (_, true) => "y\r",
        (_, false) => "n\r",
    }
}

/// Why an adapter can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AdapterError {
    /// A command line has an unclosed quote.
    #[error("{field}: unclosed quote")]
    UnclosedQuote {
        /// The column, e.g. `launch_cmd`.
        field: &'static str,
    },
    /// A command line is empty.
    #[error("{field} is empty")]
    EmptyCommand {
        /// The column.
        field: &'static str,
    },
    /// A command line uses a `{placeholder}` Tako doesn't know.
    #[error("{field}: unknown placeholder {{{name}}}")]
    UnknownPlaceholder {
        /// The column.
        field: &'static str,
        /// The placeholder's name.
        name: String,
    },
    /// A command line needs a value that isn't there.
    #[error("{field}: no value for {{{name}}}")]
    MissingValue {
        /// The column.
        field: &'static str,
        /// The placeholder's name.
        name: String,
    },
    /// A value would change the command's meaning (it starts with `-`, or holds characters a
    /// session id never has).
    #[error("{name}: refused value {value:?}")]
    UnsafeValue {
        /// The placeholder's name.
        name: &'static str,
        /// The value.
        value: String,
    },
    /// A pattern doesn't compile.
    #[error("{field}: bad pattern: {source}")]
    Pattern {
        /// The column.
        field: &'static str,
        /// Why.
        #[source]
        source: Box<regex::Error>,
    },
    /// The capture strategy has no pattern with a group to read the session id from.
    #[error("resume_pattern must have one capture group for the capture strategy")]
    NoCaptureGroup,
    /// `interrupt_keys` names a key Tako doesn't know.
    #[error("interrupt_keys: unknown key {0:?}")]
    UnknownKey(String),
    /// A prompt template didn't render.
    #[error(transparent)]
    Template(#[from] tako_config::ConfigError),
}

/// A `cli_adapter` row, checked and compiled.
#[derive(Debug)]
pub struct Adapter {
    /// The adapter's code, e.g. `claude`.
    pub code: String,
    launch_cmd: Vec<String>,
    resume_cmd: Option<Vec<String>>,
    /// How a stopped session resumes.
    pub strategy: ResumeStrategy,
    /// Watches the terminal for idle, permission and clear, and reads the session id.
    pub detector: Detector,
    /// Bytes that interrupt the agent; empty when the adapter has none.
    pub interrupt: Vec<u8>,
    /// The transcript's format.
    pub transcript_format: TranscriptFormat,
    /// Where the transcript is ([`transcript::locate`]); none for pty_only.
    pub transcript_locator: Option<String>,
}

impl Adapter {
    /// Checks and compiles a row: both commands split and use only known placeholders, every
    /// pattern compiles, and the interrupt keys are known.
    ///
    /// # Errors
    ///
    /// As [`AdapterError`].
    pub fn new(row: &CliAdapter) -> Result<Self, AdapterError> {
        let launch_cmd = render::words(&row.launch_cmd, "launch_cmd")?;
        let resume_cmd = row
            .resume_cmd
            .as_deref()
            .map(|c| render::words(c, "resume_cmd"))
            .transpose()?;
        Ok(Self {
            code: row.code.clone(),
            launch_cmd,
            resume_cmd,
            strategy: row.resume_strategy,
            detector: Detector::new(row)?,
            interrupt: row
                .interrupt_keys
                .as_deref()
                .map(render::keys)
                .transpose()?
                .unwrap_or_default(),
            transcript_format: row.transcript_format,
            transcript_locator: row.transcript_locator.clone(),
        })
    }
}

#[cfg(test)]
mod tests;
