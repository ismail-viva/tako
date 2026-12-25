//! The editor in a window: keys and clicks against a stand-in for takod.

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{TestAppContext, VisualTestContext};
use serde_json::json;
use tako_core::workflow::{Graph, Stage, StageType, WorkflowDoc};
use tako_proto::setup::{WorkflowDryRunParams, WorkflowView};

use super::model::Sel;
use crate::app::TakoApp;
use crate::connection::{Control, Request, SetupCall};
use crate::shell::nav::Destination;
use crate::store::{Setup, Update};
use crate::workflows::Call;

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

/// Opens your workflow (w2) from the list.
fn open_ours(
    view: &gpui::Entity<TakoApp>,
    cx: &mut VisualTestContext,
    asked: &mut UnboundedReceiver<Request>,
) {
    cx.simulate_keystrokes("j enter");
    assert_eq!(next(asked), Request::WorkflowGet("w2".into()));
    view.update(cx, |app, cx| {
        app.workflow_result(Ok(Box::new(view_of("w2", false))), cx);
    });
    draw(cx);
}

/// Enter opens a workflow; a built-in one refuses changes and is duplicated; in yours a stage
/// is renamed and deleted (after asking), each change saving the draft; then publish and the
/// dry run of the profile on show.
#[gpui::test]
fn the_editor_edits_saves_and_publishes(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    cx.simulate_keystrokes("enter");
    assert_eq!(next(&mut asked), Request::WorkflowGet("w1".into()));
    view.update(cx, |app, cx| {
        app.workflow_result(Ok(Box::new(view_of("w1", true))), cx);
    });
    draw(cx);
    cx.simulate_keystrokes("n");
    view.read_with(cx, |app, _| {
        assert!(app.toast.as_deref().unwrap().contains("duplicate it"));
    });
    cx.simulate_keystrokes("d");
    let Request::Workflow(Call::Duplicate(p)) = next(&mut asked) else {
        panic!("not a copy")
    };
    assert_eq!((p.id.as_str(), p.scope.as_str()), ("w1", "global"));
    // takod answers a copy that is refused: nothing was in flight but that.
    view.update(cx, |app, cx| app.workflow_done(Err("no".into()), cx));
    assert_eq!(next(&mut asked), Request::WorkflowGet("w1".into()));

    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| assert!(!app.workflows.editing));
    open_ours(&view, cx, &mut asked);

    // The first stage: Enter goes to the inspector, Enter on Name types.
    cx.simulate_keystrokes("l enter enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.typing.as_deref(), Some("Plan"));
    });
    draw(cx);
    cx.simulate_keystrokes("backspace backspace backspace backspace");
    cx.simulate_input("Scope");
    cx.simulate_keystrokes("enter");
    let graph = saved(&mut asked);
    assert_eq!(graph["format"], 1);
    assert_eq!(graph["balanced"]["stages"][0]["name"], "Scope");
    view.read_with(cx, |app, _| {
        assert!(app.workflows.open.as_ref().unwrap().is_draft);
        assert!(app.workflows.ed.as_ref().unwrap().dirty());
    });
    draw(cx);

    // Role and type are stepped: l on Role goes from developer to tester.
    cx.simulate_keystrokes("j j l");
    let graph = saved(&mut asked);
    assert_eq!(graph["balanced"]["stages"][0]["role"], "tester");

    // x asks first; Enter deletes and saves.
    cx.simulate_keystrokes("escape x");
    view.read_with(cx, |app, _| {
        assert_eq!(
            app.confirm.as_ref().unwrap().title.as_ref(),
            "Delete Scope?"
        );
    });
    cx.simulate_keystrokes("enter");
    let graph = saved(&mut asked);
    assert_eq!(graph["balanced"]["stages"].as_array().unwrap().len(), 2);
    assert_eq!(graph["balanced"]["edges"][0]["to"], "build");
    draw(cx);

    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    assert_eq!(
        next(&mut asked),
        Request::Workflow(Call::Publish("w2".into()))
    );
    cx.simulate_keystrokes("] t");
    assert_eq!(
        next(&mut asked),
        Request::WorkflowDryRun(WorkflowDryRunParams {
            id: "w2".into(),
            profile: Some("performance".into()),
        })
    );
}

