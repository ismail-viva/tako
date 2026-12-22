//! Step 1.2: the session transition table (step 4.2 adds delivery, 4.5 approvals, step 9.1 the
//! task lifecycle). The legacy task status and work item tables left with the old engine.
//!
//! The expected edges below are written out by hand from the data model ("Workflow" text and the
//! "Session lifecycle and resume" diagram), separately from the tables in `tako_core::machine`.
//! Each test checks every (status, event, guard facts) triple, so a table can neither miss an
//! edge nor hold an extra one.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use proptest::prelude::*;
use tako_core::machine::approval::{self, ApprovalEvent as AE};
use tako_core::machine::delivery::{self, DeliveryEvent as DE};
use tako_core::machine::lifecycle::{self, LifecycleEvent as LE, LifecycleState as L};
use tako_core::machine::session::{self, SessionEvent as SE};
use tako_core::machine::{Basis, Guard, Guards, Symbol, Table, TransitionError};
use tako_core::status::{
    ApprovalStatus as A, ApprovalType as AT, DeliveryState as D, SessionStatus as S,
};

type TransitionFn<St, Ev> = fn(St, Ev, &Guards) -> Result<St, TransitionError<St, Ev>>;
type Expected<St, Ev> = &'static [(St, Ev, Option<Guard>, St)];

/// Every edge in the data model's session diagram, in its order, then the decided ones.
const SESSION_EDGES: Expected<S, SE> = &[
    (S::Starting, SE::Launched, None, S::Running),
    (S::Running, SE::IdleMatched, None, S::Idle),
    (S::Idle, SE::Input, None, S::Running),
    (S::Running, SE::PermissionMatched, None, S::WaitingApproval),
    (S::WaitingApproval, SE::ApprovalAnswered, None, S::Running),
    (S::Running, SE::Submitted, None, S::Completed),
    (S::Idle, SE::Submitted, None, S::Completed),
    (S::Running, SE::Stop, None, S::Stopped),
    (S::Idle, SE::Stop, None, S::Stopped),
    (S::Running, SE::Crash, None, S::Failed),
    (S::Running, SE::Interrupt, None, S::Interrupted),
    (S::Idle, SE::Interrupt, None, S::Interrupted),
    (S::WaitingApproval, SE::Interrupt, None, S::Interrupted),
    (S::Interrupted, SE::DaemonStart, None, S::Starting),
    (S::Stopped, SE::Attach, None, S::Starting),
    (S::Completed, SE::Attach, None, S::Starting),
    (S::Failed, SE::Attach, None, S::Starting),
    (S::Running, SE::Clear, None, S::Closed),
    (S::Idle, SE::Clear, None, S::Closed),
    (S::Stopped, SE::Unassign, None, S::Closed),
    (S::Stopped, SE::ArchiveTask, None, S::Closed),
    (S::Completed, SE::ArchiveTask, None, S::Closed),
    // Not in the diagram; decided with Ismail on 2026-12-13.
    (S::Starting, SE::Crash, None, S::Failed),
    (S::Starting, SE::Interrupt, None, S::Interrupted),
    (S::Idle, SE::Crash, None, S::Failed),
    (S::WaitingApproval, SE::Crash, None, S::Failed),
    (S::WaitingApproval, SE::Stop, None, S::Stopped),
    (S::Failed, SE::Unassign, None, S::Closed),
    (S::Failed, SE::ArchiveTask, None, S::Closed),
    (S::Interrupted, SE::Unassign, None, S::Closed),
    (S::Interrupted, SE::ArchiveTask, None, S::Closed),
];

/// The session diagram exactly as the data model draws it.
const DOC_SESSION_DIAGRAM: &str = "stateDiagram-v2
    [*] --> starting: task starts with the agent assigned
    starting --> running: launch_cmd or resume_cmd runs
    running --> idle: idle_pattern matches
    idle --> running: input or queued messages
    running --> waiting_approval: permission_pattern matches
    waiting_approval --> running: you answer the approval
    running --> completed: tako done or approval submitted
    idle --> completed: tako done or approval submitted
    running --> stopped: you stop it, or it exits
    idle --> stopped: you stop it, or it exits
    running --> failed: crash or launch error
    running --> interrupted: reboot or daemon shutdown
    idle --> interrupted: reboot or daemon shutdown
    waiting_approval --> interrupted: reboot or daemon shutdown
    interrupted --> starting: daemon starts again, no attach needed
    stopped --> starting: you attach
    completed --> starting: you attach
    failed --> starting: you attach
    running --> closed: conversation cleared or new session, opens the next tab
    idle --> closed: conversation cleared or new session, opens the next tab
    stopped --> closed: you unassign the agent or archive the task
    completed --> closed: you archive the task
    closed --> [*]
