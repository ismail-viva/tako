//! Workflows as they were stored before graphs per profile. Nothing writes that format any
//! more, but tasks started then still run on it, so the tests of the stage executor and the
//! scheduler do too; `graphs.rs` has the ones on today's documents.

use serde_json::{Value, json};
use tako_core::workflow::{Condition, Stage, WorkflowDoc};

/// A graph in the old format: stages in order, with transitions, "run together" groups and
/// templates on top.
#[derive(Clone)]
pub(super) struct Format1 {
    pub(super) stages: Vec<Stage>,
    pub(super) transitions: Vec<Value>,
    pub(super) parallel: Vec<Value>,
    pub(super) handoffs: Vec<Value>,
}

impl Format1 {
    pub(super) fn sequential(stages: Vec<Stage>) -> Self {
        Self {
            stages,
            transitions: Vec::new(),
            parallel: Vec::new(),
            handoffs: Vec::new(),
        }
    }

    /// The stored JSON, checked to read as a workflow without problems.
    pub(super) fn json(&self) -> String {
        let json = json!({
            "format": 1,
            "stages": self.stages,
            "transitions": self.transitions,
            "parallel": self.parallel,
            "handoffs": self.handoffs,
        })
        .to_string();
        assert_eq!(WorkflowDoc::from_json(&json).unwrap().validate(), Ok(()));
        json
    }
}

/// A transition.
pub(super) fn t(from: &str, on: Condition, to: &str, max: Option<u32>) -> Value {
    json!({ "from": from, "to": to, "on": on, "max_attempts": max })
}

/// The built-in workflow `code` as the release before stored it.
pub(super) fn built_in(code: &str) -> String {
    let all: Value = serde_json::from_str(include_str!(
        "../../../../tako-core/src/workflow/testdata/format1.json"
    ))
    .unwrap();
    all[code].to_string()
}
