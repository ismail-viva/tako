//! Step 0.2 stack spike (throwaway; see docs/adr/0002-stack.md).
//!
//! A GPUI window with a sidebar, a 10,000-row list, one live terminal pane
//! (portable-pty plus alacritty_terminal, drawn in GPUI) running the user's
//! shell, and a light and dark switch.
//!
//! Usage:
//!   stack-spike                 open the window
//!   stack-spike --bench         run the scripted measurements, print them, quit
//!   stack-spike --cold-start N  launch the spike N times and time the first frame
//!   stack-spike --first-frame   print the time to first frame and quit (used by --cold-start)

mod metrics;
mod terminal;
mod theme;

use std::io::{BufRead, BufReader};
use std::process::{Command, ExitCode, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use gpui::{
    App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, Global, KeyBinding,
    Keystroke, ScrollStrategy, SharedString, UniformListScrollHandle, Window, WindowAppearance,
    WindowBounds, WindowOptions, canvas, div, prelude::*, px, size, uniform_list,
};

use crate::metrics::{Metrics, summary};
use crate::terminal::TerminalPane;
use crate::theme::{Mode, Theme};

/// The spike's keyboard actions.
mod keys {
    // `actions!` generates public unit structs with no docs.
    #![allow(missing_docs)]
    gpui::actions!(spike, [ToggleTheme, SelectNext, SelectPrevious, Quit]);
}
use keys::{Quit, SelectNext, SelectPrevious, ToggleTheme};

/// Number of rows in the list.
const ROWS: usize = 10_000;
/// Letters the bench types at the shell prompt.
const LETTERS: [&str; 8] = ["t", "a", "k", "o", "s", "p", "i", "e"];
/// Marker the cold-start harness looks for on the child's stdout.
const FIRST_FRAME_MARKER: &str = "TAKO_SPIKE_FIRST_FRAME_MS=";

/// When `main` started, for time-to-first-frame.
static STARTED: OnceLock<Instant> = OnceLock::new();

/// The active theme, readable from every view.
#[derive(Clone)]
pub(crate) struct ThemeGlobal(pub(crate) Theme);

impl Global for ThemeGlobal {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunMode {
    Interactive,
    Bench,
    FirstFrame,
}

fn main() -> ExitCode {
    STARTED.get_or_init(Instant::now);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        None => run_app(RunMode::Interactive),
        Some("--bench") => run_app(RunMode::Bench),
        Some("--first-frame") => run_app(RunMode::FirstFrame),
        Some("--cold-start") => cold_start(args.get(1).map(String::as_str)),
        Some(other) => Err(anyhow::anyhow!(
            "unknown argument {other:?}; see the usage in src/main.rs"
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("stack-spike: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// Launches this binary `runs` times with `--first-frame` and times each from
/// spawn to the first-frame marker on its stdout.
fn cold_start(runs: Option<&str>) -> Result<()> {
    let runs: usize = runs
        .unwrap_or("10")
        .parse()
        .context("--cold-start takes a count")?;
    let exe = std::env::current_exe().context("find this binary")?;
    let mut spawn_to_frame = Vec::with_capacity(runs);
    let mut main_to_frame = Vec::with_capacity(runs);
    for run in 0..runs {
        let started = Instant::now();
        let mut child = Command::new(&exe)
            .arg("--first-frame")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("launch the spike")?;
        let stdout = child.stdout.take().context("child stdout")?;
        let mut seen = None;
        for line in BufReader::new(stdout).lines() {
            let line = line.context("read child stdout")?;
            if let Some(ms) = line.strip_prefix(FIRST_FRAME_MARKER) {
                seen = Some((
                    started.elapsed(),
                    ms.trim().parse::<f64>().unwrap_or(f64::NAN),
                ));
                break;
            }
        }
        let status = child.wait().context("wait for the spike")?;
        let Some((elapsed, inner_ms)) = seen else {
            bail!("run {run}: the spike exited ({status}) without drawing a frame");
        };
        spawn_to_frame.push(elapsed);
        main_to_frame.push(Duration::from_secs_f64(inner_ms / 1000.0));
    }
    println!(
        "{}",
        summary("cold start: spawn to first frame", &spawn_to_frame)
    );
    println!(
        "{}",
        summary("cold start: main() to first frame", &main_to_frame)
    );
    Ok(())
}

fn run_app(mode: RunMode) -> Result<()> {
    gpui_platform::application().run(move |cx: &mut App| {
        cx.bind_keys([
            KeyBinding::new("ctrl-alt-t", ToggleTheme, None),
            KeyBinding::new("down", SelectNext, Some("TaskList")),
            KeyBinding::new("up", SelectPrevious, Some("TaskList")),
            KeyBinding::new("ctrl-q", Quit, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_global(ThemeGlobal(Theme::for_mode(Mode::Dark)));

        let bounds = Bounds::centered(None, size(px(1280.0), px(820.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // A benchmark measures a focused window. Under a bare X server
                // (CI, Xvfb) no window manager ever activates the window, so
                // GPUI would hold it to its 30 fps inactive-window limit.
                inactive_frame_interval: if mode == RunMode::Bench {
                    None
                } else {
                    WindowOptions::default().inactive_frame_interval
                },
                ..Default::default()
            },
            move |window, cx| {
                let mode_for_os = match window.appearance() {
                    WindowAppearance::Light | WindowAppearance::VibrantLight => Mode::Light,
                    WindowAppearance::Dark | WindowAppearance::VibrantDark => Mode::Dark,
                };
                cx.set_global(ThemeGlobal(Theme::for_mode(mode_for_os)));
                cx.new(|cx| Spike::new(mode, window, cx))
            },
        );
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("stack-spike: could not open a window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
    Ok(())
}

/// The root view: sidebar, list and terminal.
struct Spike {
    list: Entity<TaskList>,
    terminal: Result<Entity<TerminalPane>, SharedString>,
    metrics: Metrics,
    first_frame_seen: bool,
    mode: RunMode,
    _bench: Option<gpui::Task<()>>,
}

impl Spike {
    fn new(mode: RunMode, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let metrics = Metrics::default();
        let list = cx.new(|cx| TaskList::new(metrics.clone(), cx));
        let terminal = match terminal::Pty::spawn() {
            Ok(pty) => {
                let metrics = metrics.clone();
                Ok(cx.new(|cx| TerminalPane::new(pty, metrics, window, cx)))
            }
            Err(error) => Err(SharedString::from(format!("{error:#}"))),
        };
        if let Ok(terminal) = &terminal {
            window.focus(&terminal.focus_handle(cx), cx);
        }
        let mut spike = Self {
            list,
            terminal,
            metrics,
            first_frame_seen: false,
            mode,
            _bench: None,
        };
        if mode == RunMode::Bench {
            spike._bench = Some(spike.start_bench(window, cx));
        }
        spike
    }

    fn toggle_theme(&mut self, _: &ToggleTheme, _window: &mut Window, cx: &mut Context<Self>) {
        let next = cx.global::<ThemeGlobal>().0.mode.toggled();
        cx.set_global(ThemeGlobal(Theme::for_mode(next)));
        cx.refresh_windows();
    }

    /// The scripted measurement run: list keys, terminal echo, then a flood
    /// of output; prints the spike's and GPUI's numbers, then quits.
    fn start_bench(&self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            let executor = cx.background_executor().clone();
            let wait = move |ms: u64| executor.timer(Duration::from_millis(ms));
            // Let the shell start and print its prompt.
            wait(2000).await;

            // 1. List: 40 down-arrow presses through the normal key dispatch.
            let _ = this.update_in(cx, |spike, window, cx| {
                window.focus(&spike.list.focus_handle(cx), cx);
            });
            for _ in 0..40 {
                // Through the window, not the root view: dispatch re-enters views.
                let _ = cx.update(|window, cx| {
                    if let Ok(key) = Keystroke::parse("down") {
                        window.dispatch_keystroke(key, cx);
                    }
                });
                wait(60).await;
            }

            // 2. Terminal: 40 letters typed at the prompt; each echo is timed.
            let _ = this.update_in(cx, |spike, window, cx| {
                if let Ok(terminal) = &spike.terminal {
                    window.focus(&terminal.focus_handle(cx), cx);
                }
            });
            wait(300).await;
            for index in 0..40 {
                let letter = LETTERS[index % LETTERS.len()];
                let _ = cx.update(|window, cx| {
                    if let Ok(key) = Keystroke::parse(letter) {
                        window.dispatch_keystroke(key, cx);
                    }
                });
                wait(80).await;
            }

            // 3. Stream: clear the line, then flood the terminal with output.
            let _ = this.update_in(cx, |spike, _, cx| {
                spike.metrics.set_streaming(true);
                if let Ok(terminal) = &spike.terminal {
                    terminal.read(cx).write_bytes(clear_line_key());
                    terminal.read(cx).write_bytes(stream_command().as_bytes());
                }
            });
            let stream_started = Instant::now();
            wait(1000).await;
            loop {
                wait(200).await;
                let quiet = this
                    .update(cx, |spike, _| {
                        spike
                            .metrics
                            .last_bytes_at()
                            .is_some_and(|at| at.elapsed() > Duration::from_millis(700))
                    })
                    .unwrap_or(true);
                if quiet || stream_started.elapsed() > Duration::from_secs(30) {
                    break;
                }
            }
            let _ = this.update_in(cx, |spike, window, cx| {
                spike.metrics.set_streaming(false);
                spike.print_report(window);
                cx.quit();
            });
        })
    }

    fn print_report(&self, window: &Window) {
        println!("== stack-spike bench ({}) ==", std::env::consts::OS);
        for line in self.metrics.report() {
            println!("{line}");
        }
        let frames = window.frame_duration_snapshot();
        println!(
            "{}",
            histogram_line!(
                "gpui draw duration (all frames)",
                frames.draw_duration_histogram
            )
        );
        println!(
            "{}",
            histogram_line!(
                "gpui dirty to present (all frames)",
                frames.dirty_to_present_histogram
            )
        );
        println!(
            "{}",
            histogram_line!(
                "gpui present interval while animating",
                frames.present_interval_histogram
            )
        );
        for group in &frames.by_refresh_interval {
            println!(
                "gpui frames at refresh {:?}: drawn={} on_time={} late={} missed_refreshes={} unmeasured={}",
                group.refresh_interval,
                group.frames_drawn,
                group.frames_on_time,
                group.frames_late,
                group.missed_refreshes,
                group.frames_unmeasured
            );
        }
        let input = window.input_latency_snapshot();
        println!(
            "{}",
            histogram_line!("gpui input to present", input.latency_histogram)
        );
    }
}

/// Formats a GPUI profiler histogram (nanoseconds) like [`summary`].
macro_rules! histogram_line {
    ($name:expr, $histogram:expr) => {{
        let histogram = &$histogram;
        if histogram.is_empty() {
            format!("{}: no samples", $name)
        } else {
            let ms = |nanos: u64| nanos as f64 / 1_000_000.0;
            format!(
                "{}: n={} p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
                $name,
                histogram.len(),
                ms(histogram.value_at_quantile(0.50)),
                ms(histogram.value_at_quantile(0.95)),
                ms(histogram.value_at_quantile(0.99)),
                ms(histogram.max())
            )
        }
    }};
}
use histogram_line;

/// The key that clears the shell's command line: Escape in cmd.exe, ctrl-U elsewhere.
fn clear_line_key() -> &'static [u8] {
    if cfg!(windows) { &[0x1b] } else { &[0x15] }
}

/// A command that prints about 100 MB of text as fast as the shell can.
fn stream_command() -> String {
    if cfg!(windows) {
        "for /L %i in (1,1,300000) do @echo stream line %i the quick brown fox jumps over the lazy dog 0123456789\r".to_string()
    } else {
        "yes 'stream line: the quick brown fox jumps over the lazy dog 0123456789' | head -n 1500000\r"
            .to_string()
    }
}

impl Render for Spike {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.first_frame_seen {
            self.first_frame_seen = true;
            let mode = self.mode;
            window.on_next_frame(move |_, cx| {
                let started = STARTED.get().copied().unwrap_or_else(Instant::now);
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                if mode == RunMode::FirstFrame {
                    println!("{FIRST_FRAME_MARKER}{ms:.2}");
                    cx.quit();
                } else {
                    println!("first frame after {ms:.1} ms");
                }
            });
        }

        let theme = cx.global::<ThemeGlobal>().0.clone();
        let terminal = match &self.terminal {
            Ok(terminal) => div().size_full().child(terminal.clone()),
            Err(message) => div()
                .size_full()
                .p_4()
                .text_color(theme.text)
                .child(format!("Terminal failed to start: {message}")),
        };

        div()
            .id("spike")
            .on_action(cx.listener(Self::toggle_theme))
            .flex()
            .flex_row()
            .size_full()
            .bg(theme.background)
            .text_color(theme.text)
            .text_sm()
            .child(sidebar(&theme, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .h(px(320.0))
                            .border_b_1()
                            .border_color(theme.border)
                            .child(self.list.clone()),
                    )
                    .child(div().flex_1().min_h_0().child(terminal)),
            )
    }
}

fn sidebar(theme: &Theme, cx: &mut Context<Spike>) -> impl IntoElement {
    let items = [
        "Dashboard",
        "Tasks",
        "Needs you",
        "Sessions",
        "Activity",
        "Settings",
    ];
    div()
        .flex()
        .flex_col()
        .w(px(220.0))
        .h_full()
        .p_3()
        .gap_1()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(div().pb_3().text_base().child("Tako spike"))
        .children(items.iter().enumerate().map(|(index, label)| {
            div()
                .px_2()
                .py_1()
                .rounded_md()
                .when(index == 1, |item| item.bg(theme.selection))
                .child(*label)
        }))
        .child(div().flex_1())
        .child(
            div()
                .id("theme-toggle")
                .px_2()
                .py_1()
                .rounded_md()
                .border_1()
                .border_color(theme.border)
                .cursor_pointer()
                .hover(|style| style.bg(theme.surface_alt))
                .on_click(cx.listener(|spike, _, window, cx| {
                    spike.toggle_theme(&ToggleTheme, window, cx);
                }))
                .child(format!("Theme: {} (ctrl-alt-t)", theme.mode.label())),
        )
        .child(
            div()
                .pt_2()
                .text_xs()
                .text_color(theme.text_muted)
                .child("Click the terminal to type. Up and down move the list."),
        )
}

/// The 10,000-row list.
struct TaskList {
    selected: usize,
    /// A key press whose frame has not been painted yet.
    pending_key: Option<Instant>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
    metrics: Metrics,
}

impl TaskList {
    fn new(metrics: Metrics, cx: &mut Context<Self>) -> Self {
        Self {
            selected: 0,
            pending_key: None,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
            metrics,
        }
    }

    fn select(&mut self, index: usize, _window: &mut Window, cx: &mut Context<Self>) {
        self.pending_key.get_or_insert_with(Instant::now);
        self.selected = index.min(ROWS - 1);
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn next(&mut self, _: &SelectNext, window: &mut Window, cx: &mut Context<Self>) {
        self.select(self.selected + 1, window, cx);
    }

    fn previous(&mut self, _: &SelectPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.select(self.selected.saturating_sub(1), window, cx);
    }
}

impl Focusable for TaskList {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

const STATUSES: [&str; 5] = ["Queued", "Working", "Needs you", "In review", "Done"];
const AGENTS: [&str; 4] = ["claude", "codex", "gemini", "opencode"];

impl Render for TaskList {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected;
        // Times the key press to the end of painting the frame that shows it.
        let probe = self.pending_key.take().map(|pressed| {
            let metrics = self.metrics.clone();
            canvas(
                |_, _, _| (),
                move |_, (), _, _| metrics.list_frame(pressed, Instant::now()),
            )
            .absolute()
            .size_0()
        });
        div()
            .id("task-list")
            .track_focus(&self.focus)
            .key_context("TaskList")
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::previous))
            .size_full()
            .child(
                uniform_list(
                    "tasks",
                    ROWS,
                    cx.processor(move |_list, range: std::ops::Range<usize>, _window, cx| {
                        let theme = cx.global::<ThemeGlobal>().0.clone();
                        range
                            .map(|index| {
                                let row = div()
                                    .id(index)
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .gap_4()
                                    .px_3()
                                    .h(px(28.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(
                                        move |list: &mut TaskList, _, window, cx| {
                                            window.focus(&list.focus, cx);
                                            list.select(index, window, cx);
                                        },
                                    ));
                                let row = if index == selected {
                                    row.bg(theme.selection)
                                } else if index % 2 == 1 {
                                    row.bg(theme.surface_alt)
                                } else {
                                    row
                                };
                                row.child(
                                    div()
                                        .w(px(70.0))
                                        .text_color(theme.text_muted)
                                        .child(format!("T-{}", index + 1)),
                                )
                                .child(div().flex_1().child(format!(
                                    "Task {} · add CSV export for report {}",
                                    index + 1,
                                    index % 97
                                )))
                                .child(
                                    div()
                                        .w(px(90.0))
                                        .text_color(theme.text_muted)
                                        .child(AGENTS[index % AGENTS.len()]),
                                )
                                .child(
                                    div()
                                        .w(px(90.0))
                                        .text_color(theme.accent)
                                        .child(STATUSES[index % STATUSES.len()]),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full(),
            )
            .children(probe)
    }
}
