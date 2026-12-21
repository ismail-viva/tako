//! The leader: Space (or `keys.leader`) starts a key sequence, and the which-key panel shows
//! what each next key does. Sequences come from the keymap's `<leader>` rows.
//!
//! At its first level the panel is page-aware: it opens with the keys of the screen you're on,
//! then the leader's own keys grouped by what they do. Moving keys (`j`, `k`, arrows, Enter,
//! Tab) are left out, since every list has them.

use super::bindings::Keymap;
use super::registry::Command;

/// What a key does after the leader and the keys so far.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    /// Runs this command; the leader closes.
    Run(&'static Command),
    /// Starts a group; the panel shows what comes next.
    More,
    /// Nothing is bound there; the leader closes.
    Nothing,
}

/// One line of the which-key panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Hint {
    /// The next key.
    pub(crate) key: String,
    /// The command, or the group's name.
    pub(crate) label: String,
    /// It opens a group rather than running a command.
    pub(crate) group: bool,
}

/// One titled block of the which-key panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    /// The block's heading (the screen's name, `General`, `Go to`).
    pub(crate) title: String,
    /// Its lines; keys are already written for display.
    pub(crate) hints: Vec<Hint>,
}

/// Commands that only move the selection or focus; the panel leaves them out.
const MOVING_COMMANDS: &[&str] = &[
    "list.next",
    "list.prev",
    "board.column_prev",
    "board.column_next",
    "focus.next",
    "focus.prev",
];

/// Keys that move around in every list; the panel leaves them out, in table form or as the
/// status bar writes them.
const MOVING_KEYS: &[&str] = &[
    "j",
    "k",
    "h",
    "l",
    "up",
    "down",
    "left",
    "right",
    "enter",
    "tab",
    "shift-tab",
    "j k",
    "h l",
    "↑ ↓",
    "⏎",
    "⇥",
    "[ ]",
    "␣",
    "⌘K",
    "drag",
];

/// Whether a key or command only moves around, so the panel hides it.
#[must_use]
pub(crate) fn is_moving(keys: &str, command: Option<&str>) -> bool {
    MOVING_KEYS.contains(&keys) || command.is_some_and(|c| MOVING_COMMANDS.contains(&c))
}

/// What a group's first key means, for the panel.
pub(crate) fn group_name(key: &str) -> &'static str {
    match key {
        "g" => "Go to",
        "w" => "Panes",
        _ => "More",
    }
}

/// The step for `key` after `prefix` (the keys pressed since the leader).
#[must_use]
pub(crate) fn step(map: &Keymap, context: &str, prefix: &[String], key: &str) -> Step {
    let mut more = false;
    for (rest, command) in map.leader_bindings(context) {
        if rest.len() <= prefix.len()
            || rest[..prefix.len()] != *prefix
            || rest[prefix.len()] != key
        {
            continue;
        }
        if rest.len() == prefix.len() + 1 {
            return Step::Run(command);
        }
        more = true;
    }
    if more { Step::More } else { Step::Nothing }
}

/// The panel's lines after `prefix`, in binding order, one per next key.
#[must_use]
pub(crate) fn hints(map: &Keymap, context: &str, prefix: &[String]) -> Vec<Hint> {
    let mut out: Vec<Hint> = Vec::new();
    for (rest, command) in map.leader_bindings(context) {
        if rest.len() <= prefix.len() || rest[..prefix.len()] != *prefix {
            continue;
        }
        let key = rest[prefix.len()];
        if out.iter().any(|h| h.key == key) {
            continue;
        }
        let group = rest.len() > prefix.len() + 1;
        out.push(Hint {
            key: key.to_owned(),
            label: if group {
                group_name(key).to_owned()
            } else {
                command.title.to_owned()
            },
            group,
        });
    }
    out
}

/// The screen's own keys in `context`: one line per command, in table order, without the
/// moving keys. Keys are written for display.
#[must_use]
pub(crate) fn page_hints(map: &Keymap, context: &str) -> Vec<Hint> {
    let mut out: Vec<Hint> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (keys, command) in map.direct_bindings(context) {
        if is_moving(keys, Some(command.command)) {
            continue;
        }
        let id = command.id();
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        out.push(Hint {
            key: map.show(keys),
            label: command.title.to_owned(),
            group: false,
        });
    }
    out
}

/// The status bar's keys for a screen the keymap has no context for, without the moving ones
/// and without keys `known` already lists.
#[must_use]
pub(crate) fn extra_hints(listed: &[(&str, &str)], known: &[Hint], mac: bool) -> Vec<Hint> {
    listed
        .iter()
        .filter(|(keys, _)| !is_moving(keys, None))
        .map(|(keys, what)| {
            let key = if mac {
                (*keys).to_owned()
            } else {
                keys.replace('⌘', "⌃")
            };
            let mut label = (*what).to_owned();
            if let Some(first) = label.get(..1) {
                label = first.to_uppercase() + &label[1..];
            }
            Hint {
                key,
                label,
                group: false,
            }
        })
        .filter(|h| !known.iter().any(|k| k.key == h.key))
        .collect()
}

