//! Approval states, from the data model's approval statuses and step 4.5 of the plan.
//!
//! An approval is asked once (`pending`) and decided once. Which decisions an approval takes
//! depends on its type ([`allows`]): you answer a clarification, approve, request changes on or
//! reject a stage or a merge, allow or deny a permission, and answer or acknowledge a blocker.
//! On a written task those three start it, send it back to its writer or archive it; on a plan,
//! approve and request changes; on a problem they try again, send the work back with your note or
//! cancel the task.
//! The daemon cancels an approval nobody needs any more and marks a permission prompt stale when
//! its session was cut off.

use super::{Basis, Edge, Guards, Table, TransitionError, events};
use crate::status::ApprovalStatus::{
    self, Acknowledged, Answered, Approved, Cancelled, ChangesRequested, Pending, Rejected, Stale,
};
use crate::status::ApprovalType;

events! {
    /// What can happen to an approval.
    ApprovalEvent {
        /// You approve (a permission: you allow it).
        Approve => "approve",
        /// You send it back with feedback.
        RequestChanges => "request_changes",
        /// You reject it (a permission: you deny it).
        Reject => "reject",
        /// You answer it, or answered its prompt in the terminal.
        Answer => "answer",
        /// You saw it.
        Acknowledge => "acknowledge",
        /// The daemon withdraws it: nobody waits for it any more.
        Cancel => "cancel",
        /// Its session was cut off while it waited.
        Stale => "stale",
    }
}

const fn edge(
    event: ApprovalEvent,
    to: ApprovalStatus,
    label: &'static str,
    basis: Basis,
) -> Edge<ApprovalStatus, ApprovalEvent> {
    Edge {
        from: Pending,
        event,
        guard: None,
        to,
        label,
        basis,
    }
}

use ApprovalEvent as E;

/// The approval table.
pub static TABLE: Table<ApprovalStatus, ApprovalEvent> = Table {
    name: "approval",
    initial: Pending,
    initial_label: "asked",
    terminal: &[
        Approved,
        ChangesRequested,
        Rejected,
        Answered,
        Acknowledged,
        Cancelled,
        Stale,
    ],
    edges: &[
        edge(E::Approve, Approved, "you approve", Basis::Doc),
        edge(
            E::RequestChanges,
            ChangesRequested,
            "you request changes",
            Basis::Doc,
        ),
        edge(E::Reject, Rejected, "you reject", Basis::Doc),
        edge(E::Answer, Answered, "you answer", Basis::Doc),
        edge(E::Acknowledge, Acknowledged, "you acknowledge", Basis::Doc),
        edge(E::Cancel, Cancelled, "nobody waits for it", Basis::Doc),
        edge(E::Stale, Stale, "its session was cut off", Basis::Decided),
    ],
};

/// Whether an approval of type `ty` takes `event`.
#[must_use]
pub const fn allows(ty: ApprovalType, event: ApprovalEvent) -> bool {
    use ApprovalType as T;
    match event {
        E::Cancel | E::Stale => true,
        E::Approve => matches!(
            ty,
            T::Work | T::Merge | T::Permission | T::Task | T::Plan | T::Problem
        ),
        E::Reject => matches!(
            ty,
            T::Work | T::Merge | T::Permission | T::Task | T::Problem
        ),
        E::RequestChanges => {
            matches!(ty, T::Work | T::Merge | T::Task | T::Plan | T::Problem)
        }
        E::Answer => matches!(ty, T::Clarification | T::Blocker | T::Permission),
        E::Acknowledge => matches!(ty, T::Blocker),
    }
}

/// The approval status after `event` on an approval of type `ty` in state `from`.
///
/// # Errors
///
/// A [`TransitionError`] when there is no such move, or the type doesn't take the event.
pub fn transition(
    ty: ApprovalType,
    from: ApprovalStatus,
    event: ApprovalEvent,
) -> Result<ApprovalStatus, TransitionError<ApprovalStatus, ApprovalEvent>> {
    if !allows(ty, event) {
        return Err(TransitionError::NoEdge {
            machine: TABLE.name,
            from,
            event,
        });
    }
    TABLE.transition(from, event, &Guards::default())
}
