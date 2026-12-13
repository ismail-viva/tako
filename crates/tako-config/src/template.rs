//! Prompt template variables and the renderer. Templates write variables as `{{name}}`
//! (spaces inside the braces are allowed); an unknown name is an error, never left as text.

use std::collections::BTreeMap;

pub use tako_db::seed::TEMPLATE_VARIABLES as VARIABLES;

use crate::ConfigError;

/// Help text for a template variable, shown in the template editor; `None` if Tako doesn't know
/// it.
#[must_use]
pub fn help(name: &str) -> Option<&'static str> {
    Some(match name {
        "agent.instructions" => "The agent's own instructions",
        "agent.name" => "The agent's display name",
        "agent.role" => "The agent's role, e.g. developer",
        "approval.question" => "What the approval asks",
        "message.from" => "Who sent the message",
        "message.priority" => "The message's priority",
        "project.name" => "The project's name",
        "project.workspaces" => "The project's workspaces and their paths",
        "session.handle" => "The session's handle, e.g. nova@TAK-12/api",
        "session.unread_messages" => "Messages waiting for the session",
        "task.acceptance_criteria" => "The task's acceptance criteria",
        "task.changes" => "What the task changed so far",
        "task.checks" => "The task's checks and their results",
        "task.goal" => "The task's goal",
        "task.key" => "The task key, e.g. TAK-12",
        "task.pinned_notes" => "Notes pinned on the task",
        "task.risks" => "Risks found during intake",
        "task.status" => "The task's status",
        "task.title" => "The task's title",
        "work_mode.instructions" => "The work mode's instructions",
        "work_mode.name" => "The work mode's name",
        "workspace.name" => "The workspace's name",
        "workspace.path" => "The workspace's path on disk",
        _ => return None,
    })
}

/// One piece of a parsed template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece<'a> {
    Text(&'a str),
    Var(&'a str),
}

fn parse(body: &str) -> Result<Vec<Piece<'_>>, ConfigError> {
    let mut pieces = Vec::new();
    let mut rest = body;
    let mut offset = 0;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            pieces.push(Piece::Text(&rest[..open]));
        }
        let after = &rest[open + 2..];
        let close = after.find("}}").ok_or(ConfigError::Unclosed {
            offset: offset + open,
        })?;
        let name = after[..close].trim();
        if !VARIABLES.contains(&name) {
            return Err(ConfigError::UnknownVariable {
                name: name.to_owned(),
                offset: offset + open,
            });
        }
        pieces.push(Piece::Var(name));
        let used = open + 2 + close + 2;
        rest = &rest[used..];
        offset += used;
    }
    if !rest.is_empty() {
        pieces.push(Piece::Text(rest));
    }
    Ok(pieces)
}

/// Checks a template body and returns the variables it uses, in order of first use.
///
/// # Errors
///
/// [`ConfigError::UnknownVariable`] or [`ConfigError::Unclosed`].
pub fn check(body: &str) -> Result<Vec<&str>, ConfigError> {
    let mut used = Vec::new();
    for piece in parse(body)? {
        if let Piece::Var(name) = piece
            && !used.contains(&name)
        {
            used.push(name);
        }
    }
    Ok(used)
}

/// Renders `body` with `values`. Every variable the body uses needs a value (an empty string is
/// fine); values for variables it doesn't use are ignored.
///
/// # Errors
///
/// As [`check`], or [`ConfigError::MissingValue`].
pub fn render(body: &str, values: &BTreeMap<&str, String>) -> Result<String, ConfigError> {
    let mut out = String::with_capacity(body.len());
    for piece in parse(body)? {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Var(name) => {
                out.push_str(values.get(name).ok_or_else(|| ConfigError::MissingValue {
                    name: name.to_owned(),
                })?)
            }
        }
    }
    Ok(out)
}
