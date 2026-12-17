//! Tako configuration: the settings schema, setting lookup, prompt templates and TOML import and
//! export.
//!
//! - [`schema`]: every setting key, declared once, with its type, default, help and scopes.
//! - [`agent`]: the rules every agent row follows (permissions, reporting lines, retirement).
//! - [`lookup`]: a setting's value for an agent, workspace and project (agent, workspace,
//!   project, global, then the default).
//! - [`template`]: template variables and the renderer.
//! - [`work_mode`]: the rules every work mode row follows.
//! - [`toml_io`]: export and import of keybindings, themes, templates, settings (policy), work
//!   modes, CLI adapters and agents, checked before anything is written.

pub mod agent;
pub mod lookup;
pub mod schema;
pub mod template;
pub mod toml_io;
pub mod work_mode;

use tako_db::DbError;

/// Why a config value, template or import was refused. Every message names where the problem
/// is.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// A value doesn't fit its key or field.
    #[error("{at} {problem}")]
    Invalid {
        /// The key or field, e.g. `automation.max_retries` or `agent nova: role`.
        at: String,
        /// What is wrong, as the rest of the sentence.
        problem: String,
    },
    /// A template names a variable Tako doesn't know.
    #[error("unknown template variable {{{{{name}}}}} at byte {offset}")]
    UnknownVariable {
        /// The variable as written.
        name: String,
        /// Where it starts in the body.
        offset: usize,
    },
    /// A template opens `{{` and never closes it.
    #[error("unclosed {{{{ at byte {offset}")]
    Unclosed {
        /// Where the `{{` is.
        offset: usize,
    },
    /// A known variable had no value when rendering.
    #[error("no value for template variable {{{{{name}}}}}")]
    MissingValue {
        /// The variable.
        name: String,
    },
    /// The TOML text doesn't parse.
    #[error("config file is not valid TOML: {0}")]
    Toml(String),
    /// The database refused a read or write.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<rusqlite::Error> for ConfigError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Db(DbError::from(e))
    }
}
