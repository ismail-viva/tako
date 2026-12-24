#![allow(clippy::unwrap_used)]

use super::doc::{DocProblem, LEAD, upgrade};
use super::edge::{self, TemplateKind};
use super::handoff::{Handoff, Output, START};
use super::talk::{self, Allowed, Party, Refused};
use super::*;

fn s(key: &str, role: &str) -> Stage {
    let mut stage = Stage::new(key, key, StageType::Build);
    stage.role = Some(role.to_owned());
    stage
}

fn bare(key: &str) -> Stage {
    Stage::new(key, key, StageType::Build)
}

fn gate(key: &str) -> Stage {
    let mut stage = Stage::new(key, key, StageType::HumanApproval);
    stage.mode = ExecutionMode::Manual;
    stage
}

fn seq(keys: &[&str]) -> Graph {
    Graph::sequential(keys.iter().map(|k| s(k, "developer")).collect())
}

fn edge_mut<'g>(g: &'g mut Graph, from: &str, to: &str) -> &'g mut Edge {
    g.edges
        .iter_mut()
        .find(|e| e.from == from && e.to == to)
        .unwrap()
}

/// Analyze + Build in one developer group, then Test, then Review; a failed test goes back to
/// the group, and the group and Test collaborate.
fn grouped() -> Graph {
    let mut g = Graph {
        stages: vec![
            bare("analyze"),
            bare("build"),
            s("test", "tester"),
            s("review", "reviewer"),
        ],
        groups: vec![Group {
            key: "dev".into(),
            name: "Develop".into(),
            role: "developer".into(),
            stages: vec!["analyze".into(), "build".into()],
        }],
        edges: vec![
            Edge::new(START, "dev"),
            Edge {
                kind: EdgeKind::Continue,
                ..Edge::new("analyze", "build")
            },
            Edge {
                kind: EdgeKind::Collaborate,
                ..Edge::new("dev", "test")
            },
            Edge {
                on: Condition::Fail,
                max_tries: Some(2),
                ..Edge::new("test", "dev")
            },
            Edge::new("test", "review"),
            Edge::new("review", END),
        ],
    };
    g.fill_templates();
    g
}

#[test]
fn profiles_parse_and_print() {
    for p in Profile::ALL {
        assert_eq!(p.as_str().parse::<Profile>().unwrap(), p);
        assert_eq!(p.to_string(), p.as_str());
    }
    assert_eq!(Profile::default(), Profile::Balanced);
    assert!("fast".parse::<Profile>().is_err());
    assert_eq!(
        serde_json::to_string(&Profile::Performance).unwrap(),
        "\"performance\""
    );
}

#[test]
fn a_document_round_trips_and_falls_back_to_balanced() {
    let mut doc = WorkflowDoc::new(grouped());
    assert_eq!(doc.problems(), []);
    assert_eq!(doc.graph_for(Profile::Economy), &doc.balanced);
    assert!(doc.own(Profile::Economy).is_none());
    doc.set(Profile::Economy, Some(seq(&["build"])));
    doc.set(Profile::Balanced, None);
    assert_eq!(doc.graph_for(Profile::Economy).stages.len(), 1);
    assert_eq!(doc.graph_for(Profile::Performance).stages.len(), 4);
    let json = doc.to_json().unwrap();
    assert!(json.starts_with("{\"format\":2,"), "{json}");
    assert!(!json.contains("performance"), "{json}");
    assert_eq!(WorkflowDoc::from_json(&json).unwrap(), doc);
    doc.set(Profile::Economy, None);
    assert!(doc.own(Profile::Economy).is_none());
}

