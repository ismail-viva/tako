//! The shell's actions, the few keys that aren't in the keybinding table (Escape, Tab, quit
//! and window keys) and the native menu bar. Everything else is bound from the keybinding
//! table through [`crate::keys`].

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, actions};

/// Runs one of a screen's own commands: the screens built on [`crate::keys::page`] take the
/// registry's name and argument rather than an action type each.
#[derive(Debug, Clone, PartialEq, gpui::Action)]
#[action(namespace = tako, no_json)]
pub(crate) struct PageKey {
    /// The registry's command name (`usage.range`).
    pub(crate) command: &'static str,
    /// Its argument, when it has one (`tokens`).
    pub(crate) arg: &'static str,
}

actions!(
    tako,
    [
        /// ⌘1
        GoDashboard,
        /// ⌘2
        GoNeedsYou,
        /// ⌘3
        GoTasks,
        /// ⌘4
        GoSessions,
        /// ⌘5
        GoActivity,
        /// ⌘6
        GoUsage,
        /// ⌘7
        GoProjects,
        /// ⌘8
        GoAgents,
        /// ⌘,
        GoSettings,
        /// ⌘B: sidebar full, icons, hidden.
        CycleSidebar,
        /// ⌥⌘B: side panel full, icons, hidden.
        CycleSidePanel,
        /// Opens the project switcher.
        SwitchProject,
        /// Back to the previous screen.
        GoBack,
        /// Forward again after going back.
        GoForward,
        /// Settings › Themes.
        PickTheme,
        /// Closes a menu or popover.
        Dismiss,
        /// About Tako.
        About,
        /// Quits.
        Quit,
        /// Hides the app (macOS).
        Hide,
        /// Hides the other apps (macOS).
        HideOthers,
        /// Shows every app (macOS).
        ShowAll,
        /// Minimizes the window.
        Minimize,
        /// Zooms the window.
        Zoom,
        /// Closes the window.
        CloseWindow,
        /// ⌘K: the command palette.
        OpenPalette,
        /// The which-key panel, as if the leader key was pressed.
        OpenLeader,
        /// Starts takod after a manual stop.
        StartDaemon,
        /// Tab: the next focusable control.
        FocusNext,
        /// Shift-Tab: the previous one.
        FocusPrev,
        /// Enter on a focused control.
        Activate,
        /// Edit › Undo.
        Undo,
        /// Edit › Redo.
        Redo,
        /// Edit › Cut.
        Cut,
        /// Edit › Copy.
        Copy,
        /// Edit › Paste.
        Paste,
        /// Edit › Select All.
        SelectAll,
        /// The next row in a list (j).
        ListNext,
        /// The previous row in a list (k).
        ListPrev,
        /// The first row in a list (0).
        ListFirst,
        /// The last row in a list ($).
        ListLast,
        /// Opens the selected task (Enter).
        OpenTask,
        /// Shows only active tasks, or every task again (A).
        ToggleActiveOnly,
        /// Shows or hides everything archived (⇧⌘A).
        ToggleArchived,
        /// Archives the selected item, or brings an archived one back (x).
        ArchiveSelected,
        /// ⌘N: the New task overlay, from anywhere.
        NewTask,
        /// Tasks: board or list (v).
        ToggleBoardView,
        /// Tasks: type a filter (/).
        FilterList,
        /// Tasks: the next sort (o).
        CycleSort,
        /// Tasks board: the column to the left (h).
        ColumnPrev,
        /// Tasks board: the column to the right (l).
        ColumnNext,
        /// Tasks: move the selected queued task up the queue (K).
        QueueUp,
        /// Tasks: move the selected queued task down the queue (J).
        QueueDown,
        /// Tasks: raise the selected task's priority (=).
        PriorityUp,
        /// Tasks: lower the selected task's priority (-).
        PriorityDown,
        /// Task detail: resume the task's agents (t).
        AttachAgents,
        /// Your shell in a task's workspaces (S).
        OpenShell,
        /// Task detail: show the task's worktree in Finder or the file manager (o).
        RevealWorktree,
        /// Task detail: open the task's worktree in an editor (e).
        OpenInEditor,
        /// Open the text field that has the keys in your editor (Ctrl+G).
        EditField,
        /// Needs you and the Dashboard: approve, allow, answer or acknowledge (a).
        Approve,
        /// Needs you and the Dashboard: ask for changes (c).
        RequestChanges,
        /// Needs you and the Dashboard: reject or deny (x).
        Deny,
        /// Needs you: type the note (n).
        WriteNote,
        /// Task detail: the task's approval in Needs you (p).
        OpenApproval,
        /// Terminal: type into the session (i).
        TerminalInsert,
        /// Terminal: stop typing (ctrl-space).
        TerminalLeave,
        /// Terminal: detach the pane (q).
        PaneDetach,
        /// Sessions: switch the agents on screen between Attach and Watch (w).
        SessionWatch,
        /// Terminal: search the terminal (/).
        TerminalSearch,
        ScrollUp,
        ScrollDown,
        ScrollHalfUp,
        ScrollHalfDown,
        ScrollPageUp,
        ScrollPageDown,
        ScrollTop,
        ScrollBottom,
        /// Terminal: copy the selection.
        TerminalCopy,
        /// Terminal: paste into the session.
        TerminalPaste,
        /// Sessions: the card, or button, to the left (h).
        SessionPrev,
        /// Sessions: the card, or button, to the right (l).
        SessionNext,
        /// Sessions: open or close the selected session's pane (enter).
        SessionToggle,
        /// Sessions: show only the selected session (o).
        SessionOnly,
        /// Sessions: the next status filter (f).
        SessionFilter,
        /// Sessions: the next layout (L).
        LayoutCycle,
        /// Sessions: zoom the focused pane or go back to the split (Z).
        PaneZoom,
        /// Sessions: move the focused pane earlier (<).
        PaneEarlier,
        /// Sessions: move the focused pane later (>).
        PaneLater,
        /// Sessions: focus the pane to the left.
        PaneLeft,
        /// Sessions: focus the pane below.
        PaneDown,
        /// Sessions: focus the pane above.
        PaneUp,
        /// Sessions: focus the pane to the right.
        PaneRight,
        /// Sessions: stop the focused pane's session (s).
        StopSession,
        /// Sessions: resume the focused pane's session (r).
        ResumeSession,
        /// Sessions: restart the focused pane's session (R).
        RestartSession,
        /// Sessions: watch the focused pane alone, or attach (W).
        PaneReadOnly,
        /// Leader g w: the Sessions screen with its agents in Watch mode.
        GoWatch,
        /// Watch: the conversation, or everything (m).
        WatchToggleView,
        /// Watch: the agent's next session (g t).
        WatchNextTab,
        /// Watch: the agent's previous session (g T).
        WatchPrevTab,
        /// Watch: show or fold the selected entry's body (z, enter).
        WatchFold,
        /// Watch: follow live entries or pause (F).
        WatchFollow,
        /// Watch: type a search (/).
        WatchSearch,
        /// Watch: pick which kinds of entry show (f).
        WatchKinds,
        /// Watch: open the selected entry's file (g f).
        WatchOpenFile,
        /// Watch: copy the selected entry (y).
        WatchCopy,
        /// Watch: the next entry that failed (e).
        WatchNextFailed,
        /// Watch: only what failed, or everything again (E).
        WatchOnlyFailed,
        /// Watch: answer the agent from the page (n).
        WatchAnswer,
        /// Workflow editor: add a stage after the selection (n).
        WorkflowAddStage,
        /// Workflow editor: start an edge at the selection (e).
        WorkflowAddEdge,
        /// Workflow editor: mark the stage for a group (space).
        WorkflowMark,
        /// Workflow editor: group the marked stages (g).
        WorkflowGroup,
        /// Workflow editor: ungroup (G).
        WorkflowUngroup,
        /// Workflow editor: delete the selection (x).
        WorkflowDelete,
        /// Workflow editor: move the stage earlier (alt-left).
        WorkflowMoveEarlier,
        /// Workflow editor: move the stage later (alt-right).
        WorkflowMoveLater,
        /// Workflow editor: the profile before ([).
        WorkflowProfilePrev,
        /// Workflow editor: the next profile (]).
        WorkflowProfileNext,
        /// Workflow editor: use the Balanced graph on this profile, or its own (=).
        WorkflowSameAsBalanced,
        /// Workflow editor: dry run (t).
        WorkflowDryRun,
        /// Workflow editor: a global copy (d).
        WorkflowDuplicate,
        /// Workflow editor: a copy for the current project (D).
        WorkflowDuplicateProject,
        /// Workflow editor: drop the draft (X).
        WorkflowDiscardDraft,
        /// Workflow editor: take the last change back (u).
        WorkflowUndo,
        /// Workflow editor: make the change taken back again (ctrl-r).
        WorkflowRedo,
        /// Workflow editor: save the draft (cmd-enter).
        WorkflowSave,
        /// Workflow editor: save and publish (shift-cmd-enter).
        WorkflowPublish,
        /// Workflow editor: the template as its receiver reads it (p).
        WorkflowPreviewTemplate,
        /// Workflow editor: put the built-in template back (r).
        WorkflowBuiltinTemplate,
    ]
);

