//! The Projects screen against a fake connection.

use futures::channel::mpsc::unbounded;
use gpui::TestAppContext;
use serde_json::json;
use tako_proto::setup::ArchiveSetParams;

use super::model::{Field, FormKind};
use crate::app::TakoApp;
use crate::connection::{Control, Request, SetupCall};
use crate::shell::nav::Destination;
use crate::store::{Setup, Update};

fn setup(dir: &std::path::Path) -> Setup {
    Setup {
        projects: vec![json!({"id": "p1", "name": "Shop", "key_prefix": "SHOP",
                              "description": ""})],
        workspaces: vec![json!({"id": "w1", "project_id": "p1", "name": "Backend",
                                "short_code": "be", "path": dir.to_string_lossy(),
                                "default_branch": "main", "status": "active"})],
        agents: vec![
            json!({"id": "a1", "name": "Nova", "code_name": "nova", "role": "developer",
                   "status": "active"}),
            json!({"id": "a2", "name": "Atlas", "code_name": "atlas", "role": "planner",
                   "status": "active"}),
        ],
        role_defaults: vec![],
        settings: vec![],
        cli_adapters: vec![],
        ..Setup::default()
    }
}

/// The screen's keys and forms send takod's setup calls; a refusal stays in the form.
#[gpui::test]
fn projects_are_set_up_from_the_keys(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("web");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    tx.unbounded_send(Update::Setup(Box::new(setup(dir.path()))))
        .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Projects, cx));
    cx.run_until_parked();

    // + raises tasks at once.
    cx.simulate_keystrokes("+");
    let Request::Setup(SetupCall::UpdateProject(p)) = asked.try_recv().unwrap() else {
        panic!("not an update");
    };
    assert_eq!(p.fields["max_parallel_tasks"], 3);

    // r picks the developer row; 1 adds its first agent as a default.
    cx.simulate_keystrokes("r 1");
    let Request::Setup(SetupCall::SetRole(p)) = asked.try_recv().unwrap() else {
        panic!("not a role default");
    };
    assert_eq!(p.fields["role"], "developer");
    assert_eq!(p.fields["agent_id"], "a1");

    // w opens the workspace form; a bad path is refused before takod is asked.
    cx.simulate_keystrokes("w");
    // It opens inside the project's details, which stay the chosen project.
    view.update(cx, |app, _| {
        assert!(matches!(
            app.projects_ui.form.as_ref().map(|f| &f.kind),
            Some(FormKind::AddWorkspace { project_id, .. }) if project_id == "p1"
        ));
        assert_eq!(app.projects_detail().map(|d| d.id).as_deref(), Some("p1"));
    });
    cx.simulate_keystrokes("n o p e enter");
    view.read_with(cx, |app, _| {
        let form = app.projects_ui.form.as_ref().unwrap();
        assert_eq!(form.error.as_ref().map(|e| e.field), Some(Field::Path));
    });
    assert!(asked.try_recv().is_err());
    view.update(cx, |app, _| {
        let form = app.projects_ui.form.as_mut().unwrap();
        form.fields[0].1 = repo.to_string_lossy().into_owned();
    });
    cx.simulate_keystrokes("tab tab tab tab c a r g o space t e s t enter");
    let Request::Setup(SetupCall::AddWorkspace(p)) = asked.try_recv().unwrap() else {
        panic!("not a workspace add");
    };
    assert_eq!(p.name, "web");
    assert_eq!(p.verify_command.as_deref(), Some("cargo test"));
    // takod's refusal shows in the form; its answer closes it.
    tx.unbounded_send(Update::SetupDone(Err("nested repo".into())))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |app, _| {
        let form = app.projects_ui.form.as_ref().unwrap();
        assert!(!form.submitting);
        assert_eq!(
            form.error.as_ref().map(|e| e.message.as_str()),
            Some("nested repo")
        );
    });
    cx.simulate_keystrokes("enter");
    assert!(asked.try_recv().is_ok());
    tx.unbounded_send(Update::SetupDone(Ok("web added on main".into())))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |app, _| {
        assert!(app.projects_ui.form.is_none());
        assert_eq!(app.toast.as_deref(), Some("web added on main"));
    });

    // n opens the new project form; the key prefix is upper case as typed.
    cx.simulate_keystrokes("n");
    // A click on a field focuses it; the form is drawn in the details, so p1 stays chosen.
    view.update(cx, |app, cx| {
        let form = app.projects_ui.form.as_mut().unwrap();
        assert_eq!(form.kind, FormKind::NewProject);
        form.focus_on(Field::Description);
        app.projects_edit(Field::Name, cx);
        assert_eq!(
            app.projects_ui.form.as_ref().unwrap().focused(),
            Field::Name
        );
        assert_eq!(app.projects_detail().map(|d| d.id).as_deref(), Some("p1"));
    });
    cx.simulate_keystrokes("D o c s tab d o c s enter");
    let Request::Setup(SetupCall::CreateProject(p)) = asked.try_recv().unwrap() else {
        panic!("not a create");
    };
    assert_eq!(p.fields["key_prefix"], "DOCS");
    tx.unbounded_send(Update::SetupDone(Ok("Docs created".into())))
        .unwrap();
    cx.run_until_parked();

    // x opens the confirmation popup; Esc keeps the project, Enter archives it.
    cx.simulate_keystrokes("x");
    assert!(asked.try_recv().is_err());
    view.read_with(cx, |app, _| assert!(app.confirm.is_some()));
    cx.simulate_keystrokes("escape");
    assert!(asked.try_recv().is_err());
    cx.simulate_keystrokes("x enter");
    assert_eq!(
        asked.try_recv().unwrap(),
        Request::Setup(SetupCall::SetArchived(ArchiveSetParams {
            table: "project".into(),
            id: "p1".into(),
            archived: true,
        }))
    );
}

