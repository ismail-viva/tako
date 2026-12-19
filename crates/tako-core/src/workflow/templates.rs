//! The built-in workflow templates from the multi-workspace spec, plus the generic fallback the
//! resolver uses when nothing else matches. The migration seeds them as global workflow
//! definitions; "Use template" copies one into a project or global definition.

use super::{Condition, ExecutionMode, Stage, StageType, Transition, WorkflowGraph};

/// One built-in template.
#[derive(Debug, Clone, Copy)]
pub struct Template {
    /// Stable code, e.g. `tdd`.
    pub code: &'static str,
    /// What the gallery shows.
    pub name: &'static str,
    /// One line on when to use it.
    pub description: &'static str,
    /// Builds the graph.
    pub graph: fn() -> WorkflowGraph,
}

/// The generic fallback, the last level of workflow resolution.
pub const GENERIC: &str = "generic";

/// The 7 templates in the spec's order, then the generic fallback.
pub const ALL: &[Template] = &[
    Template {
        code: "standard",
        name: "Standard Development",
        description: "Analyze, plan, build, test, review and validate",
        graph: standard,
    },
    Template {
        code: "tdd",
        name: "TDD",
        description: "Tests first, then build until they pass",
        graph: tdd,
    },
    Template {
        code: "bug_fix",
        name: "Bug Fix",
        description: "Reproduce the bug, add a regression test, fix it",
        graph: bug_fix,
    },
    Template {
        code: "debug",
        name: "Debug",
        description: "Reproduce, investigate, fix and validate",
        graph: debug,
    },
    Template {
        code: "refactor",
        name: "Refactoring",
        description: "Restructure code without changing behaviour",
        graph: refactor,
    },
    Template {
        code: "pr_review",
        name: "PR Review",
        description: "Review a change and write feedback",
        graph: pr_review,
    },
    Template {
        code: "quick",
        name: "Quick Task",
        description: "Small changes with the fewest stages",
        graph: quick,
    },
    Template {
        code: GENERIC,
        name: "Generic",
        description: "Fallback when no workflow is set: analyze, build, test, validate",
        graph: generic,
    },
];

/// The old fixed pipeline (implement, test, review, fix, verify) as a workflow: tasks that were
/// already running when the flow changed finish on it (migration 0008). Not in the gallery.
pub const LEGACY: Template = Template {
    code: "legacy",
    name: "Legacy pipeline",
    description: "The fixed flow before workflows: implement, test, review, fix, verify",
    graph: legacy,
};

/// The template with `code`, the legacy pipeline included.
#[must_use]
pub fn by_code(code: &str) -> Option<&'static Template> {
    ALL.iter()
        .chain(std::iter::once(&LEGACY))
        .find(|t| t.code == code)
}

/// Fix loops: how often a failed check may send the work back.
const FIX_ATTEMPTS: u32 = 3;

fn stage(key: &str, name: &str, stage_type: StageType, role: &str) -> Stage {
    let mut stage = Stage::new(key, name, stage_type);
    stage.role = Some(role.to_owned());
    stage
}

fn optional(mut stage: Stage) -> Stage {
    stage.optional = true;
    stage.on_failure = super::FailureAction::Skip;
    stage
}

fn inputs(mut stage: Stage, from: &[&str]) -> Stage {
    stage.inputs = from.iter().map(|s| (*s).to_owned()).collect();
    stage
}

fn approval() -> Stage {
    let mut stage = Stage::new("approval", "Human Approval", StageType::HumanApproval);
    stage.mode = ExecutionMode::Manual;
    stage
}

fn on(from: &str, condition: Condition, to: &str) -> Transition {
    Transition {
        from: from.to_owned(),
        to: to.to_owned(),
        on: condition,
        max_attempts: None,
    }
}

fn looped(from: &str, condition: Condition, to: &str) -> Transition {
    Transition {
        max_attempts: Some(FIX_ATTEMPTS),
        ..on(from, condition, to)
    }
}

fn analyze() -> Stage {
    stage("analyze", "Analyze", StageType::Analyze, "planner")
}

fn build() -> Stage {
    inputs(
        stage("build", "Build", StageType::Build, "developer"),
        &["analyze"],
    )
}

fn test() -> Stage {
    stage("test", "Test", StageType::Test, "tester")
}

fn review() -> Stage {
    stage("review", "Review", StageType::Review, "reviewer")
}

fn validate() -> Stage {
    stage("validate", "Validate", StageType::Validate, "tester")
}

fn fix() -> Stage {
    stage("fix", "Fix", StageType::Fix, "developer")
}

/// Analyze → Plan → Build → Test → Review → Validate; a failed test or review goes back to
/// Build.
#[must_use]
pub fn standard() -> WorkflowGraph {
    let mut graph = WorkflowGraph::sequential(vec![
        analyze(),
        stage("plan", "Plan", StageType::Plan, "planner"),
        inputs(
            stage("build", "Build", StageType::Build, "developer"),
            &["analyze", "plan"],
        ),
        test(),
        review(),
        validate(),
    ]);
    graph.transitions = vec![
        looped("test", Condition::Fail, "build"),
        looped("review", Condition::Fail, "build"),
    ];
    graph
}

