//! The editor in a window: keys and clicks against a stand-in for takod.

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;
use tako_core::workflow::{Graph, Profile, Stage, StageType, WorkflowDoc};
use tako_proto::setup::{WorkflowDryRunParams, WorkflowView};

use super::model::Sel;
use crate::app::TakoApp;
use crate::connection::{Control, Request, SetupCall};
use crate::shell::nav::Destination;
use crate::store::{Setup, Update};
use crate::workflows::{Call, Done};

/// The keys that save and publish, as this platform has them.
const SAVE: &str = if cfg!(target_os = "macos") {
    "cmd-enter"
} else {
    "ctrl-enter"
};
const PUBLISH: &str = if cfg!(target_os = "macos") {
    "cmd-shift-enter"
} else {
    "ctrl-shift-enter"
};

fn staged(key: &str, name: &str, kind: StageType, role: &str) -> Stage {
    let mut s = Stage::new(key, name, kind);
    s.role = Some(role.to_owned());
    s
}

fn doc() -> WorkflowDoc {
    WorkflowDoc::new(Graph::sequential(vec![
        staged("plan", "Plan", StageType::Plan, "developer"),
        staged("build", "Build", StageType::Build, "developer"),
        staged("test", "Test", StageType::Test, "tester"),
    ]))
}

fn view_of(id: &str, builtin: bool) -> WorkflowView {
    WorkflowView {
        id: id.into(),
        name: if builtin { "TDD" } else { "Ours" }.into(),
        scope: "global".into(),
        is_builtin: builtin,
        current_version: Some(1),
        doc: serde_json::to_value(doc()).unwrap(),
        ..WorkflowView::default()
    }
}

/// The Workflows pane with a built-in workflow (w1) and one of yours (w2).
fn open(
    cx: &mut TestAppContext,
) -> (
    gpui::Entity<TakoApp>,
    &mut VisualTestContext,
    UnboundedReceiver<Request>,
) {
    let (tx, rx) = unbounded();
    let (control, asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    let role = |code: &str| json!({"code": code, "name": code, "archived_at": null});
    tx.unbounded_send(Update::Setup(Box::new(Setup {
        workflows: vec![
            json!({"id": "w1", "name": "TDD", "scope": "global", "is_builtin": 1, "current_version_id": "v1"}),
            json!({"id": "w2", "name": "Ours", "scope": "global", "is_builtin": 0, "current_version_id": "v2"}),
        ],
        roles: vec![role("lead"), role("developer"), role("tester")],
        agents: vec![json!({"name": "Nova", "role": "developer", "rank": 1, "model": "big", "model_economy": "small", "archived_at": null})],
        ..Setup::default()
    })))
    .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| {
        app.go(Destination::Settings, cx);
        app.settings_ui.section = crate::settings::model::WORKFLOWS;
        // The screens are drawn once takod answers.
        app.store.counts = Some(tako_proto::setup::Counts::default());
        app.store.link = crate::store::Link::Live {
            daemon_version: "test".into(),
        };
        cx.notify();
    });
    cx.run_until_parked();
    // The sender stays open for as long as the window does.
    std::mem::forget(tx);
    (view, cx, asked)
}

fn next(asked: &mut UnboundedReceiver<Request>) -> Request {
    loop {
        match asked.try_recv() {
            Ok(Request::Preview(_)) => {}
            Ok(r) => return r,
            Err(_) => panic!("no request"),
        }
    }
}

fn saved(asked: &mut UnboundedReceiver<Request>) -> serde_json::Value {
    match next(asked) {
        Request::Workflow(Call::Save(p)) => p.graph,
        other => panic!("not a save: {other:?}"),
    }
}

fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, cx| window.draw(cx).clear(cx));
}

/// The first workflow, yours (w2), as takod answers the read its row sent; then into its graphs.
fn open_ours(
    view: &gpui::Entity<TakoApp>,
    cx: &mut VisualTestContext,
    asked: &mut UnboundedReceiver<Request>,
) {
    draw(cx);
    assert_eq!(next(asked), Request::WorkflowGet("w2".into()));
    answer(view, cx, view_of("w2", false));
    cx.simulate_keystrokes("enter");
    draw(cx);
}

fn answer(view: &gpui::Entity<TakoApp>, cx: &mut VisualTestContext, v: WorkflowView) {
    view.update(cx, |app, cx| app.workflow_result(Ok(Box::new(v)), cx));
    draw(cx);
}

