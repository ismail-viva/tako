//! The task page: a header with what waits for you and its answers, then three tabs. Overview
//! has the ask, criteria, what the delivery came to, results and notes; Progress shows the
//! stages and the delivery's steps as lines or as one graph, and what happened; Changes has the
//! commits. The panel on the right always shows the details of the selection: the task's on
//! Overview, the selected step's on Progress, the selected commit's on Changes.
//!
//! It opens over Tasks or the Dashboard (Enter), reads takod's `task.detail` through the
//! connection thread (re-read after every event) and runs its actions: Attach (t), Watch (w),
//! Terminal (S), what needs you (n, or a, c and x right there), Cancel (X) and when Tako asks
//! you (A). Escape goes back.

pub(crate) mod act;
mod blocks;
pub(crate) mod git;
mod git_view;
pub(crate) mod graph;
mod line;
pub(crate) mod model;
pub(crate) mod moments;
pub(crate) mod runs;
pub(crate) mod stage;
mod view;
mod work;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, StatefulInteractiveElement as _,
    Styled as _, div, px,
};

use self::model::Model;
use crate::app::TakoApp;
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::reveal::Reveal;
use crate::connection::Request;
use crate::parts::Part;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;

/// The open detail screen.
#[derive(Debug, Clone)]
pub(crate) struct DetailState {
    /// The task, by key (or id).
    pub(crate) task: String,
    /// The screen it opened over; it shows while that screen is the destination.
    pub(crate) from: Destination,
    /// The page's scroll, on Overview and under the lines.
    pub(crate) reveal: Reveal,
    /// The tab on show.
    pub(crate) tab: runs::Tab,
    /// The run on the Progress tab (0 = newest).
    pub(crate) run: usize,
    /// The Progress tab shows its graph, not its lines.
    pub(crate) graph: bool,
    /// The selected step on the Progress tab; the most telling one until you pick.
    pub(crate) focus: Option<usize>,
    /// The note being written under what waits for you.
    pub(crate) note: Option<act::Note>,
    /// The attempt on show, by its place from the first; the newest until you pick.
    pub(crate) attempt: Option<usize>,
    /// The reassign picker's row, while open.
    pub(crate) picker: Option<usize>,
    /// The graph's scroll, which keeps the selected stage in view.
    pub(crate) view: Reveal,
    /// The way the graph runs; whichever fits until you turn it.
    pub(crate) direction: Option<crate::flow::layout::Direction>,
    /// The graph's size; what fits until you zoom.
    pub(crate) zoom: Option<f32>,
    /// The size it was last drawn at.
    pub(crate) shown: Rc<Cell<f32>>,
    /// The canvas's size in the last frame.
    pub(crate) room: Rc<Cell<(f32, f32)>>,
    /// The page's size in the last frame.
    pub(crate) page: Rc<Cell<(f32, f32)>>,
    /// What the stage received is unfolded.
    pub(crate) brief: bool,
    /// The goal shows as its Markdown source.
    pub(crate) source: bool,
    /// Which activity of the task shows.
    pub(crate) filter: model::Kind,
    /// What the Changes tab has picked.
    pub(crate) git: git::GitState,
}

impl DetailState {
    /// `task`'s page over `from`.
    fn new(task: String, from: Destination) -> Self {
        Self {
            task,
            from,
            reveal: Reveal::default(),
            tab: runs::Tab::default(),
            run: 0,
            graph: false,
            focus: None,
            note: None,
            attempt: None,
            picker: None,
            view: Reveal::default(),
            direction: None,
            zoom: None,
            shown: Rc::new(Cell::new(1.0)),
            room: Rc::default(),
            page: Rc::default(),
            brief: false,
            source: false,
            filter: model::Kind::default(),
            git: git::GitState::default(),
        }
    }
}

/// Narrower than this, the details go under the page instead of beside it.
const NARROW: f32 = 860.0;
/// The details' width beside the page.
const SIDE: f32 = 372.0;

