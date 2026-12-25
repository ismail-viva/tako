//! Opening a folder and the page of a new project, against a fake connection.

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{Entity, TestAppContext, VisualTestContext};
use serde_json::json;
use tako_proto::setup::{Counts, ProjectOpened, TaskCreateParams};

use crate::app::TakoApp;
use crate::connection::{Control, Request};
use crate::keys::bindings::platform_keys;
use crate::projects::model::{Field, FormKind};
use crate::shell::nav::Destination;
use crate::shell::state::PanelMode;
use crate::store::{ProjectInfo, Setup, Update};

type Open<'a> = (
    Entity<TakoApp>,
    &'a mut VisualTestContext,
    UnboundedSender<Update>,
    UnboundedReceiver<Request>,
);

fn setup(installed: bool) -> Setup {
    Setup {
        projects: vec![json!({"id": "p1", "name": "Shop Api", "key_prefix": "SA",
                              "description": ""})],
        workspaces: vec![json!({"id": "w1", "project_id": "p1", "name": "Shop Api",
                                "short_code": "api", "path": "/code/shop-api",
                                "default_branch": "main", "status": "active"})],
        cli_adapters: vec![json!({"id": "c1", "code": "claude", "name": "Claude Code",
                                  "installed_at": installed.then_some("/bin/claude")})],
        agents: vec![
            json!({"id": "a1", "name": "Lead", "code_name": "lead", "role": "planner",
                            "builtin": "lead", "status": "active", "cli_adapter_id": "c1"}),
        ],
        ..Setup::default()
    }
}

fn counts(projects: u64) -> Counts {
    Counts {
        projects,
        ..Counts::default()
    }
}

/// The app connected to a takod with no project.
fn open(cx: &mut TestAppContext, installed: bool) -> Open<'_> {
    let (tx, rx) = unbounded();
    let (control, asked) = Control::for_test();
    let (view, cx) = cx.add_window_view(move |window, cx| {
        let mut app = TakoApp::new(rx, None, window, cx);
        app.control = Some(control);
        // Where it was left the last time.
        app.shell.destination = Destination::Settings;
        app
    });
    tx.unbounded_send(Update::Connected {
        daemon_version: "0.1.0".into(),
        counts: counts(0),
    })
    .unwrap();
    let mut rows = setup(installed);
    rows.projects.clear();
    rows.workspaces.clear();
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    (view, cx, tx, asked)
}

fn asks_to_open(asked: &mut UnboundedReceiver<Request>) -> Option<String> {
    while let Ok(r) = asked.try_recv() {
        if let Request::OpenProject(path) = r {
            return Some(path);
        }
    }
    None
}

fn opened(existing: bool) -> Update {
    Update::ProjectOpened(Ok(Box::new(ProjectOpened {
        project_id: "p1".into(),
        name: "Shop Api".into(),
        key_prefix: "SA".into(),
        workspace_id: "w1".into(),
        branch: "main".into(),
        existing,
        check: Some("cargo test".into()),
        check_from: Some("Cargo.toml".into()),
        ..ProjectOpened::default()
    })))
}

/// Without a project the app opens on how to add one: p types a path, a refusal stays under it,
/// and o without a picker is the path field too.
#[gpui::test]
fn the_first_run_opens_a_folder(cx: &mut TestAppContext) {
    let (view, cx, tx, mut asked) = open(cx, true);
    view.read_with(cx, |app, _| {
        assert!(app.on_start(), "wherever it was left");
        assert_eq!(app.sidebar_mode(), PanelMode::Hidden);
    });
    assert!(cx.debug_bounds("start-clis").is_some());
    cx.simulate_keystrokes("p enter");
    view.read_with(cx, |app, _| assert!(app.start.error.is_some()));
    assert_eq!(asks_to_open(&mut asked), None);
    cx.simulate_keystrokes("~ / n o p e / enter");
    assert_eq!(asks_to_open(&mut asked).as_deref(), Some("~/nope"));
    tx.unbounded_send(Update::ProjectOpened(Err(
        "There is no folder there.".into()
    )))
    .unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("start-error").is_some());
    view.read_with(cx, |app, _| {
        assert_eq!(
            app.start.path.as_ref().map(|p| p.text.as_str()),
            Some("~/nope/"),
            "what you typed is there to put right"
        );
    });
    // Esc goes back to the buttons; o opens the field where there is no picker, and says so.
    cx.simulate_keystrokes("escape");
    view.read_with(cx, |app, _| assert!(app.start.path.is_none()));
    cx.simulate_keystrokes("o");
    view.read_with(cx, |app, _| {
        assert!(app.start.path.is_some() && app.start.no_picker);
    });
    // Other screens can be reached, and the first run waits on the Dashboard.
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(&platform_keys("cmd-,"));
    view.read_with(cx, |app, _| assert!(app.on_settings() && !app.on_start()));
    cx.simulate_keystrokes(&platform_keys("cmd-1"));
    view.read_with(cx, |app, _| assert!(app.on_start()));
    // New task needs a folder first.
    cx.simulate_keystrokes(&platform_keys("cmd-n"));
    view.read_with(cx, |app, _| {
        assert!(app.new_task.is_none() && app.on_start());
    });
}

