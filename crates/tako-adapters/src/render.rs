//! Commands, environment, interrupt keys and launch instructions.
//!
//! A command line (`launch_cmd`, `resume_cmd`) is split into words once, the way a shell would
//! split plain words and quotes, and nothing else: `;`, `|`, `$()`, globs and `~` stay text,
//! because the program runs from argv with no shell. `{placeholder}`s are filled in after the
//! split, so a value is always part of one argument, whatever it holds.

use std::collections::BTreeMap;

use crate::AdapterError;

/// Placeholders a command line may use.
pub const PLACEHOLDERS: &[&str] = &["resume_token", "model"];

/// Environment variables every session gets; see [`Env`].
pub mod var {
    /// The daemon's socket address.
    pub const SOCKET: &str = "TAKO_SOCKET";
    /// The session row's id.
    pub const SESSION_ID: &str = "TAKO_SESSION_ID";
    /// The sender name, e.g. `nova@SHOP-42.be`.
    pub const HANDLE: &str = "TAKO_HANDLE";
    /// The agent's code name.
    pub const AGENT: &str = "TAKO_AGENT";
    /// The task key; empty for project-level sessions.
    pub const TASK: &str = "TAKO_TASK";
    /// The workspace's short code; empty for project-level sessions.
    pub const WORKSPACE: &str = "TAKO_WORKSPACE";
    /// The session's worktree mode.
    pub const WORKTREE_MODE: &str = "TAKO_WORKTREE_MODE";
    /// The task's work mode code; empty for project-level sessions.
    pub const WORK_MODE: &str = "TAKO_WORK_MODE";
    /// Proves the caller; only its hash is stored.
    pub const TOKEN: &str = "TAKO_TOKEN";
    /// Every variable, so none leaks in from the daemon's own environment.
    pub const ALL: &[&str] = &[
        SOCKET,
        SESSION_ID,
        HANDLE,
        AGENT,
        TASK,
        WORKSPACE,
        WORKTREE_MODE,
        WORK_MODE,
        TOKEN,
    ];
}

/// Splits a command line into words. Single quotes keep everything; double quotes keep
/// everything but `\"` and `\\`; outside quotes a backslash keeps the next character.
///
/// # Errors
///
/// When a quote isn't closed, the line is empty, or it uses an unknown placeholder.
pub fn words(line: &str, field: &'static str) -> Result<Vec<String>, AdapterError> {
    let words = split(line, field)?;
    if words.is_empty() {
        return Err(AdapterError::EmptyCommand { field });
    }
    for word in &words {
        for name in placeholders(word) {
            if !PLACEHOLDERS.contains(&name) {
                return Err(AdapterError::UnknownPlaceholder {
                    field,
                    name: name.to_owned(),
                });
            }
        }
    }
    Ok(words)
}

fn split(line: &str, field: &'static str) -> Result<Vec<String>, AdapterError> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(AdapterError::UnclosedQuote { field }),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => word.push(c),
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => return Err(AdapterError::UnclosedQuote { field }),
                        },
                        Some(c) => word.push(c),
                        None => return Err(AdapterError::UnclosedQuote { field }),
                    }
                }
            }
            '\\' => {
                in_word = true;
                if let Some(c) = chars.next() {
                    word.push(c);
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// The `{name}`s in a word, where a name is lowercase letters and `_`.
fn placeholders(word: &str) -> impl Iterator<Item = &str> {
    word.match_indices('{').filter_map(|(at, _)| {
        let rest = &word[at + 1..];
        let end = rest.find('}')?;
        let name = &rest[..end];
        (!name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
            .then_some(name)
    })
}

/// Values for a command line's placeholders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Values {
    /// The CLI's own session id.
    pub resume_token: Option<String>,
    /// The agent's model.
    pub model: Option<String>,
}

/// The agent's own additions to the command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentArgs {
    /// `agent.model`: `--model <model>` unless the command has `{model}`.
    pub model: Option<String>,
    /// `agent.extra_args`: split like a command line, appended as they are.
    pub extra_args: Option<String>,
}

/// Fills in `words` (from [`words`]) and appends the agent's arguments.
///
/// # Errors
///
/// When a placeholder has no value, a value isn't safe ([`check_token`], [`check_model`]), or
/// `extra_args` doesn't split or uses a placeholder.
pub fn argv(
    words: &[String],
    field: &'static str,
    values: &Values,
    agent: &AgentArgs,
) -> Result<Vec<String>, AdapterError> {
    let model = agent.model.as_deref().or(values.model.as_deref());
    if let Some(token) = &values.resume_token {
        check_token(token)?;
    }
    if let Some(model) = model {
        check_model(model)?;
    }
    let mut uses_model = false;
    let mut out = Vec::with_capacity(words.len() + 2);
    for word in words {
        let mut filled = String::with_capacity(word.len());
        let mut rest = word.as_str();
        while let Some(open) = rest.find('{') {
            filled.push_str(&rest[..open]);
            let after = &rest[open..];
            let name = placeholders(after)
                .next()
                .filter(|n| after[1..].starts_with(n));
            match name {
                Some(name) => {
                    let value = match name {
                        "resume_token" => values.resume_token.as_deref(),
                        "model" => {
                            uses_model = true;
                            model
                        }
                        _ => None,
                    };
                    filled.push_str(value.ok_or_else(|| AdapterError::MissingValue {
                        field,
                        name: name.to_owned(),
                    })?);
                    rest = &after[name.len() + 2..];
                }
                None => {
                    filled.push('{');
                    rest = &after[1..];
                }
            }
        }
        filled.push_str(rest);
        out.push(filled);
    }
    if let (Some(model), false) = (model, uses_model) {
        out.push("--model".to_owned());
        out.push(model.to_owned());
    }
    if let Some(extra) = &agent.extra_args {
        let extra = split(extra, "extra_args")?;
        if let Some(name) = extra.iter().find_map(|w| placeholders(w).next()) {
            return Err(AdapterError::UnknownPlaceholder {
                field: "extra_args",
                name: name.to_owned(),
            });
        }
        out.extend(extra);
    }
    Ok(out)
}

/// A session id that is safe as one argument: not empty, no leading `-`, at most 128 of
/// `A-Z a-z 0-9 _ . : -`.
///
/// # Errors
///
/// [`AdapterError::UnsafeValue`] otherwise.
pub fn check_token(value: &str) -> Result<(), AdapterError> {
    check(value, "resume_token", |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
    })
}

