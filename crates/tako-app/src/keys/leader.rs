//! The leader: Space (or `keys.leader`) starts a key sequence, and the which-key panel shows
//! what each next key does. Sequences come from the keymap's `<leader>` rows.
//!
//! At its first level the panel is page-aware: it opens with the keys of the screen you're on,
//! then the leader's own keys grouped by what they do, the most used first. Moving keys (`j`, `k`, arrows, Enter,
//! Tab) are left out, since every list has them.

use super::bindings::{Keymap, platform_keys};
use super::palette::command_icon;
use super::registry::Command;
use crate::components::icon::{Glyph, path};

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
    /// What it does, as an icon.
    pub(crate) icon: Glyph,
    /// The keystrokes a click on the line sends; empty when it stands for several keys (`1–3`).
    pub(crate) press: String,
}

/// One titled block of the which-key panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    /// The block's heading (the screen's name, `Everywhere`, `Go to`).
    pub(crate) title: String,
    /// The heading's icon.
    pub(crate) icon: Glyph,
    /// Its lines; keys are already written for display.
    pub(crate) hints: Vec<Hint>,
}

/// A line's height in the panel, in pixels.
pub(crate) const LINE: f32 = 28.0;
/// A block's heading, a block's padding, and the space between blocks (and around them all).
pub(crate) const HEADING: f32 = 24.0;
pub(crate) const BLOCK_PAD: f32 = 4.0;
pub(crate) const BLOCK_GAP: f32 = 8.0;
/// The panel's top line, with its rule.
pub(crate) const TOP: f32 = 41.0;
/// A column's width when there's room, and the narrowest that still reads.
pub(crate) const COLUMN: f32 = 330.0;
const NARROW_COLUMN: f32 = 250.0;

/// How the panel fits the room it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fit {
    /// Columns of lines.
    pub(crate) columns: usize,
    /// The blocks are taller than the room, so they scroll.
    pub(crate) scrolls: bool,
}

/// Fits blocks of `lines` lines into `width` by `height`: two columns, one when it's narrow,
/// more when two are too tall and it's wide enough. `headed` blocks have a heading.
#[must_use]
pub(crate) fn fit(lines: &[usize], headed: bool, width: f32, height: f32) -> Fit {
    let longest = lines.iter().copied().max().unwrap_or(1).max(1);
    let widest = (2..=longest)
        .take_while(|&c| c as f32 * NARROW_COLUMN <= width)
        .last()
        .unwrap_or(if width < 2.0 * NARROW_COLUMN { 1 } else { 2 });
    let heading = if headed { HEADING } else { 0.0 };
    let tall = |columns: usize| {
        let blocks: f32 = lines
            .iter()
            .map(|n| 2.0 * BLOCK_PAD + heading + n.div_ceil(columns) as f32 * LINE)
            .sum();
        // 2: the panel's border.
        2.0 + TOP + blocks + (lines.len() + 1) as f32 * BLOCK_GAP
    };
    let columns = (widest.min(2)..=widest)
        .find(|&c| tall(c) <= height)
        .unwrap_or(widest);
    Fit {
        columns,
        scrolls: tall(columns) > height,
    }
}

/// Commands that only move the selection or focus; the panel leaves them out.
const MOVING_COMMANDS: &[&str] = &[
    "list.next",
    "list.prev",
    "list.first",
    "list.last",
    "board.column_prev",
    "board.column_next",
    "session.prev",
    "session.next",
    "watch.prev_tab",
    // Only of use in Insert mode, where the panel never opens.
    "terminal.leave",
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
    "pageup",
    "pagedown",
    "home",
    "end",
    "enter",
    "tab",
    "shift-tab",
    "j k",
    "h l",
    "↑ ↓",
    "⏎",
    "⇥",
    "[ ]",
    // Listed one by one.
    "␣",
    "h j k l",
    "J K",
    "esc",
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

/// A group's icon.
pub(crate) fn group_icon(key: &str) -> Glyph {
    match key {
        "g" => path::ARROW_RIGHT,
        "w" => path::COLUMNS,
        _ => path::MORE,
    }
}

/// The icon for a key only the status bar lists, by what it says there.
fn listed_icon(what: &str) -> Glyph {
    match what {
        "approve" => path::CHECK,
        "changes" | "edit" => path::EDIT,
        "deny" | "reject" | "skip" => path::CLOSE,
        "pick" => path::CHECKS,
        "tab" | "tabs" | "next tab" => path::COLUMNS,
        "board" => path::BOARD,
        "list" => path::LIST,
        "filter" | "kind" => path::FILTER,
        "find" => path::SEARCH,
        "new task" | "new source" | "add workspace" => path::PLUS,
        "add project" => path::FOLDER_ADD,
        "new agent" => path::PERSON_ADD,
        "agent row" | "reassign" => path::PERSON,
        "backlog" => path::ITEMS,
        "duplicate" => path::DOC,
        "rewrite" => path::SPARKLES,
        "only this" => path::ZOOM,
        "review" | "preview import" => path::EYE,
        "archive" => path::ARCHIVE,
        "colour" => path::PALETTE,
        "disable" => path::PAUSE,
        "reset a built-in one" => path::UNDO,
        "retry" => path::REFRESH,
        "resume" => path::PLAY,
        _ => path::COMMAND,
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
            icon: if group {
                group_icon(key)
            } else {
                command_icon(command)
            },
            press: key.to_owned(),
        });
    }
    out
}

