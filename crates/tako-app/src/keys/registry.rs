//! The action registry: every command the app can run, with its id, title, group and context.
//! Key bindings, the leader and the command palette all resolve to these entries, so a command
//! that isn't here can't be bound or found.

use gpui::Action;
use serde_json::Value;

use crate::shell::actions::{
    About, Approve, ArchiveSelected, AttachAgents, CloseWindow, ColumnNext, ColumnPrev,
    CycleSidePanel, CycleSidebar, CycleSort, Deny, EditField, FilterList, GoActivity, GoAgents,
    GoBack, GoDashboard, GoForward, GoInbox, GoNeedsYou, GoProjects, GoSessions, GoSettings,
    GoTasks, GoUsage, Hide, HideOthers, ListFirst, ListLast, ListNext, ListPrev, Minimize, NewTask,
    OpenApproval, OpenInEditor, OpenLeader, OpenPalette, OpenShell, OpenTask, PickOption1,
    PickOption2, PickTheme, PriorityDown, PriorityUp, QueueDown, QueueUp, Quit, RequestChanges,
    RevealWorktree, ScrollBottom, ScrollDown, ScrollHalfDown, ScrollHalfUp, ScrollPageDown,
    ScrollPageUp, ScrollTop, ScrollUp, ShowAll, StartDaemon, SwitchProject, ToggleActiveOnly,
    ToggleArchived, ToggleBoardView, WriteNote, Zoom,
};
use crate::shell::actions::{
    GoWatch, PaneReadOnly, WatchAnswer, WatchCopy, WatchFold, WatchFollow, WatchKinds,
    WatchNextFailed, WatchNextTab, WatchOnlyFailed, WatchOpenFile, WatchPrevTab, WatchSearch,
    WatchToggleView,
};
use crate::shell::actions::{
    LayoutCycle, PaneDetach, PaneDown, PaneEarlier, PaneLater, PaneLeft, PaneRight, PaneUp,
    PaneZoom, RestartSession, ResumeSession, SessionFilter, SessionNext, SessionOnly, SessionPrev,
    SessionToggle, SessionWatch, StopSession, TerminalCopy, TerminalInsert, TerminalLeave,
    TerminalPaste, TerminalSearch,
};
use crate::shell::actions::{
    WorkflowAddEdge, WorkflowAddStage, WorkflowBuiltinTemplate, WorkflowDelete,
    WorkflowDiscardDraft, WorkflowDryRun, WorkflowDuplicate, WorkflowDuplicateProject,
    WorkflowGroup, WorkflowMark, WorkflowMoveEarlier, WorkflowMoveLater, WorkflowPreviewTemplate,
    WorkflowProfileNext, WorkflowProfilePrev, WorkflowPublish, WorkflowSameAsBalanced,
    WorkflowUngroup,
};
use crate::shell::nav::Destination;

/// One command.
#[derive(Debug)]
pub(crate) struct Command {
    /// The keybinding table's command name (`nav.go`).
    pub(crate) command: &'static str,
    /// The one argument that tells same-named commands apart (`screen = "tasks"`).
    pub(crate) arg: Option<(&'static str, &'static str)>,
    /// What the palette and the which-key panel show.
    pub(crate) title: &'static str,
    /// The palette group.
    pub(crate) group: &'static str,
    /// Where it applies: a keybinding context (`global`, or a screen's, like `dashboard`).
    pub(crate) context: &'static str,
    /// The sidebar icon it borrows, if any.
    pub(crate) destination: Option<Destination>,
    /// Builds the GPUI action that runs it.
    pub(crate) action: fn() -> Box<dyn Action>,
}

impl PartialEq for Command {
    fn eq(&self, other: &Self) -> bool {
        self.command == other.command && self.arg == other.arg
    }
}

impl Command {
    /// A stable id: the command, with its argument when it has one (`nav.go:tasks`).
    #[must_use]
    pub(crate) fn id(&self) -> String {
        let id = match self.arg {
            Some((_, v)) => format!("{}:{v}", self.command),
            None => self.command.to_owned(),
        };
        // The same command on two screens is two entries (`list.next@task_list`). The
        // Dashboard's came first and keep their bare ids.
        match self.context {
            "global" | "dashboard" => id,
            c => format!("{id}@{c}"),
        }
    }

