//! The ⌘K command palette: every registered command, then tasks, sessions and agents, narrowed
//! by a fuzzy search as you type.

use crate::components::icon::path;
use crate::shell::nav::Destination;
use crate::store::Finder;

use super::bindings::Keymap;
use super::registry::{COMMANDS, Command};

/// What a row does when picked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Run {
    /// Runs a registered command.
    Command(&'static Command),
    /// Opens a screen (tasks, sessions and agents open their list until their own views exist).
    Go(Destination),
    /// Opens a session's terminal pane (by session id and handle).
    Session(String, String),
}

/// One palette row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Item {
    /// The group heading.
    pub(crate) group: &'static str,
    /// What it says.
    pub(crate) label: String,
    /// The dim text beside it.
    pub(crate) hint: String,
    /// Its key hint, if bound.
    pub(crate) keys: Option<String>,
    /// Its icon path.
    pub(crate) icon: &'static str,
    /// What picking it does.
    pub(crate) run: Run,
}

/// The palette while open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PaletteState {
    /// What you typed.
    pub(crate) query: String,
    /// The highlighted row.
    pub(crate) selected: usize,
}

/// Every row, in order: commands (global ones and those of the screen's `context`), then
/// tasks, sessions and agents.
#[must_use]
pub(crate) fn items(map: &Keymap, finder: &Finder, context: Option<&str>) -> Vec<Item> {
    let mut out: Vec<Item> = COMMANDS
        .iter()
        .filter(|c| c.context == "global" || Some(c.context) == context)
        .map(|c| Item {
            group: c.group,
            label: c.title.to_owned(),
            hint: String::new(),
            keys: map.hint(&c.id()),
            icon: c.destination.map_or(path::COMMAND, Destination::icon),
            run: Run::Command(c),
        })
        .collect();
    for (group, found, d) in [
        ("Tasks", &finder.tasks, Destination::Tasks),
        ("Sessions", &finder.sessions, Destination::Sessions),
        ("Agents", &finder.agents, Destination::Agents),
    ] {
        out.extend(found.iter().map(|f| Item {
            group,
            label: f.label.clone(),
            hint: f.hint.clone(),
            keys: None,
            icon: d.icon(),
            run: if d == Destination::Sessions && !f.id.is_empty() {
                Run::Session(f.id.clone(), f.label.clone())
            } else {
                Run::Go(d)
            },
        }));
    }
    out
}

/// The rows matching `query`, best first; all rows for an empty query.
#[must_use]
pub(crate) fn filter(items: Vec<Item>, query: &str) -> Vec<Item> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return items;
    }
    let mut scored: Vec<(i64, usize, Item)> = items
        .into_iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let text = format!("{} {} {}", it.label, it.hint, it.group);
            fuzzy(&q, &text).map(|s| (s, i, it))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, it)| it).collect()
}

/// A fuzzy score for `query` (lower case) in `text`: every query character in order, more for
/// runs and for word starts; `None` when it doesn't match.
#[must_use]
pub(crate) fn fuzzy(query: &str, text: &str) -> Option<i64> {
    let text: Vec<char> = text.to_lowercase().chars().collect();
    let mut score = 0i64;
    let mut at = 0usize;
    let mut last: Option<usize> = None;
    for q in query.chars().filter(|c| !c.is_whitespace()) {
        let found = (at..text.len()).find(|&i| text[i] == q)?;
        score += 1;
        if last.is_some_and(|l| l + 1 == found) {
            score += 5;
        }
        if found == 0 || !text[found - 1].is_alphanumeric() {
            score += 8;
        }
        last = Some(found);
        at = found + 1;
    }
    // Earlier matches rank higher.
    Some(score * 100 - i64::try_from(last.unwrap_or(0)).unwrap_or(i64::MAX / 200))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Found;

    #[test]
    fn every_registered_command_has_a_palette_entry() {
        let map = Keymap::builtin("vim");
        let all = items(&map, &Finder::default(), None);
        for c in COMMANDS {
            let screen = items(&map, &Finder::default(), Some(c.context));
            assert!(
                screen
                    .iter()
                    .any(|i| i.run == Run::Command(c) && i.label == c.title),
                "{} has no palette entry",
                c.id()
            );
        }
        let palette = all
            .iter()
            .find(|i| i.label == "Open the command palette")
            .unwrap();
        assert_eq!(palette.keys, Some(map.show("cmd-k")));
    }

    #[test]
    fn fuzzy_search_ranks_word_starts_and_finds_tasks() {
        let finder = Finder {
            tasks: vec![Found {
                label: "SHOP-42 Add CSV export".into(),
                hint: "Awaiting approval".into(),
                ..Found::default()
            }],
            sessions: vec![Found {
                label: "orion@SHOP-42.fe".into(),
                hint: "Running".into(),
                ..Found::default()
            }],
            agents: vec![Found {
                label: "Nova".into(),
                hint: "Lead".into(),
                ..Found::default()
            }],
            ..Finder::default()
        };
        let all = items(&Keymap::builtin("vim"), &finder, None);
        let first = |q: &str| filter(all.clone(), q).first().map(|i| i.label.clone());
        assert_eq!(first("tasks").as_deref(), Some("Tasks"));
        assert_eq!(first("csv").as_deref(), Some("SHOP-42 Add CSV export"));
        assert_eq!(first("orion").as_deref(), Some("orion@SHOP-42.fe"));
        assert_eq!(first("nova").as_deref(), Some("Nova"));
        assert!(filter(all.clone(), "zzzz").is_empty());
        assert_eq!(filter(all.clone(), "").len(), all.len());
        assert!(fuzzy("sb", "sidebar") < fuzzy("sb", "show both"));
    }
}
