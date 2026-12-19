//! Task lifecycle: the 8 board states of the multi-workspace flow (plan phase 9, step 9.1).
//!
//! The lifecycle says where a task stands with you; what agents do inside In Progress is the
//! task's workflow (stages per workspace), which never becomes a board column. Edges marked
//! [`Basis::Doc`] come from the multi-workspace spec and its plan; [`Basis::Decided`] edges were
//! added so no state is a dead end (Reprocess, Defer, and the per-state unblock events).
//!
//! Blocked remembers the state it left (`task.blocked_from_state`); [`unblock_event`] picks the
//! event that returns there, so unblocking stays table-driven. [`from_legacy`] maps the 13 old
//! task statuses onto the lifecycle for the migration backfill.

use std::fmt;
use std::str::FromStr;

use super::{Basis, Edge, Guard, Guards, Table, TransitionError, events};
use crate::status::{ParseEnumError, StringEnum, TaskStatus};

/// Where a task stands with you: one board column per state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LifecycleState {
    /// `inbox`: imported or captured, waiting for intake.
    Inbox,
    /// `backlog`: intake done but needs your review, an answer or a priority.
    Backlog,
    /// `ready`: approved and eligible for the scheduler.
    Ready,
    /// `in_progress`: at least one workspace track is running.
    InProgress,
    /// `awaiting_approval`: a Human Approval stage or a delivery gate waits for you.
    AwaitingApproval,
    /// `blocked`: a failure, dependency or permission needs you.
    Blocked,
    /// `done`: every execution and delivery requirement is met.
    Done,
    /// `archived`: cancelled, rejected, duplicate or archived.
    Archived,
}

impl LifecycleState {
    /// Every state, in board order.
    pub const ALL: &'static [Self] = &[
        Self::Inbox,
        Self::Backlog,
        Self::Ready,
        Self::InProgress,
        Self::AwaitingApproval,
        Self::Blocked,
        Self::Done,
        Self::Archived,
    ];

    /// The text stored in the database.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inbox => "inbox",
            Self::Backlog => "backlog",
            Self::Ready => "ready",
            Self::InProgress => "in_progress",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Blocked => "blocked",
            Self::Done => "done",
            Self::Archived => "archived",
        }
    }

    /// The board column title.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Inbox => "Inbox",
            Self::Backlog => "Backlog",
            Self::Ready => "Ready",
            Self::InProgress => "In Progress",
            Self::AwaitingApproval => "Awaiting Approval",
            Self::Blocked => "Blocked",
            Self::Done => "Done",
            Self::Archived => "Archived",
        }
    }
}

impl StringEnum for LifecycleState {
    const KIND: &'static str = "task lifecycle state";
    const COLUMNS: &'static [&'static str] = &["task.lifecycle_state", "task.blocked_from_state"];
    const ALL: &'static [Self] = Self::ALL;
    const VALUES: &'static [&'static str] = &[
        "inbox",
        "backlog",
        "ready",
        "in_progress",
        "awaiting_approval",
        "blocked",
        "done",
        "archived",
    ];

    fn as_str(self) -> &'static str {
        Self::as_str(self)
    }
}

impl fmt::Display for LifecycleState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for LifecycleState {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|state| state.as_str() == s)
            .ok_or_else(|| ParseEnumError {
                kind: <Self as StringEnum>::KIND,
                value: s.to_owned(),
                expected: <Self as StringEnum>::VALUES.join(", "),
            })
    }
}

use LifecycleState::{
    Archived, AwaitingApproval, Backlog, Blocked, Done, InProgress, Inbox, Ready,
};

