#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::format1::Format1;
use super::handoff::{self, START};
use super::templates;
use super::*;

/// One profile's graph in a line: nodes in order with their role (a group in brackets), `>`
/// for a hand-off, `=` for Collaborate, `*` an Open stage, `?` one you may skip; then each way
/// back with its maximum of tries.
fn sketch(g: &Graph) -> String {
    let show = |node: &str| {
        let names: Vec<String> = g
            .members(node)
            .iter()
            .map(|s| {
                let open = if s.open { "*" } else { "" };
                let optional = if s.optional { "?" } else { "" };
                format!("{}{open}{optional}", s.name)
            })
            .collect();
        let names = if g.group(node).is_some() {
            format!("[{}]", names.join(" + "))
        } else {
            names.concat()
        };
        format!("{names} {}", g.role_of(node).unwrap_or("you"))
    };
    let mark = |e: &Edge| match e.kind {
        EdgeKind::Collaborate => "=",
        _ => ">",
    };
    let mut node = g.start().unwrap();
    let mut out = show(node);
    while let Some(e) = g.next(node, &Condition::Pass).filter(|e| e.to != END) {
        node = &e.to;
        write!(out, " {} {}", mark(e), show(node)).unwrap();
    }
    for e in g.flow().filter(|e| e.on == Condition::Fail) {
        let (from, to) = (g.node_name(&e.from), g.node_name(&e.to));
        write!(out, " | {from} {} {to} x{}", mark(e), e.max_tries.unwrap()).unwrap();
    }
    // A Fix stage off the line.
    if let Some(e) = g
        .next("fix", &Condition::Pass)
        .filter(|_| g.stage("fix").unwrap().optional)
    {
        write!(out, " | {} {} {}", show("fix"), mark(e), g.node_name(&e.to)).unwrap();
    }
    out
}

/// The three graphs of each built-in workflow, as Ismail approved them on 2026-12-25.
#[test]
fn the_built_in_workflows_are_the_approved_drawings() {
    let approved = include_str!("testdata/built_in.txt");
    let mut drawn = String::new();
    for t in templates::ALL {
        let doc = t.doc();
        writeln!(drawn, "{}", t.name).unwrap();
        for p in Profile::ALL {
            writeln!(drawn, "  {}: {}", p.title(), sketch(doc.own(p).unwrap())).unwrap();
        }
    }
    assert_eq!(drawn, approved);
}

#[test]
fn every_built_in_workflow_can_be_published_and_round_trips() {
    assert_eq!(templates::ALL.len(), 8);
    for t in templates::ALL.iter().chain([&templates::LEGACY]) {
        let doc = t.doc();
        assert_eq!(doc.problems(), [], "{}", t.code);
        assert_eq!(
            WorkflowDoc::from_json(&doc.to_json().unwrap()).unwrap(),
            doc
        );
        assert_eq!(templates::by_code(t.code).unwrap().name, t.name);
        for p in Profile::ALL {
            let g = doc.graph_for(p);
            for role in g.roles() {
                assert!(crate::role::is_built_in(role), "{} {role}", t.code);
            }
            // Only the first agent reads the whole task.
            for e in g.edges.iter().filter(|e| e.to != END) {
                assert_eq!(
                    e.template.contains("{{task.brief}}"),
                    e.from == START,
                    "{} {p} {} to {}",
                    t.code,
                    e.from,
                    e.to
                );
            }
        }
    }
    assert!(templates::by_code("nope").is_none());
    let legacy = templates::LEGACY.doc();
    assert!(legacy.own(Profile::Economy).is_none());
    assert!(
        !templates::ALL.iter().any(|t| t.code == "legacy"),
        "not in the gallery"
    );
}