fn done(view: &gpui::Entity<TakoApp>, cx: &mut VisualTestContext, what: Done, ok: bool) {
    let result = if ok {
        Ok(("w2".into(), String::new()))
    } else {
        Err("no".into())
    };
    view.update(cx, |app, cx| app.workflow_done(&what, result, cx));
}

fn pick(view: &gpui::Entity<TakoApp>, cx: &mut VisualTestContext, sel: Sel) {
    view.update(cx, |app, cx| {
        let profile = app.workflows.ed.as_ref().unwrap().profile;
        app.wf_pick(profile, sel, cx);
    });
    draw(cx);
}

/// The document as it is on the page.
fn page(view: &gpui::Entity<TakoApp>, cx: &mut VisualTestContext) -> serde_json::Value {
    view.read_with(cx, |app, _| {
        serde_json::to_value(&app.workflows.ed.as_ref().unwrap().doc).unwrap()
    })
}

/// The first workflow is read and shown without a key; moving over the list shows the next at
/// once; one built in refuses changes and is copied, and the copy is shown, ready to change.
#[gpui::test]
fn the_list_shows_each_workflow_at_once(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    draw(cx);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    draw(cx);
    assert!(asked.try_recv().is_err(), "each is asked for once");
    answer(&view, cx, view_of("w2", false));
    view.read_with(cx, |app, _| {
        assert!(!app.workflows.editing, "the list keeps the keys");
        assert_eq!(app.workflows.open.as_ref().unwrap().name, "Ours");
        let ed = app.workflows.ed.as_ref().unwrap();
        assert_eq!(ed.sel, Some(Sel::Stage("plan".into())));
    });

    cx.simulate_keystrokes("j");
    draw(cx);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w1".into()));
    // An answer to the one just left isn't shown in place of this one.
    answer(&view, cx, view_of("w2", false));
    view.read_with(cx, |app, _| assert!(app.workflows.open.is_none()));
    answer(&view, cx, view_of("w1", true));
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.open.as_ref().unwrap().name, "TDD");
    });

    // In it, Enter and p show the exact text a stage gets; nothing can be changed.
    cx.simulate_keystrokes("enter enter");
    draw(cx);
    view.read_with(cx, |app, _| assert!(app.workflows.preview));
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| {
        assert!(!app.workflows.preview && app.workflows.editing);
    });
    cx.simulate_keystrokes("n");
    view.read_with(cx, |app, _| {
        assert!(app.toast.as_deref().unwrap().contains("make a copy"));
        assert!(app.workflows.adding.is_none());
    });
    cx.simulate_keystrokes("d");
    let Request::Workflow(Call::Duplicate(p)) = next(&mut asked) else {
        panic!("not a copy")
    };
    assert_eq!((p.id.as_str(), p.scope.as_str()), ("w1", "global"));
    view.update(cx, |app, cx| {
        app.workflow_done(&Done::Duplicate, Ok(("w3".into(), String::new())), cx);
    });
    draw(cx);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w3".into()));
    let mut copy = view_of("w3", false);
    copy.name = "TDD 2".into();
    answer(&view, cx, copy);
    view.read_with(cx, |app, _| {
        assert!(app.workflows.editing, "the copy is there to be changed");
        assert_eq!(app.workflows.open.as_ref().unwrap().name, "TDD 2");
    });
}