/// The screen's own keys in `context`: one line per command, in table order, without the
/// moving keys. Keys are written for display.
#[must_use]
pub(crate) fn page_hints(
    map: &Keymap,
    context: &str,
    applies: impl Fn(&Command) -> bool,
) -> Vec<Hint> {
    let mut out: Vec<Hint> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for (keys, command) in map.direct_bindings(context) {
        if is_moving(keys, Some(command.command)) || !applies(command) {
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
            icon: command_icon(command),
            press: platform_keys(keys),
        });
    }
    out
}

/// The screen's fixed keys that the status bar lists, without the moving ones and without keys
/// `known` already lists.
#[must_use]
pub(crate) fn extra_hints(listed: &[super::page::Shown], known: &[Hint]) -> Vec<Hint> {
    listed
        .iter()
        .filter(|h| h.fixed && !is_moving(&h.keys, None))
        .map(|h| {
            let (keys, what) = (&h.keys, h.what);
            let mut label = what.to_owned();
            if let Some(first) = label.get(..1) {
                label = first.to_uppercase() + &label[1..];
            }
            let mut chars = keys.chars();
            let press = match (chars.next(), chars.next(), chars.next()) {
                (Some(c), None, _) => c.to_string(),
                (Some('⇧'), Some(c), None) => format!("shift-{}", c.to_lowercase()),
                _ => String::new(),
            };
            Hint {
                key: keys.clone(),
                label,
                group: false,
                icon: listed_icon(what),
                press,
            }
        })
        .filter(|h| !known.iter().any(|k| k.key == h.key))
        .collect()
}

/// The leader's own keys at the first level, most used first: `Everywhere`, `Go to` (screens),
/// `View`, then `Panes`, each in binding order. Keys are written for display.
#[must_use]
pub(crate) fn leader_sections(map: &Keymap, context: &str) -> Vec<Section> {
    let mut general = Vec::new();
    let mut go = Vec::new();
    let mut view = Vec::new();
    let mut panes = Vec::new();
    for h in hints(map, context, &[]) {
        let command = map
            .leader_bindings(context)
            .find(|(rest, _)| *rest == [h.key.as_str()])
            .map(|(_, c)| c);
        // A group's own block already names it, so its line says what it holds.
        let label = match (h.group, h.key.as_str()) {
            (true, "g") => "More screens".to_owned(),
            (true, "w") => "Move between panes".to_owned(),
            _ => h.label.clone(),
        };
        let shown = Hint {
            key: map.show(&h.key),
            label,
            ..h.clone()
        };
        match (h.group, h.key.as_str()) {
            (true, "g") => go.push(shown),
            (true, "w") => panes.push(shown),
            _ if command.is_some_and(|c| c.command == "nav.go") => go.push(shown),
            _ if command.is_some_and(|c| c.group == "View") => view.push(shown),
            _ => general.push(shown),
        }
    }
    [
        ("Everywhere", path::COMMAND, general),
        ("Go to", group_icon("g"), go),
        ("View", path::MONITOR, view),
        ("Panes", group_icon("w"), panes),
    ]
    .into_iter()
    .filter(|(_, _, hints)| !hints.is_empty())
    .map(|(title, icon, hints)| Section {
        title: title.to_owned(),
        icon,
        hints,
    })
    .collect()
}

/// The panel's first level, where each key does one thing.
#[derive(Debug, Default)]
pub(crate) struct Root {
    /// The screen's own keys.
    pub(crate) page: Vec<Hint>,
    /// The leader's keys, grouped.
    pub(crate) sections: Vec<Section>,
    /// Leader keys the screen's keys pushed aside: the key to press, then the bound one.
    moved: Vec<(String, String)>,
}