impl TakoApp {
    /// Opens `task`'s detail over the current screen and asks takod to watch it.
    pub(crate) fn open_detail(&mut self, task: String, cx: &mut Context<Self>) {
        self.parts.reset();
        self.store.detail = None;
        self.detail = Some(DetailState::new(task.clone(), self.shell.destination));
        if !self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::OpenDetail(Some(task))))
        {
            self.toast_error("Can't reach takod".into(), cx);
        }
        cx.notify();
    }

    /// Opens `task` on the changes it makes.
    pub(crate) fn open_changes(&mut self, task: String, cx: &mut Context<Self>) {
        self.open_detail(task, cx);
        if let Some(d) = self.detail.as_mut() {
            d.tab = runs::Tab::Changes;
        }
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
                    if let Err(e) = crate::platform::quiet_command(&program[0])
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
        let tab = state.tab;
        let work = self.detail_work();
        let git = self.git_tab();
        // Not measured before the first frame.
        let narrow = (1.0..NARROW).contains(&state.page.get().0);
        let scrolls = |id: &'static str, inside: AnyElement| {
            div()
                .id(id)
                .size_full()
                .overflow_y_scroll()
                .track_scroll(state.reveal.handle())
                .child(inside)
                .into_any_element()
        };
        let graph = self.on_graph();
        // Before the task starts there are no steps: the tab says so over its activity.
        let idle = work.as_ref().is_some_and(|w| w.rows.is_empty());
        let main = match &work {
            Some(w) if graph && !idle => self.work_view(w, cx).into_any_element(),
            Some(w) => self.story_view(w, &m, cx),
            None => match &git {
                Some(g) => div()
                    .relative()
                    .child(work::measure(&state.git.width))
                    .child(self.git_view(g, cx))
                    .into_any_element(),
                None => self.detail_overview(&m, cx),
            },
        };
        let side = match work.as_ref().map(|w| w.panel.as_ref()) {
            Some(Some(p)) => Some(self.stage_view(p, narrow && !graph, cx).into_any_element()),
            // Nothing has a step to select.
            Some(None) => None,
            None => Some(match &git {
                Some(g) => self.git_side(g, cx).into_any_element(),
                None => self.detail_side(&m, cx).into_any_element(),
            }),
        };
        let steps = work.is_some();
        let mut lines = work
            .as_ref()
            .filter(|_| !graph && !idle)
            .map(|w| self.lines_view(w, cx));
        let aside = |d: gpui::Div| d.bg(t.glass.pane(t.c.win)).border_color(hsla(t.c.line));
        // The canvas scrolls by itself.
        let still = graph && !idle;
        let body = if !narrow {
            let main = if still {
                main
            } else {
                scrolls("task-detail", main)
            };
            div()
                .flex()
                .flex_row()
                .child(self.part(Part::Detail, div().flex_1().min_w_0().h_full().child(main)))
                .children(side.map(|s| {
                    self.part(
                        Part::Panel,
                        aside(div().flex_none().w(px(SIDE)).h_full().border_l_1()).child(
                            if steps {
                                s
                            } else {
                                div()
                                    .id("detail-side")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(self.parts.panel.handle())
                                    .child(s)
                                    .into_any_element()
                            },
                        ),
                    )
                }))
        } else if still {
            div()
                .flex()
                .flex_col()
                .child(self.part(Part::Detail, div().flex_1().min_h_0().w_full().child(main)))
                .children(side.map(|s| {
                    self.part(
                        Part::Panel,
                        aside(
                            div()
                                .flex_none()
                                .w_full()
                                .h(gpui::relative(0.46))
                                .border_t_1(),
                        )
                        .child(s),
                    )
                }))
        } else {
            // One column that scrolls as a whole; what a step did comes right under the lines.
            let side = side.map(|s| {
                let d = aside(div());
                if steps {
                    d.border_b_1()
                } else {
                    d.border_t_1()
                }
                .child(s)
            });
            let all = if steps {
                div().children(lines.take()).children(side).child(main)
            } else {
                div().child(main).children(side)
            }
            .into_any_element();
            div().child(self.part(
                Part::Detail,
                div().size_full().child(scrolls("task-detail", all)),
            ))
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(work::measure(&state.page))
            .child(self.detail_header(&m, tab, cx))
            // Many workspaces never push their story off the page.
            .children(lines.map(|l| {
                div()
                    .id("detail-lines")
                    .flex_none()
                    .max_h(gpui::relative(0.5))
                    .overflow_y_scroll()
                    .child(l)
            }))
            .child(body.flex_1().min_h_0().w_full())
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::TestAppContext;

    use super::*;
    use crate::store::Update;

    /// Enter on a task in Tasks opens its detail through takod; a, s, o and e run its actions;
    /// Escape goes back and stops the watch.
    #[gpui::test]
    fn enter_opens_and_its_keys_act(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
        let key = view.read_with(cx, |app, _| {
            let m = app.tasks_model().unwrap();
            app.tasks_selected(&m).unwrap().key.clone()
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

        // t with no session to attach to says so (crate::picker tests the rest).
        cx.simulate_keystrokes("t");
        view.read_with(cx, |app, _| {
            let toast = app.toast.as_deref().unwrap();
            assert!(toast.contains("no agents running"), "{toast}");
        });
        // S asks takod for the task's workspaces (crate::picker tests what follows).
        cx.simulate_keystrokes("S");
        assert_eq!(asked.try_recv().ok(), Some(Request::Shells(key.clone())));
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
