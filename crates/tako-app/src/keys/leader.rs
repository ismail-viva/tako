//! The leader: Space (or `keys.leader`) starts a key sequence, and the which-key panel shows
//! what each next key does. Sequences come from the keymap's `<leader>` rows.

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

/// What a group's first key means, for the panel.
fn group_name(key: &str) -> &'static str {
    match key {
        "g" => "Go to",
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
        assert!(
            !root.iter().any(|h| h.key == "n"),
            "task.new isn't built yet"
        );

        assert_eq!(step(&map, "global", &[], "g"), Step::More);
        let g = vec!["g".to_owned()];
        assert_eq!(title(&g), "Leader › Go to");
        let go = hints(&map, "global", &g);
        assert!(go.iter().any(|h| h.key == "t" && h.label == "Tasks"));
        assert!(!go.iter().any(|h| h.key == "w"), "no Watch screen yet");
        match step(&map, "global", &g, "t") {
            Step::Run(c) => assert_eq!(c.id(), "nav.go:tasks"),
            other => panic!("{other:?}"),
        }
        assert_eq!(step(&map, "global", &g, "q"), Step::Nothing);
    }
}
