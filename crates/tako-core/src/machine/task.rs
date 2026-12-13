//! Task statuses: the workflow stages in the data model's "Workflow" text.
//!
//! The doc does not say how a task leaves `clarifying` or `blocked`, how it reaches `archived`,
//! how it is cancelled before approval, or what happens when a merge fails. Those edges were
//! decided with Ismail and carry [`Basis::Decided`].

use super::{Basis, Edge, Guard, Guards, Table, TransitionError, events};
use crate::status::TaskStatus::{
    self, Archived, AwaitingApproval, Backlog, Blocked, Cancelled, Clarifying, Done, InProgress,
    InReview, Merging, Planned, Testing, Todo,
};

events! {
    /// What can happen to a task.
    TaskEvent {
        /// The planner opens a clarification approval at intake.
        Clarify => "clarify",
        /// The planner finished intake and nothing is unclear; the task joins the queue.
        Queue => "queue",
        /// You answered the clarification.
        ClarificationAnswered => "clarification_answered",
        /// A slot is free and the planner splits the work, assigns agents and creates worktrees.
        Plan => "plan",
        /// The sessions start (after you approve the plan when `plan_approval` is on).
        Start => "start",
        /// Every implement work item is done.
        ImplementDone => "implement_done",
        /// The testers' checks passed.
        TestsPassed => "tests_passed",
        /// A test or review check failed; fix items were created for the feedback.
        CheckFailed => "check_failed",
        /// The lead submitted the review summary.
        SubmitForApproval => "submit_for_approval",
        /// `auto_merge` is on, so Tako delivers without your approval.
        AutoMerge => "auto_merge",
        /// You approved the work.
        Approve => "approve",
        /// You requested changes.
        RequestChanges => "request_changes",
        /// You rejected the work.
        Reject => "reject",
        /// Every task branch merged and final verification passed.
        Merged => "merged",
        /// A merge conflicted or final verification failed; a blocker approval is opened.
        MergeFailed => "merge_failed",
        /// You answered the blocker.
        Unblock => "unblock",
        /// You cancelled the task.
        Cancel => "cancel",
        /// You archived the task.
        Archive => "archive",
    }
}

const fn edge(
    from: TaskStatus,
    event: TaskEvent,
    guard: Option<Guard>,
    to: TaskStatus,
    label: &'static str,
) -> Edge<TaskStatus, TaskEvent> {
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
    from: TaskStatus,
    event: TaskEvent,
    to: TaskStatus,
    label: &'static str,
) -> Edge<TaskStatus, TaskEvent> {
    Edge {
        from,
        event,
        guard: None,
        to,
        label,
        basis: Basis::Decided,
    }
}

const QA_FAILED: &str = "a check failed, fix items created";
const CANCEL: &str = "you cancel the task";
const QA_LIMIT: &str = "a check failed after max_qa_iterations";

use TaskEvent as E;

/// The task table, in workflow order.
pub static TABLE: Table<TaskStatus, TaskEvent> = Table {
    name: "task",
    initial: Backlog,
    initial_label: "you type a goal",
    terminal: &[Archived],
    edges: &[
        // Intake.
        edge(
            Backlog,
            E::Clarify,
            None,
            Clarifying,
            "unclear or risky, clarification approval",
        ),
        edge(
            Backlog,
            E::Queue,
            None,
            Todo,
            "intake done, joins the queue",
        ),
        decided(
            Clarifying,
            E::ClarificationAnswered,
            Backlog,
            "you answer, intake goes on",
        ),
        // Planning and assignment.
        edge(
            Todo,
            E::Plan,
            Some(Guard::DependenciesDone),
            Planned,
            "slot free, planner splits and assigns",
        ),
        edge(
            Planned,
            E::Start,
            None,
            InProgress,
            "sessions start, after plan approval if on",
        ),
        // Quality assurance.
        edge(
            InProgress,
            E::ImplementDone,
            None,
            Testing,
            "every implement item done",
        ),
        edge(
            Testing,
            E::TestsPassed,
            None,
            InReview,
            "tests pass, reviewers check",
        ),
        edge(
            Testing,
            E::CheckFailed,
            Some(Guard::IterationUnderLimit),
            InProgress,
            QA_FAILED,
        ),
        edge(
            Testing,
            E::CheckFailed,
            Some(Guard::IterationAtLimit),
            Blocked,
            QA_LIMIT,
        ),
        edge(
            InReview,
            E::CheckFailed,
            Some(Guard::IterationUnderLimit),
            InProgress,
            QA_FAILED,
        ),
        edge(
            InReview,
            E::CheckFailed,
            Some(Guard::IterationAtLimit),
            Blocked,
            QA_LIMIT,
        ),
        // Approval and delivery.
        edge(
            InReview,
            E::SubmitForApproval,
            Some(Guard::RequiredChecksPassed),
            AwaitingApproval,
            "lead submits the review summary",
        ),
        edge(
            InReview,
            E::AutoMerge,
            Some(Guard::RequiredChecksPassed),
            Merging,
            "auto_merge on, skips your approval",
        ),
        edge(AwaitingApproval, E::Approve, None, Merging, "you approve"),
        edge(
            AwaitingApproval,
            E::RequestChanges,
            None,
            InProgress,
            "you request changes",
        ),
        edge(AwaitingApproval, E::Reject, None, Cancelled, "you reject"),
        edge(
            Merging,
            E::Merged,
            None,
            Done,
            "branches merged, final verification passed",
        ),
        decided(
            Merging,
            E::MergeFailed,
            Blocked,
            "merge or final verification failed",
        ),
        // Ways out of blocked, done and cancelled.
        decided(Blocked, E::Unblock, InProgress, "you answer the blocker"),
        decided(Done, E::Archive, Archived, "you archive the task"),
        decided(Cancelled, E::Archive, Archived, "you archive the task"),
        // Cancelling before the end.
        decided(Backlog, E::Cancel, Cancelled, CANCEL),
        decided(Clarifying, E::Cancel, Cancelled, CANCEL),
        decided(Todo, E::Cancel, Cancelled, CANCEL),
        decided(Planned, E::Cancel, Cancelled, CANCEL),
        decided(InProgress, E::Cancel, Cancelled, CANCEL),
        decided(Testing, E::Cancel, Cancelled, CANCEL),
        decided(InReview, E::Cancel, Cancelled, CANCEL),
        decided(AwaitingApproval, E::Cancel, Cancelled, CANCEL),
        decided(Merging, E::Cancel, Cancelled, CANCEL),
        decided(Blocked, E::Cancel, Cancelled, CANCEL),
    ],
};

/// The task status after `event` in status `from`.
///
/// # Errors
///
/// A [`TransitionError`] when the workflow has no such move or its guard does not hold.
pub fn transition(
    from: TaskStatus,
    event: TaskEvent,
    guards: &Guards,
) -> Result<TaskStatus, TransitionError<TaskStatus, TaskEvent>> {
    TABLE.transition(from, event, guards)
}
