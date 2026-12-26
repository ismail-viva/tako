//! The ⌘K command palette: every registered command, then tasks, sessions and agents, narrowed
//! by a fuzzy search as you type.

use crate::components::icon::{Glyph, path};
use crate::shell::nav::Destination;
use crate::store::Finder;

use super::bindings::Keymap;
use super::registry::{COMMANDS, Command};

/// What a row does when picked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Run {
    /// Runs a registered command.
    Command(&'static Command),
    /// Opens a task's page (by key).
    Task(String),
    /// Shows an agent on Agents (by id).
    Agent(String),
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
    pub(crate) icon: crate::components::icon::Glyph,
    /// What picking it does.
    pub(crate) run: Run,
}

/// The palette while open.
#[derive(Debug, Clone, Default)]
pub(crate) struct PaletteState {
    /// What you typed.
    pub(crate) query: String,
    /// The highlighted row.
    pub(crate) selected: usize,
    /// Where the list is scrolled to.
    pub(crate) scroll: gpui::ScrollHandle,
}

/// The list child that shows `rows[selected]`: each group's heading is a child of its own, and
/// the first row brings its heading along.
#[must_use]
pub(crate) fn list_child(rows: &[Item], selected: usize) -> usize {
    if selected == 0 {
        return 0;
    }
    let mut group = "";
    let headings = rows
        .iter()
        .take(selected + 1)
        .filter(|r| std::mem::replace(&mut group, r.group) != r.group)
        .count();
    selected + headings
}

/// Every row, in order: commands (global ones and those of the screen's `contexts`), then
/// tasks, sessions and agents. `applies` leaves out the screen's commands that do nothing there
/// now.
#[must_use]
pub(crate) fn items(
    map: &Keymap,
    finder: &Finder,
    contexts: &[&str],
    applies: impl Fn(&Command) -> bool,
) -> Vec<Item> {
    let mut out: Vec<Item> = COMMANDS
        .iter()
        .filter(|c| c.context == "global" || (contexts.contains(&c.context) && applies(c)))
        // A screen's own key for something you can do everywhere is one row.
        .filter(|c| c.context == "global" || !COMMANDS.iter().any(|g| g.context == "global" && g == *c))
        .map(|c| Item {
            group: c.group,
            label: c.title.to_owned(),
            hint: String::new(),
            // A section's digit only works in Settings.
            keys: map
                .hint(&c.id())
                .filter(|_| c.command != "settings.open" || contexts.contains(&"settings")),
            icon: command_icon(c),
            run: Run::Command(c),
        })
        .collect();
    for (group, found, d) in [
        ("Tasks", &finder.tasks, Destination::Tasks),
        ("Sessions", &finder.sessions, Destination::Sessions),
        ("Agents", &finder.agents, Destination::Agents),
    ] {
        out.extend(found.iter().map(|f| {
            Item {
                group,
                label: f.label.clone(),
                hint: f.hint.clone(),
                keys: None,
                icon: d.icon(),
                run: match d {
                    Destination::Sessions => Run::Session(f.id.clone(), f.label.clone()),
                    Destination::Agents => Run::Agent(f.id.clone()),
                    // The label is the key, then the title.
                    _ => Run::Task(
                        f.label
                            .split_whitespace()
                            .next()
                            .unwrap_or_default()
                            .to_owned(),
                    ),
                },
            }
        }));
    }
    out
}

