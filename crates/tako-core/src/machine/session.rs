//! Agent session statuses: the data model's "Session lifecycle and resume" diagram, plus seven
//! edges its lifecycle text implies but the diagram leaves out (decided with Ismail, marked
//! [`Basis::Decided`]): a launch error or shutdown while starting, a lost heartbeat while idle or
//! waiting for approval, stopping while waiting for approval, and closing a failed or interrupted
//! session.

use super::{Basis, Edge, Guards, Table, TransitionError, events};
use crate::status::SessionStatus::{
    self, Closed, Completed, Failed, Idle, Interrupted, Running, Starting, Stopped, WaitingApproval,
};

events! {
    /// What can happen to an agent session.
    SessionEvent {
        /// `launch_cmd` or `resume_cmd` runs.
        Launched => "launched",
        /// The adapter's `idle_pattern` matches.
        IdleMatched => "idle_matched",
        /// Input or queued messages reach the session.
        Input => "input",
        /// The adapter's `permission_pattern` matches.
        PermissionMatched => "permission_matched",
        /// You answer the permission approval.
        ApprovalAnswered => "approval_answered",
        /// `tako done` or `tako approval work`.
        Submitted => "submitted",
        /// You stop the session, or its process exits.
        Stop => "stop",
        /// The process crashes, fails to launch, or stops heartbeating with no process left.
        Crash => "crash",
        /// A reboot or daemon shutdown.
        Interrupt => "interrupt",
        /// The daemon starts again and resumes interrupted sessions.
        DaemonStart => "daemon_start",
        /// You attach to a session that is not alive.
        Attach => "attach",
        /// The conversation is cleared or a new session starts (the next tab opens).
        Clear => "clear",
        /// You unassign the agent.
        Unassign => "unassign",
        /// You archive the task.
        ArchiveTask => "archive_task",
    }
}

const fn edge(
    from: SessionStatus,
    event: SessionEvent,
    to: SessionStatus,
    label: &'static str,
) -> Edge<SessionStatus, SessionEvent> {
    Edge {
        from,
        event,
        guard: None,
        to,
        label,
        basis: Basis::Doc,
    }
}

const fn decided(
    from: SessionStatus,
    event: SessionEvent,
    to: SessionStatus,
    label: &'static str,
) -> Edge<SessionStatus, SessionEvent> {
    Edge {
        from,
        event,
        guard: None,
        to,
        label,
        basis: Basis::Decided,
    }
}

const LAUNCHED: &str = "launch_cmd or resume_cmd runs";
const SUBMITTED: &str = "tako done or approval submitted";
const STOP: &str = "you stop it, or it exits";
const INTERRUPT: &str = "reboot or daemon shutdown";
const ATTACH: &str = "you attach";
const CLEAR: &str = "conversation cleared or new session, opens the next tab";
const UNASSIGN_OR_ARCHIVE: &str = "you unassign the agent or archive the task";

use SessionEvent as E;

/// The session table: the diagram's edges in its order, then the decided ones.
pub static TABLE: Table<SessionStatus, SessionEvent> = Table {
    name: "session",
    initial: Starting,
    initial_label: "task starts with the agent assigned",
    terminal: &[Closed],
    edges: &[
        edge(Starting, E::Launched, Running, LAUNCHED),
        edge(Running, E::IdleMatched, Idle, "idle_pattern matches"),
        edge(Idle, E::Input, Running, "input or queued messages"),
        edge(
            Running,
            E::PermissionMatched,
            WaitingApproval,
            "permission_pattern matches",
        ),
        edge(
            WaitingApproval,
            E::ApprovalAnswered,
            Running,
            "you answer the approval",
        ),
        edge(Running, E::Submitted, Completed, SUBMITTED),
        edge(Idle, E::Submitted, Completed, SUBMITTED),
        edge(Running, E::Stop, Stopped, STOP),
        edge(Idle, E::Stop, Stopped, STOP),
        edge(Running, E::Crash, Failed, "crash or launch error"),
        edge(Running, E::Interrupt, Interrupted, INTERRUPT),
        edge(Idle, E::Interrupt, Interrupted, INTERRUPT),
        edge(WaitingApproval, E::Interrupt, Interrupted, INTERRUPT),
        edge(
            Interrupted,
            E::DaemonStart,
            Starting,
            "daemon starts again, no attach needed",
        ),
        edge(Stopped, E::Attach, Starting, ATTACH),
        edge(Completed, E::Attach, Starting, ATTACH),
        edge(Failed, E::Attach, Starting, ATTACH),
        edge(Running, E::Clear, Closed, CLEAR),
        edge(Idle, E::Clear, Closed, CLEAR),
        edge(Stopped, E::Unassign, Closed, UNASSIGN_OR_ARCHIVE),
        edge(Stopped, E::ArchiveTask, Closed, UNASSIGN_OR_ARCHIVE),
        edge(Completed, E::ArchiveTask, Closed, "you archive the task"),
        decided(Starting, E::Crash, Failed, "launch error"),
        decided(Starting, E::Interrupt, Interrupted, INTERRUPT),
        decided(Idle, E::Crash, Failed, "no heartbeat and no process"),
        decided(
            WaitingApproval,
            E::Crash,
            Failed,
            "crash, or no heartbeat and no process",
        ),
        decided(WaitingApproval, E::Stop, Stopped, STOP),
        decided(Failed, E::Unassign, Closed, UNASSIGN_OR_ARCHIVE),
        decided(Failed, E::ArchiveTask, Closed, UNASSIGN_OR_ARCHIVE),
        decided(Interrupted, E::Unassign, Closed, UNASSIGN_OR_ARCHIVE),
        decided(Interrupted, E::ArchiveTask, Closed, UNASSIGN_OR_ARCHIVE),
    ],
};

/// The session status after `event` in status `from`.
///
/// # Errors
///
/// A [`TransitionError`] when the session table has no such move.
pub fn transition(
    from: SessionStatus,
    event: SessionEvent,
    guards: &Guards,
) -> Result<SessionStatus, TransitionError<SessionStatus, SessionEvent>> {
    TABLE.transition(from, event, guards)
}