#[test]
fn a_stage_hears_the_stages_it_needs() {
    let text = |code: &str, p: Profile, from: &str, on: Condition| {
        let doc = templates::by_code(code).unwrap().doc();
        doc.graph_for(p).next(from, &on).unwrap().template.clone()
    };
    use Condition::{Fail, Pass};
    use Profile::{Balanced, Performance};
    // Build after the tests also gets the analysis; coming back from a failure it doesn't.
    let build = text("tdd", Performance, "generate_tests", Pass);
    assert!(build.contains("{{stages.analyze.files}}") && build.contains("{{stages.plan.steps}}"));
    assert!(build.contains("{{prev.tests}}"));
    let again = text("refactor", Performance, "test", Fail);
    assert!(
        !again.contains("{{stages.") && again.contains("{{prev.failure}}"),
        "{again}"
    );
    // Feedback gets the review from before the checks.
    let feedback = text("pr_review", Balanced, "checks", Pass);
    assert!(feedback.contains("{{stages.review.notes}}"), "{feedback}");
    let review = text("standard", Balanced, "test", Pass);
    assert!(
        review.contains("since commit {{workspace.base}}"),
        "{review}"
    );
    let validate = text("standard", Balanced, "review", Pass);
    assert!(
        validate.contains("{{task.definition_of_done}}"),
        "{validate}"
    );
    // Inside a group, Validate still gets what it checks against.
    let g = templates::by_code("generic").unwrap().doc().balanced;
    let go_on = &g.continues("test").unwrap().template;
    assert!(go_on.contains("{{task.definition_of_done}}"), "{go_on}");
}

#[test]
fn passed_fields_read_back_as_typed() {
    let text = "how_to_run!: Steps to run it; risks: What to watch";
    let fields = handoff::parse_passes(text);
    assert!(fields[0].required && !fields[1].required);
    assert_eq!(handoff::passes_text(&fields), text);
    assert_eq!(handoff::parse_passes(" ; "), []);
}

#[test]
fn rendering_never_expands_values() {
    let value = |name: &str| match name {
        "prev.stage" => Some("Build".to_owned()),
        "prev.summary" => Some("see {{task.brief}}".to_owned()),
        _ => None,
    };
    let out = edge::render(
        "Hello.\n\nFrom {{prev.stage}}:\n{{prev.summary}}\n\n\nRisks:\n{{task.risks}}\n\n\
         {{prev.stage}} is done",
        value,
    )
    .unwrap();
    assert_eq!(
        out,
        "Hello.\n\nFrom Build:\nsee {{task.brief}}\n\nBuild is done"
    );
}

/// The built-in workflows as they were stored before graphs per profile.
fn stored() -> BTreeMap<String, serde_json::Value> {
    serde_json::from_str(include_str!("testdata/format1.json")).unwrap()
}

#[test]
fn a_workflow_stored_in_format_1_reads_as_a_graph_that_runs_the_same() {
    let all = stored();
    assert_eq!(all.len(), 9);
    for (code, json) in all {
        let old: Format1 = serde_json::from_value(json.clone()).unwrap();
        let doc = WorkflowDoc::from_json(&json.to_string()).unwrap();
        assert_eq!(doc.format, DOC_FORMAT);
        assert_eq!(doc.problems(), [], "{code}");
        assert!(doc.own(Profile::Economy).is_none() && doc.own(Profile::Performance).is_none());
        let g = &doc.balanced;
        assert_eq!(g.stages.len(), old.stages.len());
        assert!(g.groups.is_empty());
        assert_eq!(g.start(), Some(old.stages[0].key.as_str()));
        // On pass each stage goes to the next one, unless a transition says otherwise.
        for (i, s) in old.stages.iter().enumerate() {
            let next = old.stages.get(i + 1).map_or(END, |n| n.key.as_str());
            let own = old
                .transitions
                .iter()
                .find(|t| t.from == s.key && t.on == Condition::Pass);
            let e = g.next(&s.key, &Condition::Pass).unwrap();
            assert_eq!(
                e.to,
                own.map_or(next, |t| t.to.as_str()),
                "{code} {}",
                s.key
            );
        }
        for t in &old.transitions {
            let e = g.next(&t.from, &t.on).unwrap();
            assert_eq!((&e.to, e.max_tries), (&t.to, t.max_attempts), "{code}");
        }
        let fails = g.flow().filter(|e| e.on == Condition::Fail).count();
        let had = old
            .transitions
            .iter()
            .filter(|t| t.on == Condition::Fail)
            .count();
        assert_eq!(fails, had, "{code}");
    }
}
