//! The orchestrator: the workflow engine's reactors. Intake starts the planner on new tasks,
//! the queue's loop runs the scheduler (runs, stages, parent orchestration) and the delivery
//! pipeline, and the sources bring tasks in.

pub(crate) mod asks;
pub(crate) mod autonomy;
pub(crate) mod brief;
pub(crate) mod checkup;
pub(crate) mod commits;
pub(crate) mod control;
pub(crate) mod delivery;
// `reassign`, `skip` and parts of `Started` wait for the Run tab (step 11.4).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod executor;
pub(crate) mod files;
pub(crate) mod gates;
pub(crate) mod intake;
pub(crate) mod parent;
pub(crate) mod pipeline;
pub(crate) mod queue;
pub(crate) mod scheduler;
pub(crate) mod sources;
pub(crate) mod team;
pub(crate) mod triage;
pub(crate) mod watch;
