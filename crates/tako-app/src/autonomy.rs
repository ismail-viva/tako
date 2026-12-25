//! When Tako asks you, in words: the three levels of `automation.autonomy`, as New task, the
//! first run and Settings show them.

use serde_json::Value;

use crate::settings::model::{self, Scope};
use crate::store::Setup;

/// One level.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Level {
    /// What takod calls it.
    pub(crate) code: &'static str,
    /// Its name in a list.
    pub(crate) name: &'static str,
    /// Its name on a chip.
    pub(crate) chip: &'static str,
    /// What it means for one task, beside its name.
    pub(crate) line: &'static str,
    /// What it means for a project.
    pub(crate) about: &'static str,
    /// What happens to a task, its plan and its merge, and whether that waits for you.
    pub(crate) does: [(&'static str, &'static str, bool); 3],
    /// What comes after the task is written.
    next: &'static str,
}

/// Every level, from the least asking to the most.
pub(crate) const LEVELS: [Level; 3] = [
    Level {
        code: "when_stuck",
        name: "Only when stuck",
        chip: "Asks only when stuck",
        line: "merges by itself once your checks pass",
        about: "You hear when it’s done, or when agents can’t go on.",
        does: [
            ("Task", "Starts", false),
            ("Plan", "Goes on", false),
            ("Merge", "If checks pass", false),
        ],
        next: "Agents start by themselves, and it merges once your checks pass.",
    },
    Level {
        code: "before_merge",
        name: "Before merge",
        chip: "Asks before merge",
        line: "agents start right away, you approve the result",
        about: "Agents work alone, and you approve the result.",
        does: [
            ("Task", "Starts", false),
            ("Plan", "Goes on", false),
            ("Merge", "Asks you", true),
        ],
        next: "Agents start by themselves, and Tako asks you before it merges.",
    },
    Level {
        code: "every_step",
        name: "At every step",
        chip: "Asks at every step",
        line: "the task, the plan and the merge",
        about: "You approve the task, the plan and the merge.",
        does: [
            ("Task", "Asks you", true),
            ("Plan", "Asks you", true),
            ("Merge", "Asks you", true),
        ],
        next: "Tako asks you before agents start, before they build and before it merges.",
    },
];

/// The level takod calls `code`; Before merge, its default, for anything else.
#[must_use]
pub(crate) fn level(code: &str) -> &'static Level {
    LEVELS.iter().find(|l| l.code == code).unwrap_or(&LEVELS[1])
}

/// The level of the project `id`: its own, else the global one.
#[must_use]
pub(crate) fn of_project(setup: Option<&Setup>, id: &str) -> &'static Level {
    let (value, _) = setup.map_or((Value::Null, model::Source::Default), |s| {
        model::resolve(s, &model::AUTONOMY[0], &Scope::Project(id.to_owned()))
    });
    level(value.as_str().unwrap_or_default())
}

/// What happens once a task is started, in one or two sentences.
#[must_use]
pub(crate) fn what_next(ask_first: bool, level: &Level) -> String {
    let first = if ask_first {
        "The Analyst asks you about it in Needs you, then writes the task."
    } else {
        "The Writer turns this into a task."
    };
    format!("{first} {}", level.next)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_levels_are_takods() {
        let codes = LEVELS.map(|l| l.code);
        let model::Kind::Choice(choices) = model::AUTONOMY[0].kind else {
            panic!("not a choice");
        };
        assert_eq!(codes, choices);
        assert_eq!(level("nonsense").code, "before_merge");
        // A level's words say what it asks: more for each.
        let asks = LEVELS.map(|l| l.does.iter().filter(|(_, _, asks)| *asks).count());
        assert_eq!(asks, [0, 1, 3]);
    }

    #[test]
    fn a_projects_own_level_comes_before_the_global_one() {
        let row = |scope: &str, id: Option<&str>, value: &str| {
            json!({"scope": scope, "scope_id": id, "key": "automation.autonomy",
                   "value_json": format!("\"{value}\"")})
        };
        let setup = Setup {
            settings: vec![
                row("global", None, "when_stuck"),
                row("project", Some("p1"), "every_step"),
            ],
            ..Setup::default()
        };
        assert_eq!(of_project(Some(&setup), "p1").code, "every_step");
        assert_eq!(of_project(Some(&setup), "p2").code, "when_stuck");
        assert_eq!(of_project(None, "p1").code, "before_merge");
    }

    #[test]
    fn what_comes_next_changes_with_the_level() {
        assert!(what_next(false, &LEVELS[1]).ends_with("asks you before it merges."));
        assert!(what_next(false, &LEVELS[0]).contains("merges once your checks pass"));
        assert!(what_next(true, &LEVELS[2]).starts_with("The Analyst asks you"));
    }
}