/// Nothing is saved until you say so: a stage is renamed, given another role and deleted; undo
/// and redo go through that; Ctrl+Enter saves once, and Ctrl+Shift+Enter saves what is left and
/// then publishes.
#[gpui::test]
fn changes_wait_for_save_and_publish(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);

    // The first stage: Enter goes to its details, Enter on Name types.
    cx.simulate_keystrokes("enter enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.typing.as_deref(), Some("Plan"));
    });
    draw(cx);
    cx.simulate_keystrokes("backspace backspace backspace backspace");
    cx.simulate_input("Scope");
    cx.simulate_keystrokes("enter");
    assert_eq!(page(&view, cx)["balanced"]["stages"][0]["name"], "Scope");
    draw(cx);
    // Role: l steps it, Enter lists the roles to pick from.
    cx.simulate_keystrokes("j l");
    assert_eq!(page(&view, cx)["balanced"]["stages"][0]["role"], "tester");
    cx.simulate_keystrokes("enter");
    draw(cx);
    view.read_with(cx, |app, _| assert_eq!(app.workflows.choosing, Some(2)));
    cx.simulate_keystrokes("j enter");
    assert_eq!(page(&view, cx)["balanced"]["stages"][0]["role"], "lead");
    // x asks first; Enter deletes.
    cx.simulate_keystrokes("escape x");
    view.read_with(cx, |app, _| {
        assert_eq!(
            app.confirm.as_ref().unwrap().title.as_ref(),
            "Delete Scope?"
        );
    });
    cx.simulate_keystrokes("enter");
    let count = |cx: &mut VisualTestContext| {
        page(&view, cx)["balanced"]["stages"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(count(cx), 2);
    draw(cx);
    assert!(asked.try_recv().is_err(), "nothing is saved by itself");

    cx.simulate_keystrokes("u");
    assert_eq!(count(cx), 3);
    cx.simulate_keystrokes("ctrl-r");
    assert_eq!(count(cx), 2);
    cx.simulate_keystrokes("u u u u");
    draw(cx);
    assert_eq!(page(&view, cx), serde_json::to_value(doc()).unwrap());
    view.read_with(cx, |app, _| {
        assert!(!app.workflows.ed.as_ref().unwrap().dirty());
    });
    cx.simulate_keystrokes("u");
    view.read_with(cx, |app, _| {
        assert_eq!(app.toast.as_deref(), Some("Nothing to undo"));
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-z cmd-shift-z cmd-z"
    } else {
        "ctrl-shift-z ctrl-shift-z ctrl-z"
    });
    assert_eq!(page(&view, cx)["balanced"]["stages"][0]["name"], "Scope");

    cx.simulate_keystrokes(SAVE);
    let graph = saved(&mut asked);
    assert_eq!(graph["format"], 1);
    assert_eq!(graph["balanced"]["stages"][0]["name"], "Scope");
    draw(cx);
    // Saving again while it is on its way sends nothing more.
    cx.simulate_keystrokes(SAVE);
    assert!(asked.try_recv().is_err());
    done(&view, cx, Done::Save("w2".into()), true);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    let mut stored = view_of("w2", false);
    stored.doc = graph;
    stored.is_draft = true;
    answer(&view, cx, stored);

    // Half-typed text is kept by the keys that save and publish.
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("!");
    cx.simulate_keystrokes(PUBLISH);
    let graph = saved(&mut asked);
    assert_eq!(graph["balanced"]["stages"][0]["name"], "Scope!");
    assert!(asked.try_recv().is_err(), "publishing waits for the save");
    done(&view, cx, Done::Save("w2".into()), true);
    assert_eq!(
        next(&mut asked),
        Request::Workflow(Call::Publish("w2".into()))
    );
    done(&view, cx, Done::Publish("w2".into()), true);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    let mut out = view_of("w2", false);
    (out.doc, out.current_version) = (graph, Some(2));
    answer(&view, cx, out);
    cx.simulate_keystrokes(PUBLISH);
    view.read_with(cx, |app, _| {
        assert_eq!(app.toast.as_deref(), Some("Nothing new to publish"));
    });

    // The dry run is of the profile on show, with what isn't saved.
    cx.simulate_keystrokes("escape ] t");
    let p = Profile::Performance.as_str().to_owned();
    assert_eq!(
        next(&mut asked),
        Request::WorkflowDryRun(WorkflowDryRunParams {
            id: "w2".into(),
            profile: Some(p),
            graph: None,
        })
    );
    cx.simulate_keystrokes("= t");
    let Request::WorkflowDryRun(p) = next(&mut asked) else {
        panic!("not a dry run")
    };
    assert_eq!(p.graph, Some(page(&view, cx)));
    view.update(cx, |app, cx| {
        let run = tako_proto::setup::DryRun {
            happy: vec!["Plan".into(), "Done".into()],
            with_failure: vec!["Test fails".into(), "Blocked".into()],
            problems: vec!["Something".into()],
        };
        app.dry_run_result(Ok(run.clone()), cx);
        assert!(app.workflows.dry.is_some());
        app.workflows.dry = None;
        app.dry_run_result(Ok(run.clone()), cx);
        assert!(app.workflows.dry.is_none(), "one answer for one question");
        app.workflows.dry = Some(run);
    });
    draw(cx);
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| {
        assert!(app.workflows.dry.is_none() && app.workflows.editing);
    });
}

