#![allow(clippy::unwrap_used)]

use super::templates;
use super::*;

fn s(key: &str, stage_type: StageType) -> Stage {
    Stage::new(key, key, stage_type)
}

fn t(from: &str, on: Condition, to: &str, max: Option<u32>) -> Transition {
    Transition {
        from: from.into(),
        to: to.into(),
        on,
        max_attempts: max,
    }
}

fn seq(keys: &[&str]) -> WorkflowGraph {
    WorkflowGraph::sequential(keys.iter().map(|k| s(k, StageType::Build)).collect())
}

#[test]
fn every_template_is_valid_and_round_trips() {
    assert_eq!(templates::ALL.len(), 8);
    for template in templates::ALL {
        let graph = (template.graph)();
        assert_eq!(graph.problems(), [], "{}", template.code);
        let json = graph.to_json().unwrap();
        assert_eq!(
            WorkflowGraph::from_json(&json).unwrap(),
            graph,
            "{}",
            template.code
        );
    }
    assert!(templates::by_code(templates::GENERIC).is_some());
    let legacy = templates::legacy();
    assert_eq!(legacy.problems(), []);
    assert!(templates::by_code("legacy").is_some());
    assert!(
        !templates::ALL.iter().any(|t| t.code == "legacy"),
        "not in the gallery"
    );
    assert_eq!(
        legacy.next("review", &Condition::Fail).as_deref(),
        Some("fix")
    );
    assert_eq!(
        legacy.next("fix", &Condition::Pass).as_deref(),
        Some("test")
    );
    assert!(templates::by_code("nope").is_none());
}

#[test]
fn templates_follow_the_spec_order() {
    let names = |code: &str| -> Vec<String> {
        let graph = (templates::by_code(code).unwrap().graph)();
        graph.stages.iter().map(|s| s.name.clone()).collect()
    };
    assert_eq!(
        names("standard"),
        ["Analyze", "Plan", "Build", "Test", "Review", "Validate"]
    );
    assert_eq!(
        names("tdd"),
        [
            "Analyze",
            "Generate Tests",
            "Build",
            "Test",
            "Fix",
            "Review"
        ]
    );
    assert_eq!(
        names("bug_fix"),
        [
            "Analyze Bug",
            "Reproduce",
            "Generate Regression Test",
            "Fix",
            "Test",
            "Review"
        ]
    );
    assert_eq!(
        names("debug"),
        ["Analyze", "Reproduce", "Investigate", "Fix", "Validate"]
    );
    assert_eq!(
        names("refactor"),
        ["Analyze", "Plan", "Build", "Test", "Review"]
    );
    assert_eq!(
        names("pr_review"),
        [
            "Analyze Changes",
            "Review Code",
            "Run Checks",
            "Generate Feedback",
            "Human Approval"
        ]
    );
    assert_eq!(names("quick"), ["Analyze", "Build", "Test", "Validate"]);
}

#[test]
fn tdd_loops_test_and_fix() {
    let g = templates::tdd();
    assert_eq!(g.next("test", &Condition::Fail).as_deref(), Some("fix"));
    assert_eq!(g.next("fix", &Condition::Pass).as_deref(), Some("test"));
    assert_eq!(g.next("test", &Condition::Pass).as_deref(), Some("review"));
    assert_eq!(g.next("review", &Condition::Pass).as_deref(), Some(END));
    assert_eq!(g.next("review", &Condition::Fail), None);
}

#[test]
fn parallel_groups_are_one_node() {
    let mut g = seq(&["analyze", "api", "ui", "validate"]);
    g.parallel = vec![ParallelGroup {
        key: "both".into(),
        name: "API and UI".into(),
        stages: vec!["api".into(), "ui".into()],
    }];
    assert_eq!(g.nodes(), ["analyze", "both", "validate"]);
    assert_eq!(g.next("analyze", &Condition::Pass).as_deref(), Some("both"));
    assert_eq!(
        g.next("both", &Condition::Pass).as_deref(),
        Some("validate")
    );
    assert_eq!(g.problems(), []);
    assert_eq!(g.group_of("ui").unwrap().key, "both");
}

#[test]
fn structural_problems_are_named() {
    let empty = WorkflowGraph::sequential(vec![]);
    assert_eq!(empty.validate(), Err(GraphError::NoStages));

    let mut old = seq(&["a"]);
    old.format = 9;
    assert_eq!(old.validate(), Err(GraphError::UnsupportedFormat(9)));

    let g = seq(&["a", "a", "Bad Key", "end"]);
    assert_eq!(
        g.problems(),
        [
            GraphError::DuplicateKey("a".into()),
            GraphError::BadKey("Bad Key".into()),
            GraphError::BadKey("end".into()),
        ]
    );
}

