//! The orchestrator's reactors (phase 5): intake, the queue and assignment, and execution
//! health, and QA; merge follows.

pub(crate) mod assign;
pub(crate) mod delivery;
// The scheduler (step 10.5) is the first caller of `start` outside tests.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) mod executor;
pub(crate) mod health;
pub(crate) mod intake;
pub(crate) mod qa;
pub(crate) mod queue;