/// A profile is the same as Balanced until = gives it its own graph; Space marks stages and g
/// groups them, G ungroups; e starts an edge that the next stage picked ends; what stops
/// publishing is said, and the bar jumps to it.
#[gpui::test]
fn profiles_groups_and_edges(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);

    cx.simulate_keystrokes("[ n");
    view.read_with(cx, |app, _| {
        let toast = app.toast.as_deref().unwrap();
        assert!(toast.contains("Economy is the same as Balanced"), "{toast}");
    });
    draw(cx);
    cx.simulate_keystrokes("=");
    let graph = saved(&mut asked);
    assert_eq!(graph["economy"]["stages"].as_array().unwrap().len(), 3);
    assert!(graph.get("performance").is_none());
    draw(cx);

    // In Economy: Plan and Build become one group, run by one agent.
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("plan".into()), cx));
    cx.simulate_keystrokes("space");
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("build".into()), cx));
    cx.simulate_keystrokes("space");
    draw(cx);
    cx.simulate_keystrokes("g");
    let graph = saved(&mut asked);
    let group = &graph["economy"]["groups"][0];
    assert_eq!(group["stages"], json!(["plan", "build"]));
    assert_eq!(group["role"], "developer");
    assert!(graph["balanced"].get("groups").is_none());
    view.read_with(cx, |app, _| {
        assert!(app.workflows.marked.is_empty());
        let ed = app.workflows.ed.as_ref().unwrap();
        assert_eq!(ed.sel, Some(Sel::Group("group".into())));
    });
    // The group's inspector, with the agent its role picks and the model for Economy.
    cx.simulate_keystrokes("enter");
    draw(cx);
    cx.simulate_keystrokes("escape G");
    let graph = saved(&mut asked);
    assert!(graph["economy"].get("groups").is_none());

    // An edge back from Test to Build, on fail: with no limit it stops publishing.
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("test".into()), cx));
    cx.simulate_keystrokes("e");
    draw(cx);
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("build".into()), cx));
    let graph = saved(&mut asked);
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
    draw(cx);
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    view.read_with(cx, |app, _| {
        assert!(
            app.toast
                .as_deref()
                .unwrap()
                .starts_with("Can't publish yet.")
        );
    });
    // Its maximum of tries (the edge is selected, the third field): one step makes it 1.
    view.update(cx, |app, cx| {
        let at = edges.len() - 1;
        app.wf_pick(Sel::Edge(at), cx);
    });
    cx.simulate_keystrokes("enter j j l");
    let graph = saved(&mut asked);
    assert_eq!(
        graph["economy"]["edges"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()["max_tries"],
        1
    );
    draw(cx);
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-enter"
    } else {
        "ctrl-enter"
    });
    assert_eq!(
        next(&mut asked),
        Request::Workflow(Call::Publish("w2".into()))
    );
}

/// A template is typed with `{{` completing its placeholders; one it can't hold stays open
/// with the reason; r puts Tako's own back; a click elsewhere drops half-typed text.
#[gpui::test]
fn a_template_completes_placeholders_and_refuses_unknown_ones(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    let own = doc().balanced.edges[1].template.clone();

    // The edge from Plan to Build; k from the first field wraps to the last, the template.
    view.update(cx, |app, cx| app.wf_pick(Sel::Edge(1), cx));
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
    let graph = saved(&mut asked);
    let text = graph["balanced"]["edges"][1]["template"].as_str().unwrap();
    assert!(text.ends_with("{{prev.summary}}"));

    cx.simulate_keystrokes("enter");
    cx.simulate_input(" {{nope}}");
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |app, _| {
        assert!(app.toast_error.as_deref().unwrap().contains("{{nope}}"));
        assert!(app.workflows.typing.is_some(), "the text is kept to fix");
    });
    draw(cx);
    // A click on a stage drops it, so it never lands elsewhere or holds the keyboard.
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("test".into()), cx));
    view.read_with(cx, |app, _| assert!(app.workflows.typing.is_none()));

    // p shows the template as its receiver reads it; r puts Tako's own back.
    view.update(cx, |app, cx| app.wf_pick(Sel::Edge(1), cx));
    cx.simulate_keystrokes("enter k p");
    view.read_with(cx, |app, _| assert!(app.workflows.preview));
    draw(cx);
    cx.simulate_keystrokes("r");
    let graph = saved(&mut asked);
    assert_eq!(graph["balanced"]["edges"][1]["template"], own);

    // An Open stage gets its template with the switch, and it is drawn.
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("test".into()), cx));
    cx.simulate_keystrokes("enter j j j l");
    let graph = saved(&mut asked);
    let test = &graph["balanced"]["stages"][2];
    assert_eq!(test["open"], true);
    assert!(!test["open_template"].as_str().unwrap().is_empty());
    draw(cx);
}