/// The rows matching `query`, best first; all rows for an empty query.
/// A command's icon, after the design's palette: the screen it goes to, else one for what it does,
/// else one for its group.
#[must_use]
pub(crate) fn command_icon(c: &Command) -> Glyph {
    if let Some(d) = c.destination {
        return d.icon();
    }
    if c.arg == Some(("screen", "watch")) {
        return path::WATCH;
    }
    let by_id =
        match c.command {
            "task.new" => Some(path::PLUS),
            "task.cancel" => Some(path::STOP),
            "task.autonomy" => Some(path::SHIELD),
            "task.view" => Some(path::GRID),
            "board.start" => Some(path::PLAY),
            "board.backlog" => Some(path::ITEMS),
            "task.open" | "approval.open" | "watch.open_file" => Some(path::ARROW_RIGHT),
            "task.priority_up" | "task.queue_up" | "list.prev" | "list.first"
            | "board.column_prev" => Some(path::UP),
            "task.priority_down" | "task.queue_down" | "list.next" | "list.last"
            | "board.column_next" => Some(path::DOWN),
            "approval.approve" => Some(path::CHECK),
            "approval.deny" => Some(path::CLOSE),
            "approval.request_changes" | "approval.note" => Some(path::EDIT),
            "palette.open" => Some(path::COMMAND),
            "approval.pick_option" => Some(path::CHECKS),
            "terminal.leave" => Some(path::BACK),
            "session.toggle" => Some(path::SESSIONS),
            "pane.focus" => Some(match c.arg {
                Some((_, "left")) => path::BACK,
                Some((_, "down")) => path::DOWN,
                Some((_, "up")) => path::UP,
                Some((_, "right")) => path::FORWARD,
                _ => path::COLUMNS,
            }),
            "watch.next_tab" | "session.next" | "nav.forward" => Some(path::FORWARD),
            "watch.prev_tab" | "session.prev" | "nav.back" => Some(path::BACK),
            "theme.pick" => Some(path::PALETTE),
            "leader.open" | "keys.show" => Some(path::KEYBOARD),
            "archive.toggle" | "task.archive" => Some(path::ARCHIVE),
            "sidebar.cycle" => Some(path::SIDE_LEFT),
            "inspector.cycle" => Some(path::SIDE_RIGHT),
            "project.open" | "start.pick" => Some(path::FOLDER_OPEN),
            "start.path" => Some(path::PENCIL),
            "settings.open" => Some(path::SETTINGS),
            "project.switch" => Some(path::PROJECTS),
            "daemon.start" => Some(path::SERVER),
            "app.about" => Some(path::INFO),
            "app.quit" | "window.close" => Some(path::WIN_CLOSE),
            "window.minimize" => Some(path::WIN_MIN),
            "window.zoom" => Some(path::WIN_MAX),
            "app.hide" | "app.hide_others" | "app.show_all" => Some(path::MONITOR),
            "board.toggle_view" | "watch.toggle_view" => Some(path::BOARD),
            "layout.cycle" => Some(path::GRID),
            "pane.zoom" => Some(path::ZOOM),
            "pane.move" => Some(path::GRIP),
            "pane.read_only" => Some(path::SHIELD),
            "pane.detach" => Some(path::LINK),
            "session.stop" => Some(path::STOP),
            "session.restart" | "session.resume" => Some(path::REFRESH),
            "session.watch" | "watch.follow_live" => Some(path::WATCH),
            "session.attach" | "session.shell" | "terminal.insert" => Some(path::SESSIONS),
            "terminal.copy" | "watch.copy_entry" => Some(path::DOC),
            "terminal.paste" => Some(path::ATTACH),
            "terminal.scroll" => Some(path::UPDOWN),
            "terminal.search" | "watch.search" => Some(path::SEARCH),
            "watch.toggle_fold" => Some(path::LAYERS),
            "watch.next_failed" => Some(path::ALERT),
            "watch.answer" => Some(path::MESSAGE),
            "workflow.add_stage" => Some(path::PLUS),
            "workflow.add_edge" => Some(path::BRANCH),
            "workflow.mark" | "workflow.save" => Some(path::CHECK),
            "workflow.publish" => Some(path::ROCKET),
            "workflow.undo" => Some(path::UNDO),
            "workflow.redo" => Some(path::REDO),
            "workflow.group" | "workflow.ungroup" | "workflow.duplicate" => Some(path::LAYERS),
            "workflow.delete" | "workflow.discard_draft" => Some(path::CLOSE),
            "workflow.move" => Some(path::GRIP),
            "workflow.profile" | "workflow.same_as_balanced" => Some(path::RULES),
            "workflow.dry_run" => Some(path::PLAY),
            "workflow.preview_template" => Some(path::WATCH),
            "workflow.builtin_template" => Some(path::REFRESH),
            "settings.use" => Some(path::CHECK),
            "approval.backlog" => Some(path::ITEMS),
            "approval.diff" => Some(path::BRANCH),
            "approval.session" => Some(path::SESSIONS),
            "approval.decided" => Some(path::HISTORY),
            "approval.duplicate" | "settings.duplicate" | "settings.duplicate_project" => {
                Some(path::DOC)
            }
            "approval.rewrite" | "task.rewrite" => Some(path::SPARKLES),
            "approval.edit" | "projects.edit" | "agents.edit" | "settings.edit"
            | "projects.verify" => Some(path::EDIT),
            "projects.new" | "projects.workspace" | "settings.new" => Some(path::PLUS),
            "agents.new" => Some(path::PERSON_ADD),
            "agents.avatar"
            | "agents.role"
            | "agents.role_back"
            | "projects.agents"
            | "task.reassign"
            | "approval.other_agent" => Some(path::PERSON),
            "agents.color" | "agents.color_edit" | "settings.accent" => Some(path::PALETTE),
            "agents.disable" => Some(path::PAUSE),
            "agents.reset" | "settings.reset" | "settings.reset_all" => Some(path::UNDO),
            "agents.archive" | "projects.archive" | "settings.remove" => Some(path::ARCHIVE),
            "projects.preview" => Some(path::EYE),
            "projects.next_tab" | "activity.next_tab" | "usage.next_tab" | "task.tab" => {
                Some(path::COLUMNS)
            }
            "activity.search" | "settings.find" | "settings.lookup" => Some(path::SEARCH),
            "activity.copy" | "task.copy" | "task.copy_branch" => Some(path::DOC),
            "dashboard.measure" | "usage.measure" | "usage.export" => Some(path::USAGE),
            "activity.details" => Some(path::LAYERS),
            "activity.kind" | "activity.status" | "activity.project" | "activity.task"
            | "activity.agent" | "activity.clear" | "usage.project" | "usage.workspace"
            | "usage.agent" | "usage.model" | "usage.clear" => Some(path::FILTER),
            "activity.minimal" | "usage.list" | "usage.group" => Some(path::LIST),
            "usage.range" | "usage.range_back" => Some(path::HISTORY),
            "usage.prices" => Some(path::MONEY),
            "projects.more"
            | "projects.fewer"
            | "agents.sessions_fewer"
            | "agents.sessions_more"
            | "agents.rank_down"
            | "agents.rank_up" => Some(path::UPDOWN),
            "agents.cli" | "settings.patterns" | "settings.transcript" => Some(path::SESSIONS),
            "settings.scope" => Some(path::PROJECTS),
            "settings.preset" => Some(path::KEYBOARD),
            "settings.follow_system" => Some(path::MONITOR),
            "settings.backup" => Some(path::DATABASE),
            "task.needs" => Some(path::ALERT),
            "task.source" | "task.brief" => Some(path::DOC),
            "task.turn" | "task.fit" | "task.zoom_in" | "task.zoom_out" => Some(path::ZOOM),
            "task.attempt" | "task.run" => Some(path::UPDOWN),
            "task.stage" => Some(path::BRANCH),
            "task.retry" | "settings.refresh" | "settings.restart" => Some(path::REFRESH),
            "task.resume" | "settings.test" => Some(path::PLAY),
            "task.skip" => Some(path::FORWARD),
            "worktree.editor" => Some(path::EDIT),
            "worktree.reveal" => Some(path::FOLDER_OPEN),
            _ => None,
        };
    by_id.unwrap_or_else(|| {
        let verb = c.command.rsplit('.').next().unwrap_or(c.command);
        if verb.contains("filter") || verb.contains("only") || verb.contains("kinds") {
            return path::FILTER;
        }
        if verb.contains("sort") {
            return path::SORT;
        }
        match c.group {
            "Tasks" => path::TASKS,
            "View" => path::COLUMNS,
            "Window" | "App" => path::MONITOR,
            _ => path::COMMAND,
        }
    })
}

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
        let all = items(&map, &Finder::default(), &[], |_| true);
        for c in COMMANDS {
            let screen = items(&map, &Finder::default(), &[c.context], |_| true);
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
        assert_eq!(palette.keys, map.hint("palette.open"));
    }

    #[test]
    fn commands_get_icons_by_what_they_do() {
        let icon = |id: &str| {
            COMMANDS
                .iter()
                .find(|c| c.id() == id)
                .map(command_icon)
                .unwrap()
        };
        assert_eq!(icon("task.new"), path::PLUS);
        assert_eq!(icon("approval.approve"), path::CHECK);
        assert_eq!(icon("sidebar.cycle"), path::SIDE_LEFT);
        assert_eq!(icon("nav.go:tasks"), path::TASKS);
        let generic = COMMANDS
            .iter()
            .filter(|c| command_icon(c) == path::COMMAND)
            .map(|c| c.id())
            .collect::<Vec<_>>();
        assert!(
            generic.len() <= 2,
            "commands with the generic icon: {generic:?}"
        );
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
        let all = items(&Keymap::builtin("vim"), &finder, &[], |_| true);
        let first = |q: &str| filter(all.clone(), q).first().map(|i| i.label.clone());
        assert_eq!(first("tasks").as_deref(), Some("Tasks"));
        assert_eq!(first("csv").as_deref(), Some("SHOP-42 Add CSV export"));
        assert_eq!(first("orion").as_deref(), Some("orion@SHOP-42.fe"));
        assert_eq!(first("nova").as_deref(), Some("Nova"));
        let run = |q: &str| filter(all.clone(), q).first().map(|i| i.run.clone());
        assert_eq!(run("csv"), Some(Run::Task("SHOP-42".into())));
        assert!(matches!(run("nova"), Some(Run::Agent(_))));
        assert!(filter(all.clone(), "zzzz").is_empty());
        assert_eq!(filter(all.clone(), "").len(), all.len());
        assert!(fuzzy("sb", "sidebar") < fuzzy("sb", "show both"));
    }
}
