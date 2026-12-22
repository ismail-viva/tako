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
        "task.brief" => "The whole task: description, goals, criteria and definition of done",
        "task.changes" => "What the task changed so far",
        "task.checks" => "The task's checks and their results",
        "task.definition_of_done" => "The task's definition of done",
        "task.description" => "The task's description",
        "task.goal" => "The task's goal",
        "task.key" => "The task key, e.g. TAK-12",
        "task.pinned_notes" => "Notes pinned on the task",
        "task.risks" => "Risks found during intake",
        "task.status" => "The task's status",
        "task.title" => "The task's title",
        "workspace.name" => "The workspace's name",
        "workspace.path" => "The workspace's path on disk",
        _ => return None,
    })
}

/// A sample value for a template variable, used by the template editor's preview; empty for a
/// name Tako doesn't know.
#[must_use]
pub fn sample(name: &str) -> &'static str {
    match name {
        "agent.instructions" => "Keep diffs small.",
        "agent.name" => "Nova",
        "agent.role" => "developer",
        "approval.question" => "Merge SHOP-42 into main?",
        "message.from" => "orion@SHOP-42.be",
        "message.priority" => "normal",
        "project.name" => "Shop",
        "project.workspaces" => "Backend (~/code/shop-api)\nFrontend (~/code/shop-web)",
        "session.handle" => "nova@SHOP-42.be",
        "session.unread_messages" => "orion: the export test is green",
        "task.acceptance_criteria" => "- CSV has one row per order\n- Totals match the report",
        "task.brief" => {
            "SHOP-42: Add CSV export\nType: Feature. Priority: normal.\n\nGoals:\nAdd CSV export \
             to the reports page"
        }
        "task.changes" => "Added the export endpoint and its tests",
        "task.checks" => "test: passed\nreview: pending",
        "task.definition_of_done" => "- Tests added and passing",
        "task.description" => "Accountants copy the report by hand today.",
        "task.goal" => "Add CSV export to the reports page",
        "task.key" => "SHOP-42",
        "task.pinned_notes" => "Use the existing money formatter",
        "task.risks" => "Large reports may time out",
        "task.status" => "in_progress",
        "task.title" => "Add CSV export",
        "workspace.name" => "Backend",
        "workspace.path" => "~/code/shop-api",
        _ => "",
    }
}

/// The template editor's preview: `body` rendered with every variable's [`sample`], and the
/// variables it uses, in order of first use.
///
/// # Errors
///
/// As [`check`].
pub fn preview(body: &str) -> Result<(String, Vec<&str>), ConfigError> {
    let used = check(body)?;
    let values: BTreeMap<&str, String> = VARIABLES
        .iter()
        .map(|v| (*v, sample(v).to_owned()))
        .collect();
    Ok((render(body, &values)?, used))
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

/// Variables Tako no longer has, with the text they stood for: the built-in Standard work mode's
/// (migration 0015 rewrote stored templates the same way).
const RETIRED: &[(&str, &str)] = &[
    (
        "work_mode.instructions",
        "Work in small, tested steps. Commit when a work item is done and message the lead when \
         you finish or get stuck.",
    ),
    ("work_mode.name", "Standard"),
];

/// `body` with every retired variable replaced by the text it stood for, for templates from an
/// older config file.
#[must_use]
pub fn without_retired(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(open) = rest.find("{{") {
        let (before, after) = rest.split_at(open);
        out.push_str(before);
        let Some(close) = after.find("}}") else {
            rest = after;
            break;
        };
        let (var, tail) = after.split_at(close + 2);
        let name = var[2..close].trim();
        out.push_str(
            RETIRED
                .iter()
                .find(|(retired, _)| *retired == name)
                .map_or(var, |(_, text)| text),
        );
        rest = tail;
    }
    out.push_str(rest);
    out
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
