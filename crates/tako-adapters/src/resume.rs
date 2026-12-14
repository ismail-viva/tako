//! Which command a session runs, by the adapter's resume strategy.
//!
//! - `flag`: Tako picks the CLI's session id ([`flag_token`]) and passes it at launch; resuming
//!   passes it again to `resume_cmd`.
//! - `capture`: the CLI picks it; the daemon reads it from the screen with `resume_pattern`
//!   ([`crate::Detector::capture`]) and passes it to `resume_cmd`.
//! - `none`: the CLI can't resume; a stopped session starts fresh with `launch_cmd`, and step 3.5
//!   pastes a recap.

use tako_core::status::ResumeStrategy;

use crate::render::{self, AgentArgs, Values};
use crate::{Adapter, AdapterError};

/// The command a session runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    /// `launch_cmd`: a fresh conversation.
    Launch,
    /// `resume_cmd` with the session's `resume_token`: the same conversation.
    Resume,
}

/// A rendered command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// Which command it is.
    pub which: Which,
    /// Program and arguments, for a spawn with no shell.
    pub argv: Vec<String>,
    /// A resume that can't continue the CLI's conversation: the session needs a recap.
    pub needs_recap: bool,
}

impl Adapter {
    /// The command for a session. `resume_token` is the session's stored token (for `flag`, the
    /// one Tako picked when the session was created); `resuming` is a relaunch of a session
    /// that ran before.
    ///
    /// # Errors
    ///
    /// When the command needs a value that's missing or unsafe.
    pub fn command(
        &self,
        resume_token: Option<&str>,
        resuming: bool,
        agent: &AgentArgs,
    ) -> Result<Command, AdapterError> {
        let values = Values {
            resume_token: resume_token.map(str::to_owned),
            model: None,
        };
        let resume = match (&self.resume_cmd, resume_token) {
            (Some(cmd), Some(_)) if resuming && self.strategy != ResumeStrategy::None => Some(cmd),
            _ => None,
        };
        Ok(match resume {
            Some(cmd) => Command {
                which: Which::Resume,
                argv: render::argv(cmd, "resume_cmd", &values, agent)?,
                needs_recap: false,
            },
            None => Command {
                which: Which::Launch,
                argv: render::argv(&self.launch_cmd, "launch_cmd", &values, agent)?,
                needs_recap: resuming,
            },
        })
    }

    /// Whether Tako picks the CLI's session id when the session is created.
    #[must_use]
    pub fn picks_token(&self) -> bool {
        self.strategy == ResumeStrategy::Flag
    }
}

/// A fresh session id for the `flag` strategy: a version 4 UUID from 16 random bytes (Claude
/// Code's `--session-id` takes only a UUID).
#[must_use]
pub fn flag_token(mut bytes: [u8; 16]) -> String {
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}