";

/// The task lifecycle (step 9.1), written out from the multi-workspace plan.
const LIFECYCLE_EDGES: Expected<L, LE> = &[
    (L::Inbox, LE::Triage, None, L::Backlog),
    (L::Inbox, LE::Approve, None, L::Ready),
    (L::Backlog, LE::Approve, None, L::Ready),
    (L::Backlog, LE::Reprocess, None, L::Inbox),
    (L::Ready, LE::Defer, None, L::Backlog),
    (
        L::Ready,
        LE::Start,
        Some(Guard::DependenciesDone),
        L::InProgress,
    ),
    (
        L::InProgress,
        LE::RequestApproval,
        None,
        L::AwaitingApproval,
    ),
    (L::InProgress, LE::Complete, None, L::Done),
    (L::AwaitingApproval, LE::Approve, None, L::InProgress),
    (L::AwaitingApproval, LE::RequestChanges, None, L::InProgress),
    (L::AwaitingApproval, LE::Complete, None, L::Done),
    (L::Ready, LE::Block, None, L::Blocked),
    (L::InProgress, LE::Block, None, L::Blocked),
    (L::AwaitingApproval, LE::Block, None, L::Blocked),
    (L::Blocked, LE::UnblockReady, None, L::Ready),
    (L::Blocked, LE::UnblockInProgress, None, L::InProgress),
    (L::Blocked, LE::UnblockApproval, None, L::AwaitingApproval),
    (L::Inbox, LE::Reject, None, L::Archived),
    (L::Backlog, LE::Reject, None, L::Archived),
    (L::AwaitingApproval, LE::Reject, None, L::Archived),
    (L::Ready, LE::Cancel, None, L::Archived),
    (L::InProgress, LE::Cancel, None, L::Archived),
    (L::AwaitingApproval, LE::Cancel, None, L::Archived),
    (L::Blocked, LE::Cancel, None, L::Archived),
    (L::Inbox, LE::Archive, None, L::Archived),
    (L::Backlog, LE::Archive, None, L::Archived),
    (L::Ready, LE::Archive, None, L::Archived),
    (L::Done, LE::Archive, None, L::Archived),
    (L::Archived, LE::Unarchive, None, L::Backlog),
    (L::Archived, LE::UnarchiveDone, None, L::Done),
];

/// The expected result of `event` in `from` with `guards`, from a hand-written edge list.
fn expected<St: Symbol, Ev: Symbol>(
    edges: Expected<St, Ev>,
    from: St,
    event: Ev,
    guards: &Guards,
) -> Option<St> {
    let mut hits = edges
        .iter()
        .filter(|(f, e, g, _)| *f == from && *e == event && g.is_none_or(|g| g.holds(guards)));
    let hit = hits.next().map(|(_, _, _, to)| *to);
    assert!(
        hits.next().is_none(),
        "expected list is ambiguous at {from} on {event}"
    );
    hit
}

/// Checks every (status, event, guards) triple against the expected list, both ways.
fn check_exhaustive<St: Symbol, Ev: Symbol>(
    table: &Table<St, Ev>,
    statuses: &[St],
    events: &[Ev],
    edges: Expected<St, Ev>,
) {
    for &from in statuses {
        for &event in events {
            for guards in Guards::all_combinations() {
                let want = expected(edges, from, event, &guards);
                let got = table.transition(from, event, &guards).ok();
                assert_eq!(
                    got, want,
                    "{} at {from} on {event} with {guards:?}",
                    table.name
                );
            }
        }
    }
    let table_edges: Vec<_> = table
        .edges
        .iter()
        .map(|e| (e.from, e.event, e.guard, e.to))
        .collect();
    assert_eq!(
        table_edges,
        edges.to_vec(),
        "{}: table order or content differs",
        table.name
    );
}