#[test]
fn stage_problems_are_named() {
    let mut a = s("a", StageType::Build);
    a.name = " ".into();
    a.max_retries = 11;
    a.timeout_minutes = Some(0);
    a.on_failure = FailureAction::Skip;
    a.role = Some("wizard".into());
    a.inputs = vec!["ghost".into(), "b".into()];
    let mut gate = s("b", StageType::HumanApproval);
    gate.role = Some("reviewer".into());
    let g = WorkflowGraph::sequential(vec![a, gate]);
    assert_eq!(
        g.problems(),
        [
            GraphError::EmptyName("a".into()),
            GraphError::TooManyRetries("a".into()),
            GraphError::BadRole {
                stage: "a".into(),
                role: "wizard".into()
            },
            GraphError::ZeroTimeout("a".into()),
            GraphError::SkipNotOptional("a".into()),
            GraphError::UnknownKey {
                place: "stage a inputs".into(),
                key: "ghost".into()
            },
            GraphError::BadApprovalGate("b".into()),
        ]
    );
}

#[test]
fn inputs_must_run_earlier() {
    let mut g = seq(&["a", "b"]);
    g.stages[0].inputs = vec!["b".into()];
    assert_eq!(
        g.validate(),
        Err(GraphError::InputNotBefore {
            stage: "a".into(),
            input: "b".into()
        })
    );
}

#[test]
fn group_problems_are_named() {
    let mut g = seq(&["a", "b", "c"]);
    g.parallel = vec![
        ParallelGroup {
            key: "solo".into(),
            name: "Solo".into(),
            stages: vec!["a".into()],
        },
        ParallelGroup {
            key: "pair".into(),
            name: "Pair".into(),
            stages: vec!["a".into(), "zz".into()],
        },
    ];
    assert_eq!(
        g.problems(),
        [
            GraphError::SmallGroup("solo".into()),
            GraphError::StageInTwoGroups("a".into()),
            GraphError::UnknownKey {
                place: "parallel group pair".into(),
                key: "zz".into()
            },
        ]
    );
}

#[test]
fn transition_problems_are_named() {
    let mut g = seq(&["a", "b", "c"]);
    g.parallel = vec![ParallelGroup {
        key: "bc".into(),
        name: "B and C".into(),
        stages: vec!["b".into(), "c".into()],
    }];
    g.transitions = vec![
        t(END, Condition::Pass, "a", None),
        t("a", Condition::Fail, "nowhere", None),
        t("a", Condition::Result(" ".into()), "bc", None),
        t("a", Condition::Fail, "b", None),
        t("bc", Condition::Fail, "a", Some(0)),
    ];
    assert_eq!(
        g.problems(),
        [
            GraphError::FromEnd,
            GraphError::UnknownKey {
                place: "transition to".into(),
                key: "nowhere".into()
            },
            GraphError::EmptyResult("a".into()),
            GraphError::TransitionInsideGroup("b".into()),
            GraphError::DuplicateTransition {
                from: "a".into(),
                on: Condition::Fail
            },
            GraphError::BadLoopLimit {
                from: "bc".into(),
                to: "a".into()
            },
        ]
    );
}

#[test]
fn loops_need_a_limit() {
    let mut g = seq(&["build", "test"]);
    g.transitions = vec![t("test", Condition::Fail, "build", None)];
    assert_eq!(g.validate(), Err(GraphError::UnboundedLoop("build".into())));
    g.transitions[0].max_attempts = Some(3);
    assert_eq!(g.validate(), Ok(()));

    // A pass loop with no way out never ends and has no limit.
    let mut spin = seq(&["a", "b"]);
    spin.transitions = vec![t("b", Condition::Pass, "a", None)];
    assert!(
        spin.problems()
            .contains(&GraphError::NoWayToEnd("a".into()))
    );
    assert!(
        spin.problems()
            .contains(&GraphError::UnboundedLoop("a".into()))
    );
}

#[test]
fn flow_problems_are_named() {
    let mut g = seq(&["a", "b", "c"]);
    g.transitions = vec![t("a", Condition::Pass, END, None)];
    assert_eq!(
        g.problems(),
        [
            GraphError::Unreachable("b".into()),
            GraphError::Unreachable("c".into()),
        ]
    );
}

#[test]
fn conditional_branches_validate() {
    let mut g = seq(&["review", "hotfix", "done_check"]);
    g.transitions = vec![
        t(
            "review",
            Condition::Result("needs_fix".into()),
            "hotfix",
            None,
        ),
        t("review", Condition::Pass, "done_check", None),
    ];
    assert_eq!(g.problems(), []);
    assert_eq!(
        g.next("review", &Condition::Result("needs_fix".into()))
            .as_deref(),
        Some("hotfix")
    );
}

#[test]
fn unknown_json_fields_are_refused() {
    let json = r#"{"format":1,"stages":[{"key":"a","name":"A","type":"build","colour":"x"}]}"#;
    assert!(WorkflowGraph::from_json(json).is_err());
    let ok = r#"{"format":1,"stages":[{"key":"a","name":"A","type":"build"}]}"#;
    assert_eq!(WorkflowGraph::from_json(ok).unwrap().problems(), []);
}