    /// Whether a keybinding row's command and arguments name this entry.
    #[must_use]
    pub(crate) fn matches(&self, command: &str, args: Option<&Value>) -> bool {
        self.command == command
            && self.arg.is_none_or(|(k, v)| {
                // Arguments are strings (`screen = "tasks"`) or numbers (`option = 1`).
                match args.and_then(|a| a.get(k)) {
                    Some(Value::String(s)) => s == v,
                    Some(Value::Number(n)) => n.to_string() == v,
                    _ => false,
                }
            })
    }
}

const fn go(
    screen: &'static str,
    title: &'static str,
    d: Destination,
    action: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        command: "nav.go",
        arg: Some(("screen", screen)),
        title,
        group: "Go to",
        context: "global",
        destination: Some(d),
        action,
    }
}

const fn cmd(
    command: &'static str,
    title: &'static str,
    group: &'static str,
    action: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        command,
        arg: None,
        title,
        group,
        context: "global",
        destination: None,
        action,
    }
}

const fn on(
    context: &'static str,
    command: &'static str,
    title: &'static str,
    action: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        command,
        arg: None,
        title,
        group: "This screen",
        context,
        destination: None,
        action,
    }
}

const fn with(
    context: &'static str,
    command: &'static str,
    arg: (&'static str, &'static str),
    title: &'static str,
    action: fn() -> Box<dyn Action>,
) -> Command {
    Command {
        command,
        arg: Some(arg),
        title,
        group: "This screen",
        context,
        destination: None,
        action,
    }
}

