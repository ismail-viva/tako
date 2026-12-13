//! Work item statuses, from the data model's workflow text and the `tako work` commands.
//!
//! The doc states start, done, fail, retry and reassign. How an item becomes `blocked` or
//! `cancelled` is not stated; those six edges were decided with Ismail and carry
//! [`Basis::Decided`].

use super::{Basis, Edge, Guard, Guards, Table, TransitionError, events};
use crate::status::WorkItemStatus::{self, Blocked, Cancelled, Done, Failed, InProgress, Todo};

events! {
    /// What can happen to a work item.
    WorkItemEvent {
        /// `tako work start`.
        Start => "start",
        /// `tako work done`.
        Done => "done",
        /// `tako work fail`, or its session failed beyond resume.
        Fail => "fail",
        /// The orchestrator retries the item with the same agent (`attempt` goes up).
        Retry => "retry",
        /// The orchestrator gives the item to another matching agent (`attempt` goes up).
        Reassign => "reassign",
        /// The agent working on it is blocked.
        Block => "block",
        /// The blocker is answered.
        Unblock => "unblock",
        /// The lead removes the item, or the task is cancelled.
        Cancel => "cancel",
    }
}

const fn edge(
    from: WorkItemStatus,
    event: WorkItemEvent,
    guard: Option<Guard>,
    to: WorkItemStatus,
    label: &'static str,
) -> Edge<WorkItemStatus, WorkItemEvent> {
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
    from: WorkItemStatus,
    event: WorkItemEvent,
    to: WorkItemStatus,
    label: &'static str,
) -> Edge<WorkItemStatus, WorkItemEvent> {
    Edge {
        from,
        event,
        guard: None,
        to,
        label,
        basis: Basis::Decided,
    }
}

const CANCEL: &str = "lead removes it or the task is cancelled";

use WorkItemEvent as E;

/// The work item table.
pub static TABLE: Table<WorkItemStatus, WorkItemEvent> = Table {
    name: "work item",
    initial: Todo,
    initial_label: "planner or lead adds it",
    terminal: &[Done, Cancelled],
    edges: &[
        edge(
            Todo,
            E::Start,
            Some(Guard::DependenciesDone),
            InProgress,
            "tako work start",
        ),
        edge(InProgress, E::Done, None, Done, "tako work done"),
        edge(
            InProgress,
            E::Fail,
            None,
            Failed,
            "tako work fail, or its session failed",
        ),
        edge(
            Failed,
            E::Retry,
            Some(Guard::RetriesUnderLimit),
            Todo,
            "retried",
        ),
        edge(
            Failed,
            E::Reassign,
            Some(Guard::RetriesAtLimit),
            Todo,
            "reassigned to another agent",
        ),
        decided(InProgress, E::Block, Blocked, "agent is blocked"),
        decided(Blocked, E::Unblock, InProgress, "blocker answered"),
        decided(Todo, E::Cancel, Cancelled, CANCEL),
        decided(InProgress, E::Cancel, Cancelled, CANCEL),
        decided(Blocked, E::Cancel, Cancelled, CANCEL),
        decided(Failed, E::Cancel, Cancelled, CANCEL),
    ],
};

/// The work item status after `event` in status `from`.
///
/// # Errors
///
/// A [`TransitionError`] when there is no such move or its guard does not hold.
pub fn transition(
    from: WorkItemStatus,
    event: WorkItemEvent,
    guards: &Guards,
) -> Result<WorkItemStatus, TransitionError<WorkItemStatus, WorkItemEvent>> {
    TABLE.transition(from, event, guards)
}
