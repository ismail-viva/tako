//! What each screen's keys do, in one place: the keys the status bar lists for the screen, the
//! commands that do something on it (the palette and the which-key panel leave the others
//! out), and the running of the commands that screens take by name.
//!
//! A hint names commands, never keys: its keys are read from the keymap, so a rebound command
//! shows its new key and one without a key shows none. The few keys no table holds (moving in
//! a list, digits, Enter, Escape, and the keys inside a popup) are listed as [`H::Fixed`].

use gpui::{Context, Keystroke};

use super::bindings::Keymap;
use super::registry::Command;
use crate::app::TakoApp;
use crate::detail::runs::Tab;
use crate::live::Place;
use crate::settings::model as settings;
use crate::shell::nav::Destination;
use crate::terminal::sessions::Zone;

/// One hint: what it does, and where its keys come from.
#[derive(Debug, Clone, Copy)]
pub(crate) enum H {
    /// Commands of the table's context, by id without it (`list.next`), or of another when the
    /// id says so (`session.watch@terminal`, `palette.open@global`).
    Do(&'static [&'static str], &'static str),
    /// Keys the screen always takes.
    Fixed(&'static str, &'static str),
}
use H::{Do, Fixed};

/// A screen's hints and the keybinding context its commands are in.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Table {
    pub(crate) context: &'static str,
    pub(crate) hints: &'static [H],
}

/// A hint as the status bar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Shown {
    pub(crate) keys: String,
    pub(crate) what: &'static str,
    /// It is a [`H::Fixed`] one.
    pub(crate) fixed: bool,
}

const MOVE: H = Do(&["list.next", "list.prev"], "move");
const PALETTE: H = Do(&["palette.open@global"], "commands");
const J_K: &str = "j k";
const TABS: H = Do(
    &["task.tab:overview", "task.tab:progress", "task.tab:changes"],
    "tabs",
);
const NEEDS: H = Do(&["task.needs"], "needs you");
const ZOOM: H = Do(&["task.zoom_in", "task.zoom_out"], "zoom");

const EMBEDDED: &[H] = &[if cfg!(target_os = "macos") {
    Fixed("⌘C ⌘V", "copy, paste")
} else {
    Fixed("⌃⇧C ⌃⇧V", "copy, paste")
}];
const NEW_TASK: &[H] = &[
    Fixed("⌘⏎", "start"),
    Fixed("tab", "next"),
    Fixed("esc", "close"),
    Do(&["field.editor@global"], "your editor"),
];
/// New task on one of its chips.
const NEW_TASK_CHIP: &[H] = &[
    Fixed("⌘⏎", "start"),
    Fixed("tab", "next"),
    Fixed("esc", "back to the text"),
];
/// New task on when Tako asks you.
const NEW_TASK_LEVEL: &[H] = &[
    Fixed("⌘⏎", "start"),
    Fixed("1–3", "when to ask"),
    Fixed("tab", "next"),
    Fixed("esc", "back to the text"),
];
/// The page of a project just opened.
const READY: &[H] = &[
    Fixed("⌘⏎", "start the task"),
    Fixed("tab", "next field"),
    Fixed("esc", "to the Dashboard"),
    Do(&["field.editor@global"], "your editor"),
    PALETTE,
];
/// The page's rows of what Tako picked.
const READY_ROWS: &[H] = &[
    Fixed("↑ ↓", "row"),
    Fixed("⏎", "change"),
    Fixed("esc", "back to the task"),
    PALETTE,
];
const START: &[H] = &[
    Do(&["start.pick"], "open folder"),
    Do(&["start.path"], "type a path"),
    PALETTE,
];
/// The path has the keys.
const START_PATH: &[H] = &[
    Fixed("⏎", "open"),
    if cfg!(target_os = "macos") {
        Fixed("⌘O", "browse")
    } else {
        Fixed("⌃O", "browse")
    },
    Fixed("esc", "back"),
];
const PICKER: &[H] = &[
    Fixed(J_K, "move"),
    Fixed("␣", "select"),
    Fixed("*", "all or none"),
    Fixed("⏎", "open"),
    Fixed("esc", "cancel"),
];
const AVATARS: &[H] = &[
    Fixed("h j k l", "move"),
    Fixed("u", "upload"),
    Fixed("⏎", "done"),
];
const PALETTE_OPEN: &[H] = &[
    Fixed("↑ ↓", "move"),
    Fixed("⏎", "run"),
    Fixed("esc", "close"),
];