/// Analyze → Generate Tests → Build → Test → Fix (if needed) → Review.
#[must_use]
pub fn tdd() -> WorkflowGraph {
    let mut fix_stage = optional(fix());
    fix_stage.inputs = vec!["test".to_owned()];
    let mut graph = WorkflowGraph::sequential(vec![
        analyze(),
        inputs(
            stage(
                "generate_tests",
                "Generate Tests",
                StageType::GenerateTests,
                "tester",
            ),
            &["analyze"],
        ),
        inputs(
            stage("build", "Build", StageType::Build, "developer"),
            &["analyze", "generate_tests"],
        ),
        test(),
        fix_stage,
        review(),
    ]);
    graph.transitions = vec![
        on("test", Condition::Pass, "review"),
        on("test", Condition::Fail, "fix"),
        looped("fix", Condition::Pass, "test"),
    ];
    graph
}

/// Analyze Bug → Reproduce → Generate Regression Test → Fix → Test → Review (optional).
#[must_use]
pub fn bug_fix() -> WorkflowGraph {
    let mut graph = WorkflowGraph::sequential(vec![
        stage("analyze", "Analyze Bug", StageType::Analyze, "planner"),
        inputs(
            stage("reproduce", "Reproduce", StageType::Custom, "tester"),
            &["analyze"],
        ),
        inputs(
            stage(
                "regression_test",
                "Generate Regression Test",
                StageType::GenerateTests,
                "tester",
            ),
            &["reproduce"],
        ),
        inputs(fix(), &["reproduce", "regression_test"]),
        test(),
        optional(review()),
    ]);
    graph.transitions = vec![looped("test", Condition::Fail, "fix")];
    graph
}

/// Analyze → Reproduce → Investigate → Fix → Validate.
#[must_use]
pub fn debug() -> WorkflowGraph {
    let mut graph = WorkflowGraph::sequential(vec![
        analyze(),
        inputs(
            stage("reproduce", "Reproduce", StageType::Custom, "tester"),
            &["analyze"],
        ),
        inputs(
            stage("investigate", "Investigate", StageType::Custom, "developer"),
            &["reproduce"],
        ),
        inputs(fix(), &["investigate"]),
        validate(),
    ]);
    graph.transitions = vec![looped("validate", Condition::Fail, "fix")];
    graph
}

/// Analyze → Plan → Build → Test → Review.
#[must_use]
pub fn refactor() -> WorkflowGraph {
    let mut graph = WorkflowGraph::sequential(vec![
        analyze(),
        stage("plan", "Plan", StageType::Plan, "planner"),
        inputs(
            stage("build", "Build", StageType::Build, "developer"),
            &["analyze", "plan"],
        ),
        test(),
        review(),
    ]);
    graph.transitions = vec![
        looped("test", Condition::Fail, "build"),
        looped("review", Condition::Fail, "build"),
    ];
    graph
}

/// Analyze Changes → Review Code → Run Checks (optional) → Generate Feedback → Human Approval
/// (optional).
#[must_use]
pub fn pr_review() -> WorkflowGraph {
    let mut gate = optional(approval());
    gate.inputs = vec!["feedback".to_owned()];
    WorkflowGraph::sequential(vec![
        stage("analyze", "Analyze Changes", StageType::Analyze, "reviewer"),
        inputs(
            stage("review", "Review Code", StageType::Review, "reviewer"),
            &["analyze"],
        ),
        optional(stage("checks", "Run Checks", StageType::Test, "tester")),
        inputs(
            stage(
                "feedback",
                "Generate Feedback",
                StageType::Custom,
                "reviewer",
            ),
            &["review"],
        ),
        gate,
    ])
}

/// Analyze → Build → Test (optional) → Validate.
#[must_use]
pub fn quick() -> WorkflowGraph {
    WorkflowGraph::sequential(vec![analyze(), build(), optional(test()), validate()])
}

/// Analyze → Build → Test → Validate.
#[must_use]
pub fn generic() -> WorkflowGraph {
    let mut graph = WorkflowGraph::sequential(vec![analyze(), build(), test(), validate()]);
    graph.transitions = vec![looped("test", Condition::Fail, "build")];
    graph
}

/// Implement → Test → Review → Verify; a failed test or review goes to Fix, then back to Test.
#[must_use]
pub fn legacy() -> WorkflowGraph {
    let mut fix_stage = optional(fix());
    fix_stage.inputs = vec!["test".to_owned(), "review".to_owned()];
    let mut graph = WorkflowGraph::sequential(vec![
        stage("implement", "Implement", StageType::Build, "developer"),
        test(),
        review(),
        fix_stage,
        stage("verify", "Verify", StageType::Validate, "tester"),
    ]);
    graph.transitions = vec![
        on("test", Condition::Fail, "fix"),
        on("review", Condition::Fail, "fix"),
        on("review", Condition::Pass, "verify"),
        looped("fix", Condition::Pass, "test"),
    ];
    graph
}
