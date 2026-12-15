//! Message delivery states: one recipient's copy of a message, from the data model's delivery
//! states and step 4.2 of the plan (queued and urgent lanes, delivered versus read).
//!
//! A copy is queued, pasted into the recipient's terminal (`pasting`, then `delivered`) and read
//! when the recipient acks or replies. A paste cut off by a restart is pasted again; a copy can
//! be read before it is pasted (`tako inbox` shows it whole). Your Inbox's copy is written
//! delivered, since nothing is pasted for it.

use super::{Basis, Edge, Guards, Table, TransitionError, events};
use crate::status::DeliveryState::{self, Delivered, Expired, Failed, Pasting, Queued, Read};

events! {
    /// What can happen to a delivery.
    DeliveryEvent {
        /// The daemon starts typing it into the recipient's terminal.
        Paste => "paste",
        /// The paste and its Enter were written.
        Pasted => "pasted",
        /// The recipient acks or replies.
        Read => "read",
        /// Pasting kept failing.
        Fail => "fail",
        /// The recipient's session is gone for good before it was pasted.
        Expire => "expire",
    }
}

const fn edge(
    from: DeliveryState,
    event: DeliveryEvent,
    to: DeliveryState,
    label: &'static str,
) -> Edge<DeliveryState, DeliveryEvent> {
    Edge {
        from,
        event,
        guard: None,
        to,
        label,
        basis: Basis::Doc,
    }
}

use DeliveryEvent as E;

/// The delivery table.
pub static TABLE: Table<DeliveryState, DeliveryEvent> = Table {
    name: "delivery",
    initial: Queued,
    initial_label: "sent",
    terminal: &[Read, Failed, Expired],
    edges: &[
        edge(
            Queued,
            E::Paste,
            Pasting,
            "urgent now, or queued at an idle prompt",
        ),
        edge(Pasting, E::Paste, Pasting, "pasted again after a restart"),
        edge(Pasting, E::Pasted, Delivered, "pasted with Enter"),
        edge(Delivered, E::Read, Read, "ack or reply"),
        edge(Queued, E::Read, Read, "ack or reply before it was pasted"),
        edge(Pasting, E::Fail, Failed, "pasting kept failing"),
        edge(Queued, E::Expire, Expired, "the recipient is gone"),
    ],
};

/// The delivery state after `event` in state `from`.
///
/// # Errors
///
/// A [`TransitionError`] when there is no such move.
pub fn transition(
    from: DeliveryState,
    event: DeliveryEvent,
) -> Result<DeliveryState, TransitionError<DeliveryState, DeliveryEvent>> {
    TABLE.transition(from, event, &Guards::default())
}