const STEP: H = Fixed("h l", "step");
const DECIDE: [H; 3] = [
    Do(&["approval.approve"], "approve"),
    Do(&["approval.request_changes"], "send back"),
    Do(&["approval.deny"], "reject"),
];
/// What the same keys do about a stuck task.
const STUCK: [H; 3] = [
    Do(&["approval.approve"], "try again"),
    Do(&["approval.request_changes"], "send back"),
    Do(&["approval.deny"], "cancel task"),
];
const TASK_LINE: &[H] = &[
    STEP,
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["task.view"], "graph"),
    Do(&["task.retry"], "retry"),
    Do(&["task.reassign"], "other agent"),
    Do(&["task.skip"], "skip"),
    Do(&["task.resume"], "resume"),
    Do(&["task.attempt:prev", "task.attempt:next"], "attempt"),
    Do(&["task.run:prev", "task.run:next"], "run"),
    Do(&["task.brief"], "prompt"),
    Do(&["task.filter"], "filter"),
    Fixed("J K", "scroll"),
    NEEDS,
    Do(&["task.cancel"], "cancel task"),
];
const TASK_GRAPH: &[H] = &[
    Fixed("h j k l", "step"),
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["task.view"], "line"),
    Do(&["task.turn"], "turn"),
    Do(&["task.fit"], "fit"),
    ZOOM,
    Do(&["task.retry"], "retry"),
    Do(&["task.reassign"], "other agent"),
    Do(&["task.skip"], "skip"),
    Do(&["task.resume"], "resume"),
    Do(&["task.attempt:prev", "task.attempt:next"], "attempt"),
    Do(&["task.run:prev", "task.run:next"], "run"),
    Do(&["task.brief"], "prompt"),
    Fixed("J K", "scroll"),
    NEEDS,
    Do(&["task.cancel"], "cancel task"),
];
/// The Progress tab on a step that waits for you: the decision comes first.
const TASK_WAITS: &[H] = &[
    DECIDE[0],
    DECIDE[1],
    DECIDE[2],
    STEP,
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["task.view"], "line or graph"),
    NEEDS,
    Do(&["task.cancel"], "cancel task"),
];
/// The same of a stuck task.
const TASK_STUCK: &[H] = &[
    STUCK[0],
    STUCK[1],
    STUCK[2],
    STEP,
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["task.view"], "line or graph"),
    NEEDS,
];
const OVERVIEW: &[H] = &[
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["session.attach"], "attach"),
    Do(&["session.shell"], "terminal"),
    Do(&["task.source"], "Markdown"),
    Do(&["task.rewrite"], "rewrite"),
    Do(&["task.autonomy"], "when Tako asks"),
    NEEDS,
    Do(&["task.cancel"], "cancel task"),
];
/// The Overview of a task that waits for you.
const OVERVIEW_WAITS: &[H] = &[
    DECIDE[0],
    DECIDE[1],
    DECIDE[2],
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["task.source"], "Markdown"),
    Do(&["task.autonomy"], "when Tako asks"),
    NEEDS,
    Do(&["task.cancel"], "cancel task"),
];
/// The same of a stuck task.
const OVERVIEW_STUCK: &[H] = &[
    STUCK[0],
    STUCK[1],
    STUCK[2],
    TABS,
    Do(&["session.watch"], "watch"),
    Do(&["task.source"], "Markdown"),
    Do(&["task.autonomy"], "when Tako asks"),
    NEEDS,
];
const CHANGES: &[H] = &[
    Fixed(J_K, "commit"),
    Fixed("h l", "workspace"),
    Fixed("J K", "file"),
    Fixed("⏎", "its lines"),
    Do(&["task.copy"], "copy hash"),
    Do(&["task.copy_branch"], "copy branch"),
    Do(&["task.stage"], "its stage"),
    Do(&["worktree.reveal"], "worktree"),
    TABS,
];

/// The Dashboard's hints around what a, c and x do about the selected row.
macro_rules! dashboard {
    ($($act:expr),*) => {
        &[
            MOVE,
            Do(&["task.open"], "open"),
            Do(&["session.watch"], "watch"),
            $($act,)*
            Fixed("h l", "day"),
            Do(&["dashboard.measure"], "time or tokens"),
            PALETTE,
        ]
    };
}
const YES: &[&str] = &["approval.approve"];
const REWORK: &[&str] = &["approval.request_changes"];
const NO: &[&str] = &["approval.deny"];
const DASHBOARD: &[H] = dashboard!();
const DASH_PROBLEM: &[H] = dashboard!(
    Do(YES, "try again"),
    Do(REWORK, "send back"),
    Do(NO, "cancel task")
);
const DASH_MERGE: &[H] = dashboard!(
    Do(YES, "merge"),
    Do(REWORK, "ask for changes"),
    Do(NO, "reject")
);
const DASH_PLAN: &[H] = dashboard!(Do(YES, "approve plan"), Do(REWORK, "ask for changes"));
const DASH_TASK: &[H] = dashboard!(
    Do(YES, "start"),
    Do(REWORK, "ask for changes"),
    Do(NO, "reject")
);
const DASH_QUESTION: &[H] = dashboard!(Fixed("1–9", "pick"), Do(YES, "send answer"));
const DASH_BLOCKER: &[H] = dashboard!(Do(YES, "send guidance"), Do(REWORK, "acknowledge"));
const DASH_PERMISSION: &[H] = dashboard!(Do(YES, "allow once"), Do(NO, "deny"));
const DASH_STAGE: &[H] = dashboard!(
    Do(YES, "approve"),
    Do(REWORK, "ask for changes"),
    Do(NO, "reject")
);

