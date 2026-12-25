//! The shell's own state: where the window is, how the sidebar and side panel show, and which
//! project is picked. Pure, so its rules are tested without a window; saved beside the window
//! state so the app reopens the way it was left.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::nav::Destination;

/// How a sidebar or side panel shows (⌘B and ⌥⌘B cycle through these).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PanelMode {
    /// Labels and icons.
    #[default]
    Full,
    /// Icons only.
    Icons,
    /// Not shown.
    Hidden,
}

impl PanelMode {
    /// The next mode in the cycle.
    #[must_use]
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Full => Self::Icons,
            Self::Icons => Self::Hidden,
            Self::Hidden => Self::Full,
        }
    }

    /// As the design names it in its toasts.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Icons => "Icons only",
            Self::Hidden => "Hidden",
        }
    }
}

/// The shell's state.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct ShellState {
    /// The screen on show.
    pub(crate) destination: Destination,
    /// The sidebar.
    pub(crate) sidebar: PanelMode,
    /// The side panel, on screens that have one.
    pub(crate) side_panel: PanelMode,
    /// The picked project's id; the first project when unset or gone.
    pub(crate) project: Option<String>,
    /// The project the last task was made in, until you switch projects: New task starts there.
    pub(crate) task_project: Option<String>,
    /// Screens to go back to (the title bar's ‹), newest last.
    #[serde(skip)]
    pub(crate) back: Vec<Destination>,
    /// Screens to go forward to (›), newest last.
    #[serde(skip)]
    pub(crate) forward: Vec<Destination>,
}

/// How many screens back the title bar remembers.
const HISTORY: usize = 50;

impl ShellState {
    /// Goes to `to`; answers whether anything changed.
    pub(crate) fn go(&mut self, to: Destination) -> bool {
        let changed = self.destination != to;
        if changed {
            self.back.push(self.destination);
            if self.back.len() > HISTORY {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        self.destination = to;
        changed
    }

    /// Goes back one screen; answers whether there was one.
    pub(crate) fn go_back(&mut self) -> bool {
        let Some(to) = self.back.pop() else {
            return false;
        };
        self.forward.push(self.destination);
        self.destination = to;
        true
    }

    /// Goes forward one screen; answers whether there was one.
    pub(crate) fn go_forward(&mut self) -> bool {
        let Some(to) = self.forward.pop() else {
            return false;
        };
        self.back.push(self.destination);
        self.destination = to;
        true
    }

    /// Cycles the sidebar; answers the new mode.
    pub(crate) fn cycle_sidebar(&mut self) -> PanelMode {
        self.sidebar = self.sidebar.next();
        self.sidebar
    }

    /// Cycles the side panel; `None` when this screen has none.
    pub(crate) fn cycle_side_panel(&mut self) -> Option<PanelMode> {
        if !self.destination.has_side_panel() {
            return None;
        }
        self.side_panel = self.side_panel.next();
        Some(self.side_panel)
    }

    /// The saved state, or the defaults when the file is missing or broken.
    #[must_use]
    pub(crate) fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Writes the state, creating the directory.
    ///
    /// # Errors
    ///
    /// The file system's.
    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn back_and_forward_walk_the_screens_seen() {
        let mut s = ShellState::default();
        s.go(Destination::Tasks);
        s.go(Destination::Projects);
        assert!(s.go_back());
        assert_eq!(s.destination, Destination::Tasks);
        assert!(s.go_back());
        assert_eq!(s.destination, Destination::Dashboard);
        assert!(!s.go_back());
        assert!(s.go_forward());
        assert_eq!(s.destination, Destination::Tasks);
        s.go(Destination::Agents);
        assert!(!s.go_forward());
    }

    #[test]
    fn the_sidebar_cycles_full_icons_hidden() {
        let mut s = ShellState::default();
        assert_eq!(s.cycle_sidebar(), PanelMode::Icons);
        assert_eq!(s.cycle_sidebar(), PanelMode::Hidden);
        assert_eq!(s.cycle_sidebar(), PanelMode::Full);
    }

    #[test]
    fn only_screens_with_a_side_panel_cycle_it() {
        let mut s = ShellState::default();
        assert!(s.go(Destination::Sessions));
        assert_eq!(s.cycle_side_panel(), Some(PanelMode::Icons));
        assert!(s.go(Destination::Tasks));
        assert!(!s.go(Destination::Tasks));
        assert_eq!(s.cycle_side_panel(), None);
        assert_eq!(s.side_panel, PanelMode::Icons);
    }

    #[test]
    fn state_round_trips_and_junk_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app").join("shell.json");
        assert_eq!(ShellState::load(&path), ShellState::default());
        let s = ShellState {
            destination: Destination::Agents,
            sidebar: PanelMode::Icons,
            side_panel: PanelMode::Hidden,
            project: Some("p1".into()),
            ..ShellState::default()
        };
        s.save(&path).unwrap();
        assert_eq!(ShellState::load(&path), s);
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(ShellState::load(&path), ShellState::default());
        std::fs::write(&path, br#"{"sidebar":"icons"}"#).unwrap();
        assert_eq!(ShellState::load(&path).sidebar, PanelMode::Icons);
    }
}
