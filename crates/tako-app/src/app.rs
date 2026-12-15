//! The window: opens at its saved size and position, feeds the connection's updates into the
//! [`Store`], and draws the live counts with the reusable loading, empty and error views and
//! the reconnect banner. Theme tokens and components come in step 6.2; the colours here are
//! Tako Dark's.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{
    App, AppContext as _, Bounds, Context, Hsla, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div,
    point, prelude::*, px, rgb, size,
};
use serde::{Deserialize, Serialize};
use tako_client::launch::Launcher;
use tako_client::paths::Paths;
use tako_proto::setup::Counts;

use crate::connection;
use crate::store::{Link, Screen, Store, Update};

/// The window's size the first time, or when the saved place is off every screen.
const DEFAULT_SIZE: (f32, f32) = (1280.0, 820.0);
/// The smallest saved size restored; anything smaller is a broken file.
const MIN_SIZE: f32 = 480.0;
/// How long the bounds must stay put before they're written.
const SAVE_DELAY: Duration = Duration::from_millis(400);

/// Tako Dark's colours (from the seeded theme), until 6.2's theme kit.
mod color {
    pub(crate) const CONTENT: u32 = 0x0018_181B;
    pub(crate) const RAISED: u32 = 0x0020_2024;
    pub(crate) const LINE: u32 = 0x002B_2B30;
    pub(crate) const FG: u32 = 0x00F2_F2F4;
    pub(crate) const FG2: u32 = 0x00A8_A8B0;
    pub(crate) const FG3: u32 = 0x008C_8C95;
    pub(crate) const ORANGE: u32 = 0x00FF_A424;
    pub(crate) const RED: u32 = 0x00FF_6259;
    pub(crate) const GREEN: u32 = 0x0034_D158;
}

/// The window's place, saved between runs.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct WindowState {
    /// Left edge, in logical pixels.
    pub(crate) x: f32,
    /// Top edge.
    pub(crate) y: f32,
    /// Width.
    pub(crate) width: f32,
    /// Height.
    pub(crate) height: f32,
    /// Whether it was maximized (the other fields are then its restored size).
    #[serde(default)]
    pub(crate) maximized: bool,
}

impl WindowState {
    /// The saved state, if the file is there and sane.
    #[must_use]
    pub(crate) fn load(path: &Path) -> Option<Self> {
        let state: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let finite = [state.x, state.y, state.width, state.height]
            .iter()
            .all(|v| v.is_finite());
        (finite && state.width >= MIN_SIZE && state.height >= MIN_SIZE).then_some(state)
    }

    /// Writes the state, creating the directory.
    ///
    /// # Errors
    ///
    /// The file system's.
    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let json = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(tmp, path)
    }

    fn from_window(bounds: WindowBounds) -> Self {
        let (b, maximized) = match bounds {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
        };
        Self {
            x: b.origin.x.as_f32(),
            y: b.origin.y.as_f32(),
            width: b.size.width.as_f32(),
            height: b.size.height.as_f32(),
            maximized,
        }
    }

    fn bounds(&self) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(self.x), px(self.y)),
            size: size(px(self.width), px(self.height)),
        }
    }
}

/// Where the window state lives: beside takod's data.
#[must_use]
pub(crate) fn state_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("app").join("window.json")
}

/// The window's opening bounds: the saved ones when some screen still shows them.
fn opening_bounds(saved: Option<WindowState>, cx: &App) -> WindowBounds {
    let on_screen = |b: &Bounds<Pixels>| cx.displays().iter().any(|d| d.bounds().intersects(b));
    match saved {
        Some(s) if on_screen(&s.bounds()) => {
            if s.maximized {
                WindowBounds::Maximized(s.bounds())
            } else {
                WindowBounds::Windowed(s.bounds())
            }
        }
        _ => WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1)),
            cx,
        )),
    }
}

