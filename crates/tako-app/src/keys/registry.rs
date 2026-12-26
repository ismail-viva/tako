//! The action registry: every command the app can run, with its id, title, group and context.
//! Key bindings, the leader and the command palette all resolve to these entries, so a command
//! that isn't here can't be bound or found.

use gpui::Action;
use serde_json::Value;

use crate::shell::actions::{
    About, Approve, ArchiveSelected, AttachAgents, CloseWindow, ColumnNext, ColumnPrev,
    CycleSidePanel, CycleSidebar, CycleSort, Deny, EditField, FilterList, GoActivity, GoAgents,
    GoBack, GoDashboard, GoForward, GoNeedsYou, GoProjects, GoSessions, GoSettings, GoTasks,
    GoUsage, Hide, HideOthers, ListFirst, ListLast, ListNext, ListPrev, Minimize, NewTask,
    OpenApproval, OpenInEditor, OpenLeader, OpenPalette, OpenShell, OpenTask, PickTheme,
    PriorityDown, PriorityUp, QueueDown, QueueUp, Quit, RequestChanges, RevealWorktree,
    ScrollBottom, ScrollDown, ScrollHalfDown, ScrollHalfUp, ScrollPageDown, ScrollPageUp,
    ScrollTop, ScrollUp, ShowAll, StartDaemon, SwitchProject, ToggleActiveOnly, ToggleArchived,
    ToggleBoardView, WriteNote, Zoom,
};
use crate::shell::actions::{
    GoWatch, PaneReadOnly, WatchAnswer, WatchCopy, WatchFold, WatchFollow, WatchKinds,
    WatchNextFailed, WatchNextTab, WatchOnlyFailed, WatchOpenFile, WatchPrevTab, WatchSearch,
    WatchToggleView,
};
use crate::shell::actions::{
    LayoutCycle, PageKey, PaneDetach, PaneDown, PaneEarlier, PaneLater, PaneLeft, PaneRight,
    PaneUp, PaneZoom, RestartSession, ResumeSession, SessionFilter, SessionNext, SessionOnly,
    SessionPrev, SessionToggle, SessionWatch, StopSession, TerminalCopy, TerminalInsert,
    TerminalLeave, TerminalPaste, TerminalSearch,
};
use crate::shell::actions::{
    WorkflowAddEdge, WorkflowAddStage, WorkflowBuiltinTemplate, WorkflowDelete,
    WorkflowDiscardDraft, WorkflowDryRun, WorkflowDuplicate, WorkflowDuplicateProject,
    WorkflowGroup, WorkflowMark, WorkflowMoveEarlier, WorkflowMoveLater, WorkflowPreviewTemplate,
    WorkflowProfileNext, WorkflowProfilePrev, WorkflowPublish, WorkflowRedo,
    WorkflowSameAsBalanced, WorkflowSave, WorkflowUndo, WorkflowUngroup,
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

/// A command a screen runs by its name ([`crate::keys::page`]).
macro_rules! page {
    ($context:literal, $command:literal, $title:literal) => {
        on($context, $command, $title, || {
            Box::new(PageKey {
                command: $command,
                arg: "",
            })
        })
    };
    ($context:literal, $command:literal, ($key:literal, $arg:literal), $title:literal) => {
        with($context, $command, ($key, $arg), $title, || {
            Box::new(PageKey {
                command: $command,
                arg: $arg,
            })
        })
    };
}

/// A section of Settings, from anywhere.
macro_rules! section {
    ($section:literal, $title:literal) => {
        Command {
            command: "settings.open",
            arg: Some(("section", $section)),
            title: $title,
            group: "Settings",
            context: "global",
            destination: None,
            action: || {
                Box::new(PageKey {
                    command: "settings.open",
                    arg: $section,
                })
            },
        }
    };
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
    cmd("project.open", "Open a project folder", "Commands", || {
        Box::new(PageKey {
            command: "project.open",
            arg: "",
        })
    }),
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
    section!("general", "Settings: General"),
    section!("automation", "Settings: Automation"),
    section!("sessions", "Settings: Sessions"),
    section!("keybindings", "Settings: Keybindings"),
    section!("themes", "Settings: Themes"),
    section!("data", "Settings: Data and daemon"),
    section!("task_types", "Settings: Task types"),
    section!("workflows", "Settings: Workflows"),
    section!("templates", "Settings: Prompt templates"),
    section!("clis", "Settings: Agent CLIs"),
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
    page!(
        "approval",
        "approval.pick_option",
        ("option", "1"),
        "Answer with option 1"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "2"),
        "Answer with option 2"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "3"),
        "Answer with option 3"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "4"),
        "Answer with option 4"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "5"),
        "Answer with option 5"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "6"),
        "Answer with option 6"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "7"),
        "Answer with option 7"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "8"),
        "Answer with option 8"
    ),
    page!(
        "approval",
        "approval.pick_option",
        ("option", "9"),
        "Answer with option 9"
    ),
    on("approval", "approval.note", "Write a note", || {
        Box::new(WriteNote)
    }),
    on("approval", "task.open", "Open the approval's task", || {
        Box::new(OpenTask)
    }),
    page!(
        "approval",
        "approval.other_agent",
        "Give the stuck task to another agent"
    ),
    page!("approval", "approval.diff", "Open the changes to merge"),
    page!("approval", "approval.session", "Open the session that asks"),
    page!("approval", "approval.edit", "Edit the written task's setup"),
    page!(
        "approval",
        "approval.rewrite",
        "Have the Writer rewrite the task"
    ),
    page!(
        "approval",
        "approval.backlog",
        "Put the task in the backlog"
    ),
    page!(
        "approval",
        "approval.duplicate",
        "Close the task as a duplicate"
    ),
    page!("approval", "approval.filter", "Next filter"),
    page!(
        "approval",
        "approval.decided",
        "What waits, or what you decided"
    ),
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
        "Drop the draft's changes",
        || Box::new(WorkflowDiscardDraft),
    ),
    on("workflow", "workflow.undo", "Undo the last change", || {
        Box::new(WorkflowUndo)
    }),
    on("workflow", "workflow.redo", "Redo the change", || {
        Box::new(WorkflowRedo)
    }),
    on("workflow", "workflow.save", "Save the draft", || {
        Box::new(WorkflowSave)
    }),
    on("workflow", "workflow.publish", "Save and publish", || {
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
    page!(
        "dashboard",
        "dashboard.measure",
        "Agent hours or tokens by day"
    ),
    page!("activity", "activity.details", "Show or hide the details"),
    page!("activity", "activity.kind", "Next kind"),
    page!("activity", "activity.status", "Next status"),
    page!("activity", "activity.project", "Next project"),
    page!("activity", "activity.task", "Next task"),
    page!("activity", "activity.agent", "Next agent"),
    page!("activity", "activity.minimal", "Minimal or full rows"),
    page!("activity", "activity.search", "Search the activity"),
    page!("activity", "activity.copy", "Copy the event"),
    page!("activity", "activity.clear", "Clear the filters"),
    page!("activity", "activity.next_tab", "Next tab"),
    page!("usage", "usage.next_tab", "Next tab"),
    page!("usage", "usage.measure", ("by", "tokens"), "Measure tokens"),
    page!(
        "usage",
        "usage.measure",
        ("by", "time"),
        "Measure working time"
    ),
    page!("usage", "usage.measure", ("by", "cost"), "Measure cost"),
    page!("usage", "usage.measure", ("by", "runs"), "Measure runs"),
    page!("usage", "usage.range", "Next range"),
    page!("usage", "usage.range_back", "Previous range"),
    page!("usage", "usage.project", "Next project"),
    page!("usage", "usage.workspace", "Next workspace"),
    page!("usage", "usage.agent", "Next agent"),
    page!("usage", "usage.model", "Next model"),
    page!("usage", "usage.list", "Breakdown or history"),
    page!("usage", "usage.group", "Group by the next thing"),
    page!("usage", "usage.clear", "Clear the filters"),
    page!("usage", "usage.prices", "Edit the model prices"),
    page!("usage", "usage.export", "Export as CSV"),
    page!("start", "start.pick", "Pick the project folder"),
    page!("start", "start.path", "Type the folder's path"),
    page!("projects", "projects.next_tab", "Next tab"),
    page!(
        "projects",
        "projects.new",
        "Open a project folder, or a new source on Sources"
    ),
    page!("projects", "projects.workspace", "Add a workspace"),
    page!("projects", "projects.edit", "Edit the project or source"),
    page!("projects", "projects.more", "More tasks at once"),
    page!("projects", "projects.fewer", "Fewer tasks at once"),
    page!("projects", "projects.verify", "Edit the verify command"),
    page!("projects", "projects.agents", "Next row of agents"),
    page!(
        "projects",
        "projects.preview",
        "Preview what the source imports"
    ),
    page!(
        "projects",
        "projects.archive",
        "Archive the project or source"
    ),
    page!("agents", "agents.new", "New agent"),
    page!("agents", "agents.edit", "Edit the agent"),
    page!("agents", "agents.avatar", "Pick its avatar"),
    page!("agents", "agents.color", "Next colour"),
    page!("agents", "agents.color_edit", "Type a colour"),
    page!("agents", "agents.role", "Next role"),
    page!("agents", "agents.role_back", "Previous role"),
    page!("agents", "agents.cli", "Next agent CLI"),
    page!("agents", "agents.sessions_fewer", "Fewer sessions at once"),
    page!("agents", "agents.sessions_more", "More sessions at once"),
    page!("agents", "agents.rank_down", "Lower its rank"),
    page!("agents", "agents.rank_up", "Raise its rank"),
    page!("agents", "agents.disable", "Disable or enable the agent"),
    page!("agents", "agents.reset", "Reset a built-in agent"),
    page!("agents", "agents.archive", "Archive the agent"),
    page!("settings", "settings.new", "New item, or a set of keys"),
    page!(
        "settings",
        "settings.edit",
        "Edit the item, or export on Data and daemon"
    ),
    page!("settings", "settings.duplicate", "Duplicate the item"),
    page!(
        "settings",
        "settings.duplicate_project",
        "Duplicate the workflow for this project"
    ),
    page!(
        "settings",
        "settings.remove",
        "Archive the item, or delete the backup"
    ),
    page!("settings", "settings.use", "Use the template"),
    page!(
        "settings",
        "settings.reset",
        "Put the item back to its default"
    ),
    page!(
        "settings",
        "settings.reset_all",
        "Put everything on the page back"
    ),
    page!("settings", "settings.find", "Find on this page"),
    page!(
        "settings",
        "settings.filter",
        "Next filter, or find a moment"
    ),
    page!("settings", "settings.scope", "Global or this project"),
    page!("settings", "settings.preset", "Mac or Vim keys"),
    page!("settings", "settings.lookup", "Look up a key"),
    page!("settings", "settings.accent", "Next accent colour"),
    page!(
        "settings",
        "settings.follow_system",
        "Follow the system theme"
    ),
    page!("settings", "settings.test", "Test the agent CLI"),
    page!("settings", "settings.patterns", "Show or fold the patterns"),
    page!(
        "settings",
        "settings.transcript",
        "Show or fold the transcript settings"
    ),
    page!("settings", "settings.backup", "Back up now"),
    page!("settings", "settings.refresh", "Read the daemon again"),
    page!("settings", "settings.restart", "Restart takod"),
    page!("task", "task.tab", ("tab", "overview"), "Overview tab"),
    page!("task", "task.tab", ("tab", "progress"), "Progress tab"),
    page!("task", "task.tab", ("tab", "changes"), "Changes tab"),
    page!("task", "task.cancel", "Cancel the task"),
    page!("task", "task.autonomy", "When Tako asks you about it"),
    page!("task", "task.view", "Its steps as a line or a graph"),
    page!("task", "task.needs", "Go to what waits for you"),
    page!("task", "task.rewrite", "Have the Writer rewrite it"),
    page!("task", "task.source", "Rendered text or its Markdown"),
    page!("task", "task.filter", "Next kind of activity"),
    page!("task", "task.turn", "Turn the graph"),
    page!("task", "task.fit", "Fit the graph"),
    page!("task", "task.zoom_in", "Zoom the graph in"),
    page!("task", "task.zoom_out", "Zoom the graph out"),
    page!("task", "task.attempt", ("go", "prev"), "Previous attempt"),
    page!("task", "task.attempt", ("go", "next"), "Next attempt"),
    page!("task", "task.run", ("go", "prev"), "Previous run"),
    page!("task", "task.run", ("go", "next"), "Next run"),
    page!("task", "task.brief", "Show the stage's prompt"),
    page!("task", "task.retry", "Retry the stage"),
    page!("task", "task.reassign", "Give the stage to another agent"),
    page!("task", "task.skip", "Skip the stage"),
    page!("task", "task.resume", "Resume the stage"),
    page!("task", "task.copy", "Copy the commit hash"),
    page!("task", "task.copy_branch", "Copy the branch"),
    page!("task", "task.stage", "Show the stage that made it"),
    on(
        "task",
        "approval.approve",
        "Approve what waits, or try a stuck task again",
        || Box::new(Approve),
    ),
    on(
        "task",
        "approval.deny",
        "Reject what waits, or cancel a stuck task",
        || Box::new(Deny),
    ),
    on(
        "task",
        "approval.request_changes",
        "Send the work back with a note",
        || Box::new(RequestChanges),
    ),
    page!("task_list", "board.start", "Start the task"),
    page!("task_list", "board.backlog", "Back to the backlog"),
    on("task_list", "task.new", "New task", || Box::new(NewTask)),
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