/// A profile is the same as Balanced until = gives it its own graph; Space marks stages and g
/// groups them, G ungroups; e starts a hand-off that the next stage picked ends; what stops
/// publishing is said, and the page goes to it.
#[gpui::test]
fn profiles_groups_and_hand_offs(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);

    cx.simulate_keystrokes("[ n");
    view.read_with(cx, |app, _| {
        let toast = app.toast.as_deref().unwrap();
        assert!(toast.contains("Economy is the same as Balanced"), "{toast}");
    });
    draw(cx);
    cx.simulate_keystrokes("=");
    let graph = page(&view, cx);
    assert_eq!(graph["economy"]["stages"].as_array().unwrap().len(), 3);
    assert!(graph.get("performance").is_none());
    draw(cx);

    // In Economy: Plan and Build become one group, run by one agent.
    pick(&view, cx, Sel::Stage("plan".into()));
    cx.simulate_keystrokes("space");
    pick(&view, cx, Sel::Stage("build".into()));
    cx.simulate_keystrokes("space");
    draw(cx);
    cx.simulate_keystrokes("g");
    let graph = page(&view, cx);
    let group = &graph["economy"]["groups"][0];
    assert_eq!(group["stages"], json!(["plan", "build"]));
    assert_eq!(group["role"], "developer");
    assert!(graph["balanced"].get("groups").is_none());
    view.read_with(cx, |app, _| {
        assert!(app.workflows.marked.is_empty());
        let ed = app.workflows.ed.as_ref().unwrap();
        assert_eq!(ed.sel, Some(Sel::Group("group".into())));
    });
    // The group's details, with the agent its role picks and the model for Economy.
    cx.simulate_keystrokes("enter");
    draw(cx);
    cx.simulate_keystrokes("escape G");
    assert!(page(&view, cx)["economy"].get("groups").is_none());

    // A way back from Test to Build, on fail: with no limit it stops publishing.
    pick(&view, cx, Sel::Stage("test".into()));
    cx.simulate_keystrokes("e");
    draw(cx);
    pick(&view, cx, Sel::Stage("build".into()));
    let graph = page(&view, cx);
    let edges = graph["economy"]["edges"].as_array().unwrap();
    let back = edges.last().unwrap();
    assert_eq!(
        (
            back["from"].as_str(),
            back["to"].as_str(),
            back["on"].as_str()
        ),
        (Some("test"), Some("build"), Some("fail"))
    );
    cx.simulate_keystrokes(PUBLISH);
    view.read_with(cx, |app, _| {
        let toast = app.toast.as_deref().unwrap();
        assert!(toast.starts_with("Can't publish yet."), "{toast}");
    });
    assert!(asked.try_recv().is_err());
    // How often it may be taken is its third field: one step makes it once.
    pick(&view, cx, Sel::Edge(edges.len() - 1));
    cx.simulate_keystrokes("enter j j l");
    let graph = page(&view, cx);
    let edges = graph["economy"]["edges"].as_array().unwrap();
    assert_eq!(edges.last().unwrap()["max_tries"], 1);
    draw(cx);
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(PUBLISH);
    assert_eq!(saved(&mut asked), graph);
}

/// Up and down go from one profile's graph to the next, left and right stay in one; n lists
/// the stages to add, and the one picked goes after what is selected.
#[gpui::test]
fn moving_between_the_graphs_and_adding_a_stage(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    let at = |cx: &mut VisualTestContext| {
        view.read_with(cx, |app, _| {
            let ed = app.workflows.ed.as_ref().unwrap();
            (ed.profile, ed.sel.clone().unwrap())
        })
    };
    let stage = |k: &str| Sel::Stage(k.into());
    assert_eq!(at(cx), (Profile::Balanced, stage("plan")));
    cx.simulate_keystrokes("l");
    assert_eq!(at(cx), (Profile::Balanced, Sel::Edge(1)));
    cx.simulate_keystrokes("l");
    assert_eq!(at(cx), (Profile::Balanced, stage("build")));
    cx.simulate_keystrokes("j");
    assert_eq!(at(cx), (Profile::Performance, stage("build")));
    cx.simulate_keystrokes("l l l l l");
    assert_eq!(at(cx), (Profile::Performance, stage("test")));
    cx.simulate_keystrokes("k k k");
    assert_eq!(at(cx), (Profile::Economy, stage("test")));

    cx.simulate_keystrokes("j h h n");
    view.read_with(cx, |app, _| assert_eq!(app.workflows.adding, Some(0)));
    draw(cx);
    // Analyze, Plan, Generate Tests, Build, Test, Review.
    cx.simulate_keystrokes("j j j j j enter");
    draw(cx);
    let graph = page(&view, cx);
    let names: Vec<&str> = graph["balanced"]["stages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Plan", "Build", "Review", "Test"]);
    assert_eq!(graph["balanced"]["stages"][2]["role"], "reviewer");
    // One press takes the whole stage back.
    cx.simulate_keystrokes("u");
    assert_eq!(page(&view, cx), serde_json::to_value(doc()).unwrap());
    cx.simulate_keystrokes("n escape");
    view.read_with(cx, |app, _| {
        assert!(app.workflows.adding.is_none() && app.workflows.editing);
    });
}