const OPEN: H = Do(&["task.open"], "open");
const NOTE: H = Do(&["approval.note"], "write");
const NEXT_FILTER: H = Do(&["approval.filter"], "filter");
const DECIDED: H = Do(&["approval.decided"], "decided");
const SESSION: H = Do(&["approval.session"], "session");
const NEEDS_NONE: &[H] = &[NEXT_FILTER, DECIDED, PALETTE];
/// The note takes the keys.
const NEEDS_WRITING: &[H] = &[
    Fixed("⌘⏎", "send"),
    Fixed("⏎", "keep it"),
    Fixed("esc", "stop"),
    Do(&["field.editor@global"], "your editor"),
];
/// The other agents to pick from are open.
const NEEDS_AGENTS: &[H] = &[
    Fixed(J_K, "move"),
    Fixed("⏎", "hand it over"),
    Fixed("esc", "close"),
];
const NEEDS_PROBLEM: &[H] = &[
    MOVE,
    OPEN,
    Do(&["approval.approve"], "try again"),
    Do(&["approval.request_changes"], "send back"),
    Do(&["approval.other_agent"], "other agent"),
    Do(&["approval.deny"], "cancel task"),
    NEXT_FILTER,
    DECIDED,
];
const NEEDS_MERGE: &[H] = &[
    MOVE,
    OPEN,
    Do(&["approval.approve"], "merge"),
    Do(&["approval.request_changes"], "ask for changes"),
    Do(&["approval.deny"], "reject"),
    Do(&["approval.diff"], "diff"),
    NEXT_FILTER,
    DECIDED,
];
const NEEDS_PLAN: &[H] = &[
    MOVE,
    OPEN,
    Do(&["approval.approve"], "approve plan"),
    Do(&["approval.request_changes"], "ask for changes"),
    NEXT_FILTER,
    DECIDED,
];
const NEEDS_TASK: &[H] = &[
    MOVE,
    OPEN,
    Do(&["approval.approve"], "start"),
    Do(&["approval.edit"], "edit"),
    Do(&["approval.request_changes"], "ask for changes"),
    Do(&["approval.deny"], "reject"),
    Do(&["approval.rewrite"], "rewrite"),
    Do(&["approval.backlog"], "backlog"),
    Do(&["approval.duplicate"], "duplicate"),
    NEXT_FILTER,
    DECIDED,
];
const NEEDS_QUESTION: &[H] = &[
    MOVE,
    OPEN,
    Do(
        &[
            "approval.pick_option:1",
            "approval.pick_option:2",
            "approval.pick_option:3",
            "approval.pick_option:4",
            "approval.pick_option:5",
            "approval.pick_option:6",
            "approval.pick_option:7",
            "approval.pick_option:8",
            "approval.pick_option:9",
        ],
        "answer",
    ),
    NOTE,
    Do(&["approval.approve"], "send answer"),
    SESSION,
    NEXT_FILTER,
    DECIDED,
];
const NEEDS_BLOCKER: &[H] = &[
    MOVE,
    OPEN,
    NOTE,
    Do(&["approval.approve"], "send guidance"),
    Do(&["approval.request_changes"], "acknowledge"),
    SESSION,
    NEXT_FILTER,
    DECIDED,
];
const NEEDS_PERMISSION: &[H] = &[
    MOVE,
    OPEN,
    Do(&["approval.approve"], "allow once"),
    Do(&["approval.deny"], "deny"),
    SESSION,
    NEXT_FILTER,
    DECIDED,
];
/// A stage of the workflow that waits for you.
const NEEDS_STAGE: &[H] = &[
    MOVE,
    OPEN,
    Do(&["approval.approve"], "approve"),
    Do(&["approval.request_changes"], "ask for changes"),
    Do(&["approval.deny"], "reject"),
    Do(&["approval.diff"], "diff"),
    NEXT_FILTER,
    DECIDED,
];

const TASK_LIST: &[H] = &[
    Do(&["list.next", "list.prev"], "task"),
    Do(&["task.open"], "open"),
    Do(&["board.toggle_view"], "board"),
    Do(&["list.filter"], "filter"),
    Do(&["list.sort"], "sort"),
    Do(&["board.start"], "start"),
    Do(&["board.backlog"], "to backlog"),
    Do(&["task.new"], "new task"),
    Do(&["session.attach"], "attach"),
];
const BOARD: &[H] = &[
    Do(&["board.column_prev", "board.column_next"], "column"),
    Do(&["list.next", "list.prev"], "card"),
    Do(&["task.open"], "open"),
    Do(&["board.toggle_view"], "list"),
    Do(&["list.filter"], "filter"),
    Do(&["board.start"], "start"),
    Do(&["board.backlog"], "to backlog"),
    Do(&["task.new"], "new task"),
    Fixed("drag", "move"),
];

const TYPING: &[H] = &[
    Do(&["terminal.leave"], "Normal mode"),
    if cfg!(target_os = "macos") {
        Fixed("⌘C ⌘V", "copy, paste")
    } else {
        Fixed("⌃⇧C ⌃⇧V", "copy, paste")
    },
];
const HALF: H = Do(
    &["terminal.scroll:half_up", "terminal.scroll:half_down"],
    "scroll",
);
const MODES: &[H] = &[
    Do(&["session.prev", "session.next"], "button"),
    Do(&["list.next", "list.prev"], "sessions"),
    Do(&["session.toggle"], "open"),
    Do(&["terminal.insert"], "insert"),
    HALF,
];
const READING: &[H] = &[
    Do(&["list.next", "list.prev"], "scroll"),
    Do(&["list.first"], "first"),
    Do(&["list.last"], "newest"),
    Do(&["watch.pick_kinds"], "filter"),
    Do(&["watch.search"], "search"),
    Do(&["watch.toggle_fold"], "show or fold"),
    Do(&["watch.next_failed"], "next failure"),
    Do(&["watch.answer"], "answer"),
    Do(&["session.watch@terminal"], "terminals"),
];
const SESSIONS: &[H] = &[
    Do(&["terminal.insert"], "insert"),
    Do(&["session.watch"], "watch or attach"),
    HALF,
    Do(&["session.prev", "session.next"], "session"),
    Do(&["list.next", "list.prev"], "buttons"),
    Do(&["session.toggle"], "open or close"),
    Do(&["session.only"], "only this"),
    Do(&["pane.detach"], "detach"),
    Do(&["terminal.search"], "find"),
];

const ACTIVITY: &[H] = &[
    Fixed(J_K, "event"),
    Fixed("⏎", "open"),
    Do(&["activity.next_tab"], "usage"),
    Do(&["activity.details"], "details"),
    Do(&["activity.kind"], "kind"),
    Do(&["activity.status"], "status"),
    Do(
        &["activity.project", "activity.task", "activity.agent"],
        "project, task, agent",
    ),
    Do(&["activity.minimal"], "minimal"),
    Do(&["activity.search"], "search"),
    Do(&["activity.copy"], "copy"),
    Do(&["activity.clear"], "clear the filters"),
    PALETTE,
];
const USAGE: &[H] = &[
    Do(&["usage.next_tab"], "activity"),
    Do(
        &[
            "usage.measure:tokens",
            "usage.measure:time",
            "usage.measure:cost",
            "usage.measure:runs",
        ],
        "measure",
    ),
    Do(&["usage.range"], "range"),
    Do(
        &[
            "usage.project",
            "usage.workspace",
            "usage.agent",
            "usage.model",
        ],
        "filters",
    ),
    Do(&["usage.list"], "list"),
    Do(&["usage.group"], "group"),
    Fixed(J_K, "row"),
    Fixed("⏎", "open"),
    Do(&["usage.prices"], "prices"),
    Do(&["usage.export"], "export"),
    Do(&["usage.range_back"], "previous range"),
    Do(&["usage.clear"], "clear the filters"),
    PALETTE,
];