/// Every status is reachable from the initial one, and only terminal statuses are dead ends.
fn check_shape<St: Symbol, Ev: Symbol>(table: &Table<St, Ev>, statuses: &[St]) {
    let mut reached = vec![table.initial];
    let mut i = 0;
    while i < reached.len() {
        let from = reached[i];
        for edge in table.edges.iter().filter(|e| e.from == from) {
            if !reached.contains(&edge.to) {
                reached.push(edge.to);
            }
        }
        i += 1;
    }
    for &status in statuses {
        assert!(
            reached.contains(&status),
            "{}: {status} is unreachable",
            table.name
        );
        let has_way_out = table.edges.iter().any(|e| e.from == status);
        assert_eq!(
            has_way_out,
            !table.is_terminal(status),
            "{}: {status} terminal flag does not match its edges",
            table.name
        );
    }
}

// Table-driven: one assertion per allowed edge, with the edge's guard satisfied.

fn satisfying(guard: Option<Guard>) -> Guards {
    Guards {
        dependencies_done: guard == Some(Guard::DependenciesDone),
    }
}

fn violating(guard: Guard) -> Guards {
    match guard {
        Guard::DependenciesDone => Guards::default(),
    }
}

fn check_each_edge<St: Symbol, Ev: Symbol>(
    transition: TransitionFn<St, Ev>,
    edges: Expected<St, Ev>,
) {
    for &(from, event, guard, to) in edges {
        assert_eq!(
            transition(from, event, &satisfying(guard)),
            Ok(to),
            "{from} on {event}"
        );
        if let Some(g) = guard {
            let sibling = edges.iter().any(|&(f, e, sg, _)| {
                f == from && e == event && sg.is_some_and(|sg| sg != g && sg.holds(&violating(g)))
            });
            let got = transition(from, event, &violating(g));
            if sibling {
                assert_ne!(got, Ok(to), "{from} on {event} must need {g}");
            } else {
                assert!(
                    matches!(got, Err(TransitionError::GuardFailed { guard, .. }) if guard == g),
                    "{from} on {event} must need {g}"
                );
            }
        }
    }
}

#[test]
fn session_each_edge() {
    check_each_edge(session::transition, SESSION_EDGES);
}

#[test]
fn lifecycle_each_edge() {
    check_each_edge(lifecycle::transition, LIFECYCLE_EDGES);
}