/// What isn't saved stays while you look at another workflow, and closing Tako asks about it:
/// Esc keeps editing, Enter saves and then closes.
#[gpui::test]
fn unsaved_changes_are_kept_and_asked_about(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    let may_close = |cx: &mut VisualTestContext| view.update(cx, |app, cx| app.wf_may_close(cx));
    assert!(may_close(cx));
    cx.simulate_keystrokes("] = escape j");
    draw(cx);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w1".into()));
    answer(&view, cx, view_of("w1", true));
    view.read_with(cx, |app, _| {
        assert_eq!(app.wf_unsaved_names(), ["Ours"]);
    });
    cx.simulate_keystrokes("k");
    draw(cx);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    answer(&view, cx, view_of("w2", false));
    assert!(page(&view, cx).get("performance").is_some());
    // A copy would leave the changes out, so it waits for a save.
    cx.simulate_keystrokes("d");
    view.read_with(cx, |app, _| {
        assert!(app.toast.as_deref().unwrap().starts_with("Save Ours first"));
    });

    assert!(!may_close(cx));
    draw(cx);
    view.read_with(cx, |app, _| {
        let title = app.confirm.as_ref().unwrap().title.clone();
        assert_eq!(title.as_ref(), "Save Ours before closing Tako?");
    });
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| {
        assert!(app.confirm.is_none());
        assert_eq!(app.wf_unsaved_names(), ["Ours"]);
    });
    assert!(!may_close(cx));
    cx.simulate_keystrokes(SAVE);
    assert!(saved(&mut asked).get("performance").is_some());
    // takod refuses: Tako stays open with the changes in it.
    done(&view, cx, Done::Save("w2".into()), false);
    view.read_with(cx, |app, _| {
        assert!(!app.workflows.closing);
        assert!(app.toast_error.as_deref().unwrap().contains("Not saved"));
        assert_eq!(app.wf_unsaved_names(), ["Ours"]);
    });
    assert!(!may_close(cx));
    cx.simulate_keystrokes("x");
    assert!(may_close(cx), "closed without saving: nothing left to ask");
}