const PROJECT: &[H] = &[
    Fixed(J_K, "project"),
    Do(&["projects.next_tab"], "next tab"),
    Do(&["projects.new"], "open a folder"),
    Do(&["projects.workspace"], "add workspace"),
    Do(&["projects.edit"], "edit"),
    Do(&["projects.more", "projects.fewer"], "tasks at once"),
    Fixed("[ ]", "workspace"),
    Do(&["projects.verify"], "verify"),
    Do(&["projects.agents"], "agent row"),
    Fixed("1–9", "agent"),
    Do(&["projects.archive"], "archive"),
];
const SOURCES: &[H] = &[
    Fixed(J_K, "source"),
    Fixed("[ ]", "project"),
    Do(&["projects.next_tab"], "next tab"),
    Do(&["projects.new"], "new source"),
    Do(&["projects.edit"], "edit"),
    Do(&["projects.preview"], "preview import"),
    Do(&["projects.archive"], "archive"),
];
const PIPELINE: &[H] = &[
    Fixed(J_K, "row"),
    Fixed("⏎", "change"),
    Fixed("[ ]", "project"),
    Do(&["projects.next_tab"], "next tab"),
];

const AGENTS: &[H] = &[
    Fixed(J_K, "agent"),
    Fixed("1–5", "section"),
    Do(&["agents.new"], "new agent"),
    Do(&["agents.edit"], "edit"),
    Do(&["agents.avatar"], "avatar"),
    Fixed("h l", "character"),
    Do(&["agents.color"], "colour"),
    Do(&["agents.role"], "role"),
    Do(&["agents.disable"], "disable"),
    Do(&["agents.archive"], "archive"),
    Do(&["agents.reset"], "reset a built-in one"),
    Do(&["agents.cli"], "CLI"),
    Do(
        &["agents.sessions_fewer", "agents.sessions_more"],
        "sessions",
    ),
    Do(&["agents.rank_up", "agents.rank_down"], "rank"),
    Do(&["agents.color_edit"], "type a colour"),
    Do(&["agents.role_back"], "previous role"),
];

const SECTION: H = Fixed("[ ]", "section");
const ROWS: H = Fixed(J_K, "row");
const CHANGE: H = Fixed("h l", "change");
const GENERAL: &[H] = &[
    ROWS,
    CHANGE,
    Do(&["settings.reset"], "reset this one"),
    Do(&["settings.reset_all"], "reset all"),
    SECTION,
    PALETTE,
];
const AUTOMATION: &[H] = &[
    ROWS,
    CHANGE,
    Do(&["settings.scope"], "global or project"),
    SECTION,
    PALETTE,
];
const SETTINGS_SESSIONS: &[H] = &[ROWS, CHANGE, SECTION, PALETTE];
const KEYBINDINGS: &[H] = &[
    ROWS,
    Fixed("⏎", "change"),
    Do(&["settings.new"], "add keys"),
    Fixed("␣", "on or off"),
    Do(&["settings.reset"], "reset"),
    Do(&["settings.reset_all"], "reset all"),
    Do(&["settings.find"], "find"),
    Do(&["settings.lookup"], "look up a key"),
    Do(&["settings.filter"], "filter"),
    Fixed("h l", "place"),
    Do(&["settings.preset"], "preset"),
    SECTION,
];
const THEMES: &[H] = &[
    Fixed("h j k l", "theme"),
    Fixed("⏎", "use"),
    Do(&["settings.accent"], "accent"),
    Do(&["settings.follow_system"], "follow the system"),
    Do(&["settings.filter"], "filter"),
    Do(&["settings.find"], "find"),
    SECTION,
    PALETTE,
];
const DATA: &[H] = &[
    Fixed(J_K, "backup"),
    Fixed("- +", "keep for"),
    Do(&["settings.backup"], "back up"),
    Fixed("⏎", "restore"),
    Do(&["settings.remove"], "delete"),
    Do(&["settings.edit"], "export"),
    Do(&["settings.refresh"], "read again"),
    Do(&["settings.restart"], "restart takod"),
    Do(&["settings.find"], "find a table"),
    SECTION,
];
const TYPES: &[H] = &[
    Fixed(J_K, "type"),
    Do(&["settings.new"], "new"),
    Do(&["settings.edit"], "edit"),
    Do(&["settings.duplicate"], "duplicate"),
    Do(&["settings.remove"], "archive"),
    SECTION,
    PALETTE,
];
const WORKFLOWS: &[H] = &[
    Fixed(J_K, "workflow"),
    Fixed("⏎", "go in"),
    Do(&["settings.duplicate"], "copy to edit"),
    Do(&["settings.duplicate_project"], "copy for this project"),
    Do(&["settings.test"], "dry run"),
    Do(&["settings.new"], "new role or stage type"),
    Do(&["settings.remove"], "archive"),
    SECTION,
    PALETTE,
];
const TEMPLATES: &[H] = &[
    Fixed(J_K, "moment"),
    Fixed("h l", "template"),
    Do(&["settings.use"], "use"),
    Do(&["settings.new"], "new"),
    Do(&["settings.edit"], "edit"),
    Do(&["settings.duplicate"], "duplicate"),
    Do(&["settings.reset"], "reset"),
    Do(&["settings.remove"], "archive"),
    Do(&["settings.filter"], "find a moment"),
    Do(&["settings.find"], "find a variable"),
    SECTION,
];
const CLIS: &[H] = &[
    Fixed(J_K, "CLI"),
    Do(&["settings.new"], "new"),
    Do(&["settings.edit"], "edit"),
    Do(&["settings.duplicate"], "duplicate"),
    Do(&["settings.test"], "test"),
    Do(&["settings.patterns"], "patterns"),
    Do(&["settings.transcript"], "transcript"),
    Do(&["settings.reset"], "reset"),
    Do(&["settings.remove"], "archive"),
    Do(&["settings.find"], "find"),
    SECTION,
];
const EDITOR: &[H] = &[
    Fixed("h j k l", "move"),
    Fixed("⏎", "details"),
    Do(&["workflow.add_stage"], "add stage"),
    Do(&["workflow.delete"], "delete"),
    Do(&["workflow.undo"], "undo"),
    Do(&["workflow.redo"], "redo"),
    Do(&["workflow.save"], "save"),
    Do(&["workflow.publish"], "publish"),
    Do(&["workflow.add_edge"], "hand-off"),
    Do(&["workflow.mark"], "mark"),
    Do(&["workflow.group"], "group"),
    Do(
        &["workflow.profile:prev", "workflow.profile:next"],
        "profile",
    ),
    Do(&["workflow.dry_run"], "dry run"),
    Fixed("esc", "back"),
];
/// A built-in workflow is read: its hints are what reading needs.
const READ_ONLY: &[H] = &[
    Fixed("h j k l", "move"),
    Fixed("⏎", "exact text"),
    Do(
        &["workflow.profile:prev", "workflow.profile:next"],
        "profile",
    ),
    Do(&["workflow.dry_run"], "dry run"),
    Do(&["workflow.duplicate:global"], "copy to edit"),
    Do(&["workflow.duplicate:project"], "copy for this project"),
    Fixed("esc", "back"),
];