/// Runs the app until its window closes. With `first_frame`, prints the time from `started`
/// to the first frame and quits (the cold-start check).
pub(crate) fn run(started: Instant, first_frame: bool) {
    gpui_platform::application().run(move |cx: &mut App| {
        let paths = match Paths::detect() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("tako-app: can't find Tako's directories: {e}");
                cx.quit();
                return;
            }
        };
        let updates = match connection::spawn(paths.clone(), Launcher::default()) {
            Ok(rx) => rx,
            Err(e) => {
                eprintln!("tako-app: can't start the connection thread: {e}");
                cx.quit();
                return;
            }
        };
        let state_file = state_file(&paths);
        let bounds = opening_bounds(WindowState::load(&state_file), cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("Tako".into()),
                ..Default::default()
            }),
            app_id: Some("tako".into()),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                let mut app = TakoApp::new(updates, Some(state_file), window, cx);
                if first_frame {
                    app.report_first_frame = Some(started);
                }
                app
            })
        });
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("tako-app: can't open a window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// The root view.
pub(crate) struct TakoApp {
    /// What the views read.
    pub(crate) store: Store,
    state_file: Option<PathBuf>,
    report_first_frame: Option<Instant>,
    _updates: Task<()>,
    _bounds: gpui::Subscription,
    _quit: gpui::Subscription,
    save: Option<Task<()>>,
    /// Bounds not yet written (a quit inside [`SAVE_DELAY`] writes them).
    unsaved: Option<WindowState>,
}

impl TakoApp {
    /// A view fed by `updates`; saves its window's bounds to `state_file` when given.
    pub(crate) fn new(
        mut updates: UnboundedReceiver<Update>,
        state_file: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pump = cx.spawn_in(window, async move |this, cx| {
            while let Some(update) = updates.next().await {
                let alive = this.update(cx, |app, cx| {
                    if app.store.apply(update) {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let bounds = cx.observe_window_bounds(window, |app, window, cx| {
            app.schedule_save(window.window_bounds(), cx);
        });
        let quit = cx.on_app_quit(|app: &mut Self, _| {
            if let (Some(state), Some(path)) = (app.unsaved.take(), &app.state_file)
                && let Err(e) = state.save(path)
            {
                tracing::warn!(%e, "can't save the window state");
            }
            async {}
        });
        Self {
            store: Store::default(),
            state_file,
            report_first_frame: None,
            _updates: pump,
            _bounds: bounds,
            _quit: quit,
            save: None,
            unsaved: None,
        }
    }

    /// Writes the bounds once they've settled (a drag sends many).
    fn schedule_save(&mut self, bounds: WindowBounds, cx: &mut Context<Self>) {
        let Some(path) = self.state_file.clone() else {
            return;
        };
        let state = WindowState::from_window(bounds);
        self.unsaved = Some(state);
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            if let Err(e) = state.save(&path) {
                tracing::warn!(%e, "can't save the window state");
            }
            let _gone = this.update(cx, |app, _| {
                if app.unsaved == Some(state) {
                    app.unsaved = None;
                }
            });
        }));
    }
}

impl Render for TakoApp {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(started) = self.report_first_frame.take() {
            window.on_next_frame(move |_, cx| {
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                println!("first frame after {ms:.1} ms");
                cx.quit();
            });
        }
        let main = match self.store.screen() {
            Screen::Loading => loading_view("Connecting to takod…").into_any_element(),
            Screen::Error(error) => {
                error_view("Can't reach takod", &format!("{error}. Retrying…")).into_any_element()
            }
            Screen::Empty => empty_view(
                "Nothing here yet",
                "Create a project with `tako project create`, then add a task.",
            )
            .into_any_element(),
            Screen::Counts(counts) => counts_view(counts).into_any_element(),
        };
        div()
            .id("tako-app")
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(color::CONTENT))
            .text_color(rgb(color::FG))
            .text_sm()
            .children(self.store.banner().map(banner))
            .child(status_line(&self.store.link))
            .child(div().flex_1().min_h_0().child(main))
    }
}

/// The reconnect banner over the content.
pub(crate) fn banner(text: String) -> impl IntoElement {
    div()
        .id("reconnect-banner")
        .w_full()
        .px_4()
        .py_2()
        .bg(rgb(color::RAISED))
        .border_b_1()
        .border_color(rgb(color::ORANGE))
        .text_color(rgb(color::ORANGE))
        .child(text)
}

fn status_line(link: &Link) -> impl IntoElement {
    let (dot, text): (u32, SharedString) = match link {
        Link::Connecting => (color::FG3, "Connecting".into()),
        Link::Live { daemon_version } => (color::GREEN, format!("takod {daemon_version}").into()),
        Link::Reconnecting { .. } => (color::RED, "Offline".into()),
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .px_4()
        .py_2()
        .border_b_1()
        .border_color(rgb(color::LINE))
        .text_xs()
        .text_color(rgb(color::FG2))
        .child(div().size_2().rounded_full().bg(rgb(dot)))
        .child(text)
}

/// A centred message: the shape the loading, empty and error views share.
fn centered(title: &str, detail: Option<&str>, accent: Hsla) -> gpui::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_base()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(accent)
                .child(title.to_owned()),
        )
        .children(detail.map(|d| div().text_color(rgb(color::FG2)).child(d.to_owned())))
}

/// Reusable: content is on its way.
pub(crate) fn loading_view(label: &str) -> impl IntoElement {
    centered(label, None, rgb(color::FG2).into())
}

/// Reusable: loaded, with nothing to show yet, and what to do about it.
pub(crate) fn empty_view(title: &str, hint: &str) -> impl IntoElement {
    centered(title, Some(hint), rgb(color::FG).into())
}

/// Reusable: it failed, and why.
pub(crate) fn error_view(title: &str, detail: &str) -> impl IntoElement {
    centered(title, Some(detail), rgb(color::RED).into())
}

fn counts_view(c: &Counts) -> impl IntoElement {
    let stat = |label: &str, value: u64| {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_4()
            .min_w(px(140.0))
            .rounded_lg()
            .bg(rgb(color::RAISED))
            .border_1()
            .border_color(rgb(color::LINE))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(color::FG3))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(value.to_string()),
            )
    };
    let by_status = c.tasks.iter().map(|(status, n)| {
        div()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(rgb(color::RAISED))
            .text_xs()
            .text_color(rgb(color::FG2))
            .child(format!("{} {n}", status.replace('_', " ")))
    });
    div()
        .flex()
        .flex_col()
        .gap_4()
        .p_6()
        .child(
            div()
                .text_lg()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child("Dashboard"),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_3()
                .child(stat("Needs you", c.pending_approvals))
                .child(stat("Tasks", c.total_tasks()))
                .child(stat("Live sessions", c.live_sessions))
                .child(stat("Projects", c.projects))
                .child(stat("Agents", c.agents)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .children(by_status),
        )
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;

    use super::*;

    fn counts(tasks: u64, seq: i64) -> Counts {
        Counts {
            projects: 1,
            agents: 1,
            tasks: [("backlog".to_owned(), tasks)].into_iter().collect(),
            live_sessions: 0,
            pending_approvals: 0,
            seq,
        }
    }

    #[test]
    fn window_state_round_trips_and_rejects_junk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app").join("window.json");
        assert_eq!(WindowState::load(&path), None);
        let state = WindowState {
            x: 40.0,
            y: 60.0,
            width: 1100.0,
            height: 700.0,
            maximized: true,
        };
        state.save(&path).unwrap();
        assert_eq!(WindowState::load(&path), Some(state));
        std::fs::write(&path, br#"{"x":0,"y":0,"width":10,"height":10}"#).unwrap();
        assert_eq!(WindowState::load(&path), None, "too small to be real");
        std::fs::write(&path, b"not json").unwrap();
        assert_eq!(WindowState::load(&path), None);
    }

    #[test]
    fn window_state_reads_back_the_restored_size_of_a_maximized_window() {
        let b = Bounds {
            origin: point(px(10.0), px(20.0)),
            size: size(px(900.0), px(600.0)),
        };
        let s = WindowState::from_window(WindowBounds::Maximized(b));
        assert!(s.maximized);
        assert_eq!(s.bounds(), b);
    }

    /// A resize is written once it settles.
    #[gpui::test]
    fn resizing_saves_the_window_state(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.json");
        let (_tx, rx) = unbounded();
        let file = Some(path.clone());
        let (_view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, file, window, cx));
        cx.simulate_resize(size(px(1000.0), px(700.0)));
        cx.run_until_parked();
        assert!(!path.exists(), "waits for the bounds to settle");
        cx.executor().advance_clock(SAVE_DELAY * 2);
        cx.run_until_parked();
        let saved = WindowState::load(&path).expect("saved");
        assert_eq!((saved.width, saved.height), (1000.0, 700.0));
    }

    /// The window shows counts, puts up the banner when the daemon drops (keeping the old
    /// counts), and clears it with fresh counts when it comes back.
    #[gpui::test]
    fn reconnect_shows_a_banner_then_clears_it(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| TakoApp::new(rx, None, window, cx));

        tx.unbounded_send(Update::Connecting).unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| assert_eq!(app.store.screen(), Screen::Loading));

        tx.unbounded_send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: counts(1, 5),
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert_eq!(app.store.banner(), None);
            assert_eq!(app.store.counts.as_ref().map(Counts::total_tasks), Some(1));
        });

        tx.unbounded_send(Update::Disconnected {
            error: "takod closed the connection".into(),
        })
        .unwrap();
        tx.unbounded_send(Update::Connecting).unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert!(app.store.banner().is_some());
            assert!(
                matches!(app.store.screen(), Screen::Counts(_)),
                "old counts stay"
            );
        });

        tx.unbounded_send(Update::Connected {
            daemon_version: "0.1.0".into(),
            counts: counts(2, 9),
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert_eq!(app.store.banner(), None);
            assert_eq!(app.store.counts.as_ref().map(Counts::total_tasks), Some(2));
            assert_eq!(app.store.reconnects, 1);
        });
    }
}