/// A text is typed with `{{` completing its placeholders; one it can't hold stays open with the
/// reason; r puts Tako's own back; a click elsewhere keeps what can be used.
#[gpui::test]
fn a_text_completes_placeholders_and_refuses_unknown_ones(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    let own = doc().balanced.edges[1].template.clone();
    let text =
        |cx: &mut VisualTestContext| page(&view, cx)["balanced"]["edges"][1]["template"].clone();

    // The arrow from Plan to Build; k from the first field wraps to the last, its text.
    pick(&view, cx, Sel::Edge(1));
    cx.simulate_keystrokes("enter k enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.typing.as_deref(), Some(own.as_str()));
    });
    cx.simulate_input(" {{prev.su");
    draw(cx);
    cx.simulate_keystrokes("tab");
    view.read_with(cx, |app, _| {
        let text = app.workflows.typing.as_deref().unwrap();
        assert!(text.ends_with(" {{prev.summary}}"), "{text}");
    });
    cx.simulate_keystrokes("enter");
    assert!(text(cx).as_str().unwrap().ends_with("{{prev.summary}}"));

    cx.simulate_keystrokes("enter");
    cx.simulate_input(" {{nope}}");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |app, _| {
        assert!(app.toast_error.as_deref().unwrap().contains("{{nope}}"));
        assert!(app.workflows.typing.is_some(), "the text is kept to fix");
    });
    draw(cx);
    // Undo while typing takes back just what was typed.
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-z"
    } else {
        "ctrl-z"
    });
    view.read_with(cx, |app, _| assert!(app.workflows.typing.is_none()));
    assert!(text(cx).as_str().unwrap().ends_with("{{prev.summary}}"));
    cx.simulate_keystrokes("enter");
    // A click on a stage ends it, so it never lands elsewhere or holds the keyboard: text that
    // can be used is kept, any other is dropped.
    cx.simulate_input(" {{nope}}");
    pick(&view, cx, Sel::Stage("build".into()));
    view.read_with(cx, |app, _| assert!(app.workflows.typing.is_none()));
    assert!(text(cx).as_str().unwrap().ends_with("{{prev.summary}}"));
    cx.simulate_keystrokes("enter enter");
    cx.simulate_input("er");
    pick(&view, cx, Sel::Edge(1));
    let graph = page(&view, cx);
    assert_eq!(graph["balanced"]["stages"][1]["name"], "Builder");
    cx.simulate_keystrokes("u");
    pick(&view, cx, Sel::Stage("build".into()));

    // p shows what the stage gets as it reads it, from the stage too; r puts Tako's own back.
    cx.simulate_keystrokes("p");
    draw(cx);
    view.read_with(cx, |app, _| assert!(app.workflows.preview));
    cx.simulate_keystrokes("r");
    assert_eq!(text(cx), own.as_str());

    // A stage that can ask anyone gets a text for that, and it is drawn.
    pick(&view, cx, Sel::Stage("test".into()));
    cx.simulate_keystrokes("enter j j j j j j j j l");
    draw(cx);
    let graph = page(&view, cx);
    let test = &graph["balanced"]["stages"][2];
    assert_eq!(test["open"], true);
    assert!(!test["open_template"].as_str().unwrap().is_empty());
}

/// Deleting an arrow asks, and so does = where a profile has a graph of its own to lose.
#[gpui::test]
fn an_arrow_and_a_graph_of_its_own_go_after_asking(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    let asking = |cx: &mut VisualTestContext| view.read_with(cx, |app, _| app.confirm.is_some());
    let edges = doc().balanced.edges.len();
    pick(&view, cx, Sel::Edge(1));
    cx.simulate_keystrokes("x");
    assert!(asking(cx));
    cx.simulate_keystrokes("enter");
    let left = page(&view, cx)["balanced"]["edges"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(left, edges - 1);

    cx.simulate_keystrokes("[ =");
    assert!(!asking(cx), "its own graph is new: nothing to lose");
    assert!(page(&view, cx).get("economy").is_some());
    cx.simulate_keystrokes("=");
    assert!(asking(cx));
    cx.simulate_keystrokes("enter");
    assert!(page(&view, cx).get("economy").is_none());
    assert!(asked.try_recv().is_err());
}

/// takod's read after a save keeps the profile and the selection; dropping the draft goes back
/// to the published version, and undo brings the changes back.
#[gpui::test]
fn a_read_after_a_save_keeps_your_place(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    cx.simulate_keystrokes("] =");
    cx.simulate_keystrokes(SAVE);
    let graph = saved(&mut asked);
    pick(&view, cx, Sel::Stage("build".into()));
    done(&view, cx, Done::Save("w2".into()), true);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    let mut stored = view_of("w2", false);
    stored.doc = graph;
    stored.is_draft = true;
    answer(&view, cx, stored);
    let own = |cx: &mut VisualTestContext| {
        view.read_with(cx, |app, _| {
            let ed = app.workflows.ed.as_ref().unwrap();
            assert_eq!(ed.profile, Profile::Performance);
            (ed.dirty(), !ed.same_as_balanced(ed.profile))
        })
    };
    assert_eq!(own(cx), (false, true));
    view.read_with(cx, |app, _| {
        let ed = app.workflows.ed.as_ref().unwrap();
        assert_eq!(ed.sel, Some(Sel::Stage("build".into())));
    });

    cx.simulate_keystrokes("X enter");
    assert_eq!(
        next(&mut asked),
        Request::Workflow(Call::Discard("w2".into()))
    );
    done(&view, cx, Done::Discard("w2".into()), true);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    answer(&view, cx, view_of("w2", false));
    assert_eq!(own(cx), (false, false));
    cx.simulate_keystrokes("u");
    assert_eq!(own(cx), (true, true));
    // With no draft X takes back what isn't saved, without asking: undo has it.
    cx.simulate_keystrokes("X");
    assert_eq!(own(cx), (false, false));
    draw(cx);
}

/// In a window half a screen wide the list is one line, which opens; and everything still draws.
#[gpui::test]
fn a_narrow_window_has_the_list_as_one_line(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    cx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(700.0)));
    draw(cx);
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    answer(&view, cx, view_of("w2", false));
    view.read_with(cx, |app, _| assert!(!app.wf_room().1));
    view.update(cx, |app, cx| {
        app.workflows.menu = true;
        cx.notify();
    });
    draw(cx);
    cx.simulate_keystrokes("j");
    draw(cx);
    view.read_with(cx, |app, _| {
        assert!(app.workflows.menu, "moving keeps it open");
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |app, _| assert!(!app.workflows.menu));
}

