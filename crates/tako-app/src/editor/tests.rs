#![allow(clippy::unwrap_used)]

use futures::channel::mpsc::unbounded;
use gpui::{Entity, TestAppContext, VisualTestContext};

use super::run::Outcome;
use crate::app::TakoApp;
use crate::shell::nav::Destination;

fn open(cx: &mut TestAppContext) -> (Entity<TakoApp>, &mut VisualTestContext) {
    let (tx, rx) = unbounded();
    let (view, cx) = cx.add_window_view(|window, cx| TakoApp::new(rx, None, window, cx));
    // Keeps the view's updates open for the test's life.
    std::mem::forget(tx);
    (view, cx)
}

fn done(view: &Entity<TakoApp>, cx: &mut VisualTestContext, id: u64, outcome: Outcome) {
    view.update(cx, |app, cx| app.field_edit_done(id, outcome, cx));
}

fn clipboard(cx: &mut VisualTestContext) -> Option<String> {
    cx.read_from_clipboard().and_then(|c| c.text())
}

#[gpui::test]
fn ctrl_g_edits_the_filter_and_the_text_comes_back(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |app, cx| {
        app.go_main(Destination::Tasks, cx);
        app.tasks_start_filter(cx);
    });
    cx.simulate_keystrokes("a b ctrl-g");
    view.read_with(cx, |app, _| {
        assert_eq!(app.field_edit.as_ref().map(|e| e.text.as_str()), Some("ab"));
    });
    // The sheet holds the keys: nothing is typed underneath.
    cx.simulate_keystrokes("x enter backspace ctrl-g");
    done(&view, cx, 1, Outcome::Text("abc d".into()));
    view.read_with(cx, |app, _| {
        assert_eq!(app.field_edit, None);
        assert_eq!(app.tasks.filters.query, "abc d");
        assert!(app.tasks.typing, "the field keeps the keys");
    });
}

#[gpui::test]
fn text_saved_after_escape_goes_to_the_clipboard(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |app, cx| {
        app.go_main(Destination::Tasks, cx);
        app.tasks_start_filter(cx);
    });
    cx.simulate_keystrokes("a ctrl-g escape b");
    done(&view, cx, 1, Outcome::Text("late".into()));
    view.read_with(cx, |app, _| assert_eq!(app.tasks.filters.query, "ab"));
    assert_eq!(clipboard(cx).as_deref(), Some("late"));
    // A second edit isn't answered by the first.
    cx.simulate_keystrokes("ctrl-g");
    done(&view, cx, 1, Outcome::Text("older".into()));
    view.read_with(cx, |app, _| {
        assert!(app.field_edit.is_some());
        assert_eq!(app.tasks.filters.query, "ab");
    });
}

#[gpui::test]
fn a_failed_editor_says_so_and_changes_nothing(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |app, cx| {
        app.go_main(Destination::Tasks, cx);
        app.tasks_start_filter(cx);
    });
    cx.simulate_keystrokes("a ctrl-g");
    done(
        &view,
        cx,
        1,
        Outcome::Failed("nvim closed with error 1".into()),
    );
    view.read_with(cx, |app, _| {
        assert!(app.field_edit.as_ref().unwrap().failed.is_some());
        assert_eq!(app.tasks.filters.query, "a");
    });
    cx.simulate_keystrokes("enter");
    view.read_with(cx, |app, _| {
        assert_eq!(app.field_edit, None);
        assert!(app.tasks.typing, "Enter closed only the message");
    });
}

#[gpui::test]
fn without_a_field_it_only_says_so(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    cx.simulate_keystrokes("ctrl-g");
    view.read_with(cx, |app, _| {
        assert_eq!(app.field_edit, None);
        assert!(app.toast.is_some());
    });
}

#[gpui::test]
fn the_palette_and_a_workflow_field_work_too(cx: &mut TestAppContext) {
    let (view, cx) = open(cx);
    view.update(cx, |app, cx| app.toggle_palette(cx));
    cx.simulate_keystrokes("t ctrl-g");
    done(&view, cx, 1, Outcome::Text("theme".into()));
    view.update(cx, |app, cx| {
        assert_eq!(app.palette.as_ref().unwrap().query, "theme");
        app.toggle_palette(cx);
        app.go_main(Destination::Settings, cx);
        app.settings_ui.section = crate::settings::model::WORKFLOWS;
        app.workflows.typing = Some("Build".into());
    });
    // Other Ctrl keys end the typing here; this one doesn't.
    cx.simulate_keystrokes("ctrl-g");
    done(&view, cx, 2, Outcome::Text("Build it".into()));
    view.read_with(cx, |app, _| {
        assert_eq!(app.workflows.typing.as_deref(), Some("Build it"));
    });
}