/// Every command, in palette order.
pub(crate) const COMMANDS: &[Command] = &[
    go("dashboard", "Dashboard", Destination::Dashboard, || {
        Box::new(GoDashboard)
    }),
    go("inbox", "Needs you", Destination::NeedsYou, || {
        Box::new(GoNeedsYou)
    }),
    go("tasks", "Tasks", Destination::Tasks, || Box::new(GoTasks)),
    go("intake", "Inbox", Destination::Inbox, || Box::new(GoInbox)),
    go("sessions", "Sessions", Destination::Sessions, || {
        Box::new(GoSessions)
    }),
    go("activity", "Activity", Destination::Activity, || {
        Box::new(GoActivity)
    }),
    go("usage", "Usage", Destination::Usage, || Box::new(GoUsage)),
    go("projects", "Projects", Destination::Projects, || {
        Box::new(GoProjects)
    }),
    go("agents", "Agents", Destination::Agents, || {
        Box::new(GoAgents)
    }),
    go("settings", "Settings", Destination::Settings, || {
        Box::new(GoSettings)
    }),
    cmd("task.new", "New task", "Tasks", || Box::new(NewTask)),
    cmd("nav.back", "Go back", "Go to", || Box::new(GoBack)),
    cmd("nav.forward", "Go forward", "Go to", || Box::new(GoForward)),
    cmd("theme.pick", "Pick a theme", "View", || Box::new(PickTheme)),
    cmd(
        crate::editor::COMMAND,
        "Open the text field in your editor",
        "View",
        || Box::new(EditField),
    ),
    cmd(
        "palette.open",
        "Open the command palette",
        "Commands",
        || Box::new(OpenPalette),
    ),
    cmd("leader.open", "Show the leader keys", "Commands", || {
        Box::new(OpenLeader)
    }),
    cmd("keys.show", "Show keyboard shortcuts", "Commands", || {
        Box::new(OpenLeader)
    }),
    cmd(
        "sidebar.cycle",
        "Sidebar: full, icons or hidden",
        "View",
        || Box::new(CycleSidebar),
    ),
    cmd(
        "inspector.cycle",
        "Side panel: full, icons or hidden",
        "View",
        || Box::new(CycleSidePanel),
    ),
    cmd("archive.toggle", "Show or hide archived", "View", || {
        Box::new(ToggleArchived)
    }),
    cmd("project.switch", "Switch project", "Commands", || {
        Box::new(SwitchProject)
    }),
    cmd("daemon.start", "Start takod", "Commands", || {
        Box::new(StartDaemon)
    }),
    cmd("app.about", "About Tako", "App", || Box::new(About)),
    cmd("window.minimize", "Minimize the window", "Window", || {
        Box::new(Minimize)
    }),
    cmd("window.zoom", "Zoom the window", "Window", || {
        Box::new(Zoom)
    }),
    cmd("window.close", "Close the window", "Window", || {
        Box::new(CloseWindow)
    }),
    cmd("app.hide", "Hide Tako", "App", || Box::new(Hide)),
    cmd("app.hide_others", "Hide other apps", "App", || {
        Box::new(HideOthers)
    }),
    cmd("app.show_all", "Show all apps", "App", || Box::new(ShowAll)),
    cmd("app.quit", "Quit Tako", "App", || Box::new(Quit)),
    on("dashboard", "list.next", "Next task", || Box::new(ListNext)),
    on("dashboard", "list.prev", "Previous task", || {
        Box::new(ListPrev)
    }),
    on("dashboard", "list.first", "First task", || {
        Box::new(ListFirst)
    }),
    on("dashboard", "list.last", "Last task", || Box::new(ListLast)),
    on("dashboard", "task.open", "Open the selected task", || {
        Box::new(OpenTask)
    }),
    on(
        "dashboard",
        "filter.active_only",
        "Show only active tasks, or all",
        || Box::new(ToggleActiveOnly),
    ),
    on("task_list", "list.next", "Next task", || Box::new(ListNext)),
    on("task_list", "list.prev", "Previous task", || {
        Box::new(ListPrev)
    }),
    on("task_list", "list.first", "First task", || {
        Box::new(ListFirst)
    }),
    on("task_list", "list.last", "Last task", || Box::new(ListLast)),
    on("task_list", "task.open", "Open the selected task", || {
        Box::new(OpenTask)
    }),
    on(
        "task_list",
        "filter.active_only",
        "Show only active tasks, or all",
        || Box::new(ToggleActiveOnly),
    ),
    on("task_list", "board.toggle_view", "Board or list", || {
        Box::new(ToggleBoardView)
    }),
    on("task_list", "list.filter", "Filter tasks", || {
        Box::new(FilterList)
    }),
    on("task_list", "list.sort", "Sort the list", || {
        Box::new(CycleSort)
    }),
    on(
        "task_list",
        "board.column_prev",
        "Column to the left",
        || Box::new(ColumnPrev),
    ),
    on(
        "task_list",
        "board.column_next",
        "Column to the right",
        || Box::new(ColumnNext),
    ),
    on("task_list", "task.queue_up", "Move up the queue", || {
        Box::new(QueueUp)
    }),
    on(
        "task_list",
        "task.queue_down",
        "Move down the queue",
        || Box::new(QueueDown),
    ),
    on(
        "task_list",
        "task.priority_up",
        "Raise the priority",
        || Box::new(PriorityUp),
    ),
    on(
        "task_list",
        "task.priority_down",
        "Lower the priority",
        || Box::new(PriorityDown),
    ),
    on("task_list", "task.archive", "Archive or un-archive", || {
        Box::new(ArchiveSelected)
    }),
    on("task", "task.archive", "Archive or un-archive", || {
        Box::new(ArchiveSelected)
    }),
    on(
        "task_list",
        "session.attach",
        "Attach to its agents",
        || Box::new(AttachAgents),
    ),
    on("task", "session.attach", "Attach to its agents", || {
        Box::new(AttachAgents)
    }),
    on(
        "task",
        "session.shell",
        "Open terminals in its workspaces",
        || Box::new(OpenShell),
    ),
    on(
        "task_list",
        "session.shell",
        "Open terminals in its workspaces",
        || Box::new(OpenShell),
    ),
    on(
        "terminal",
        "session.attach",
        "Attach to the task's agents",
        || Box::new(AttachAgents),
    ),
    on(
        "terminal",
        "session.shell",
        "Open the task's terminals",
        || Box::new(OpenShell),
    ),
    on("task", "worktree.reveal", "Reveal the worktree", || {
        Box::new(RevealWorktree)
    }),
    on(
        "task",
        "worktree.editor",
        "Open the worktree in an editor",
        || Box::new(OpenInEditor),
    ),
    on("task", "approval.open", "Review its approval", || {
        Box::new(OpenApproval)
    }),
    on(
        "dashboard",
        "approval.approve",
        "Approve the selected task",
        || Box::new(Approve),
    ),
    on(
        "dashboard",
        "approval.request_changes",
        "Ask for changes on the selected task",
        || Box::new(RequestChanges),
    ),
    on(
        "dashboard",
        "approval.deny",
        "Reject the selected task's approval",
        || Box::new(Deny),
    ),
    on("approval", "list.next", "Next approval", || {
        Box::new(ListNext)
    }),
    on("approval", "list.prev", "Previous approval", || {
        Box::new(ListPrev)
    }),
    on("approval", "list.first", "First approval", || {
        Box::new(ListFirst)
    }),
    on("approval", "list.last", "Last approval", || {
        Box::new(ListLast)
    }),
    on("approval", "approval.approve", "Approve", || {
        Box::new(Approve)
    }),
    on(
        "approval",
        "approval.request_changes",
        "Ask for changes",
        || Box::new(RequestChanges),
    ),
    on("approval", "approval.deny", "Reject or deny", || {
        Box::new(Deny)
    }),
    Command {
        command: "approval.pick_option",
        arg: Some(("option", "1")),
        title: "Pick option 1",
        group: "This screen",
        context: "approval",
        destination: None,
        action: || Box::new(PickOption1),
    },
    Command {
        command: "approval.pick_option",
        arg: Some(("option", "2")),
        title: "Pick option 2",
        group: "This screen",
        context: "approval",
        destination: None,
        action: || Box::new(PickOption2),
    },
    on("approval", "approval.note", "Write a note", || {
        Box::new(WriteNote)
    }),
    on("approval", "task.open", "Open the approval's task", || {
        Box::new(OpenTask)
    }),
    on(
        "terminal",
        "terminal.insert",
        "Insert mode: keys go to the agent",
        || Box::new(TerminalInsert),
    ),
    on("terminal", "terminal.leave", "Back to Normal mode", || {
        Box::new(TerminalLeave)
    }),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "up"),
        "Scroll up a line",
        || Box::new(ScrollUp),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "down"),
        "Scroll down a line",
        || Box::new(ScrollDown),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "half_up"),
        "Scroll up half a screen",
        || Box::new(ScrollHalfUp),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "half_down"),
        "Scroll down half a screen",
        || Box::new(ScrollHalfDown),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "page_up"),
        "Scroll up a screen",
        || Box::new(ScrollPageUp),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "page_down"),
        "Scroll down a screen",
        || Box::new(ScrollPageDown),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "top"),
        "Scroll to the oldest line",
        || Box::new(ScrollTop),
    ),
    with(
        "terminal",
        "terminal.scroll",
        ("by", "bottom"),
        "Scroll to the newest line",
        || Box::new(ScrollBottom),
    ),
    on(
        "terminal",
        "session.watch",
        "Watch or attach, in place",
        || Box::new(SessionWatch),
    ),
    on("terminal", "pane.detach", "Detach the pane", || {
        Box::new(PaneDetach)
    }),
    on("terminal", "terminal.search", "Search the terminal", || {
        Box::new(TerminalSearch)
    }),
    on("terminal", "terminal.copy", "Copy the selection", || {
        Box::new(TerminalCopy)
    }),
    on(
        "terminal",
        "terminal.paste",
        "Paste into the session",
        || Box::new(TerminalPaste),
    ),
    on(
        "terminal",
        "list.next",
        "Between the sessions and Attach, Watch, Terminal",
        || Box::new(ListNext),
    ),
    on(
        "terminal",
        "list.prev",
        "Back between the sessions and Attach, Watch, Terminal",
        || Box::new(ListPrev),
    ),
    on("terminal", "list.first", "First session", || {
        Box::new(ListFirst)
    }),
    on("terminal", "list.last", "Last session", || {
        Box::new(ListLast)
    }),
    on("terminal", "session.next", "Next session", || {
        Box::new(SessionNext)
    }),
    on("terminal", "session.prev", "Previous session", || {
        Box::new(SessionPrev)
    }),
    on(
        "terminal",
        "session.toggle",
        "Open or close the pane",
        || Box::new(SessionToggle),
    ),
    on("terminal", "session.only", "Only this session", || {
        Box::new(SessionOnly)
    }),
    on("terminal", "session.filter", "Next status filter", || {
        Box::new(SessionFilter)
    }),
    on("terminal", "layout.cycle", "Next layout", || {
        Box::new(LayoutCycle)
    }),
    on("terminal", "pane.zoom", "Zoom the pane", || {
        Box::new(PaneZoom)
    }),
    with(
        "terminal",
        "pane.move",
        ("direction", "earlier"),
        "Move the pane earlier",
        || Box::new(PaneEarlier),
    ),
    with(
        "terminal",
        "pane.move",
        ("direction", "later"),
        "Move the pane later",
        || Box::new(PaneLater),
    ),
    with(
        "terminal",
        "pane.focus",
        ("direction", "left"),
        "Move the keys to the part on the left",
        || Box::new(PaneLeft),
    ),
    with(
        "terminal",
        "pane.focus",
        ("direction", "down"),
        "Move the keys to the part below",
        || Box::new(PaneDown),
    ),
    with(
        "terminal",
        "pane.focus",
        ("direction", "up"),
        "Move the keys to the part above",
        || Box::new(PaneUp),
    ),
    with(
        "terminal",
        "pane.focus",
        ("direction", "right"),
        "Move the keys to the part on the right",
        || Box::new(PaneRight),
    ),
    on("terminal", "session.stop", "Stop the session", || {
        Box::new(StopSession)
    }),
    on("terminal", "session.resume", "Resume the session", || {
        Box::new(ResumeSession)
    }),
    on("terminal", "session.restart", "Restart the session", || {
        Box::new(RestartSession)
    }),
    on(
        "terminal",
        "pane.read_only",
        "Watch or attach this pane",
        || Box::new(PaneReadOnly),
    ),
    Command {
        command: "nav.go",
        arg: Some(("screen", "watch")),
        title: "Sessions in Watch mode",
        group: "Go to",
        context: "global",
        destination: None,
        action: || Box::new(GoWatch),
    },
    on("dashboard", "session.watch", "Watch its agents", || {
        Box::new(SessionWatch)
    }),
    on("task_list", "session.watch", "Watch its agents", || {
        Box::new(SessionWatch)
    }),
    on("task", "session.watch", "Watch its agents", || {
        Box::new(SessionWatch)
    }),
    on(
        "watch",
        "watch.toggle_view",
        "The conversation or everything",
        || Box::new(WatchToggleView),
    ),
    on(
        "watch",
        "watch.next_tab",
        "The agent's next session",
        || Box::new(WatchNextTab),
    ),
    on(
        "watch",
        "watch.prev_tab",
        "The agent's previous session",
        || Box::new(WatchPrevTab),
    ),
    on(
        "watch",
        "watch.toggle_fold",
        "Show or fold the entry",
        || Box::new(WatchFold),
    ),
    on("watch", "watch.follow_live", "Follow live entries", || {
        Box::new(WatchFollow)
    }),
    on("watch", "watch.search", "Search what the agent did", || {
        Box::new(WatchSearch)
    }),
    on("watch", "watch.pick_kinds", "Pick what shows", || {
        Box::new(WatchKinds)
    }),
    on("watch", "watch.open_file", "Open the edited file", || {
        Box::new(WatchOpenFile)
    }),
    on("watch", "watch.copy_entry", "Copy the entry", || {
        Box::new(WatchCopy)
    }),
    on("watch", "watch.next_failed", "Next failed entry", || {
        Box::new(WatchNextFailed)
    }),
    on("watch", "watch.only_failed", "Only what failed", || {
        Box::new(WatchOnlyFailed)
    }),
    on("watch", "watch.answer", "Answer the agent", || {
        Box::new(WatchAnswer)
    }),
    on("watch", "list.next", "Scroll down", || Box::new(ListNext)),
    on("watch", "list.prev", "Scroll up", || Box::new(ListPrev)),
    on("watch", "list.first", "First entry", || Box::new(ListFirst)),
    on("watch", "list.last", "Last entry", || Box::new(ListLast)),
    on("workflow", "workflow.add_stage", "Add a stage", || {
        Box::new(WorkflowAddStage)
    }),
    on("workflow", "workflow.add_edge", "Add an edge", || {
        Box::new(WorkflowAddEdge)
    }),
    on(
        "workflow",
        "workflow.mark",
        "Mark the stage for a group",
        || Box::new(WorkflowMark),
    ),
    on(
        "workflow",
        "workflow.group",
        "Group the marked stages",
        || Box::new(WorkflowGroup),
    ),
    on("workflow", "workflow.ungroup", "Ungroup", || {
        Box::new(WorkflowUngroup)
    }),
    on(
        "workflow",
        "workflow.delete",
        "Delete the selection",
        || Box::new(WorkflowDelete),
    ),
    with(
        "workflow",
        "workflow.move",
        ("direction", "earlier"),
        "Move the stage earlier",
        || Box::new(WorkflowMoveEarlier),
    ),
    with(
        "workflow",
        "workflow.move",
        ("direction", "later"),
        "Move the stage later",
        || Box::new(WorkflowMoveLater),
    ),
    with(
        "workflow",
        "workflow.profile",
        ("direction", "prev"),
        "The profile before",
        || Box::new(WorkflowProfilePrev),
    ),
    with(
        "workflow",
        "workflow.profile",
        ("direction", "next"),
        "The next profile",
        || Box::new(WorkflowProfileNext),
    ),
    on(
        "workflow",
        "workflow.same_as_balanced",
        "Use the Balanced graph, or its own",
        || Box::new(WorkflowSameAsBalanced),
    ),
    on("workflow", "workflow.dry_run", "Dry run", || {
        Box::new(WorkflowDryRun)
    }),
    with(
        "workflow",
        "workflow.duplicate",
        ("scope", "global"),
        "Duplicate the workflow",
        || Box::new(WorkflowDuplicate),
    ),
    with(
        "workflow",
        "workflow.duplicate",
        ("scope", "project"),
        "Duplicate it for this project",
        || Box::new(WorkflowDuplicateProject),
    ),
    on(
        "workflow",
        "workflow.discard_draft",
        "Drop the draft",
        || Box::new(WorkflowDiscardDraft),
    ),
    on("workflow", "workflow.publish", "Publish", || {
        Box::new(WorkflowPublish)
    }),
    on(
        "workflow",
        "workflow.preview_template",
        "Preview the template",
        || Box::new(WorkflowPreviewTemplate),
    ),
    on(
        "workflow",
        "workflow.builtin_template",
        "Use the built-in template",
        || Box::new(WorkflowBuiltinTemplate),
    ),
];