/// Under the workflows: a built-in role is read only and is duplicated into a form; a new
/// stage type is typed, checked and sent; takod's refusal stays in the form and its yes closes
/// it; your own is edited and archived after asking.
#[gpui::test]
fn roles_and_stage_types_are_made_copied_and_archived(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    view.update(cx, |app, cx| {
        let mut setup = (**app.store.setup.as_ref().unwrap()).clone();
        setup.roles = vec![
            json!({"id": "r1", "code": "lead", "name": "Lead", "description": "Goes first", "is_builtin": 1, "sort": 1, "archived_at": null}),
            json!({"id": "r9", "code": "security", "name": "Security", "description": "", "is_builtin": 0, "sort": 0, "archived_at": null}),
        ];
        app.store.apply(Update::Setup(Box::new(setup)));
        app.store.link = crate::store::Link::Live {
            daemon_version: "test".into(),
        };
        cx.notify();
    });
    draw(cx);
    // Rows: two workflows, then the roles, Lead (built in) and Security (yours), and the stage
    // types.
    cx.simulate_keystrokes("j j enter enter");
    view.read_with(cx, |app, _| {
        assert!(app.toast.as_deref().unwrap().contains("read only"));
        assert!(app.workflows.form.is_none());
    });
    cx.simulate_keystrokes("d");
    view.read_with(cx, |app, _| {
        let form = app.workflows.form.as_ref().unwrap();
        assert!(app.workflows.in_items);
        assert_eq!(form.title(), "New role");
        assert_eq!(form.code(), "lead_copy");
    });
    draw(cx);
    cx.simulate_keystrokes("escape j enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.form.as_ref().unwrap().title(), "Edit role");
    });
    // The workflows passed on the way were read.
    while asked.try_recv().is_ok() {}
    cx.simulate_keystrokes("space 2 ctrl-enter");
    let Request::Setup(SetupCall::UpdateRole(p)) = next(&mut asked) else {
        panic!("not a role update")
    };
    assert_eq!(
        (p.id.as_str(), &p.fields["name"]),
        ("r9", &json!("Security 2"))
    );
    view.update(cx, |app, cx| {
        app.setup_done(Ok("Role Security 2 saved".into()), cx)
    });
    view.read_with(cx, |app, _| assert!(app.workflows.form.is_none()));

    // A new stage type, from the list of them.
    draw(cx);
    cx.simulate_keystrokes("escape j enter n");
    view.read_with(cx, |app, _| {
        assert_eq!(
            app.workflows.form.as_ref().unwrap().title(),
            "New stage type"
        );
    });
    // No name yet: refused in the form, nothing sent.
    cx.simulate_keystrokes("ctrl-enter");
    view.read_with(cx, |app, _| {
        assert!(app.workflows.form.as_ref().unwrap().error.is_some());
    });
    cx.simulate_input("Spike");
    cx.simulate_keystrokes("tab tab");
    cx.simulate_input("Try it quickly");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("and say what you learned");
    cx.simulate_keystrokes("tab");
    cx.simulate_input("finding!: What you learned");
    draw(cx);
    cx.simulate_keystrokes("ctrl-enter");
    let Request::Setup(SetupCall::CreateStageType(p)) = next(&mut asked) else {
        panic!("not a new stage type")
    };
    assert_eq!(p.fields["code"], "spike");
    assert_eq!(
        p.fields["guidance"],
        "Try it quickly\nand say what you learned"
    );
    assert_eq!(p.fields["passes_json"][0]["required"], true);
    view.update(cx, |app, cx| {
        app.setup_done(Err("there is already a stage type \"spike\"".into()), cx);
    });
    view.read_with(cx, |app, _| {
        let form = app.workflows.form.as_ref().unwrap();
        assert!(form.error.as_deref().unwrap().contains("already"));
        assert!(!form.sending);
    });
    cx.simulate_keystrokes("ctrl-enter");
    assert!(matches!(
        next(&mut asked),
        Request::Setup(SetupCall::CreateStageType(_))
    ));
    view.update(cx, |app, cx| {
        app.setup_done(Ok("Stage type Spike created".into()), cx);
        // takod's rows now have it: the list moves to it.
        let mut setup = (**app.store.setup.as_ref().unwrap()).clone();
        setup.stage_types = vec![json!({"id": "t1", "code": "spike", "name": "Spike", "guidance": "", "passes_json": "[]", "archived_at": null})];
        app.store.apply(Update::Setup(Box::new(setup)));
        cx.notify();
    });
    draw(cx);
    view.read_with(cx, |app, _| {
        assert!(app.workflows.form.is_none());
        assert_eq!(app.wf_item().unwrap().code, "spike");
    });
    cx.simulate_keystrokes("x");
    view.read_with(cx, |app, _| {
        let asked = app.confirm.as_ref().unwrap();
        assert!(asked.title.contains("Spike"));
    });
    cx.simulate_keystrokes("enter");
    assert_eq!(
        next(&mut asked),
        Request::Setup(SetupCall::ArchiveStageType(tako_proto::setup::IdParams {
            id: "t1".into()
        }))
    );
}

