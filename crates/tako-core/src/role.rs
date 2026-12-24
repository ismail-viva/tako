//! The roles Tako ships with.
//!
//! A role is a code ([`crate::RoleCode`]) with a name: what an agent is, what a workflow stage
//! or group asks for, and what an assignment on a task fills. The `role` table holds these
//! built-in ones, which can't be changed, and the ones you add.

/// Leads a workspace's work on a task: goes first, owns the approach and is the one agents in
/// other workspaces talk to.
pub const LEAD: &str = "lead";
/// Writes the change.
pub const DEVELOPER: &str = "developer";
/// Checks the change works.
pub const TESTER: &str = "tester";
/// Reads the change before it merges.
pub const REVIEWER: &str = "reviewer";
/// Plans the work. With no planner on a task, the lead plans.
pub const PLANNER: &str = "planner";
/// Designs screens and flows.
pub const DESIGNER: &str = "designer";
/// An agent with no role in a workflow; its title says what it does.
pub const CUSTOM: &str = "custom";

/// A built-in role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltIn {
    /// Its code.
    pub code: &'static str,
    /// Its name.
    pub name: &'static str,
    /// What it does, in a line.
    pub description: &'static str,
}

/// Every built-in role, in the order they are listed.
pub const BUILT_IN: &[BuiltIn] = &[
    BuiltIn {
        code: LEAD,
        name: "Lead",
        description: "Goes first, owns the approach and speaks for the workspace.",
    },
    BuiltIn {
        code: PLANNER,
        name: "Planner",
        description: "Plans the work. With no planner on a task, the lead plans.",
    },
    BuiltIn {
        code: DEVELOPER,
        name: "Developer",
        description: "Writes the change.",
    },
    BuiltIn {
        code: TESTER,
        name: "Tester",
        description: "Checks the change works.",
    },
    BuiltIn {
        code: REVIEWER,
        name: "Reviewer",
        description: "Reads the change before it merges.",
    },
    BuiltIn {
        code: DESIGNER,
        name: "Designer",
        description: "Designs screens and flows.",
    },
    BuiltIn {
        code: CUSTOM,
        name: "Other",
        description: "No role in a workflow; the agent's title says what it does.",
    },
];

/// Whether `code` is a built-in role.
#[must_use]
pub fn is_built_in(code: &str) -> bool {
    BUILT_IN.iter().any(|r| r.code == code)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::RoleCode;

    #[test]
    fn built_in_codes_are_valid_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for r in BUILT_IN {
            r.code.parse::<RoleCode>().unwrap();
            assert!(seen.insert(r.code), "{}", r.code);
            assert!(!r.name.is_empty() && !r.description.is_empty());
        }
        assert!(is_built_in(LEAD) && !is_built_in("wizard"));
        assert!("Dev Ops".parse::<RoleCode>().is_err());
    }
}