const fn table(context: &'static str, hints: &'static [H]) -> Table {
    Table { context, hints }
}

/// A task tab's hints: `waits` when something there waits for you, `graph` when Progress shows
/// its graph.
/// `asks` is set when something waits for you there: true for a stuck task.
pub(crate) fn of_tab(tab: Tab, asks: Option<bool>, graph: bool) -> Table {
    table(
        "task",
        match tab {
            Tab::Progress if asks == Some(true) => TASK_STUCK,
            Tab::Progress if asks.is_some() => TASK_WAITS,
            Tab::Progress if graph => TASK_GRAPH,
            Tab::Progress => TASK_LINE,
            Tab::Overview if asks == Some(true) => OVERVIEW_STUCK,
            Tab::Overview if asks.is_some() => OVERVIEW_WAITS,
            Tab::Overview => OVERVIEW,
            Tab::Changes => CHANGES,
        },
    )
}

/// A Settings section's hints.
pub(crate) fn of_section(at: usize) -> Table {
    table(
        "settings",
        match at {
            settings::GENERAL => GENERAL,
            settings::AUTOMATION => AUTOMATION,
            settings::SESSIONS => SETTINGS_SESSIONS,
            settings::KEYS => KEYBINDINGS,
            settings::THEMES => THEMES,
            settings::DATA => DATA,
            settings::TYPES => TYPES,
            settings::WORKFLOWS => WORKFLOWS,
            settings::TEMPLATES => TEMPLATES,
            _ => CLIS,
        },
    )
}

/// What Needs you lists for what is asked: an approval's type, or nothing to decide.
fn of_need(asked: Option<&str>) -> Table {
    table(
        "approval",
        match asked {
            None => NEEDS_NONE,
            Some("problem") => NEEDS_PROBLEM,
            Some("merge") => NEEDS_MERGE,
            Some("plan") => NEEDS_PLAN,
            Some("task") => NEEDS_TASK,
            Some("clarification") => NEEDS_QUESTION,
            Some("blocker") => NEEDS_BLOCKER,
            Some("permission") => NEEDS_PERMISSION,
            Some(_) => NEEDS_STAGE,
        },
    )
}

/// The registry id of `id` as a table in `context` writes it.
pub(crate) fn full_id(id: &str, context: &str) -> String {
    match id.split_once('@') {
        Some((id, "global")) => id.to_owned(),
        Some(_) => id.to_owned(),
        // The Dashboard's commands keep their bare ids.
        None if context == "dashboard" => id.to_owned(),
        None => format!("{id}@{context}"),
    }
}

/// `1 2 3 4` as `1–4`; anything else one after the other.
fn together(keys: &[String]) -> String {
    let digit = |k: &String| k.parse::<u8>().ok().filter(|_| k.len() == 1);
    let run = keys.len() > 1
        && keys
            .windows(2)
            .all(|w| matches!((digit(&w[0]), digit(&w[1])), (Some(a), Some(b)) if b == a + 1));
    match (run, keys.first(), keys.last()) {
        (true, Some(a), Some(b)) => format!("{a}–{b}"),
        _ => keys.join(" "),
    }
}

/// `table`'s hints with the keys `map` has for them; a command without a key is left out.
pub(crate) fn shown(table: Table, map: &Keymap) -> Vec<Shown> {
    table
        .hints
        .iter()
        .filter_map(|h| match h {
            Fixed(keys, what) => Some(Shown {
                keys: if cfg!(target_os = "macos") {
                    (*keys).to_owned()
                } else {
                    keys.replace('⌘', "⌃")
                },
                what,
                fixed: true,
            }),
            Do(ids, what) => {
                let keys: Vec<String> = ids
                    .iter()
                    .filter_map(|id| map.hint(&full_id(id, table.context)))
                    .collect();
                (!keys.is_empty()).then(|| Shown {
                    keys: together(&keys),
                    what,
                    fixed: false,
                })
            }
        })
        .collect()
}

