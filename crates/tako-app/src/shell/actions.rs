//! The shell's actions, their keys and the native menu bar.
//!
//! Keys use ⌘ on macOS and Ctrl elsewhere. Step 6.4 moves these into the action registry and
//! the keybinding table.

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, actions};

use super::nav::Destination;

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

/// The key for a destination, as the keymap writes it.
#[must_use]
pub(crate) fn destination_key(d: Destination) -> &'static str {
    match d {
        Destination::Dashboard => key("cmd-1", "ctrl-1"),
        Destination::NeedsYou => key("cmd-2", "ctrl-2"),
        Destination::Tasks => key("cmd-3", "ctrl-3"),
        Destination::Sessions => key("cmd-4", "ctrl-4"),
        Destination::Activity => key("cmd-5", "ctrl-5"),
        Destination::Usage => key("cmd-6", "ctrl-6"),
        Destination::Projects => key("cmd-7", "ctrl-7"),
        Destination::Agents => key("cmd-8", "ctrl-8"),
        Destination::Settings => key("cmd-,", "ctrl-,"),
    }
}

/// The key that cycles the sidebar.
pub(crate) const SIDEBAR_KEY: &str = key("cmd-b", "ctrl-b");
/// The key that cycles the side panel.
pub(crate) const SIDE_PANEL_KEY: &str = key("alt-cmd-b", "alt-ctrl-b");

/// The shell's key bindings.
#[must_use]
pub(crate) fn bindings() -> Vec<KeyBinding> {
    let mut b = vec![
        KeyBinding::new(destination_key(Destination::Dashboard), GoDashboard, None),
        KeyBinding::new(destination_key(Destination::NeedsYou), GoNeedsYou, None),
        KeyBinding::new(destination_key(Destination::Tasks), GoTasks, None),
        KeyBinding::new(destination_key(Destination::Sessions), GoSessions, None),
        KeyBinding::new(destination_key(Destination::Activity), GoActivity, None),
        KeyBinding::new(destination_key(Destination::Usage), GoUsage, None),
        KeyBinding::new(destination_key(Destination::Projects), GoProjects, None),
        KeyBinding::new(destination_key(Destination::Agents), GoAgents, None),
        KeyBinding::new(destination_key(Destination::Settings), GoSettings, None),
        KeyBinding::new(SIDEBAR_KEY, CycleSidebar, None),
        KeyBinding::new(SIDE_PANEL_KEY, CycleSidePanel, None),
        KeyBinding::new("escape", Dismiss, None),
        KeyBinding::new(key("cmd-q", "ctrl-q"), Quit, None),
        KeyBinding::new(key("cmd-w", "ctrl-w"), CloseWindow, None),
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

/// The native menu bar with the standard items, plus Go and View for the shell.
#[must_use]
pub(crate) fn menus() -> Vec<Menu> {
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
            MenuItem::action("Cycle Sidebar", CycleSidebar),
            MenuItem::action("Cycle Side Panel", CycleSidePanel),
        ]),
        Menu::new("Go").items([
            MenuItem::action("Dashboard", GoDashboard),
            MenuItem::action("Needs You", GoNeedsYou),
            MenuItem::action("Tasks", GoTasks),
            MenuItem::action("Sessions", GoSessions),
            MenuItem::action("Activity", GoActivity),
            MenuItem::action("Usage", GoUsage),
            MenuItem::separator(),
            MenuItem::action("Projects", GoProjects),
            MenuItem::action("Agents", GoAgents),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
        ]),
        Menu::new("Help").items([MenuItem::action("About Tako", About)]),
    ]
}

/// Binds the keys, sets the menu bar and handles the app-wide actions.
pub(crate) fn install(cx: &mut App) {
    cx.bind_keys(bindings());
    cx.set_menus(menus());
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
}
