//! `message` and `delivery`.

use tako_core::UnixMs;
use tako_core::ids::{DeliveryId, MessageId, ProjectId, SessionId, TaskId};
use tako_core::status::{DeliveryState, MessageKind, MessagePriority, MessageTarget};

use super::table_row;

table_row! {
    /// A message between sessions or with you; one [`Delivery`] per recipient.
    Message = "message", id MessageId {
        /// The project.
        project_id: ProjectId,
        /// The task, for context.
        task_id: Option<TaskId>,
        /// The sender; null means you (set null when the session goes).
        from_session_id: Option<SessionId>,
        /// What kind of target `to_ref` names.
        to_kind: MessageTarget,
        /// Code name, task key or workspace code; null exactly when the target is you.
        to_ref: Option<String>,
        /// Urgent or normal lane.
        priority: MessagePriority,
        /// The text.
        body: String,
        /// The message this answers.
        reply_to_id: Option<MessageId>,
        /// Someone's words, or a prompt or nudge from Tako.
        kind: MessageKind,
    }
}

table_row! {
    /// One recipient's copy of a message (deleted with the message).
    Delivery = "delivery", id DeliveryId {
        /// The message.
        message_id: MessageId,
        /// The recipient session; null means your Inbox.
        recipient_session_id: Option<SessionId>,
        /// Where it stands.
        state: DeliveryState,
        /// Delivery attempts so far.
        attempts: u32,
        /// When it was pasted in.
        delivered_at: Option<UnixMs>,
        /// When it was read.
        read_at: Option<UnixMs>,
        /// The last failure.
        error: Option<String>,
    }
}