/// The contexts whose commands do something only where the screen's table lists them.
const LISTED: [&str; 6] = [
    "start", "activity", "usage", "projects", "agents", "settings",
];

/// The task tabs a command is only for; `None` when every tab has it.
fn tabs_of(command: &str) -> Option<&'static [Tab]> {
    Some(match command {
        "task.attempt" | "task.run" | "task.brief" | "task.retry" | "task.reassign"
        | "task.skip" | "task.resume" | "task.view" | "task.turn" | "task.fit" | "task.zoom_in"
        | "task.zoom_out" | "task.filter" => &[Tab::Progress],
        "task.source" => &[Tab::Overview],
        "task.copy" | "task.copy_branch" | "task.stage" => &[Tab::Changes],
        _ => return None,
    })
}

impl TakoApp {
    /// The hints of what is on show.
    pub(crate) fn hint_table(&self) -> Table {
        if self.embedded().is_some() {
            return table("global", EMBEDDED);
        }
        if let Some(form) = &self.new_task {
            use crate::new_task::model::Field;
            return table(
                "global",
                match form.focus {
                    Field::Goal => NEW_TASK,
                    Field::Autonomy => NEW_TASK_LEVEL,
                    _ => NEW_TASK_CHIP,
                },
            );
        }
        if self.picker.is_some() {
            return table("global", PICKER);
        }
        if self.avatar_open() {
            return table("global", AVATARS);
        }
        if self.palette.is_some() {
            return table("global", PALETTE_OPEN);
        }
        self.screen_table()
    }

    /// The hints of the screen itself, whatever is open over it.
    fn screen_table(&self) -> Table {
        if self.on_start() {
            let typing = self.start.path.is_some();
            return table("start", if typing { START_PATH } else { START });
        }
        if let Some(ready) = self.ready() {
            let rows = ready.row.is_some();
            return table("global", if rows { READY_ROWS } else { READY });
        }
        if self.on_detail() {
            let tab = self.detail.as_ref().map(|d| d.tab).unwrap_or_default();
            return of_tab(tab, self.page_waits(), self.on_graph());
        }
        match self.shell.destination {
            Destination::Dashboard => table(
                "dashboard",
                match self.dashboard_asked().as_deref() {
                    None => DASHBOARD,
                    Some("problem") => DASH_PROBLEM,
                    Some("merge") => DASH_MERGE,
                    Some("plan") => DASH_PLAN,
                    Some("task") => DASH_TASK,
                    Some("clarification") => DASH_QUESTION,
                    Some("blocker") => DASH_BLOCKER,
                    Some("permission") => DASH_PERMISSION,
                    Some(_) => DASH_STAGE,
                },
            ),
            // What a, c and x do depends on what is asked, as the buttons say.
            Destination::NeedsYou if self.needs.typing => table("approval", NEEDS_WRITING),
            Destination::NeedsYou if self.needs_picking() => table("approval", NEEDS_AGENTS),
            Destination::NeedsYou => {
                let selected = self.needs_selected();
                of_need(selected.as_ref().map(|(_, i)| i.kind()))
            }
            Destination::Tasks if self.tasks.view == crate::tasks::model::View::List => {
                table("task_list", TASK_LIST)
            }
            Destination::Tasks => table("task_list", BOARD),
            Destination::Sessions if self.no_sessions() => table("terminal", NEEDS_NONE),
            Destination::Sessions if self.term_typing() => table("terminal", TYPING),
            Destination::Sessions if self.sessions.zone == Zone::Modes => table("terminal", MODES),
            Destination::Sessions if self.pane_reading() => table("watch", READING),
            Destination::Sessions => table("terminal", SESSIONS),
            Destination::Activity => table("activity", ACTIVITY),
            Destination::Usage => table("usage", USAGE),
            Destination::Projects => table(
                "projects",
                match self.projects_ui.tab {
                    crate::projects::Tab::Overview => PROJECT,
                    crate::projects::Tab::Sources => SOURCES,
                    crate::projects::Tab::Delivery => PIPELINE,
                },
            ),
            Destination::Agents => table("agents", AGENTS),
            Destination::Settings if self.on_workflows() && self.workflows.editing => {
                let read = self.workflows.ed.as_ref().is_some_and(|ed| ed.read_only);
                table("workflow", if read { READ_ONLY } else { EDITOR })
            }
            Destination::Settings => of_section(self.settings_ui.section),
        }
    }

    /// Whether `c`, a command of the screen on show, does something there now.
    pub(crate) fn page_applies(&self, c: &Command) -> bool {
        if c.context == "task" {
            let tab = self.detail.as_ref().map(|d| d.tab).unwrap_or_default();
            // The graph's own keys do nothing on the lines, and the other way round.
            let own = match c.command {
                "task.turn" | "task.fit" | "task.zoom_in" | "task.zoom_out" => self.on_graph(),
                "task.filter" => !self.on_graph(),
                _ => true,
            };
            return own && tabs_of(c.command).is_none_or(|tabs| tabs.contains(&tab));
        }
        // What a request can be answered with depends on what it asks.
        let asks = c.context == "approval" && c.command.starts_with("approval.");
        if !LISTED.contains(&c.context) && !asks {
            return true;
        }
        let table = self.screen_table();
        let id = c.id();
        table.context == c.context
            && table.hints.iter().any(|h| match h {
                Do(ids, _) => ids.iter().any(|x| full_id(x, table.context) == id),
                Fixed(..) => false,
            })
    }

    /// Runs the command `ks` is bound to, when it is one a screen takes by name; true when it
    /// was used.
    pub(super) fn page_stroke(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        self.page_contexts().into_iter().any(|context| {
            self.keymap.stroke(ks, context).is_some_and(|c| {
                let arg = c.arg.map_or("", |(_, arg)| arg);
                self.page_run(c.command, arg, cx)
            })
        })
    }