/// A model name that is safe as one argument: as [`check_token`], plus `/` and `@` (e.g.
/// `anthropic/claude-sonnet-4`).
///
/// # Errors
///
/// [`AdapterError::UnsafeValue`] otherwise.
pub fn check_model(value: &str) -> Result<(), AdapterError> {
    check(value, "model", |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-' | b'/' | b'@')
    })
}

fn check(value: &str, name: &'static str, ok: impl Fn(u8) -> bool) -> Result<(), AdapterError> {
    if value.is_empty() || value.len() > 128 || value.starts_with('-') || !value.bytes().all(ok) {
        return Err(AdapterError::UnsafeValue {
            name,
            value: value.to_owned(),
        });
    }
    Ok(())
}

/// The session-independent `TAKO_*` variables; the daemon adds the socket, session id and
/// token.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Env {
    /// `TAKO_HANDLE`.
    pub handle: String,
    /// `TAKO_AGENT`.
    pub agent: String,
    /// `TAKO_TASK`.
    pub task: String,
    /// `TAKO_WORKSPACE`.
    pub workspace: String,
    /// `TAKO_WORKTREE_MODE`.
    pub worktree_mode: String,
    /// `TAKO_WORK_MODE`.
    pub work_mode: String,
}

impl Env {
    /// The variables, every one present (empty when there's no value).
    #[must_use]
    pub fn vars(&self) -> Vec<(&'static str, String)> {
        vec![
            (var::HANDLE, self.handle.clone()),
            (var::AGENT, self.agent.clone()),
            (var::TASK, self.task.clone()),
            (var::WORKSPACE, self.workspace.clone()),
            (var::WORKTREE_MODE, self.worktree_mode.clone()),
            (var::WORK_MODE, self.work_mode.clone()),
        ]
    }
}

/// Turns `interrupt_keys` (e.g. `Esc`, `Ctrl-C`, `Esc Esc`) into the bytes to type. Names are
/// separated by spaces or commas and are case-insensitive: Esc, Enter, Tab, Space, Backspace,
/// and Ctrl-A to Ctrl-Z (also `Ctrl+C`, `C-c`, `^C`).
///
/// # Errors
///
/// [`AdapterError::UnknownKey`] for any other name.
pub fn keys(line: &str) -> Result<Vec<u8>, AdapterError> {
    let mut out = Vec::new();
    for name in line.split([' ', ',']).filter(|n| !n.is_empty()) {
        let lower = name.to_ascii_lowercase();
        let byte = match lower.as_str() {
            "esc" | "escape" => 0x1b,
            "enter" | "return" => b'\r',
            "tab" => b'\t',
            "space" => b' ',
            "backspace" => 0x7f,
            _ => {
                let letter = ["ctrl-", "ctrl+", "c-", "^"]
                    .iter()
                    .find_map(|p| lower.strip_prefix(p))
                    .filter(|l| l.len() == 1)
                    .map(|l| l.as_bytes()[0])
                    .filter(u8::is_ascii_lowercase)
                    .ok_or_else(|| AdapterError::UnknownKey(name.to_owned()))?;
                letter - b'a' + 1
            }
        };
        out.push(byte);
    }
    Ok(out)
}

/// Builds a session's launch instructions: the work mode's instructions are rendered first
/// (they may use template variables too) and become `{{work_mode.instructions}}`, then the
/// launch template is rendered with every value.
///
/// # Errors
///
/// When either template uses an unknown variable or one with no value.
pub fn instructions(
    template: &str,
    work_mode_instructions: &str,
    values: &BTreeMap<&str, String>,
) -> Result<String, AdapterError> {
    let mut values = values.clone();
    let mode = tako_config::template::render(work_mode_instructions, &values)?;
    values.insert("work_mode.instructions", mode);
    Ok(tako_config::template::render(template, &values)?)
}