/// The registry entry a keybinding row names, if the app has that command yet.
#[must_use]
pub(crate) fn find(command: &str, args: Option<&Value>) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.matches(command, args))
}

/// The entry for a row in `context`: that screen's own entry first, else any.
#[must_use]
pub(crate) fn find_in(
    command: &str,
    args: Option<&Value>,
    context: &str,
) -> Option<&'static Command> {
    COMMANDS
        .iter()
        .find(|c| c.context == context && c.matches(command, args))
        .or_else(|| find(command, args))
}

/// The entry with this id.
#[cfg(test)]
#[must_use]
pub(crate) fn by_id(id: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.id() == id)
}

/// The Go to entry for a destination.
#[must_use]
pub(crate) fn for_destination(d: Destination) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.destination == Some(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_every_destination_has_an_entry() {
        let mut ids: Vec<_> = COMMANDS.iter().map(Command::id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len());
        for d in Destination::ALL {
            assert!(for_destination(d).is_some(), "{d:?}");
        }
        let args = serde_json::json!({ "screen": "tasks" });
        assert_eq!(
            find("nav.go", Some(&args)).map(Command::id).as_deref(),
            Some("nav.go:tasks")
        );
        assert!(find("nav.go", None).is_none());
        assert_eq!(find("task.new", None).map(|c| c.title), Some("New task"));
        assert_eq!(
            find("list.next", None).map(|c| c.context),
            Some("dashboard")
        );
        assert_eq!(
            by_id("sidebar.cycle").map(|c| c.title),
            Some("Sidebar: full, icons or hidden")
        );
    }
}
