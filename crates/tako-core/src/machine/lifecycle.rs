//! Task lifecycle: the 8 board states of the multi-workspace flow (plan phase 9, step 9.1).
//!
//! The lifecycle says where a task stands with you; what agents do inside In Progress is the
//! task's workflow (stages per workspace), which never becomes a board column. Edges marked
//! [`Basis::Doc`] come from the multi-workspace spec and its plan; [`Basis::Decided`] edges were
//! added so no state is a dead end (Reprocess, Defer, and the per-state unblock events).
//!
//! Blocked remembers the state it left (`task.blocked_from_state`); [`unblock_event`] picks the
//! event that returns there, so unblocking stays table-driven.

use super::{Basis, Edge, Guard, Guards, Table, TransitionError, events};
pub use crate::status::LifecycleState;

impl LifecycleState {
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
        /// You request changes at an approval gate; the run goes back to Build.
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
        /// You bring back an archived task that was never done.
        Unarchive => "unarchive",
        /// You bring back an archived task that was done.
        UnarchiveDone => "unarchive_done",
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
    terminal: &[],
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
            "you request changes, back to Build",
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
        // And back.
        decided(Archived, E::Unarchive, Backlog, "you un-archive"),
        decided(
            Archived,
            E::UnarchiveDone,
            Done,
            "you un-archive finished work",
        ),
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn parse_errors_name_the_lifecycle() {
        let err = "testing".parse::<LifecycleState>().unwrap_err();
        assert!(err.to_string().contains("task lifecycle state"));
        assert_eq!(
            LifecycleState::AwaitingApproval.title(),
            "Awaiting Approval"
        );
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
}