#[test]
fn defaults_stay_out_of_the_json() {
    let json = serde_json::to_value(seq(&["build"])).unwrap();
    let first = &json["edges"][0];
    assert_eq!(first["from"], START);
    assert!(first.get("kind").is_none());
    assert!(first.get("on").is_none());
    assert!(first.get("max_tries").is_none());
    assert!(json["edges"][1].get("template").is_none());
    assert!(json.get("groups").is_none());
    assert!(json["stages"][0].get("open").is_none());
    assert!(serde_json::from_str::<Graph>(r#"{"stages":[],"edges":[],"parallel":[]}"#).is_err());
}

#[test]
fn a_problem_in_another_profile_names_it() {
    let mut doc = WorkflowDoc::new(seq(&["build"]));
    let mut economy = seq(&["build"]);
    economy.stages[0].role = None;
    doc.economy = Some(economy);
    assert_eq!(
        doc.problems(),
        [DocProblem {
            profile: Profile::Economy,
            problem: Problem::NoRole("build".into()),
        }]
    );
    assert_eq!(
        doc.validate().unwrap_err().to_string(),
        "Economy graph: \"build\" needs a role"
    );
    doc.format = 3;
    assert_eq!(
        doc.problems()[0].problem,
        Problem::UnsupportedFormat(3),
        "an unknown format is the only problem reported"
    );
}

#[test]
fn nodes_members_and_roles_follow_the_groups() {
    let g = grouped();
    assert_eq!(g.problems(), []);
    assert_eq!(g.nodes(), ["dev", "test", "review"]);
    assert_eq!(g.start(), Some("dev"));
    assert_eq!(g.node_of("build"), "dev");
    assert_eq!(g.first_stage("dev").unwrap().key, "analyze");
    assert_eq!(g.role_of("dev"), Some("developer"));
    assert_eq!(g.role_of("build"), Some("developer"));
    assert_eq!(g.role_of("test"), Some("tester"));
    assert_eq!(g.node_name("dev"), "analyze + build");
    assert_eq!(g.node_name(START), "Start");
    assert_eq!(g.continues("analyze").unwrap().to, "build");
    assert!(g.continues("build").is_none());
    assert_eq!(g.next("dev", &Condition::Pass).unwrap().to, "test");
    assert_eq!(g.next("test", &Condition::Fail).unwrap().to, "dev");
    assert!(g.next("review", &Condition::Fail).is_none());
    assert!(g.next("test", &Condition::Fail).unwrap().is_conditional());
    assert!(!g.next("test", &Condition::Pass).unwrap().is_conditional());
    assert_eq!(
        g.roles().into_iter().collect::<Vec<_>>(),
        ["developer", "reviewer", "tester"]
    );
}

#[test]
fn stage_rules() {
    let check = |change: fn(&mut Graph), want: Problem| {
        let mut g = seq(&["a", "b"]);
        change(&mut g);
        assert!(
            g.problems().contains(&want),
            "{:?} lacks {want:?}",
            g.problems()
        );
    };
    assert_eq!(Graph::default().problems(), [Problem::NoStages]);
    check(
        |g| g.stages[0].key = "A b".into(),
        Problem::BadKey("A b".into()),
    );
    check(
        |g| g.stages[1].key = "a".into(),
        Problem::DuplicateKey("a".into()),
    );
    check(
        |g| g.stages[0].name = " ".into(),
        Problem::EmptyName("a".into()),
    );
    check(
        |g| g.stages[0].max_retries = 11,
        Problem::TooManyRetries("a".into()),
    );
    check(
        |g| g.stages[0].timeout_minutes = Some(0),
        Problem::ZeroTimeout("a".into()),
    );
    check(
        |g| g.stages[0].on_failure = FailureAction::Skip,
        Problem::SkipNotOptional("a".into()),
    );
    check(|g| g.stages[0].role = None, Problem::NoRole("a".into()));
    check(
        |g| g.stages[0].role = Some("Dev Ops".into()),
        Problem::BadRole {
            node: "a".into(),
            role: "Dev Ops".into(),
        },
    );
    check(
        |g| g.stages[0].stage_type = StageType::HumanApproval,
        Problem::BadApprovalGate("a".into()),
    );
    check(
        |g| g.stages[0].kind = Some("spike".into()),
        Problem::BadKind("a".into()),
    );
    check(
        |g| g.stages[0].inputs = vec!["zz".into()],
        Problem::UnknownKey {
            place: "stage a inputs".into(),
            key: "zz".into(),
        },
    );
    check(
        |g| {
            g.stages[0].passes = Some(vec![Output {
                key: "stage".into(),
                about: "x".into(),
                required: false,
            }]);
        },
        Problem::BadOutput {
            stage: "a".into(),
            key: "stage".into(),
        },
    );
    check(
        |g| {
            let o = Output {
                key: "notes".into(),
                about: "x".into(),
                required: false,
            };
            g.stages[0].passes = Some(vec![o.clone(), o]);
        },
        Problem::DuplicateOutput {
            stage: "a".into(),
            key: "notes".into(),
        },
    );
    check(
        |g| g.stages[0].open = true,
        Problem::NoOpenTemplate("a".into()),
    );
}

#[test]
fn a_custom_stage_may_name_your_own_type_and_a_gate_needs_no_role() {
    let mut spike = s("a", "developer");
    spike.stage_type = StageType::Custom;
    spike.kind = Some("spike".into());
    let mut g = Graph::sequential(vec![spike, gate("ok")]);
    assert_eq!(g.problems(), []);
    // A template that names a field the stage no longer passes on stops the publish.
    g.stages[0].passes = Some(Vec::new());
    edge_mut(&mut g, "a", "ok").template = "{{prev.changes}}".into();
    assert!(matches!(g.problems()[..], [Problem::BadTemplate { .. }]));
    edge_mut(&mut g, "a", "ok").template = "{{prev.summary}}".into();
    assert_eq!(g.problems(), []);
    assert_eq!(g.kinds().into_iter().collect::<Vec<_>>(), ["spike"]);
    assert_eq!(g.role_of("ok"), None);
}

#[test]
fn group_rules() {
    let check = |change: fn(&mut Graph), want: Problem| {
        let mut g = grouped();
        change(&mut g);
        assert!(
            g.problems().contains(&want),
            "{:?} lacks {want:?}",
            g.problems()
        );
    };
    check(
        |g| g.groups[0].role = String::new(),
        Problem::NoRole("dev".into()),
    );
    check(
        |g| g.groups[0].role = "Dev".into(),
        Problem::BadRole {
            node: "dev".into(),
            role: "Dev".into(),
        },
    );
    check(
        |g| g.groups[0].name = String::new(),
        Problem::EmptyName("dev".into()),
    );
    check(
        |g| g.stages[1].role = Some("developer".into()),
        Problem::MemberRole("build".into()),
    );
    check(
        |g| g.groups[0].stages.truncate(1),
        Problem::SmallGroup("dev".into()),
    );
    check(
        |g| g.groups[0].stages.push("nope".into()),
        Problem::UnknownKey {
            place: "group dev".into(),
            key: "nope".into(),
        },
    );
    check(
        |g| g.groups[0].stages.push("build".into()),
        Problem::StageInTwoGroups("build".into()),
    );
    check(
        |g| g.edges.retain(|e| e.kind != EdgeKind::Continue),
        Problem::MissingContinue {
            group: "dev".into(),
            from: "analyze".into(),
            to: "build".into(),
        },
    );
    check(
        |g| {
            g.stages[1] = gate("build");
        },
        Problem::ApprovalInGroup("build".into()),
    );
    check(
        |g| g.groups[0].key = "test".into(),
        Problem::DuplicateKey("test".into()),
    );
}

#[test]
fn edge_rules() {
    let check = |change: fn(&mut Graph), want: Problem| {
        let mut g = grouped();
        change(&mut g);
        assert!(
            g.problems().contains(&want),
            "{:?} lacks {want:?}",
            g.problems()
        );
    };
    check(|g| g.edges.retain(|e| e.from != START), Problem::NoStart);
    check(
        |g| g.edges.push(Edge::new(START, "test")),
        Problem::BadStart,
    );
    check(
        |g| edge_mut(g, START, "dev").kind = EdgeKind::Collaborate,
        Problem::BadStart,
    );
    check(
        |g| edge_mut(g, START, "dev").max_tries = Some(2),
        Problem::BadStart,
    );
    check(|g| g.edges.push(Edge::new(END, "test")), Problem::FromEnd);
    check(
        |g| g.edges.push(Edge::new("review", START)),
        Problem::FromEnd,
    );
    check(
        |g| edge_mut(g, "test", "review").to = "nope".into(),
        Problem::UnknownKey {
            place: "edge to".into(),
            key: "nope".into(),
        },
    );
    check(
        |g| edge_mut(g, "test", "dev").to = "build".into(),
        Problem::EdgeInsideGroup("build".into()),
    );
    check(
        |g| edge_mut(g, "test", "review").kind = EdgeKind::Continue,
        Problem::BadContinue {
            from: "test".into(),
            to: "review".into(),
        },
    );
    check(
        |g| {
            let e = edge_mut(g, "analyze", "build");
            (e.from, e.to) = ("build".into(), "analyze".into());
        },
        Problem::BadContinue {
            from: "build".into(),
            to: "analyze".into(),
        },
    );
    check(
        |g| edge_mut(g, "analyze", "build").max_tries = Some(2),
        Problem::BadContinue {
            from: "analyze".into(),
            to: "build".into(),
        },
    );
    check(
        |g| edge_mut(g, "test", "dev").on = Condition::Result(" ".into()),
        Problem::EmptyResult("test".into()),
    );
    check(
        |g| edge_mut(g, "test", "dev").on = Condition::Pass,
        Problem::DuplicateEdge {
            from: "test".into(),
            on: Condition::Pass,
        },
    );
    check(
        |g| edge_mut(g, "test", "dev").max_tries = Some(21),
        Problem::BadTries {
            from: "test".into(),
            to: "dev".into(),
        },
    );
    check(
        |g| edge_mut(g, "test", "dev").max_tries = Some(0),
        Problem::BadTries {
            from: "test".into(),
            to: "dev".into(),
        },
    );
}

#[test]
fn template_rules() {
    let mut g = grouped();
    edge_mut(&mut g, "dev", "test").template = "  ".into();
    assert_eq!(
        g.problems(),
        [Problem::NoTemplate {
            from: "analyze + build".into(),
            to: "test".into(),
        }]
    );
    edge_mut(&mut g, "dev", "test").template = "{{prev.sumary}}".into();
    assert_eq!(
        g.problems(),
        [Problem::BadTemplate {
            from: "analyze + build".into(),
            to: "test".into(),
            message: "{{prev.sumary}} is not something this template can use (did you mean {{prev.summary}}?)".into(),
        }]
    );
    // The start has nothing before it, and only an Open template has a receiver to name.
    let mut g = grouped();
    edge_mut(&mut g, START, "dev").template = "{{prev.summary}}".into();
    assert!(matches!(g.problems()[..], [Problem::BadTemplate { .. }]));
    let mut g = grouped();
    edge_mut(&mut g, "test", "review").template = "{{to.agent}}".into();
    assert!(matches!(g.problems()[..], [Problem::BadTemplate { .. }]));
    // An edge to the end needs none.
    let mut g = grouped();
    assert!(edge_mut(&mut g, "review", END).template.is_empty());
    assert_eq!(g.problems(), []);

    let mut g = grouped();
    g.stages[3].open = true;
    g.stages[3].open_template = "{{question}} {{prev.summary}}".into();
    assert_eq!(
        g.problems(),
        [Problem::BadOpenTemplate {
            stage: "review".into(),
            message: "{{prev.summary}} is not something this template can use".into(),
        }]
    );
    g.stages[3].open_template = edge::default_template(&g, TemplateKind::Open, "review", "");
    assert_eq!(g.problems(), []);
}

#[test]
fn flow_rules() {
    let mut g = seq(&["a", "b", "c"]);
    g.edges.retain(|e| !(e.from == "b" && e.to == "c"));
    assert_eq!(
        g.problems(),
        [
            Problem::NoPassEdge("b".into()),
            Problem::Unreachable("c".into()),
            Problem::NoWayToEnd("a".into()),
            Problem::NoWayToEnd("b".into()),
        ]
    );

    // A way back needs a maximum of tries somewhere on the loop.
    let mut g = seq(&["a", "b"]);
    g.edges.push(Edge {
        on: Condition::Fail,
        ..Edge::new("b", "a")
    });
    g.fill_templates();
    assert_eq!(g.problems(), [Problem::UnboundedLoop("a".into())]);
    edge_mut(&mut g, "b", "a").max_tries = Some(3);
    assert_eq!(g.problems(), []);

    // A stage may send itself round again, with a maximum.
    let mut g = seq(&["a"]);
    g.edges.push(Edge {
        on: Condition::Result("again".into()),
        max_tries: Some(2),
        ..Edge::new("a", "a")
    });
    g.fill_templates();
    assert_eq!(g.problems(), []);
}

#[test]
fn every_kind_has_a_built_in_template_that_passes_its_own_check() {
    let g = grouped();
    for (kind, from, to) in [
        (TemplateKind::HandOff, START, "dev"),
        (TemplateKind::HandOff, "test", "review"),
        (TemplateKind::Collaborate, "dev", "test"),
        (TemplateKind::Continue, "analyze", "build"),
        (TemplateKind::Open, "review", ""),
    ] {
        let text = edge::default_template(&g, kind, from, to);
        assert!(!text.is_empty(), "{kind:?}");
        edge::check(&g, kind, from, &text).unwrap();
        assert!(!edge::preview(&g, kind, from, &text).unwrap().contains("{{"));
    }
    let start = edge::default_template(&g, TemplateKind::HandOff, START, "dev");
    assert!(start.starts_with("{{task.brief}}"));
    assert!(!start.contains("prev."));
    let collaborate = edge::default_template(&g, TemplateKind::Collaborate, "dev", "test");
    assert!(collaborate.contains("{{prev.changes}}"), "{collaborate}");
    assert!(collaborate.contains("may ask each other"));
    let open = edge::default_template(&g, TemplateKind::Open, "review", "");
    assert!(open.contains("{{question}}") && open.contains("{{team.full}}"));
    // A gate knows the task: it only hears what came before.
    let gated = Graph::sequential(vec![s("a", "developer"), gate("ok")]);
    assert!(gated.edges[1].template.starts_with("From {{prev.stage}}"));
}

#[test]
fn placeholders_fit_their_kind() {
    let g = grouped();
    let names = |kind, from| -> Vec<String> {
        edge::variables(&g, kind, from)
            .into_iter()
            .map(|v| v.name)
            .collect()
    };
    let has = |list: &[String], name: &str| list.iter().any(|n| n == name);
    let hand = names(TemplateKind::HandOff, "dev");
    for name in [
        "prev.stage",
        "prev.agent",
        "prev.summary",
        "prev.changes",
        "next.stage",
        "next.agent",
        "agent.name",
        "agent.handle",
        "agent.role",
        "stage.attempt",
        "stage.last_failure",
        "workspace.branch",
        "task.goal",
        "team.workspace",
        "team.full",
        "stages.test.summary",
    ] {
        assert!(has(&hand, name), "{name}");
    }
    assert!(!has(&hand, "to.agent") && !has(&hand, "question") && !has(&hand, "from.summary"));
    assert!(!has(&names(TemplateKind::HandOff, START), "prev.summary"));
    let open = names(TemplateKind::Open, "review");
    for name in [
        "question",
        "to.agent",
        "to.role",
        "to.workspace",
        "agent.name",
        "team.full",
    ] {
        assert!(has(&open, name), "{name}");
    }
    assert!(!has(&open, "prev.summary") && !has(&open, "next.stage"));
    // Autocomplete works on these names as it does on today's.
    let all: Vec<&str> = hand.iter().map(String::as_str).collect();
    assert_eq!(
        crate::placeholder::fitting("Others: {{te", all.iter().copied()),
        ["team.workspace", "team.full"]
    );
}

#[test]
fn rendering_leaves_out_what_has_nothing_to_say() {
    let text = "{{task.key}}: {{task.title}}\n\nFrom {{prev.stage}} ({{prev.agent}}):\n{{prev.summary}}\n\n{{prev.stage}} failed:\n{{prev.failure}}\n\nAsk {{to.agent}} ({{to.role}})";
    let out = edge::render(text, |name| match name {
        "task.key" => Some("SHOP-1".into()),
        "task.title" => Some("Export".into()),
        "prev.stage" => Some("Build".into()),
        "prev.agent" => Some("Nova".into()),
        "prev.summary" => Some("Done.".into()),
        "to.agent" => Some("Vega".into()),
        "to.role" => Some("tester".into()),
        _ => None,
    })
    .unwrap();
    assert_eq!(
        out,
        "SHOP-1: Export\n\nFrom Build (Nova):\nDone.\n\nAsk Vega (tester)"
    );
    assert!(edge::render("{{open", |_| None).is_err());
}

#[test]
fn every_built_in_workflow_upgrades_to_a_graph_that_can_be_published() {
    for template in templates::ALL.iter().chain([&templates::LEGACY]) {
        let old = (template.graph)();
        let new = upgrade(&old);
        assert_eq!(new.problems(), [], "{}", template.code);
        assert_eq!(new.stages.len(), old.stages.len());
        assert!(new.groups.is_empty());
        // The same walk: every node goes where it went, on every condition it had.
        assert_eq!(new.start(), old.nodes().first().map(String::as_str));
        for node in old.nodes() {
            let mut conditions = vec![Condition::Pass, Condition::Fail];
            conditions.extend(old.transitions.iter().map(|t| t.on.clone()));
            for on in conditions {
                assert_eq!(
                    new.next(&node, &on).map(|e| e.to.clone()),
                    old.next(&node, &on),
                    "{} {node} on {on}",
                    template.code
                );
            }
        }
        for t in &old.transitions {
            let e = new.next(&t.from, &t.on).unwrap();
            assert_eq!(e.max_tries, t.max_attempts, "{}", template.code);
        }
        // Reading the stored format 1 JSON gives the same graph for every profile.
        let doc = WorkflowDoc::from_json(&old.to_json().unwrap()).unwrap();
        assert_eq!(doc.format, DOC_FORMAT);
        assert_eq!(doc.balanced, new);
        assert_eq!(doc.graph_for(Profile::Performance), &new);
        // Planning keeps its role; the role table decides who that is.
        if template.code == "standard" {
            assert_eq!(new.role_of("plan"), Some("planner"));
            let first = &new.edges.iter().find(|e| e.from == START).unwrap().template;
            assert!(first.starts_with("{{task.brief}}"), "{first}");
            let build = &new.next("plan", &Condition::Pass).unwrap().template;
            assert!(build.contains("{{prev.stage}}") && build.contains("{{prev.summary}}"));
            assert!(build.contains("{{stages.analyze.summary}}"), "{build}");
            assert!(!build.contains("from."), "{build}");
        }
    }
}

#[test]
fn upgrading_keeps_your_templates_and_gives_roleless_stages_to_the_lead() {
    let mut old = WorkflowGraph::sequential(vec![bare("a"), s("b", "tester"), gate("ok")]);
    old.handoffs = vec![
        Handoff {
            from: "a".into(),
            to: "b".into(),
            template: "{{ from.name }} said {{from.summary}} and {{from.changes}}, {{task.key}}"
                .into(),
        },
        Handoff {
            from: "b".into(),
            to: "a".into(),
            template: "left over".into(),
        },
    ];
    assert_eq!(old.problems(), []);
    let new = upgrade(&old);
    assert_eq!(new.problems(), []);
    assert_eq!(new.role_of("a"), Some(LEAD));
    assert_eq!(new.role_of("b"), Some("tester"));
    assert_eq!(new.role_of("ok"), None);
    assert_eq!(
        new.next("a", &Condition::Pass).unwrap().template,
        "{{prev.stage}} said {{prev.summary}} and {{prev.changes}}, {{task.key}}"
    );
    assert!(!new.edges.iter().any(|e| e.template == "left over"));
    assert_eq!(new.edges.len(), 4);
}

#[test]
fn upgrading_a_run_together_group() {
    // One role: it becomes a group, entered and left by its key.
    let mut old = WorkflowGraph::sequential(vec![
        s("a", "planner"),
        s("x", "developer"),
        s("y", "developer"),
        s("z", "tester"),
    ]);
    old.parallel = vec![ParallelGroup {
        key: "both".into(),
        name: "Both".into(),
        stages: vec!["y".into(), "x".into()],
    }];
    old.transitions = vec![Transition {
        from: "z".into(),
        to: "both".into(),
        on: Condition::Fail,
        max_attempts: Some(2),
    }];
    assert_eq!(old.problems(), []);
    let new = upgrade(&old);
    assert_eq!(new.problems(), []);
    assert_eq!(new.groups.len(), 1);
    assert_eq!(new.groups[0].stages, ["x", "y"]);
    assert_eq!(new.groups[0].role, "developer");
    assert_eq!(new.nodes(), ["a", "both", "z"]);
    assert_eq!(new.continues("x").unwrap().to, "y");
    assert_eq!(new.next("a", &Condition::Pass).unwrap().to, "both");
    assert_eq!(new.next("both", &Condition::Pass).unwrap().to, "z");
    let back = new.next("z", &Condition::Fail).unwrap();
    assert_eq!((back.to.as_str(), back.max_tries), ("both", Some(2)));

    // Two roles: the stages stay separate and run in order, as they did.
    old.stages[2].role = Some("tester".into());
    let new = upgrade(&old);
    assert_eq!(new.problems(), []);
    assert!(new.groups.is_empty());
    assert_eq!(new.nodes(), ["a", "x", "y", "z"]);
    assert_eq!(new.next("a", &Condition::Pass).unwrap().to, "x");
    assert_eq!(new.next("x", &Condition::Pass).unwrap().to, "y");
    assert_eq!(new.next("y", &Condition::Pass).unwrap().to, "z");
    assert_eq!(new.next("z", &Condition::Fail).unwrap().to, "x");
}

#[test]
fn upgrading_a_stage_that_sends_itself_round_again() {
    let mut old = WorkflowGraph::sequential(vec![s("a", "developer")]);
    old.transitions = vec![
        Transition {
            from: "a".into(),
            to: "a".into(),
            on: Condition::Result("again".into()),
            max_attempts: Some(2),
        },
        Transition {
            from: "a".into(),
            to: END.into(),
            on: Condition::Fail,
            max_attempts: None,
        },
    ];
    assert_eq!(old.problems(), []);
    let new = upgrade(&old);
    assert_eq!(new.problems(), []);
    let again = new.next("a", &Condition::Result("again".into())).unwrap();
    assert_eq!((again.to.as_str(), again.max_tries), ("a", Some(2)));
    assert_eq!(new.next("a", &Condition::Fail).unwrap().to, END);
    assert_eq!(new.next("a", &Condition::Pass).unwrap().to, END);
}

fn party<'a>(task: &'a str, workspace: &'a str, stages: &'a [&'a str], lead: bool) -> Party<'a> {
    Party {
        task: Some(task),
        workspace: Some(workspace),
        stages,
        lead,
    }
}

#[test]
fn the_message_rule_in_its_order() {
    let mut g = grouped();
    let ask = |g: &Graph, from: &Party<'_>, to: &Party<'_>, reply| {
        talk::may_message(Some(g), from, to, reply)
    };
    let dev = party("t1", "be", &["build"], false);
    let tester = party("t1", "be", &["test"], false);
    let reviewer = party("t1", "be", &["review"], false);
    let lead_be = party("t1", "be", &["analyze", "build"], true);
    let lead_fe = party("t1", "fe", &["build"], true);
    let dev_fe = party("t1", "fe", &["build"], false);
    let other_task = party("t2", "be", &["test"], true);

    // 1. Another task: refused, even as a reply, from a lead, or from an Open stage.
    assert_eq!(ask(&g, &dev, &other_task, true), Err(Refused::OtherTask));
    assert_eq!(
        ask(&g, &lead_be, &other_task, false),
        Err(Refused::OtherTask)
    );
    // 2. A reply is always allowed, with or without an edge.
    assert_eq!(ask(&g, &reviewer, &dev, true), Ok(Allowed::Reply));
    assert_eq!(ask(&g, &dev_fe, &dev, true), Ok(Allowed::Reply));
    // 4. A Collaborate edge, in both directions, and to any stage of the group.
    assert_eq!(ask(&g, &dev, &tester, false), Ok(Allowed::Collaborate));
    assert_eq!(ask(&g, &tester, &dev, false), Ok(Allowed::Collaborate));
    assert_eq!(
        ask(&g, &tester, &party("t1", "be", &["analyze"], false), false),
        Ok(Allowed::Collaborate)
    );
    // A hand-off or fail edge alone lets nobody ask.
    assert_eq!(ask(&g, &tester, &reviewer, false), Err(Refused::NoRoute));
    assert_eq!(ask(&g, &reviewer, &tester, false), Err(Refused::NoRoute));
    // The same edge in another workspace's copy of the graph joins nobody across workspaces.
    assert_eq!(
        ask(&g, &dev, &party("t1", "fe", &["test"], false), false),
        Err(Refused::NoRoute)
    );
    // 5. Lead to lead across workspaces; not to a lead's teammate, not from a teammate.
    assert_eq!(ask(&g, &lead_be, &lead_fe, false), Ok(Allowed::Leads));
    assert_eq!(ask(&g, &lead_be, &dev_fe, false), Err(Refused::NoRoute));
    assert_eq!(ask(&g, &dev, &lead_fe, false), Err(Refused::NoRoute));
    // 6. Anyone may ask their own workspace's lead; the lead needs an edge to ask them.
    assert_eq!(ask(&g, &reviewer, &lead_be, false), Ok(Allowed::OwnLead));
    assert_eq!(ask(&g, &dev_fe, &lead_fe, false), Ok(Allowed::OwnLead));
    assert_eq!(ask(&g, &lead_be, &reviewer, false), Err(Refused::NoRoute));
    assert_eq!(ask(&g, &dev_fe, &lead_be, false), Err(Refused::NoRoute));
    // 3. An Open stage may ask anyone on the task, in any workspace.
    g.stages[3].open = true;
    assert_eq!(ask(&g, &reviewer, &dev, false), Ok(Allowed::Open));
    assert_eq!(ask(&g, &reviewer, &dev_fe, false), Ok(Allowed::Open));
    assert_eq!(
        ask(&g, &reviewer, &other_task, false),
        Err(Refused::OtherTask)
    );
    // Being asked by an Open stage gives no right to start one back; only to reply.
    assert_eq!(ask(&g, &dev_fe, &reviewer, false), Err(Refused::NoRoute));
    assert!(talk::is_open(&g, &["review"]) && !talk::is_open(&g, &["test"]));
    assert_eq!(talk::partners(&g, &["test"]), ["dev"]);
    assert_eq!(talk::partners(&g, &["analyze"]), ["test"]);
    assert!(talk::partners(&g, &["review"]).is_empty());
}

#[test]
fn sessions_without_a_task_only_reach_each_other() {
    let none = Party {
        task: None,
        workspace: None,
        stages: &[],
        lead: false,
    };
    let on_task = party("t1", "be", &["build"], true);
    assert_eq!(
        talk::may_message(None, &none, &none, false),
        Ok(Allowed::NoTask)
    );
    assert_eq!(
        talk::may_message(None, &none, &on_task, true),
        Err(Refused::OtherTask)
    );
    assert_eq!(
        talk::may_message(None, &on_task, &none, false),
        Err(Refused::OtherTask)
    );
    // On a task whose graph can't be read, only replies and the lead rule are left.
    let fe = party("t1", "fe", &[], true);
    assert_eq!(
        talk::may_message(None, &on_task, &fe, false),
        Ok(Allowed::Leads)
    );
    assert_eq!(
        talk::may_message(None, &on_task, &party("t1", "be", &[], false), false),
        Err(Refused::NoRoute)
    );
}