events! {
    /// What can happen to a task's lifecycle. Each move also writes a `task_transition` row.
    LifecycleEvent {
        /// Intake finished but needs your review, an answer, or its confidence is low.
        Triage => "triage",
        /// You approve the task, or a trusted source rule does.
        Approve => "approve",
        /// You send it back through intake (e.g. after editing the description).
        Reprocess => "reprocess",
        /// You take an approved task off the Ready column.
        Defer => "defer",
        /// The scheduler starts the first workspace track.
        Start => "start",
        /// A Human Approval stage or a delivery approval gate opens.
        RequestApproval => "request_approval",
        /// You request changes at an approval gate; a new run starts.
        RequestChanges => "request_changes",
        /// A stage failed past its retries, a dependency is stuck, or delivery failed.
        Block => "block",
        /// You resolve a block that came from Ready.
        UnblockReady => "unblock_ready",
        /// You resolve a block that came from In Progress.
        UnblockInProgress => "unblock_in_progress",
        /// You resolve a block that came from Awaiting Approval.
        UnblockApproval => "unblock_approval",
        /// Every delivery requirement is met.
        Complete => "complete",
        /// You reject the task or its work.
        Reject => "reject",
        /// You cancel the task.
        Cancel => "cancel",
        /// You archive the task (also: duplicate).
        Archive => "archive",
    }
}

const fn edge(
    from: LifecycleState,
    event: LifecycleEvent,
    guard: Option<Guard>,
    to: LifecycleState,
    label: &'static str,
) -> Edge<LifecycleState, LifecycleEvent> {
    Edge {
        from,
        event,
        guard,
        to,
        label,
        basis: Basis::Doc,
    }
}

const fn decided(
    from: LifecycleState,
    event: LifecycleEvent,
    to: LifecycleState,
    label: &'static str,
) -> Edge<LifecycleState, LifecycleEvent> {
    Edge {
        from,
        event,
        guard: None,
        to,
        label,
        basis: Basis::Decided,
    }
}

use LifecycleEvent as E;

const APPROVE: &str = "you approve, or a source rule does";
const BLOCK: &str = "failure, stuck dependency or permission";
const CANCEL: &str = "you cancel";
const REJECT: &str = "you reject";
const ARCHIVE: &str = "you archive";

/// The lifecycle table, in board order.
pub static TABLE: Table<LifecycleState, LifecycleEvent> = Table {
    name: "lifecycle",
    initial: Inbox,
    initial_label: "imported, captured or created",
    terminal: &[Archived],
    edges: &[
        // Intake.
        edge(
            Inbox,
            E::Triage,
            None,
            Backlog,
            "intake needs review or an answer",
        ),
        edge(Inbox, E::Approve, None, Ready, APPROVE),
        edge(Backlog, E::Approve, None, Ready, APPROVE),
        decided(Backlog, E::Reprocess, Inbox, "you run intake again"),
        decided(Ready, E::Defer, Backlog, "you take it off Ready"),
        // Execution.
        edge(
            Ready,
            E::Start,
            Some(Guard::DependenciesDone),
            InProgress,
            "scheduler starts the first workspace track",
        ),
        edge(
            InProgress,
            E::RequestApproval,
            None,
            AwaitingApproval,
            "approval stage or delivery gate",
        ),
        edge(
            InProgress,
            E::Complete,
            None,
            Done,
            "delivery requirements met",
        ),
        edge(
            AwaitingApproval,
            E::Approve,
            None,
            InProgress,
            "you approve, delivery goes on",
        ),
        edge(
            AwaitingApproval,
            E::RequestChanges,
            None,
            InProgress,
            "you request changes, new run",
        ),
        edge(
            AwaitingApproval,
            E::Complete,
            None,
            Done,
            "approved at the last gate",
        ),
        // Blocking keeps the previous state.
        edge(Ready, E::Block, None, Blocked, "dependency stuck"),
        edge(InProgress, E::Block, None, Blocked, BLOCK),
        edge(AwaitingApproval, E::Block, None, Blocked, "delivery failed"),
        decided(Blocked, E::UnblockReady, Ready, "unblocked, back to ready"),
        decided(
            Blocked,
            E::UnblockInProgress,
            InProgress,
            "unblocked, back to in progress",
        ),
        decided(
            Blocked,
            E::UnblockApproval,
            AwaitingApproval,
            "unblocked, back to awaiting approval",
        ),
        // Ways out to Archived.
        edge(Inbox, E::Reject, None, Archived, REJECT),
        edge(Backlog, E::Reject, None, Archived, REJECT),
        edge(AwaitingApproval, E::Reject, None, Archived, REJECT),
        edge(Ready, E::Cancel, None, Archived, CANCEL),
        edge(InProgress, E::Cancel, None, Archived, CANCEL),
        edge(AwaitingApproval, E::Cancel, None, Archived, CANCEL),
        edge(Blocked, E::Cancel, None, Archived, CANCEL),
        edge(Inbox, E::Archive, None, Archived, ARCHIVE),
        edge(Backlog, E::Archive, None, Archived, ARCHIVE),
        edge(Ready, E::Archive, None, Archived, ARCHIVE),
        edge(Done, E::Archive, None, Archived, ARCHIVE),
    ],
};