/// The leader's own keys at the first level, grouped: `General`, `Go to` (screens), then
/// `Panes`, each in binding order. Keys are written for display.
#[must_use]
pub(crate) fn leader_sections(map: &Keymap, context: &str) -> Vec<Section> {
    let mut general = Vec::new();
    let mut go = Vec::new();
    let mut panes = Vec::new();
    for h in hints(map, context, &[]) {
        let navigates = !h.group
            && map
                .leader_bindings(context)
                .any(|(rest, c)| rest == [h.key.as_str()] && c.command == "nav.go");
        // A group's own block already names it, so its line says what it holds.
        let label = match (h.group, h.key.as_str()) {
            (true, "g") => "More screens".to_owned(),
            (true, "w") => "Move between panes".to_owned(),
            _ => h.label.clone(),
        };
        let shown = Hint {
            key: map.show(&h.key),
            label,
            group: h.group,
        };
        match (h.group, h.key.as_str()) {
            (true, "g") => go.push(shown),
            (true, "w") => panes.push(shown),
            _ if navigates => go.push(shown),
            _ => general.push(shown),
        }
    }
    [("General", general), ("Go to", go), ("Panes", panes)]
        .into_iter()
        .filter(|(_, hints)| !hints.is_empty())
        .map(|(title, hints)| Section {
            title: title.to_owned(),
            hints,
        })
        .collect()
}

/// The panel's title.
#[must_use]
pub(crate) fn title(prefix: &[String]) -> String {
    match prefix.first() {
        None => "Leader".to_owned(),
        Some(k) => format!("Leader › {}", group_name(k)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequences_walk_groups_and_run_commands() {
        let map = Keymap::builtin("vim");
        let root = hints(&map, "global", &[]);
        assert!(
            root.iter()
                .any(|h| h.key == "g" && h.group && h.label == "Go to")
        );
        assert!(
            root.iter()
                .any(|h| h.key == "k" && h.label == "Open the command palette")
        );
        assert!(root.iter().any(|h| h.key == "n" && h.label == "New task"));

        assert_eq!(step(&map, "global", &[], "g"), Step::More);
        let g = vec!["g".to_owned()];
        assert_eq!(title(&g), "Leader › Go to");
        let go = hints(&map, "global", &g);
        assert!(go.iter().any(|h| h.key == "t" && h.label == "Tasks"));
        assert!(go.iter().any(|h| h.key == "w"));
        match step(&map, "global", &g, "t") {
            Step::Run(c) => assert_eq!(c.id(), "nav.go:tasks"),
            other => panic!("{other:?}"),
        }
        assert_eq!(step(&map, "global", &g, "q"), Step::Nothing);
    }

    #[test]
    fn page_keys_skip_moving_keys_and_leader_keys_are_grouped() {
        let map = Keymap::builtin("vim");
        let page = page_hints(&map, "task_list");
        let keys: Vec<&str> = page.iter().map(|h| h.key.as_str()).collect();
        assert!(keys.contains(&"v") && keys.contains(&"/"), "{keys:?}");
        for moving in ["j", "k", "h", "l", "⏎"] {
            assert!(!keys.contains(&moving), "{moving} in {keys:?}");
        }
        // One line per command: watch's `x` and `m` both toggle the view.
        let watch = page_hints(&map, "watch");
        let toggles = watch
            .iter()
            .filter(|h| h.key == "x" || h.key == "m")
            .count();
        assert_eq!(toggles, 1);

        let sections = leader_sections(&map, "global");
        let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["General", "Go to", "Panes"]);
        let general: Vec<&str> = sections[0].hints.iter().map(|h| h.key.as_str()).collect();
        assert!(
            general.contains(&"k") && general.contains(&"n"),
            "{general:?}"
        );
        let go: Vec<&str> = sections[1].hints.iter().map(|h| h.key.as_str()).collect();
        assert!(
            go.contains(&"g") && go.contains(&"i") && go.contains(&"e"),
            "{go:?}"
        );
        assert!(!general.contains(&"i"));

        // The mac preset has no leader rows, so no leader blocks.
        assert!(leader_sections(&Keymap::builtin("mac"), "global").is_empty());
    }

    #[test]
    fn status_bar_keys_fill_in_without_moving_keys_or_repeats() {
        let listed = [
            ("j k", "item"),
            ("a", "approve"),
            ("⏎", "open"),
            ("⌘K", "commands"),
            ("1–3", "tabs"),
        ];
        let known = vec![Hint {
            key: "a".into(),
            label: "Approve".into(),
            group: false,
        }];
        let extra = extra_hints(&listed, &known, false);
        assert_eq!(
            extra,
            vec![Hint {
                key: "1–3".into(),
                label: "Tabs".into(),
                group: false,
            }]
        );
        assert!(is_moving("enter", None));
        assert!(is_moving("x", Some("list.next")));
        assert!(!is_moving("x", Some("approval.deny")));
    }
}