/// The editor's keys come from the keybindings: with "add a stage" moved from n to s, s adds
/// the stage and n does nothing; its command also runs as an action, as the palette sends it.
#[gpui::test]
fn the_editors_keys_can_be_rebound(cx: &mut TestAppContext) {
    use crate::keys::bindings::{Binding, Keymap};

    let (view, cx, mut asked) = open(cx);
    let mut rows: Vec<Binding> = Keymap::builtin("vim").bindings().to_vec();
    let row = rows
        .iter_mut()
        .find(|b| b.context == "workflow" && b.command == "workflow.add_stage")
        .expect("the editor's keys are seeded");
    assert_eq!(row.keys, "n");
    row.keys = "s".into();
    view.update(cx, |app, cx| {
        app.set_keymap(Keymap::load(rows, "space"), cx);
        assert_eq!(app.page_contexts(), ["settings"]);
    });
    open_ours(&view, cx, &mut asked);
    view.read_with(cx, |app, _| {
        assert_eq!(app.page_contexts(), ["workflow"]);
        // The buttons show the keys as they are now.
        assert_eq!(app.wf_key("workflow.add_stage"), "s");
        assert_eq!(app.wf_key("workflow.ungroup"), "G");
    });

    let adding =
        |cx: &mut VisualTestContext| view.read_with(cx, |app, _| app.workflows.adding.is_some());
    cx.simulate_keystrokes("n");
    assert!(!adding(cx));
    cx.simulate_keystrokes("s");
    assert!(adding(cx));
    cx.simulate_keystrokes("escape");
    cx.dispatch_action(crate::shell::actions::WorkflowAddStage);
    assert!(adding(cx));
}

/// What assistive tech reads for a stage and for an edge.
#[test]
fn stages_and_edges_have_spoken_labels() {
    use tako_core::workflow::{Condition, EdgeKind};

    let mut d = doc();
    let g = &mut d.balanced;
    assert_eq!(
        super::view::stage_label(g, "test"),
        "Stage Test, Test, role tester"
    );
    assert_eq!(super::view::stage_label(g, "gone"), "Stage gone");
    let at = g
        .edges
        .iter()
        .position(|e| e.from == "build" && e.to == "test")
        .unwrap();
    let mut e = g.edges[at].clone();
    e.kind = EdgeKind::Collaborate;
    e.on = Condition::Fail;
    e.max_tries = Some(3);
    e.template = String::new();
    assert_eq!(
        super::view::edge_label(g, &e),
        "Collaborate edge from Build to Test, on fail, at most 3 times, no template yet"
    );
}