    /// Runs the screen command `command`; false when the screen on show has none such, or it
    /// is one that has an action of its own.
    pub(crate) fn page_run(&mut self, command: &str, arg: &str, cx: &mut Context<Self>) -> bool {
        let Some((area, verb)) = command.split_once('.') else {
            return false;
        };
        match (area, verb) {
            ("project", "open") => {
                self.open_start(cx);
                return true;
            }
            ("settings", "open") => return self.open_section(arg, cx),
            ("start", _) => return self.on_start() && self.start_run(verb, cx),
            _ => {}
        }
        let used = match area {
            "task" if self.on_detail() => self.detail_run(verb, arg, cx),
            _ if self.on_detail() => false,
            "board" if self.on_tasks() && matches!(verb, "start" | "backlog") => {
                let to = if verb == "start" {
                    Place::Queued
                } else {
                    Place::Backlog
                };
                self.tasks_to(to, cx);
                true
            }
            "dashboard" if self.on_dashboard() && verb == "measure" => {
                self.dash.by_tokens = !self.dash.by_tokens;
                true
            }
            "approval" if self.on_needs() => self.needs_run(verb, arg, cx),
            "activity" if self.on_activity() => self.activity_run(verb, cx),
            "usage" if self.on_usage() => self.usage_command(verb, arg, cx),
            "projects" if self.on_projects() => self.projects_run(verb, cx),
            "agents" if self.on_agents() => self.agents_run(verb, cx),
            "settings" if self.on_settings() => self.settings_run(verb, cx),
            _ => false,
        };
        if used {
            cx.notify();
        }
        used
    }

    /// The keys a screen command is on, as the app shows them; empty when it has none.
    pub(crate) fn keys_of(&self, id: &str) -> String {
        self.key_hint(id).unwrap_or_default()
    }
}

