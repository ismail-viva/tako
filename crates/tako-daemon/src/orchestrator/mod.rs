//! The orchestrator's reactors (phase 5): intake, the queue and assignment, and execution
//! health, and QA; merge follows.

pub(crate) mod assign;
pub(crate) mod delivery;
// `reassign`, `skip` and parts of `Started` wait for the Runs tab (step 11.4).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod executor;
pub(crate) mod health;
pub(crate) mod intake;
pub(crate) mod parent;
pub(crate) mod pipeline;
pub(crate) mod qa;
pub(crate) mod queue;
pub(crate) mod scheduler;
pub(crate) mod sources;
pub(crate) mod triage;