/// A workspace card's button archives it once you confirm; with archived items shown, it brings
/// it back at once.
#[gpui::test]
fn a_workspace_is_archived_and_comes_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    let mut rows = setup(dir.path());
    let name = rows.workspaces[0]["name"].as_str().unwrap().to_owned();
    tx.unbounded_send(Update::Setup(Box::new(rows.clone())))
        .unwrap();
    cx.run_until_parked();
    let call = |archived| {
        Request::Setup(SetupCall::SetArchived(ArchiveSetParams {
            table: "workspace".into(),
            id: "w1".into(),
            archived,
        }))
    };
    view.update(cx, |app, cx| {
        app.go(Destination::Projects, cx);
        app.projects_archive_workspace("w1", &name, false, cx);
    });
    while let Ok(r) = asked.try_recv() {
        assert_ne!(r, call(true), "it asks first");
    }
    cx.simulate_keystrokes("enter");
    assert_eq!(asked.try_recv().unwrap(), call(true));
    rows.workspaces[0]["status"] = json!("archived");
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    let shown = |app: &mut TakoApp| app.projects_detail().unwrap().workspaces.len();
    view.update(cx, |app, cx| {
        let without = shown(app);
        app.toggle_archived(cx);
        assert_eq!(shown(app), without + 1);
        app.projects_archive_workspace("w1", &name, true, cx);
        assert!(app.confirm.is_none());
    });
}

/// Name, description and verify command are edited in place; picking another project drops the
/// edit.
#[gpui::test]
fn fields_are_edited_in_place(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    tx.unbounded_send(Update::Setup(Box::new(setup(dir.path()))))
        .unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| app.go(Destination::Projects, cx));
    cx.run_until_parked();

    // e edits the name in place; tab moves to the description.
    cx.simulate_keystrokes("e space 2 tab N e w enter");
    let Request::Setup(SetupCall::UpdateProject(p)) = asked.try_recv().unwrap() else {
        panic!("not an update");
    };
    assert_eq!(p.fields["name"], "Shop 2");
    assert_eq!(p.fields["description"], "New");
    tx.unbounded_send(Update::SetupDone(Ok("Shop 2 saved".into())))
        .unwrap();
    cx.run_until_parked();

    // v edits the picked workspace's verify command.
    cx.simulate_keystrokes("v backspace backspace backspace backspace c h e c k enter");
    let Request::Setup(SetupCall::SetSetting(p)) = asked.try_recv().unwrap() else {
        panic!("not a setting");
    };
    assert_eq!(p.key, "verify.command");
    assert_eq!(p.scope_id.as_deref(), Some("w1"));
    assert_eq!(p.value, json!("make check"));
    tx.unbounded_send(Update::SetupDone(Ok("saved".into())))
        .unwrap();
    cx.run_until_parked();

    // An open edit is dropped when another project is picked.
    view.update(cx, |app, cx| {
        app.projects_edit(Field::Description, cx);
        assert!(app.projects_ui.form.is_some());
        app.projects_pick("p2");
        assert!(app.projects_ui.form.is_none());
    });
}

/// Archived projects stay hidden until the archive toggle; x on one brings it back at once.
#[gpui::test]
fn archived_projects_show_on_demand_and_come_back(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = unbounded();
    let (control, mut asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: tako_proto::setup::Counts::default(),
    })
    .unwrap();
    let mut rows = setup(dir.path());
    rows.projects
        .push(json!({"id": "p2", "name": "Old", "key_prefix": "OLD", "archived_at": 5}));
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    view.update(cx, |app, cx| {
        app.go(Destination::Projects, cx);
        app.projects_ui.selected = Some("p2".into());
        assert_eq!(app.projects_detail().unwrap().id, "p1", "p2 is hidden");
        app.toggle_archived(cx);
        app.projects_ui.selected = Some("p2".into());
        assert_eq!(app.projects_detail().unwrap().id, "p2");
    });
    cx.run_until_parked();
    while asked.try_recv().is_ok() {}
    cx.simulate_keystrokes("x");
    view.read_with(cx, |app, _| assert!(app.confirm.is_none()));
    assert_eq!(
        asked.try_recv().unwrap(),
        Request::Setup(SetupCall::SetArchived(ArchiveSetParams {
            table: "project".into(),
            id: "p2".into(),
            archived: false,
        }))
    );
}