#[test]
fn lifecycle_table_is_exactly_the_plan() {
    check_exhaustive(&lifecycle::TABLE, L::ALL, LE::ALL, LIFECYCLE_EDGES);
    check_shape(&lifecycle::TABLE, L::ALL);
    assert_eq!(lifecycle::TABLE.initial, L::Inbox);
    assert_eq!(lifecycle::TABLE.terminal, &[] as &[L]);
    assert_eq!(L::ALL.len(), 8, "one board column per state");
    let decided: Vec<(String, String)> = lifecycle::TABLE
        .edges
        .iter()
        .filter(|e| e.basis == Basis::Decided)
        .map(|e| (e.from.to_string(), e.to.to_string()))
        .collect();
    assert_eq!(
        decided,
        [
            ("backlog", "inbox"),
            ("ready", "backlog"),
            ("blocked", "ready"),
            ("blocked", "in_progress"),
            ("blocked", "awaiting_approval"),
            ("archived", "backlog"),
            ("archived", "done"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
    );
}

#[test]
fn session_table_is_exactly_the_diagram() {
    check_exhaustive(&session::TABLE, S::ALL, SE::ALL, SESSION_EDGES);
    check_shape(&session::TABLE, S::ALL);
    assert_eq!(session::TABLE.initial, S::Starting);
    assert_eq!(session::TABLE.terminal, &[S::Closed]);
    let doc_edges = session::TABLE
        .edges
        .iter()
        .filter(|e| e.basis == Basis::Doc)
        .count();
    assert_eq!(doc_edges, 22, "every diagram edge is marked doc");
}

/// Every delivery edge, from the delivery states and step 4.2.
const DELIVERY_EDGES: Expected<D, DE> = &[
    (D::Queued, DE::Paste, None, D::Pasting),
    (D::Pasting, DE::Paste, None, D::Pasting),
    (D::Pasting, DE::Pasted, None, D::Delivered),
    (D::Delivered, DE::Read, None, D::Read),
    (D::Queued, DE::Read, None, D::Read),
    (D::Pasting, DE::Fail, None, D::Failed),
];

#[test]
fn delivery_table_is_exactly_the_list() {
    check_exhaustive(&delivery::TABLE, D::ALL, DE::ALL, DELIVERY_EDGES);
    check_shape(&delivery::TABLE, D::ALL);
    assert_eq!(delivery::TABLE.initial, D::Queued);
    assert_eq!(delivery::transition(D::Delivered, DE::Read), Ok(D::Read));
    assert!(delivery::transition(D::Read, DE::Paste).is_err());
}

/// Every approval edge, from the approval statuses and step 4.5.
const APPROVAL_EDGES: Expected<A, AE> = &[
    (A::Pending, AE::Approve, None, A::Approved),
    (A::Pending, AE::RequestChanges, None, A::ChangesRequested),
    (A::Pending, AE::Reject, None, A::Rejected),
    (A::Pending, AE::Answer, None, A::Answered),
    (A::Pending, AE::Acknowledge, None, A::Acknowledged),
    (A::Pending, AE::Cancel, None, A::Cancelled),
    (A::Pending, AE::Stale, None, A::Stale),
];

#[test]
fn approval_table_is_exactly_the_list() {
    check_exhaustive(&approval::TABLE, A::ALL, AE::ALL, APPROVAL_EDGES);
    check_shape(&approval::TABLE, A::ALL);
    assert_eq!(approval::TABLE.initial, A::Pending);
    // Each type takes only its own decisions.
    let takes = |ty: AT| -> Vec<AE> {
        AE::ALL
            .iter()
            .copied()
            .filter(|e| !matches!(e, AE::Cancel | AE::Stale) && approval::allows(ty, *e))
            .collect()
    };
    assert_eq!(takes(AT::Clarification), [AE::Answer]);
    assert_eq!(
        takes(AT::Plan),
        [AE::Approve, AE::RequestChanges, AE::Reject]
    );
    assert_eq!(
        takes(AT::Work),
        [AE::Approve, AE::RequestChanges, AE::Reject]
    );
    assert_eq!(
        takes(AT::Merge),
        [AE::Approve, AE::RequestChanges, AE::Reject]
    );
    assert_eq!(takes(AT::Permission), [AE::Approve, AE::Reject, AE::Answer]);
    assert_eq!(takes(AT::Blocker), [AE::Answer, AE::Acknowledge]);
    assert_eq!(takes(AT::Failure), [AE::Acknowledge]);
    assert_eq!(takes(AT::Delivered), [AE::Acknowledge]);
    assert_eq!(
        approval::transition(AT::Plan, A::Pending, AE::Approve),
        Ok(A::Approved)
    );
    assert!(approval::transition(AT::Clarification, A::Pending, AE::Approve).is_err());
    assert!(approval::transition(AT::Permission, A::Approved, AE::Reject).is_err());
}

#[test]
fn decided_edges_are_marked() {
    assert_eq!(
        session::TABLE
            .edges
            .iter()
            .filter(|e| e.basis == Basis::Decided)
            .count(),
        9
    );
}

#[test]
fn default_guards_are_cautious() {
    let none = Guards::default();
    assert!(lifecycle::transition(L::Ready, LE::Start, &none).is_err());
}

#[test]
fn errors_are_typed_and_readable() {
    let err = session::transition(S::Closed, SE::Attach, &Guards::default()).unwrap_err();
    assert_eq!(
        err,
        TransitionError::NoEdge {
            machine: "session",
            from: S::Closed,
            event: SE::Attach
        }
    );
    assert_eq!(err.to_string(), "session cannot move from closed on attach");

    let err = lifecycle::transition(L::Ready, LE::Start, &Guards::default()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "lifecycle cannot move from ready on start: needs dependencies done"
    );
}

#[test]
fn session_mermaid_matches_the_doc() {
    let doc_only: String = session::TABLE
        .mermaid()
        .lines()
        .filter(|line| !line.ends_with(" (added)"))
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(doc_only, DOC_SESSION_DIAGRAM);
}

/// docs/state-machines.md is generated from the tables. Run with `TAKO_BLESS=1` to rewrite it.
#[test]
fn docs_match_the_tables() {
    let generated = docs_markdown();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/state-machines.md");
    if std::env::var_os("TAKO_BLESS").is_some() {
        std::fs::write(path, &generated).unwrap();
    }
    let committed = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    assert_eq!(
        committed, generated,
        "run TAKO_BLESS=1 cargo nextest run -p tako-core"
    );
}

fn docs_markdown() -> String {
    let mut out = String::from(
        "# State machines\n\n\
         Generated from `crates/tako-core/src/machine/` by the `docs_match_the_tables` test \
         (`TAKO_BLESS=1 cargo nextest run -p tako-core` rewrites this file). Statuses change only \
         through these tables. Guards are in brackets. Edges marked \"(added)\" are not in the \
         data model; Ismail agreed them on 2026-12-13 (PROGRESS.md, Decisions). The task lifecycle \
         (8 board states) comes from the multi-workspace plan (2026-12-19); its \"(added)\" edges \
         keep every state reachable, and unblocking returns to `task.blocked_from_state`.\n",
    );
    section(&mut out, "Task lifecycle", &lifecycle::TABLE);
    section(&mut out, "Agent session", &session::TABLE);
    section(&mut out, "Message delivery", &delivery::TABLE);
    section(&mut out, "Approval", &approval::TABLE);
    out
}

fn section<St: Symbol, Ev: Symbol>(out: &mut String, title: &str, table: &Table<St, Ev>) {
    out.push_str(&format!(
        "\n## {title}\n\n```mermaid\n{}```\n\n",
        table.mermaid()
    ));
    out.push_str("| From | Event | Guard | To | Basis |\n| --- | --- | --- | --- | --- |\n");
    for e in table.edges {
        let guard = e.guard.map_or_else(|| "-".to_owned(), |g| g.to_string());
        let basis = match e.basis {
            Basis::Doc => "doc",
            Basis::Decided => "added",
        };
        out.push_str(&format!(
            "| {} | {} | {guard} | {} | {basis} |\n",
            e.from, e.event, e.to
        ));
    }
}

// Random event sequences.

fn walk<St: Symbol, Ev: Symbol>(
    table: &Table<St, Ev>,
    statuses: &[St],
    steps: &[(Ev, Guards)],
) -> Result<(), TestCaseError> {
    let mut state = table.initial;
    for &(event, guards) in steps {
        match table.transition(state, event, &guards) {
            Ok(to) => {
                prop_assert!(
                    !table.is_terminal(state),
                    "left terminal {state} on {event}"
                );
                prop_assert!(statuses.contains(&to));
                let edge = table.edges.iter().find(|e| {
                    e.from == state && e.event == event && e.guard.is_none_or(|g| g.holds(&guards))
                });
                prop_assert_eq!(edge.map(|e| e.to), Some(to));
                state = to;
            }
            Err(TransitionError::NoEdge {
                from, event: ev, ..
            })
            | Err(TransitionError::GuardFailed {
                from, event: ev, ..
            }) => {
                prop_assert_eq!(from, state);
                prop_assert_eq!(ev, event);
            }
        }
    }
    Ok(())
}

fn guards() -> impl Strategy<Value = Guards> {
    any::<bool>().prop_map(|d| Guards {
        dependencies_done: d,
    })
}

proptest! {
    #[test]
    fn session_random_sequences(steps in prop::collection::vec((prop::sample::select(SE::ALL), guards()), 0..200)) {
        walk(&session::TABLE, S::ALL, &steps)?;
    }

    #[test]
    fn lifecycle_random_sequences(steps in prop::collection::vec((prop::sample::select(LE::ALL), guards()), 0..200)) {
        walk(&lifecycle::TABLE, L::ALL, &steps)?;
    }

    #[test]
    fn closed_session_is_terminal(event in prop::sample::select(SE::ALL), g in guards()) {
        prop_assert!(session::transition(S::Closed, event, &g).is_err());
    }
}
