//! The task detail screen (step 7.4): one task with its goal, scope, criteria, work items,
//! check runs, approvals and timeline, and a right column of workspaces, agents and sessions,
//! dependencies, notes and details. It opens over Tasks or the Dashboard (Enter), reads
//! takod's `task.detail` through the connection thread (re-read after every event) and runs
//! its actions: Watch (w), Shell (s), Attach (a, takod's `session.launch`) and Review and
//! approve (r, Needs you). Escape goes back.

pub(crate) mod model;
pub(crate) mod runs;
mod view;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ScrollHandle,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use self::model::Model;
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::path;
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;

/// The open detail screen.
#[derive(Debug, Clone)]
pub(crate) struct DetailState {
    /// The task, by key (or id).
    pub(crate) task: String,
    /// The screen it opened over; it shows while that screen is the destination.
    pub(crate) from: Destination,
    scroll: ScrollHandle,
    /// The tab on show.
    pub(crate) tab: runs::Tab,
    /// The run chosen on the Runs tab (0 = newest).
    pub(crate) run: usize,
    /// The focused stage on the Runs tab.
    pub(crate) focus: usize,
    /// The reassign picker's row, while open.
    pub(crate) picker: Option<usize>,
}

impl TakoApp {
    /// Opens `task`'s detail over the current screen and asks takod to watch it.
    pub(crate) fn open_detail(&mut self, task: String, cx: &mut Context<Self>) {
        self.store.detail = None;
        self.detail = Some(DetailState {
            task: task.clone(),
            from: self.shell.destination,
            scroll: ScrollHandle::new(),
            tab: runs::Tab::default(),
            run: 0,
            focus: 0,
            picker: None,
        });
        if !self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::OpenDetail(Some(task))))
        {
            self.toast_error("Can't reach takod".into(), cx);
        }
        cx.notify();
    }

    /// Back to the screen under it (Escape).
    pub(crate) fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.detail = None;
        self.store.detail = None;
        if let Some(c) = &self.control {
            c.send(Request::OpenDetail(None));
        }
        cx.notify();
    }

    /// Whether the detail screen is what shows.
    pub(crate) fn on_detail(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| d.from == self.shell.destination)
    }

    /// The model of the detail on show, once read.
    pub(crate) fn detail_model(&self) -> Option<Result<Model, String>> {
        match self.store.detail.as_ref()? {
            Ok(d) => Some(Ok(model::build(d))),
            Err(e) => Some(Err(e.clone())),
        }
    }

    /// Launch agents (a): resumes the task's stopped sessions through takod.
    pub(crate) fn detail_launch(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.detail.as_ref().filter(|_| self.on_detail()) else {
            return;
        };
        let task = d.task.clone();
        if !self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Launch(task)))
        {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// The task's key and its worktrees (the sessions' first, then shared ones), while the
    /// detail shows a loaded task.
    fn detail_worktrees(&self) -> Option<(String, Vec<String>)> {
        if !self.on_detail() {
            return None;
        }
        let Some(Ok(d)) = self.store.detail.as_ref() else {
            return None;
        };
        let mut paths: Vec<String> = Vec::new();
        for p in d.sessions.iter().map(|s| s.worktree_path.as_str()).chain(
            d.workspaces
                .iter()
                .filter_map(|w| w.shared_worktree_path.as_deref()),
        ) {
            if !p.is_empty() && !paths.iter().any(|q| q == p) {
                paths.push(p.to_owned());
            }
        }
        Some((d.task.key.clone(), paths))
    }

    /// Open a shell (s): the task's worktrees. A shell pane comes with the Sessions screen.
    pub(crate) fn detail_shell(&mut self, cx: &mut Context<Self>) {
        let Some((key, mut paths)) = self.detail_worktrees() else {
            return;
        };
        paths.sort_unstable();
        let text = if paths.is_empty() {
            format!("{key} has no worktree yet")
        } else {
            format!(
                "Tako can't open a shell here yet. Worktrees: {}",
                paths.join(", ")
            )
        };
        self.toast(text, cx);
    }

    /// Reveal (o): the task's worktree in Finder, File Explorer or the file manager.
    pub(crate) fn detail_reveal(&mut self, cx: &mut Context<Self>) {
        let Some((key, paths)) = self.detail_worktrees() else {
            return;
        };
        let Some(path) = paths.first() else {
            self.toast(format!("{key} has no worktree yet"), cx);
            return;
        };
        if self.native.is_some() {
            cx.reveal_path(std::path::Path::new(path));
        }
        let place = if cfg!(target_os = "macos") {
            "Finder"
        } else if cfg!(windows) {
            "File Explorer"
        } else {
            "the file manager"
        };
        self.toast(format!("Showing {path} in {place}"), cx);
    }

    /// Open in editor (e): the task's worktree in `$TAKO_EDITOR`, else the first of Zed,
    /// Cursor, VS Code, Sublime Text or IntelliJ IDEA found on PATH, else the system's opener.
    pub(crate) fn detail_editor(&mut self, cx: &mut Context<Self>) {
        let Some((key, paths)) = self.detail_worktrees() else {
            return;
        };
        let Some(path) = paths.first().cloned() else {
            self.toast(format!("{key} has no worktree yet"), cx);
            return;
        };
        let dir = std::path::Path::new(&path);
        let argv = crate::platform::editor_argv(
            dir,
            std::env::var("TAKO_EDITOR").ok().as_deref(),
            std::env::var_os("PATH").as_deref(),
        );
        let text = match argv {
            Some(argv) => {
                let name = std::path::Path::new(&argv[0])
                    .file_stem()
                    .map_or_else(|| argv[0].clone(), |s| s.to_string_lossy().into_owned());
                if self.native.is_some() {
                    let (program, args) = argv.split_at(1);
                    if let Err(e) = std::process::Command::new(&program[0])
                        .args(args)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .map(|mut child| std::thread::spawn(move || child.wait()))
                    {
                        self.toast_error(format!("Can't start {name}: {e}"), cx);
                        return;
                    }
                }
                format!("Opening {path} in {name}")
            }
            None => {
                if self.native.is_some() {
                    cx.open_with_system(dir);
                }
                format!("Opening {path}")
            }
        };
        self.toast(text, cx);
    }

    /// takod's answer to a launch.
    pub(crate) fn launched(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Ok(text) => self.toast(text, cx),
            Err(e) => self.toast_error(format!("Can't launch: {e}"), cx),
        }
    }

    /// The screen.
    pub(crate) fn detail_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        let Some(state) = &self.detail else {
            return div().into_any_element();
        };
        let m = match self.detail_model() {
            None => return StateView::loading(&t, "Loading the task…").into_any_element(),
            Some(Err(e)) => {
                return StateView::error(
                    &t,
                    "Can't show the task",
                    format!("{e}. Press Escape to go back."),
                )
                .into_any_element();
            }
            Some(Ok(m)) => m,
        };
        let hint = |id: &str| self.key_hint(id);
        let watch = Button::new(&t, "detail-watch", "Watch")
            .kind(ButtonKind::Secondary)
            .icon(path::WATCH)
            .when_some(hint("session.watch@task"), Button::shortcut)
            .on_click(cx.listener(|app, _, _, cx| app.watch_key(cx)));
        let shell = Button::new(&t, "detail-shell", "Shell")
            .kind(ButtonKind::Secondary)
            .icon(path::SESSIONS)
            .when_some(hint("session.shell@task"), Button::shortcut)
            .on_click(cx.listener(|app, _, _, cx| app.detail_shell(cx)));
        let attach = Button::new(&t, "detail-launch", "Attach")
            .kind(ButtonKind::Secondary)
            .icon(path::ATTACH)
            .when_some(hint("session.attach@task"), Button::shortcut)
            .on_click(cx.listener(|app, _, _, cx| app.detail_launch(cx)));
        let review = Button::new(&t, "detail-review", "Review and approve")
            .kind(ButtonKind::Primary)
            .icon(path::CHECK)
            .when_some(hint("approval.open@task"), Button::shortcut)
            .on_click(cx.listener(|app, _, _, cx| app.needs_open_from_detail(cx)));
        let rewrite = crate::rewrite::can_rewrite(&m.status).then(|| {
            Button::new(&t, "detail-rewrite", "Rewrite")
                .kind(ButtonKind::Secondary)
                .icon(path::SPARKLES)
                .shortcut("⇧W")
                .on_click(cx.listener(|app, _, _, cx| app.rewrite_open(cx)))
        });
        let tab = state.tab;
        let tabs = self.detail_tabs(tab, cx);
        let body: Vec<AnyElement> = match tab {
            runs::Tab::Overview => self.detail_main(&m),
            runs::Tab::Runs => self.runs_view(cx),
            runs::Tab::Delivery => self.delivery_view(),
        };
        let buttons = div()
            .flex()
            .flex_row()
            .flex_none()
            .gap(px(8.0))
            .children(rewrite)
            .child(watch)
            .child(shell)
            .child(attach)
            .child(review)
            .into_any_element();
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(
                div()
                    .id("task-detail")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&state.scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(16.0))
                            .pt(px(22.0))
                            .px(px(26.0))
                            .pb(px(30.0))
                            .child(self.detail_header(&m, buttons))
                            .child(div().flex().flex_row().child(tabs))
                            .children(body),
                    ),
            )
            .child(self.detail_side(&m))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::TestAppContext;

    use super::*;
    use crate::store::Update;

    /// Enter on a task in Tasks opens its detail through takod; a and s run its actions;
    /// Escape goes back and stops the watch.
    #[gpui::test]
    fn enter_opens_and_a_launches(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
        let key = view.read_with(cx, |app, _| {
            let m = app.tasks_model().unwrap();
            app.tasks_selected(&m).unwrap().key
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::OpenDetail(Some(key.clone()))
        );
        view.read_with(cx, |app, _| {
            assert!(app.on_detail());
            assert!(app.detail_model().is_none(), "loading until takod answers");
        });

        let mut d = model::tests::full();
        d.task.key.clone_from(&key);
        view.update(cx, |app, cx| {
            app.store.apply(Update::Detail(Ok(Box::new(d))));
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail_model().unwrap().unwrap().key, key);
        });

        // a launches the task's agents through takod (vim preset; Enter on mac).
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        assert_eq!(asked.try_recv().unwrap(), Request::Launch(key.clone()));
        view.update(cx, |app, cx| {
            app.launched(Ok(format!("{key}: 1 resumed")), cx)
        });
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.toast.as_deref(),
                Some(format!("{key}: 1 resumed").as_str())
            );
        });
        // s names the worktrees.
        cx.simulate_keystrokes("s");
        view.read_with(cx, |app, _| {
            let toast = app.toast.as_deref().unwrap();
            assert!(
                toast.contains("/wt/nova") && toast.contains("/wt/shop-42"),
                "{toast}"
            );
        });
        // o reveals the first worktree; e opens it in an editor.
        cx.simulate_keystrokes("o");
        view.read_with(cx, |app, _| {
            let toast = app.toast.as_deref().unwrap();
            assert!(toast.starts_with("Showing /wt/"), "{toast}");
        });
        cx.simulate_keystrokes("e");
        view.read_with(cx, |app, _| {
            let toast = app.toast.as_deref().unwrap();
            assert!(toast.starts_with("Opening /wt/"), "{toast}");
        });
        // Tasks keys don't apply on the detail.
        cx.simulate_keystrokes("shift-k");
        cx.run_until_parked();
        assert!(asked.try_recv().is_err());

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(asked.try_recv().unwrap(), Request::OpenDetail(None));
        view.read_with(cx, |app, _| {
            assert!(!app.on_detail());
            assert!(app.store.detail.is_none());
        });
    }

    /// A task takod no longer has shows its error.
    #[gpui::test]
    fn a_gone_task_shows_the_error(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(5, cx);
        cx.simulate_keystrokes("enter");
        view.update(cx, |app, cx| {
            app.store
                .apply(Update::Detail(Err("no task SHOP-9".into())));
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail_model().unwrap().unwrap_err(), "no task SHOP-9");
        });
    }
}