impl Root {
    /// The leader key bound under what is pressed here.
    pub(crate) fn bound<'a>(&'a self, key: &'a str) -> &'a str {
        self.moved
            .iter()
            .find(|(to, _)| to == key)
            .map_or(key, |(_, from)| from)
    }
}

/// Settles keys that both the screen and the leader use: the screen keeps its key and the
/// leader's moves to the capital. When that's taken, for a group, and when both do the same,
/// the leader keeps it and the screen's line goes.
#[must_use]
pub(crate) fn settle(mut page: Vec<Hint>, mut sections: Vec<Section>) -> Root {
    let mut taken: Vec<String> = page
        .iter()
        .chain(sections.iter().flat_map(|s| &s.hints))
        .map(|h| h.key.clone())
        .collect();
    let mut moved = Vec::new();
    for h in sections.iter_mut().flat_map(|s| &mut s.hints) {
        let Some(at) = page.iter().position(|p| p.key == h.key) else {
            continue;
        };
        let capital = h.key.to_uppercase();
        let free = capital != h.key
            && !taken.contains(&capital)
            && !taken.contains(&format!("⇧{capital}"));
        if h.group || !free || page[at].label == h.label {
            page.remove(at);
            continue;
        }
        moved.push((capital.clone(), std::mem::take(&mut h.press)));
        taken.push(capital.clone());
        h.key.clone_from(&capital);
        h.press = capital;
    }
    Root {
        page,
        sections,
        moved,
    }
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
        let page = page_hints(&map, "task_list", |_| true);
        let keys: Vec<&str> = page.iter().map(|h| h.key.as_str()).collect();
        assert!(keys.contains(&"v") && keys.contains(&"/"), "{keys:?}");
        for moving in ["j", "k", "h", "l", "⏎"] {
            assert!(!keys.contains(&moving), "{moving} in {keys:?}");
        }
        // One line per command: watch's `x` and `m` both toggle the view.
        let watch = page_hints(&map, "watch", |_| true);
        let toggles = watch
            .iter()
            .filter(|h| h.key == "x" || h.key == "m")
            .count();
        assert_eq!(toggles, 1);

        let sections = leader_sections(&map, "global");
        let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Everywhere", "Go to", "View", "Panes"]);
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
    fn a_screen_keeps_its_key_and_the_leaders_moves() {
        let hint = |key: &str, label: &str, group| Hint {
            key: key.into(),
            label: label.into(),
            group,
            icon: path::COMMAND,
            press: key.into(),
        };
        let keys = |hints: &[Hint]| {
            hints
                .iter()
                .map(|h| h.key.clone())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let page =
            ["e", "i", "w", "n", "x"].map(|k| hint(k, if k == "n" { "New" } else { k }, false));
        let section = Section {
            title: String::new(),
            icon: path::COMMAND,
            hints: vec![
                hint("e", "Activity", false),
                hint("i", "Needs you", false),
                hint("I", "Side panel", false),
                hint("w", "Panes", true),
                hint("n", "New", false),
            ],
        };
        let root = settle(page.to_vec(), vec![section]);
        assert_eq!(keys(&root.page), "e x");
        assert_eq!(keys(&root.sections[0].hints), "E i I w n");
        assert_eq!((root.bound("E"), root.bound("i")), ("e", "i"));
    }

    #[test]
    fn status_bar_keys_fill_in_without_moving_keys_or_repeats() {
        let listed = [
            ("j k", "item", true),
            ("a", "approve", true),
            ("⏎", "open", true),
            ("⌃P", "commands", false),
            ("1–3", "tabs", true),
            ("⇧W", "rewrite", true),
        ]
        .map(|(keys, what, fixed)| crate::keys::page::Shown {
            keys: keys.into(),
            what,
            fixed,
        });
        let hint = |key: &str, label: &str, icon, press: &str| Hint {
            key: key.into(),
            label: label.into(),
            group: false,
            icon,
            press: press.into(),
        };
        let known = vec![hint("a", "Approve", path::CHECK, "a")];
        let extra = extra_hints(&listed, &known);
        assert_eq!(
            extra,
            vec![
                hint("1–3", "Tabs", path::COLUMNS, ""),
                hint("⇧W", "Rewrite", path::SPARKLES, "shift-w"),
            ]
        );
        assert!(is_moving("enter", None));
        assert!(is_moving("x", Some("list.next")));
        assert!(!is_moving("x", Some("approval.deny")));
    }
}