/// The lifecycle state after `event` in state `from`.
///
/// # Errors
///
/// A [`TransitionError`] when the table has no such move or its guard does not hold.
pub fn transition(
    from: LifecycleState,
    event: LifecycleEvent,
    guards: &Guards,
) -> Result<LifecycleState, TransitionError<LifecycleState, LifecycleEvent>> {
    TABLE.transition(from, event, guards)
}

/// The event that takes a blocked task back to `blocked_from`, the state it was blocked in.
///
/// `None` when the table has no way to block from that state (the stored value is wrong); the
/// caller then treats the task as blocked from In Progress, the common case.
#[must_use]
pub const fn unblock_event(blocked_from: LifecycleState) -> Option<LifecycleEvent> {
    match blocked_from {
        Ready => Some(E::UnblockReady),
        InProgress => Some(E::UnblockInProgress),
        AwaitingApproval => Some(E::UnblockApproval),
        Inbox | Backlog | Blocked | Done | Archived => None,
    }
}

/// The lifecycle state an old task status maps to (migration backfill).
///
/// Testing, review and merging become workflow stages and delivery steps inside In Progress;
/// clarifying becomes the Backlog "Needs answer" flag; cancelled joins Archived.
#[must_use]
pub const fn from_legacy(status: TaskStatus) -> LifecycleState {
    match status {
        TaskStatus::Backlog | TaskStatus::Clarifying => Backlog,
        TaskStatus::Todo | TaskStatus::Planned => Ready,
        TaskStatus::InProgress
        | TaskStatus::Testing
        | TaskStatus::InReview
        | TaskStatus::Merging => InProgress,
        TaskStatus::AwaitingApproval => AwaitingApproval,
        TaskStatus::Blocked => Blocked,
        TaskStatus::Done => Done,
        TaskStatus::Cancelled | TaskStatus::Archived => Archived,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn text_round_trips_and_matches_values() {
        for (state, value) in LifecycleState::ALL
            .iter()
            .zip(<LifecycleState as StringEnum>::VALUES)
        {
            assert_eq!(state.as_str(), *value);
            assert_eq!(value.parse::<LifecycleState>().unwrap(), *state);
        }
        let err = "testing".parse::<LifecycleState>().unwrap_err();
        assert!(err.to_string().contains("task lifecycle state"));
    }

    #[test]
    fn every_blockable_state_has_its_unblock_event() {
        for edge in TABLE.edges.iter().filter(|e| e.event == E::Block) {
            let event = unblock_event(edge.from).unwrap();
            assert_eq!(
                transition(Blocked, event, &Guards::default()),
                Ok(edge.from),
                "unblock from {}",
                edge.from
            );
        }
        for &state in LifecycleState::ALL {
            let blockable = TABLE
                .edges
                .iter()
                .any(|e| e.from == state && e.event == E::Block);
            assert_eq!(unblock_event(state).is_some(), blockable, "{state}");
        }
    }

    #[test]
    fn legacy_statuses_map_onto_eight_states() {
        let mut hit: Vec<LifecycleState> =
            TaskStatus::ALL.iter().map(|&s| from_legacy(s)).collect();
        hit.sort();
        hit.dedup();
        // Nothing old lands in Inbox: it is new with the source flow.
        assert_eq!(hit.len(), LifecycleState::ALL.len() - 1);
        assert!(!hit.contains(&Inbox));
        assert_eq!(from_legacy(TaskStatus::Merging), InProgress);
        assert_eq!(from_legacy(TaskStatus::Clarifying), Backlog);
        assert_eq!(from_legacy(TaskStatus::Cancelled), Archived);
    }
}