/// While no agent CLI is there takod is asked again, until one is.
#[gpui::test]
fn a_cli_installed_later_is_noticed(cx: &mut TestAppContext) {
    let (_view, cx, tx, mut asked) = open(cx, false);
    let looks = |asked: &mut UnboundedReceiver<Request>| {
        std::iter::from_fn(|| asked.try_recv().ok())
            .filter(|r| *r == Request::ReadSetup)
            .count()
    };
    looks(&mut asked);
    cx.executor().advance_clock(super::LOOK_AGAIN);
    cx.run_until_parked();
    assert_eq!(looks(&mut asked), 1);
    let mut rows = setup(true);
    rows.projects.clear();
    tx.unbounded_send(Update::Setup(Box::new(rows))).unwrap();
    cx.run_until_parked();
    cx.executor().advance_clock(super::LOOK_AGAIN * 3);
    cx.run_until_parked();
    assert_eq!(looks(&mut asked), 0);
}

/// A folder that wasn't a project shows what was picked, with the box for the first task; each
/// row goes where it is changed, and the page is still there afterwards.
#[gpui::test]
fn a_new_project_shows_its_page_until_a_task_starts(cx: &mut TestAppContext) {
    let (view, cx, tx, mut asked) = open(cx, true);
    tx.unbounded_send(opened(false)).unwrap();
    tx.unbounded_send(Update::Projects(vec![ProjectInfo {
        id: "p1".into(),
        name: "Shop Api".into(),
        key: "SA".into(),
        workspaces: 1,
        ..ProjectInfo::default()
    }]))
    .unwrap();
    tx.unbounded_send(Update::Counts(counts(1))).unwrap();
    tx.unbounded_send(Update::Setup(Box::new(setup(true))))
        .unwrap();
    cx.run_until_parked();
    assert!(cx.debug_bounds("ready").is_some());
    // Typing goes to the box; shift-Tab goes back from it to the rows, and Tab on into them.
    cx.simulate_keystrokes("G o shift-tab");
    view.read_with(cx, |app, _| {
        assert_eq!(app.ready().unwrap().row, Some(5));
        assert_eq!(app.ready_form().unwrap().goal, "Go");
    });
    // The check command is changed on Projects.
    cx.simulate_keystrokes("k k k enter");
    view.read_with(cx, |app, _| {
        assert!(app.on_projects());
        let form = app.projects_ui.form.as_ref().unwrap();
        assert!(matches!(form.kind, FormKind::Workspace { .. }));
        assert_eq!(form.focused(), Field::Verify);
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_keystrokes(&platform_keys("cmd-1"));
    assert!(
        cx.debug_bounds("ready").is_some(),
        "the page is still there"
    );
    // When Tako asks is a setting of this project.
    cx.simulate_keystrokes("j j j enter");
    view.read_with(cx, |app, _| {
        assert!(app.on_settings() && app.settings_ui.for_project);
        assert_eq!(app.settings_ui.section, crate::settings::model::AUTOMATION);
    });
    cx.simulate_keystrokes(&platform_keys("cmd-1"));
    // Esc gives the keys back to the box, and ⌘⏎ starts the task.
    cx.simulate_keystrokes("escape");
    while asked.try_recv().is_ok() {}
    cx.simulate_keystrokes(&platform_keys("cmd-enter"));
    assert_eq!(
        asked.try_recv().unwrap(),
        Request::CreateTask(TaskCreateParams {
            project: Some("SA".into()),
            goal: "Go".into(),
            mode: Some("rewrite".into()),
            ..TaskCreateParams::default()
        })
    );
    tx.unbounded_send(Update::TaskCreated(Ok("SA-1".into())))
        .unwrap();
    cx.run_until_parked();
    view.read_with(cx, |app, _| {
        assert!(!app.on_ready() && !app.on_start());
        assert_eq!(app.shell.destination, Destination::Dashboard);
        assert_eq!(app.shell.task_project.as_deref(), Some("p1"));
    });
}

/// A folder that was a project goes to it; opening one is a key away with projects too, and Esc
/// goes back to the screen it was asked on.
#[gpui::test]
fn a_known_folder_goes_to_its_project(cx: &mut TestAppContext) {
    let (view, cx, tx, _asked) = open(cx, true);
    tx.unbounded_send(Update::Projects(vec![ProjectInfo {
        id: "p1".into(),
        name: "Shop Api".into(),
        ..ProjectInfo::default()
    }]))
    .unwrap();
    tx.unbounded_send(Update::Counts(counts(1))).unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(&platform_keys("cmd-8"));
    cx.simulate_keystrokes("space O");
    view.read_with(cx, |app, _| {
        assert!(app.on_start());
        assert_ne!(app.sidebar_mode(), PanelMode::Hidden);
    });
    cx.simulate_keystrokes("escape escape");
    view.read_with(cx, |app, _| assert!(app.on_agents() && !app.on_start()));
    cx.simulate_keystrokes("space O");
    tx.unbounded_send(opened(true)).unwrap();
    cx.run_until_parked();
    view.read_with(cx, |app, _| {
        assert!(!app.on_start() && !app.on_ready());
        assert_eq!(app.shell.project.as_deref(), Some("p1"));
        assert!(app.toast.is_some());
    });
}