/// Tables that aren't picked by a value a test can count through.
#[cfg(test)]
fn others() -> Vec<Table> {
    let mut all: Vec<Table> = [
        EMBEDDED,
        NEW_TASK,
        NEW_TASK_CHIP,
        NEW_TASK_LEVEL,
        READY,
        READY_ROWS,
        PICKER,
        AVATARS,
        PALETTE_OPEN,
    ]
    .map(|h| table("global", h))
    .into();
    all.extend([
        table("start", START),
        table("start", START_PATH),
        table("dashboard", DASHBOARD),
        table("task_list", TASK_LIST),
        table("task_list", BOARD),
        table("terminal", TYPING),
        table("terminal", MODES),
        table("watch", READING),
        table("terminal", SESSIONS),
        table("activity", ACTIVITY),
        table("usage", USAGE),
        table("projects", PROJECT),
        table("projects", SOURCES),
        table("projects", PIPELINE),
        table("agents", AGENTS),
        table("workflow", EDITOR),
        table("workflow", READ_ONLY),
    ]);
    for asked in [
        "problem",
        "merge",
        "plan",
        "task",
        "clarification",
        "blocker",
        "permission",
        "work",
    ] {
        all.push(of_need(Some(asked)));
    }
    all.extend([
        of_need(None),
        table("approval", NEEDS_WRITING),
        table("approval", NEEDS_AGENTS),
    ]);
    all
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;
    use serde_json::json;

    use super::super::registry::{COMMANDS, by_id};
    use super::*;
    use crate::store::{Setup, Update};

    fn tables() -> Vec<Table> {
        let mut all = others();
        for tab in Tab::ALL {
            all.extend(
                [
                    (None, false),
                    (Some(false), false),
                    (Some(true), false),
                    (None, true),
                ]
                .map(|(w, g)| of_tab(tab, w, g)),
            );
        }
        all.extend((0..settings::SECTIONS.len()).map(of_section));
        all
    }

    /// Every hint names a command that exists, in a context the screen has, on a key that runs
    /// it there: with the Vim keys, the Mac keys, and after you move one.
    #[test]
    fn every_hint_is_a_bound_command() {
        // These have Escape, which is fixed.
        const NO_KEY: [&str; 2] = ["activity.clear@activity", "usage.clear@usage"];
        for preset in ["vim", "mac"] {
            let map = Keymap::builtin(preset);
            assert_eq!(map.refused, Vec::<String>::new(), "{preset}");
            for t in tables() {
                for h in t.hints {
                    let Do(ids, what) = h else { continue };
                    for id in *ids {
                        let id = full_id(id, t.context);
                        let c = by_id(&id).unwrap_or_else(|| panic!("no command {id}"));
                        assert!(
                            c.context == t.context
                                || c.context == "global"
                                // The Sessions screen's keys work around a page.
                                || (t.context, c.context) == ("watch", "terminal"),
                            "{id} on {}",
                            t.context
                        );
                        // The Mac keys leave some commands of the older screens to the menus.
                        let bound = map.bindings().iter().any(|b| b.target() == Some(c));
                        assert!(
                            bound || preset == "mac" || NO_KEY.contains(&id.as_str()),
                            "{preset}: {what} ({id}) has no key"
                        );
                        assert_eq!(map.hint(&id).is_some(), bound, "{id}");
                    }
                }
            }
        }
    }

    /// `a` only ever approves (or answers, which is how a question is approved) and `x` only
    /// ever rejects or removes, on every screen and with both presets.
    #[test]
    fn a_approves_and_x_removes_everywhere() {
        const REMOVES: [&str; 8] = [
            "approval.deny",
            "task.cancel",
            "task.archive",
            "projects.archive",
            "agents.archive",
            "settings.remove",
            "workflow.delete",
            "workflow.discard_draft",
        ];
        for preset in ["vim", "mac"] {
            for b in Keymap::builtin(preset).bindings() {
                // The leader's own sequences (space g a) are apart from the screens' keys.
                if b.is_leader() {
                    continue;
                }
                for stroke in b.strokes() {
                    match stroke {
                        "a" => assert!(
                            ["approval.approve", "board.start"].contains(&b.command.as_str()),
                            "{b:?}"
                        ),
                        "x" | "X" => assert!(REMOVES.contains(&b.command.as_str()), "{b:?}"),
                        _ => {}
                    }
                }
            }
        }
        for t in tables() {
            for h in t.hints {
                if let Fixed(keys, what) = h {
                    assert!(
                        !keys.split(' ').any(|k| k == "a" || k == "x"),
                        "{keys}: {what}"
                    );
                }
            }
        }
    }

    /// Every command a screen takes by name is listed somewhere, or the palette never shows it.
    #[test]
    fn every_page_command_is_listed() {
        let listed: Vec<String> = tables()
            .iter()
            .flat_map(|t| {
                t.hints.iter().flat_map(|h| match h {
                    Do(ids, _) => ids.iter().map(|id| full_id(id, t.context)).collect(),
                    Fixed(..) => Vec::new(),
                })
            })
            .collect();
        for c in COMMANDS.iter().filter(|c| LISTED.contains(&c.context)) {
            assert!(listed.contains(&c.id()), "{} is listed nowhere", c.id());
        }
    }

    #[test]
    fn keys_in_a_row_show_as_a_range() {
        let k = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(together(&k("1 2 3 4")), "1–4");
        assert_eq!(together(&k("1 3")), "1 3");
        assert_eq!(together(&k("5")), "5");
        assert_eq!(together(&k("j k")), "j k");
    }

    /// What a hint's written keys are as keystrokes: `J K`, `1–9`, `⏎`.
    fn strokes(keys: &str) -> Vec<Keystroke> {
        keys.split(' ')
            .flat_map(|k| match k.split_once('–') {
                Some((a, b)) => {
                    let n = |s: &str| s.parse::<u32>().unwrap();
                    (n(a)..=n(b)).map(|i| i.to_string()).collect()
                }
                None => vec![k.to_owned()],
            })
            .map(|k| match k.as_str() {
                "⏎" => Keystroke::parse("enter").unwrap(),
                "␣" => Keystroke::parse("space").unwrap(),
                k => {
                    let low = k.to_lowercase();
                    let mut ks = Keystroke::parse_with_os(&low, gpui::OperatingSystem::Unknown)
                        .ok()
                        .unwrap();
                    ks.modifiers.shift = k != low;
                    ks.key_char = Some(k.to_owned());
                    ks
                }
            })
            .collect()
    }

    fn setup() -> Setup {
        Setup {
            agents: vec![json!({"id": "a1", "name": "Nova", "code_name": "nova",
                                "role": "developer", "status": "active", "rank": 2,
                                "cli_adapter_id": "c1", "permissions_json": "{}",
                                "max_concurrent_sessions": 2})],
            cli_adapters: vec![json!({"id": "c1", "code": "claude", "launch_cmd": "claude"})],
            projects: vec![json!({"id": "p1", "name": "Shop", "key_prefix": "SHOP"})],
            ..Setup::default()
        }
    }

    /// The keys no table holds do something too: every screen, tab and section takes the ones
    /// its hints list.
    #[gpui::test]
    fn every_fixed_key_is_taken(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (control, _asked) = crate::connection::Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Setup(Box::new(setup()))).unwrap();
        cx.run_until_parked();
        let mut places: Vec<(Destination, usize)> = [
            Destination::Activity,
            Destination::Usage,
            Destination::Agents,
        ]
        .map(|d| (d, 0))
        .into();
        places.extend((0..3).map(|tab| (Destination::Projects, tab)));
        places.extend((0..settings::SECTIONS.len()).map(|at| (Destination::Settings, at)));
        for (to, at) in places {
            let show = |app: &mut TakoApp, cx: &mut Context<TakoApp>| {
                app.go(to, cx);
                app.projects_ui.tab = crate::projects::Tab::ALL[at.min(2)];
                app.settings_ui.section = at;
                app.settings_ui.form = None;
                app.settings_ui.recording = None;
                app.confirm = None;
            };
            view.update(cx, show);
            let hints = view.read_with(cx, |app, _| app.screen_table().hints);
            for h in hints {
                let Fixed(keys, what) = h else { continue };
                for ks in strokes(keys) {
                    view.update(cx, show);
                    let taken = cx.update(|window, cx| {
                        view.update(cx, |app, cx| app.intercept(&ks, &[], window, cx))
                    });
                    assert!(taken, "{to:?} {at}: {ks:?} ({what})");
                }
            }
        }
    }

    /// A key moved in Settings runs the command there, and the hint follows it.
    #[gpui::test]
    fn a_page_key_can_be_moved(cx: &mut TestAppContext) {
        let (_tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        view.update(cx, |app, cx| {
            let mut rows = super::super::bindings::preset("vim").unwrap();
            for r in &mut rows {
                if r.command == "activity.minimal" {
                    r.keys = "Q".into();
                }
            }
            app.set_keymap(Keymap::load(rows, "space"), cx);
            app.go(Destination::Activity, cx);
        });
        cx.simulate_keystrokes("m");
        assert!(!view.read_with(cx, |app, _| app.activity.filters.minimal));
        cx.simulate_keystrokes("shift-q");
        view.read_with(cx, |app, _| {
            assert!(app.activity.filters.minimal);
            let hints = shown(app.hint_table(), &app.keymap);
            assert!(hints.iter().any(|h| h.keys == "Q" && h.what == "minimal"));
            assert!(
                app.palette_items().iter().any(|i| {
                    i.label == "Minimal or full rows" && i.keys.as_deref() == Some("Q")
                })
            );
        });
    }
}
