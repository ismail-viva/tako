//! `cli_adapter`: how to launch, resume and read one agent CLI.

use tako_core::ids::CliAdapterId;
use tako_core::status::{ResumeStrategy, TranscriptFormat};

use super::table_row;

table_row! {
    /// One agent CLI (Claude Code, Codex, Gemini, ...).
    CliAdapter = "cli_adapter", id CliAdapterId {
        /// Unique code, e.g. `claude`.
        code: String,
        /// Display name.
        name: String,
        /// Command line that starts a fresh session.
        launch_cmd: String,
        /// Command line that resumes a session.
        resume_cmd: Option<String>,
        /// How the CLI's own session id is found.
        resume_strategy: ResumeStrategy,
        /// Regex that captures the session id; required for `capture`.
        resume_pattern: Option<String>,
        /// Regex that matches the idle prompt.
        idle_pattern: String,
        /// Regex that matches a permission prompt.
        permission_pattern: Option<String>,
        /// Regex that matches a cleared screen.
        clear_pattern: Option<String>,
        /// Keys that interrupt the agent.
        interrupt_keys: Option<String>,
        /// Where the CLI writes its transcript.
        transcript_locator: Option<String>,
        /// The transcript's format.
        transcript_format: TranscriptFormat,
    }
}