/// Deleting an edge asks, and so does = where a profile has a graph of its own to lose.
#[gpui::test]
fn an_edge_and_a_graph_of_its_own_go_after_asking(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    let asking = |cx: &mut VisualTestContext| view.read_with(cx, |app, _| app.confirm.is_some());
    let edges = view_of("w2", false).doc["balanced"]["edges"]
        .as_array()
        .unwrap()
        .len();
    view.update(cx, |app, cx| app.wf_pick(Sel::Edge(1), cx));
    cx.simulate_keystrokes("x");
    assert!(asking(cx) && asked.try_recv().is_err());
    cx.simulate_keystrokes("enter");
    let graph = saved(&mut asked);
    assert_eq!(
        graph["balanced"]["edges"].as_array().unwrap().len(),
        edges - 1
    );

    cx.simulate_keystrokes("[ =");
    assert!(!asking(cx), "its own graph is new: nothing to lose");
    saved(&mut asked);
    cx.simulate_keystrokes("=");
    assert!(asking(cx) && asked.try_recv().is_err());
    cx.simulate_keystrokes("enter");
    assert!(saved(&mut asked).get("economy").is_none());
}

/// takod's read after a save keeps the profile and the selection; a refused save puts back
/// what takod has.
#[gpui::test]
fn a_read_after_a_save_keeps_your_place(cx: &mut TestAppContext) {
    let (view, cx, mut asked) = open(cx);
    open_ours(&view, cx, &mut asked);
    cx.simulate_keystrokes("] =");
    let graph = saved(&mut asked);
    view.update(cx, |app, cx| app.wf_pick(Sel::Stage("build".into()), cx));
    view.update(cx, |app, cx| {
        app.workflow_done(Ok(("w2".into(), String::new())), cx);
    });
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    let mut stored = view_of("w2", false);
    stored.doc = graph;
    stored.is_draft = true;
    view.update(cx, |app, cx| {
        app.workflow_result(Ok(Box::new(stored)), cx);
    });
    view.read_with(cx, |app, _| {
        let ed = app.workflows.ed.as_ref().unwrap();
        assert_eq!(ed.profile, tako_core::workflow::Profile::Performance);
        assert_eq!(ed.sel, Some(Sel::Stage("build".into())));
        assert!(!ed.dirty() && !ed.same_as_balanced(ed.profile));
    });

    cx.simulate_keystrokes("n");
    saved(&mut asked);
    view.update(cx, |app, cx| app.workflow_done(Err("no".into()), cx));
    assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
    view.update(cx, |app, cx| {
        app.workflow_result(Ok(Box::new(view_of("w2", false))), cx);
    });
    view.read_with(cx, |app, _| {
        let ed = app.workflows.ed.as_ref().unwrap();
        assert!(!ed.dirty());
        assert!(ed.same_as_balanced(tako_core::workflow::Profile::Performance));
        assert!(app.toast_error.as_deref().unwrap().contains("Not saved"));
    });
    draw(cx);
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
    // Rows: two workflows, then Lead (built in) and Security (yours), then the stage types.
    cx.simulate_keystrokes("j j enter");
    view.read_with(cx, |app, _| {
        assert!(app.toast.as_deref().unwrap().contains("read only"));
        assert!(app.workflows.form.is_none());
    });
    cx.simulate_keystrokes("d");
    view.read_with(cx, |app, _| {
        let form = app.workflows.form.as_ref().unwrap();
        assert_eq!(form.title(), "New role");
        assert_eq!(form.code(), "lead_copy");
    });
    draw(cx);
    cx.simulate_keystrokes("escape j enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.form.as_ref().unwrap().title(), "Edit role");
    });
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

    // A new stage type, from a stage type's row.
    cx.simulate_keystrokes("j n");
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

    cx.simulate_keystrokes("n");
    assert!(asked.try_recv().is_err());
    cx.simulate_keystrokes("s");
    let graph = saved(&mut asked);
    assert_eq!(graph["balanced"]["stages"].as_array().unwrap().len(), 4);

    cx.dispatch_action(crate::shell::actions::WorkflowAddStage);
    let graph = saved(&mut asked);
    assert_eq!(graph["balanced"]["stages"].as_array().unwrap().len(), 5);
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
