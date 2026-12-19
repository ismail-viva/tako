//! Where the window can go: the sidebar's destinations, their keys, icons and titles.

use serde::{Deserialize, Serialize};

use crate::components::icon::{Glyph, path};

/// One place in the app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Destination {
    /// The overview.
    #[default]
    Dashboard,
    /// Approvals, questions and blockers.
    NeedsYou,
    /// Every task by stage.
    Tasks,
    /// New work to review: intake's proposals (step 11.2).
    Inbox,
    /// Agent sessions.
    Sessions,
    /// Events, messages and deliveries.
    Activity,
    /// Tokens and working time.
    Usage,
    /// Projects and their workspaces.
    Projects,
    /// The agent roster.
    Agents,
    /// Settings (⌘, rather than a number).
    Settings,
}

/// A group of destinations under a heading in the sidebar.
pub(crate) struct Section {
    /// The heading.
    pub(crate) head: &'static str,
    /// Its destinations, in order.
    pub(crate) items: &'static [Destination],
}

/// The sidebar, as the design lays it out (Settings sits in Manage, after Agents).
pub(crate) const SECTIONS: &[Section] = &[
    Section {
        head: "Work",
        items: &[
            Destination::Dashboard,
            Destination::NeedsYou,
            Destination::Tasks,
            Destination::Inbox,
            Destination::Sessions,
            Destination::Activity,
            Destination::Usage,
        ],
    },
    Section {
        head: "Manage",
        items: &[
            Destination::Projects,
            Destination::Agents,
            Destination::Settings,
        ],
    },
];

impl Destination {
    /// Every destination, in sidebar order.
    #[cfg(test)]
    pub(crate) const ALL: [Self; 10] = [
        Self::Dashboard,
        Self::NeedsYou,
        Self::Tasks,
        Self::Inbox,
        Self::Sessions,
        Self::Activity,
        Self::Usage,
        Self::Projects,
        Self::Agents,
        Self::Settings,
    ];

    /// The destination for ⌘`n` (1 to 8).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn numbered(n: usize) -> Option<Self> {
        // Inbox has no number, so ⌘4 to ⌘8 stay where they were.
        let numbered: Vec<Self> = Self::ALL
            .into_iter()
            .filter(|d| *d != Self::Inbox)
            .collect();
        (1..=8).contains(&n).then(|| numbered[n - 1])
    }

    /// The sidebar label and title.
    #[must_use]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Dashboard => "Dashboard",
            Self::NeedsYou => "Needs you",
            Self::Tasks => "Tasks",
            Self::Inbox => "Inbox",
            Self::Sessions => "Sessions",
            Self::Activity => "Activity",
            Self::Usage => "Usage",
            Self::Projects => "Projects",
            Self::Agents => "Agents",
            Self::Settings => "Settings",
        }
    }

    /// The sidebar icon.
    #[must_use]
    pub(crate) fn icon(self) -> Glyph {
        match self {
            Self::Dashboard => path::DASHBOARD,
            Self::NeedsYou => path::INBOX,
            Self::Tasks => path::TASKS,
            Self::Inbox => path::INTAKE,
            Self::Sessions => path::SESSIONS,
            Self::Activity => path::ACTIVITY,
            Self::Usage => path::USAGE,
            Self::Projects => path::PROJECTS,
            Self::Agents => path::AGENTS,
            Self::Settings => path::SETTINGS,
        }
    }

    /// The title bar's second line; `project` is the current project's name.
    #[must_use]
    pub(crate) fn subtitle(self, project: Option<&str>) -> String {
        let p = project.unwrap_or("No project");
        match self {
            Self::Dashboard => format!("{p} › Overview"),
            Self::NeedsYou => "Approvals, questions and blockers".into(),
            Self::Tasks => format!("{p} › Every task by stage"),
            Self::Inbox => format!("{p} › New work to review"),
            Self::Sessions => "All sessions".into(),
            Self::Activity => format!("{p} › Events, messages and deliveries"),
            Self::Usage => "Tokens and agent working time".into(),
            Self::Projects => "Projects and their workspaces".into(),
            Self::Agents => "Global roster · every project uses these agents".into(),
            Self::Settings => format!("Global defaults with {p} overrides"),
        }
    }

    /// The keybinding context of the screen's own keys, once the screen is built.
    #[must_use]
    pub(crate) fn key_context(self) -> Option<&'static str> {
        match self {
            Self::Dashboard => Some("dashboard"),
            Self::Tasks => Some("task_list"),
            Self::NeedsYou => Some("approval"),
            Self::Sessions => Some("terminal"),
            _ => None,
        }
    }

    /// Whether the screen has a side panel (⌥⌘B), as in the design.
    #[must_use]
    pub(crate) fn has_side_panel(self) -> bool {
        matches!(self, Self::Dashboard | Self::Sessions)
    }

    /// The side panel's title.
    #[must_use]
    pub(crate) fn side_panel_title(self) -> &'static str {
        match self {
            Self::Sessions => "Focused session",
            _ => "At a glance",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_sidebar_and_settings_has_none() {
        let keys: Vec<_> = (1..=8).filter_map(Destination::numbered).collect();
        assert_eq!(keys.len(), 8);
        assert_eq!(Destination::numbered(0), None);
        assert_eq!(Destination::numbered(9), None);
        assert!(!keys.contains(&Destination::Settings));
        let in_sections: Vec<_> = SECTIONS
            .iter()
            .flat_map(|s| s.items.iter().copied())
            .collect();
        assert_eq!(in_sections, Destination::ALL.to_vec());
    }
}