/// `mac` on macOS, `other` elsewhere (⌘ there is Ctrl here).
#[must_use]
pub(crate) const fn key(mac: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

/// The keys that aren't in the keybinding table: Escape, Tab and Shift-Tab, Enter on a focused
/// control, and the standard quit, close, hide and minimize keys.
#[must_use]
pub(crate) fn base_bindings() -> Vec<KeyBinding> {
    let mut b = vec![
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new("tab", FocusNext, None),
        KeyBinding::new("shift-tab", FocusPrev, None),
        KeyBinding::new("enter", Activate, Some("Focusable")),
        KeyBinding::new(key("cmd-q", "ctrl-q"), Quit, None),
        KeyBinding::new(key("cmd-w", "ctrl-w"), CloseWindow, None),
        KeyBinding::new(key("cmd-[", "alt-left"), GoBack, None),
        KeyBinding::new(key("cmd-]", "alt-right"), GoForward, None),
    ];
    if cfg!(target_os = "macos") {
        b.extend([
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
        ]);
    }
    b
}

/// The native menu bar with the standard items, plus Go and View for the shell. Go's Needs You
/// item carries the count of what waits for you.
#[must_use]
pub(crate) fn menus(needs_you: u64) -> Vec<Menu> {
    let needs = if needs_you == 0 {
        "Needs You".to_owned()
    } else {
        format!("Needs You ({needs_you})")
    };
    vec![
        Menu::new("Tako").items([
            MenuItem::action("About Tako", About),
            MenuItem::separator(),
            MenuItem::action("Settings…", GoSettings),
            MenuItem::separator(),
            MenuItem::action("Hide Tako", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Tako", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Task…", NewTask),
            MenuItem::action("Switch Project…", SwitchProject),
            MenuItem::separator(),
            MenuItem::action("Close Window", CloseWindow),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
        ]),
        Menu::new("View").items([
            MenuItem::action("Command Palette…", OpenPalette),
            MenuItem::action("Leader Keys", OpenLeader),
            MenuItem::separator(),
            MenuItem::action("Cycle Sidebar", CycleSidebar),
            MenuItem::action("Cycle Side Panel", CycleSidePanel),
            MenuItem::action("Show or Hide Archived", ToggleArchived),
        ]),
        Menu::new("Go").items([
            MenuItem::action("Dashboard", GoDashboard),
            MenuItem::action(needs, GoNeedsYou),
            MenuItem::action("Tasks", GoTasks),
            MenuItem::action("Sessions", GoSessions),
            MenuItem::action("Activity", GoActivity),
            MenuItem::action("Usage", GoUsage),
            MenuItem::separator(),
            MenuItem::action("Projects", GoProjects),
            MenuItem::action("Agents", GoAgents),
            MenuItem::action("Settings", GoSettings),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::action("Close", CloseWindow),
        ]),
        Menu::new("Help").items([MenuItem::action("About Tako", About)]),
    ]
}

/// The app icon's menu (the Dock menu; the jump list on Windows): Needs You with its count, and
/// New Task, in [`crate::platform::DOCK_LINKS`]'s order.
#[must_use]
pub(crate) fn dock_menu(needs_you: u64) -> Vec<MenuItem> {
    let [needs, new] = crate::platform::dock_titles(needs_you);
    vec![
        MenuItem::action(needs, GoNeedsYou),
        MenuItem::action(new, NewTask),
    ]
}

/// Sets the menu bar and handles the app-wide actions (the window binds the keys).
pub(crate) fn install(cx: &mut App) {
    cx.set_menus(menus(0));
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
}
