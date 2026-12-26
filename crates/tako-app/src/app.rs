//! The window: opens at its saved size and position, feeds the connection's updates into the
//! [`Store`], and draws the live counts with the kit's loading, empty and error views and
//! banner, in the theme the settings pick (following the system's light or dark mode when
//! `ui.follow_system` is on).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use std::sync::Arc;

use gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, Pixels, Render, SharedString, Styled as _,
    SystemNotification, SystemNotificationAction, Task, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, point, px, size,
};
use serde::{Deserialize, Serialize};
use tako_client::launch::Launcher;
use tako_client::paths::Paths;

use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::{Banner, StateView};
use crate::components::hsla;
use crate::connection::{self, Control};
use crate::glass::GlassSettings;
use crate::keys::bindings::Keymap;
use crate::keys::palette::PaletteState;
use crate::platform::deeplink::{self, DeepLink};
use crate::platform::{Claim, Native, Opens, Prefs};
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::shell::state::ShellState;
use crate::store::{Link, Screen, Store, Update};
use crate::theme::{ActiveTheme, Appearance, Theme, Themes};

/// The window's size the first time, or when the saved place is off every screen.
const DEFAULT_SIZE: (f32, f32) = (1280.0, 820.0);
/// The smallest saved size restored; anything smaller is a broken file.
const MIN_SIZE: f32 = 480.0;
/// How often the running app looks for links a second launch handed over.
const LINK_POLL: Duration = Duration::from_millis(400);
/// How often the ages on show ("2m", "now") move on without an event from takod.
const TICK: Duration = Duration::from_secs(30);
/// How long the bounds must stay put before they're written.
const SAVE_DELAY: Duration = Duration::from_millis(400);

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
/// to the first frame and quits (the cold-start check). `link` is a `tako://` link or jump
/// list task the app was launched with; when Tako is already running it goes to that app.
pub(crate) fn run(started: Instant, first_frame: bool, link: Option<DeepLink>) {
    let opened_urls: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let application = gpui_platform::application();
    let urls = Arc::clone(&opened_urls);
    application.on_open_urls(move |list| {
        if let Ok(mut queue) = urls.lock() {
            queue.extend(list);
        }
    });
    application.run(move |cx: &mut App| {
        let paths = match Paths::detect() {
            Ok(p) => p,
            Err(e) => {
                eprintln!("tako-app: can't find Tako's directories: {e}");
                quit_at_start(cx);
                return;
            }
        };
        let instance = if first_frame {
            None
        } else {
            match crate::platform::claim(&paths.runtime_dir) {
                Ok(Claim::First(instance)) => Some(instance),
                Ok(Claim::Second(mailbox)) => {
                    match crate::platform::post(&mailbox, link.as_ref().unwrap_or(&DeepLink::Open))
                    {
                        Ok(()) => {
                            quit_at_start(cx);
                            return;
                        }
                        Err(e) => tracing::warn!(%e, "can't reach the running app"),
                    }
                    None
                }
                Err(e) => {
                    tracing::warn!(%e, "can't take the app lock");
                    None
                }
            }
        };
        cx.set_app_identity("dev.tako.app", "Tako");
        crate::components::icon::install_fonts(cx);
        let native = (!first_frame).then(crate::platform::native);
        if let Some(native) = native
            && crate::platform::may_register()
        {
            if let Ok(exe) = std::env::current_exe() {
                cx.background_executor()
                    .spawn(async move {
                        if let Err(e) = native.register_links(&exe) {
                            tracing::warn!(%e, "can't register tako:// links");
                        }
                    })
                    .detach();
            }
            if cfg!(target_os = "macos") {
                cx.register_url_scheme(deeplink::SCHEME).detach();
            }
        }
        let (updates, control) = match connection::spawn(paths.clone(), Launcher::default()) {
            Ok(ok) => ok,
            Err(e) => {
                eprintln!("tako-app: can't start the connection thread: {e}");
                quit_at_start(cx);
                return;
            }
        };
        crate::shell::actions::install(cx);
        let shell_file = crate::shell::state_file(&paths);
        let sessions_file = crate::terminal::layout::state_file(&paths.data_dir);
        let state_file = state_file(&paths);
        let bounds = opening_bounds(WindowState::load(&state_file), cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            titlebar: Some(TitlebarOptions {
                title: Some("Tako".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(18.0), px(18.0))),
            }),
            app_id: Some("tako".into()),
            // The default glass until takod's settings arrive; `restyle` keeps it current.
            window_background: GlassSettings::default().resolve().background(),
            // Linux draws its own frame so the window looks the same as on macOS.
            window_decorations: Some(gpui::WindowDecorations::Client),
            ..Default::default()
        };
        let opened = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| {
                let mut app = TakoApp::new(updates, Some(state_file), window, cx);
                app.control = Some(control);
                app.shell = ShellState::load(&shell_file);
                app.shell_file = Some(shell_file);
                app.sessions = crate::terminal::sessions::Sessions::restore(sessions_file);
                if first_frame {
                    app.report_first_frame = Some(started);
                }
                app.native = native;
                app.refresh_prefs(window, cx);
                app
            });
            // The window system's own close button asks as the app's does.
            let this = view.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                this.update(cx, |app, cx| app.wf_may_close(cx))
                    .unwrap_or(true)
            });
            view
        });
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            let handle = match opened.await {
                Ok(handle) => handle,
                Err(error) => {
                    eprintln!("tako-app: can't open a window: {error:#}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            cx.update(|cx| {
                cx.on_system_notification_response(move |response, cx| {
                    let _ = handle.update(cx, |app, window, cx| {
                        app.notification_opened(&response.tag, window, cx);
                    });
                });
            });
            let mut links: Vec<DeepLink> = link.into_iter().collect();
            loop {
                if !links.is_empty() {
                    let follow = handle.update(cx, |app, window, cx| {
                        for link in links.drain(..) {
                            app.follow_link(link, window, cx);
                        }
                    });
                    if follow.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(LINK_POLL).await;
                links.extend(
                    instance
                        .as_ref()
                        .map(crate::platform::Instance::take)
                        .unwrap_or_default(),
                );
                if let Ok(mut queue) = opened_urls.lock() {
                    links.extend(queue.drain(..).filter_map(|url| deeplink::parse(&url)));
                }
            }
        })
        .detach();
        cx.activate(true);
    });
}

/// Quits before a window is open. GPUI's Linux loop forgets a quit asked for before it turns, and
/// the process would stay for good: a second `tako` would each time leave one behind.
fn quit_at_start(cx: &App) {
    cx.spawn(async move |cx| cx.update(|cx| cx.quit())).detach();
}

/// The root view.
pub(crate) struct TakoApp {
    /// What the views read.
    pub(crate) store: Store,
    state_file: Option<PathBuf>,
    report_first_frame: Option<Instant>,
    /// Starts takod after a manual stop (absent in tests).
    pub(crate) control: Option<Control>,
    /// Built-in themes with takod's rows laid over them.
    pub(crate) themes: Themes,
    /// The theme drawn with.
    pub(crate) theme: Arc<Theme>,
    _appearance: gpui::Subscription,
    _updates: Task<()>,
    _clock: Task<()>,
    _bounds: gpui::Subscription,
    _quit: gpui::Subscription,
    save: Option<Task<()>>,
    /// Bounds not yet written (a quit inside [`SAVE_DELAY`] writes them).
    unsaved: Option<WindowState>,
    /// Where the user is: destination, sidebar and side panel modes, project.
    pub(crate) shell: ShellState,
    /// Where [`Self::shell`] is saved (absent in tests).
    pub(crate) shell_file: Option<PathBuf>,
    /// The project switcher is open.
    pub(crate) switcher_open: bool,
    /// The toast on show.
    pub(crate) toast: Option<SharedString>,
    pub(crate) toast_timer: Option<Task<()>>,
    /// What went wrong last; it stays until dismissed (a click or Escape) so it can be read,
    /// and a later note such as "Copied" shows with it, not in its place.
    pub(crate) toast_error: Option<SharedString>,
    /// The connection was told no screen shows the dashboard's summary (see
    /// [`TakoApp::summary_sync`]).
    pub(crate) summary_off: bool,
    /// The window's width and height in the frame being drawn.
    pub(crate) width: f32,
    pub(crate) height: f32,
    /// The root's focus, so the shell's keys work before anything else has focus.
    pub(crate) focus: gpui::FocusHandle,
    /// The sidebar rows' focus, in order, for Tab.
    pub(crate) nav_focus: Vec<gpui::FocusHandle>,
    /// The key bindings in use.
    pub(crate) keymap: Keymap,
    /// The command palette, while open.
    pub(crate) palette: Option<PaletteState>,
    /// The confirmation popup, while open.
    pub(crate) confirm: Option<crate::confirm::Confirm>,
    /// The open agent picker (Attach and Watch).
    pub(crate) picker: Option<crate::picker::AgentPicker>,
    /// The parts of the window ctrl-h, j, k and l move between.
    pub(crate) parts: crate::parts::Parts,
    /// The keys pressed since the leader, while the which-key panel is open.
    pub(crate) leader: Option<Vec<String>>,
    /// Where the which-key panel is scrolled to, in a window too small for all of it.
    pub(crate) leader_scroll: gpui::ScrollHandle,
    /// Opening a project folder, and the page of the project just opened.
    pub(crate) start: crate::start::StartState,
    /// The New task panel, while open.
    pub(crate) new_task: Option<crate::new_task::model::NewTaskForm>,
    /// The Dashboard's selected task row.
    pub(crate) dash_sel: usize,
    /// Keeps that row in view.
    pub(crate) dash_reveal: crate::components::reveal::Reveal,
    /// The Dashboard's charts, answers and panel.
    pub(crate) dash: crate::dashboard::DashState,
    /// The Dashboard shows only active tasks (A).
    pub(crate) active_only: bool,
    /// Archived items show too, on every screen; off at each start.
    pub(crate) show_archived: bool,
    /// The Tasks screen.
    pub(crate) tasks: crate::tasks::TasksState,
    /// The text field open in your editor, while it is.
    pub(crate) field_edit: Option<crate::editor::FieldEdit>,
    /// How many fields were opened in an editor so far.
    pub(crate) field_edits: u64,
    /// The ones no longer waited for whose editor is still open.
    pub(crate) field_edits_left: Vec<crate::editor::Left>,
    /// Text from an editor for the clipboard, until Tako's window is in front.
    pub(crate) late_text: Option<String>,
    /// The Settings Workflows pane (the workflow builder).
    pub(crate) workflows: crate::workflows::WorkflowsUi,
    /// The task detail screen, while open.
    pub(crate) detail: Option<crate::detail::DetailState>,
    /// The Needs you screen.
    pub(crate) needs: crate::needs::NeedsState,
    /// The Activity screen.
    pub(crate) activity: crate::activity::ActivityState,
    /// The Usage screen.
    pub(crate) usage: crate::usage::UsageState,
    /// The Projects screen.
    pub(crate) projects_ui: crate::projects::ProjectsState,
    /// The Agents screen's state.
    pub(crate) agents_ui: crate::agents::AgentsState,
    /// The Settings screen's state.
    pub(crate) settings_ui: crate::settings::SettingsState,
    /// The Needs you count the menu bar shows.
    pub(crate) menu_count: Option<u64>,
    /// The Sessions screen: its panes and layout.
    pub(crate) sessions: crate::terminal::sessions::Sessions,
    /// The selected reference to a task, agent or session.
    pub(crate) picked: Option<crate::refs::Picked>,
    /// The OS integration (absent in tests, so they never touch the system).
    pub(crate) native: Option<&'static dyn Native>,
    /// The OS's accent and reduced-motion setting, once read.
    pub(crate) prefs: Prefs,
    /// The approvals already announced, once the first list is read.
    pub(crate) announced: Option<std::collections::HashSet<String>>,
    /// The open-at-login value last applied.
    pub(crate) login_applied: Option<bool>,
    /// The count last put on the app icon and its menu.
    pub(crate) badge: Option<u64>,
    _keys: gpui::Subscription,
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
                let alive = this.update_in(cx, |app, window, cx| {
                    if let Update::TaskCreated(result) = update {
                        app.task_created(result, cx);
                        return;
                    }
                    if let Update::ProjectOpened(result) = update {
                        app.project_opened(result, cx);
                        return;
                    }
                    if let Update::TaskChanged(result) = update {
                        app.task_changed(result, cx);
                        return;
                    }
                    if let Update::WriterOpened(result) = update {
                        app.writer_opened(result, cx);
                        return;
                    }
                    if let Update::Shells { task, result } = update {
                        app.shells_listed(&task, result, cx);
                        return;
                    }
                    if let Update::Decided(result) = update {
                        app.decided(result, cx);
                        return;
                    }
                    if let Update::DecidedList(result) = update {
                        app.decided_listed(result, cx);
                        return;
                    }
                    if let Update::SetupDone(result) = update {
                        app.setup_done(result, cx);
                        return;
                    }
                    if let Update::AdapterTested { result, .. } = &update {
                        match result {
                            Ok(t) if t.ok => {
                                app.toast(format!("{} answered: {}", t.program, t.output), cx)
                            }
                            Ok(t) => {
                                app.toast_error(format!("Test launch failed: {}", t.output), cx);
                            }
                            Err(e) => app.toast_error(format!("Can't test it: {e}"), cx),
                        }
                    }
                    if let Update::Preview { body, result } = update {
                        app.settings_preview(body, result, cx);
                        return;
                    }
                    if let Update::Term(event) = update {
                        app.term_event(event, cx);
                        return;
                    }
                    if let Update::Feed { params, result } = update {
                        app.activity_result(&params, result, cx);
                        return;
                    }
                    if let Update::Workflow(result) = update {
                        app.workflow_result(result, cx);
                        return;
                    }
                    if let Update::WorkflowDone(what, result) = update {
                        app.workflow_done(&what, result, cx);
                        return;
                    }
                    if let Update::DryRun(result) = update {
                        app.dry_run_result(result, cx);
                        return;
                    }
                    if let Update::SourcePreview(result) = update {
                        app.sources_preview_result(result, cx);
                        return;
                    }
                    if let Update::Intake { id, result } = update {
                        app.intake_read(&id, result, cx);
                        return;
                    }
                    if let Update::TaskRead { key, result } = update {
                        app.needs_task_read(key, result, cx);
                        return;
                    }
                    if let Update::TaskDone { key, title } = update {
                        app.announce_done(&key, &title, window, cx);
                        return;
                    }
                    if let Update::Usage { params, result } = update {
                        if app.dash.asks(&params) {
                            app.dashboard_usage_result(result, cx);
                        } else {
                            app.usage_result(&params, result, cx);
                        }
                        return;
                    }
                    if let Update::CommitDiff { params, result } = update {
                        app.git_answer(&params, result);
                        cx.notify();
                        return;
                    }
                    if let Update::Transcript { params, result } = update {
                        app.watch_result(&params, result, cx);
                        return;
                    }
                    if let Update::Connected { counts, .. } = &update {
                        // Without a project the app opens on how to add one, wherever you left it.
                        if app.store.counts.is_none() && counts.projects == 0 {
                            app.shell.destination = Destination::Dashboard;
                        }
                        app.term_reconnected();
                    }
                    let look = matches!(update, Update::Look(_));
                    let keys = matches!(update, Update::Keys { .. });
                    let approvals = matches!(update, Update::Approvals(_));
                    let board = matches!(update, Update::Board(_));
                    let detail = matches!(update, Update::Detail(_));
                    let sessions = matches!(update, Update::Finder(_));
                    if app.store.apply(update) {
                        if sessions {
                            app.sessions_sync(cx);
                        }
                        if keys && let Some((rows, leader)) = app.store.keys.clone() {
                            app.set_keymap(Keymap::load(rows, &leader), cx);
                        }
                        if look {
                            app.themes = app
                                .store
                                .look
                                .as_ref()
                                .map_or_else(Themes::builtin, |l| Themes::with_rows(&l.themes));
                            app.restyle(window, cx);
                            app.apply_native(cx);
                        }
                        if approvals {
                            app.needs_changed();
                            app.announce(window, cx);
                        }
                        if board {
                            app.needs_read(true);
                        }
                        if detail {
                            app.git_ask(true);
                        }
                        app.update_menu_count(cx);
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let clock = cx.spawn(async move |this, cx| {
            let mut last = std::time::SystemTime::now();
            loop {
                cx.background_executor().timer(TICK).await;
                // The wall clock, so a computer that slept catches up; never less than a tick.
                let now = std::time::SystemTime::now();
                let passed = now.duration_since(last).map_or(TICK, |d| d.max(TICK));
                last = now;
                let ms = i64::try_from(passed.as_millis()).unwrap_or(i64::MAX / 2);
                let alive = this.update(cx, |app, cx| {
                    app.store.tick(ms);
                    if let Some(Ok(feed)) = &mut app.activity.feed {
                        feed.now += ms;
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        let appearance = cx.observe_window_appearance(window, |app, window, cx| {
            app.restyle(window, cx);
            app.refresh_prefs(window, cx);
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
        let themes = Themes::builtin();
        let mut theme = themes.resolve(
            &crate::theme::Choice::default(),
            Appearance::of_window(window.appearance()),
        );
        Arc::make_mut(&mut theme).glass = GlassSettings::default().resolve();
        cx.set_global(ActiveTheme(Arc::clone(&theme)));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let nav_focus = crate::shell::nav::SECTIONS
            .iter()
            .flat_map(|s| s.items.iter())
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let keymap = Keymap::builtin("vim");
        crate::keys::apply(&keymap, cx);
        let this = cx.entity().downgrade();
        cx.observe_window_activation(window, |app, window, cx| {
            if window.is_window_active() {
                app.copy_late_text(cx);
            }
        })
        .detach();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let used = this
                .update(cx, |app, cx| {
                    app.intercept(&event.keystroke, &event.context_stack, window, cx)
                })
                .unwrap_or(false);
            if used {
                cx.stop_propagation();
            }
        });
        Self {
            store: Store::default(),
            state_file,
            report_first_frame: None,
            control: None,
            themes,
            theme,
            _appearance: appearance,
            _updates: pump,
            _clock: clock,
            _bounds: bounds,
            _quit: quit,
            save: None,
            unsaved: None,
            shell: ShellState::default(),
            shell_file: None,
            switcher_open: false,
            toast: None,
            toast_timer: None,
            toast_error: None,
            summary_off: false,
            width: f32::from(window.viewport_size().width),
            height: f32::from(window.viewport_size().height),
            focus,
            nav_focus,
            keymap,
            palette: None,
            confirm: None,
            picker: None,
            parts: crate::parts::Parts::default(),
            leader: None,
            leader_scroll: gpui::ScrollHandle::new(),
            start: crate::start::StartState::default(),
            new_task: None,
            dash_sel: 0,
            dash_reveal: crate::components::reveal::Reveal::default(),
            dash: crate::dashboard::DashState::default(),
            active_only: false,
            show_archived: false,
            tasks: crate::tasks::TasksState::new(),
            field_edit: None,
            field_edits: 0,
            field_edits_left: Vec::new(),
            late_text: None,
            workflows: crate::workflows::WorkflowsUi::default(),
            detail: None,
            needs: crate::needs::NeedsState::default(),
            activity: crate::activity::ActivityState::default(),
            usage: crate::usage::UsageState::default(),
            projects_ui: crate::projects::ProjectsState::default(),
            agents_ui: crate::agents::AgentsState::default(),
            settings_ui: crate::settings::SettingsState::default(),
            menu_count: None,
            sessions: crate::terminal::sessions::Sessions::default(),
            picked: None,
            native: None,
            prefs: Prefs::default(),
            announced: None,
            login_applied: None,
            badge: None,
            _keys: keys,
        }
    }

    /// Picks the theme again: the settings changed, or the system's light or dark mode did.
    fn restyle(&mut self, window: &Window, cx: &mut Context<Self>) {
        let choice = self
            .store
            .look
            .as_ref()
            .map(|l| l.choice.clone())
            .unwrap_or_default();
        let theme = self
            .themes
            .resolve(&choice, Appearance::of_window(window.appearance()));
        self.settings_ui.theme_used.clone_from(&theme.name);
        let named = self
            .store
            .look
            .as_ref()
            .map_or("auto", |l| l.native.accent.as_str());
        let accent = match named {
            "auto" => self.prefs.accent,
            name => crate::platform::named_accent(name),
        };
        let text = self
            .store
            .look
            .as_ref()
            .map(|l| l.text.clone())
            .unwrap_or_default();
        let mut theme = (*theme)
            .clone()
            .with_text(&text.ui, &text.mono, f32::from(text.size));
        theme.glass = self
            .store
            .look
            .as_ref()
            .map(|l| l.glass)
            .unwrap_or_default()
            .resolve();
        let theme = Arc::new(theme);
        let theme = match accent {
            Some(accent) => {
                let mut t = (*theme).clone();
                let [fill, soft, ring, fg] = crate::platform::accent_tokens(accent, t.is_dark());
                t.c.accent = fill;
                t.c.accent_soft = soft;
                t.c.accent_ring = ring;
                t.c.accent_fg = fg;
                Arc::new(t)
            }
            None => theme,
        };
        if theme != self.theme {
            if theme.glass.background() != self.theme.glass.background() {
                window.set_background_appearance(theme.glass.background());
            }
            self.theme = Arc::clone(&theme);
            cx.set_global(ActiveTheme(theme));
            cx.notify();
        }
    }

    /// Reads the OS's accent and reduced-motion setting off the main thread, then restyles.
    pub(crate) fn refresh_prefs(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(native) = self.native else {
            return;
        };
        let read = cx
            .background_executor()
            .spawn(async move { native.prefs() });
        cx.spawn_in(window, async move |this, cx| {
            let prefs = read.await;
            let _ = this.update_in(cx, |app, window, cx| {
                if app.prefs != prefs {
                    app.prefs = prefs;
                    app.restyle(window, cx);
                }
            });
        })
        .detach();
    }

    /// Makes the login item match `ui.launch_at_login` (off the main thread).
    fn apply_native(&mut self, cx: &mut Context<Self>) {
        let (Some(native), Some(look)) = (self.native, &self.store.look) else {
            return;
        };
        let on = look.native.launch_at_login;
        if self.login_applied == Some(on) || !crate::platform::may_register() {
            return;
        }
        self.login_applied = Some(on);
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = native.launch_at_login(on, &exe) {
                    tracing::warn!(%e, on, "can't set open at login");
                }
            })
            .detach();
    }

    /// Posts a system notification for each approval takod newly marked as notified, while
    /// the window isn't the one in front.
    fn announce(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(rows) = self.store.approvals.as_ref() else {
            return;
        };
        let new = crate::platform::fresh(&mut self.announced, rows);
        if self.native.is_none() || window.is_window_active() {
            return;
        }
        for row in new {
            let (title, body) = crate::platform::notice(row);
            notify(row.id.clone(), title, body, cx);
        }
    }

    /// Posts a system notification for a finished task, while the window isn't the one in front.
    fn announce_done(&mut self, key: &str, title: &str, window: &Window, cx: &mut Context<Self>) {
        if self.native.is_none() || window.is_window_active() {
            return;
        }
        let tag = Opens::Task(key.to_owned()).tag();
        notify(tag, format!("Done · {key}"), title.to_owned(), cx);
    }

    /// A notification was clicked: Needs you with its approval selected, or its finished task.
    pub(crate) fn notification_opened(
        &mut self,
        tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match Opens::of(tag) {
            Opens::Task(key) => self.follow_link(DeepLink::Task(key), window, cx),
            Opens::Approval(id) => {
                self.follow_link(DeepLink::NeedsYou, window, cx);
                self.needs_show(Some(id), cx);
            }
        }
    }

    /// Goes where `link` points and brings the window forward.
    pub(crate) fn follow_link(
        &mut self,
        link: DeepLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.activate_window();
        cx.activate(true);
        match link {
            DeepLink::Task(key) => self.open_detail(key, cx),
            DeepLink::NeedsYou => {
                if self.detail.is_some() {
                    self.close_detail(cx);
                }
                self.go(Destination::NeedsYou, cx);
            }
            DeepLink::NewTask => self.open_new_task(cx),
            DeepLink::Open => {}
        }
    }

    /// The button that starts takod after a manual stop.
    fn start_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new(&self.theme, "start-takod", "Start takod")
            .kind(ButtonKind::Primary)
            .on_click(cx.listener(|app, _, _, _| {
                if let Some(control) = &app.control {
                    control.start();
                }
            }))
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

/// Posts a system notification with an Open button.
fn notify(tag: String, title: String, body: String, cx: &mut Context<TakoApp>) {
    cx.show_system_notification(SystemNotification {
        tag: tag.into(),
        title: title.into(),
        body: body.into(),
        actions: vec![SystemNotificationAction {
            id: "open".into(),
            label: "Open".into(),
        }],
    });
}

impl Render for TakoApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(started) = self.report_first_frame.take() {
            window.on_next_frame(move |_, cx| {
                let ms = started.elapsed().as_secs_f64() * 1000.0;
                println!("first frame after {ms:.1} ms");
                cx.quit();
            });
        }
        let size = window.viewport_size();
        (self.width, self.height) = (size.width.into(), size.height.into());
        self.start_sync(cx);
        let t = Arc::clone(&self.theme);
        let to = self.shell.destination;
        let main = match self.store.screen() {
            Screen::Loading => StateView::loading(&t, "Connecting to takod…").into_any_element(),
            Screen::Error(error) => {
                StateView::error(&t, "Can't reach takod", format!("{error}. Retrying…"))
                    .into_any_element()
            }
            Screen::Stopped => StateView::empty(
                &t,
                "takod is stopped",
                "It was stopped on purpose. Start it here or with `tako daemon restart`.",
            )
            .action(self.start_button(cx))
            .into_any_element(),
            Screen::Counts(_) | Screen::Empty if self.on_start() => self.start_view(cx),
            Screen::Counts(_) | Screen::Empty if self.on_ready() => self.ready_view(cx),
            Screen::Counts(_) | Screen::Empty if self.on_detail() => self.detail_view(cx),
            Screen::Counts(_) | Screen::Empty if to == Destination::Tasks => self.tasks_view(cx),
            Screen::Counts(_) | Screen::Empty if to == Destination::Activity => {
                self.activity_view(window, cx)
            }
            Screen::Counts(_) | Screen::Empty if to == Destination::Usage => {
                self.usage_view(window, cx)
            }
            Screen::Counts(_) | Screen::Empty if to == Destination::Projects => {
                self.projects_view(window, cx)
            }
            Screen::Counts(_) | Screen::Empty if to == Destination::Settings => {
                self.settings_view(window, cx)
            }
            Screen::Counts(_) | Screen::Empty if to == Destination::Agents => self.agents_view(cx),
            Screen::Counts(_) | Screen::Empty if to == Destination::NeedsYou => self.needs_view(cx),
            Screen::Counts(_) | Screen::Empty if to == Destination::Sessions => {
                self.terminal_view(window, cx)
            }
            _ if to != Destination::Dashboard => self.placeholder(to),
            Screen::Counts(_) | Screen::Empty => div()
                .flex()
                .flex_col()
                .size_full()
                .children(status_line(&t, &self.store.link))
                .child(div().flex_1().min_h_0().child(self.dashboard_view(cx)))
                .into_any_element(),
        };
        let banner = self.store.banner().map(|text| {
            let banner = Banner::new(&t, text);
            if self.store.link == Link::Stopped {
                banner.action(self.start_button(cx)).into_any_element()
            } else {
                banner.into_any_element()
            }
        });
        self.frame(banner, main, window, cx)
    }
}

/// The connection strip above the dashboard; hidden while the link is live.
fn status_line(t: &Theme, link: &Link) -> Option<impl IntoElement> {
    let (dot, text): (gpui::Rgba, SharedString) = match link {
        Link::Connecting => (t.c.fg3, "Connecting".into()),
        Link::Live { .. } => return None,
        Link::Reconnecting { .. } => (t.c.red, "Offline".into()),
        Link::Stopped => (t.c.orange, "Stopped".into()),
    };
    let line = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(16.0))
        .py(px(7.0))
        .bg(hsla(t.c.win))
        .border_b_1()
        .border_color(hsla(t.c.line))
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg2))
        .child(div().size(px(7.0)).rounded_full().bg(hsla(dot)))
        .child(text);
    Some(line)
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;
    use tako_proto::setup::Counts;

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

    /// Ages move on without an event: the window's clock moves each read's own.
    #[gpui::test]
    fn the_clock_moves_ages_on_between_reads(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| TakoApp::new(rx, None, window, cx));
        tx.unbounded_send(Update::Summary(tako_proto::setup::Summary {
            seq: 1,
            now: 1_000,
            ..Default::default()
        }))
        .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(TICK * 2);
        cx.run_until_parked();
        let now = view.read_with(cx, |app, _| app.store.summary.as_ref().map(|s| s.now));
        assert_eq!(now, Some(1_000 + 2 * 30_000));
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

    /// Theme settings from takod pick the theme; a manual stop shows the stopped view.
    #[gpui::test]
    fn look_picks_the_theme_and_a_stop_shows_the_stopped_view(cx: &mut TestAppContext) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| TakoApp::new(rx, None, window, cx));
        view.read_with(cx, |app, _| assert!(app.theme.name.starts_with("tako-")));

        let choice = crate::theme::Choice {
            theme: "tokyo-night".into(),
            ..Default::default()
        };
        tx.unbounded_send(Update::Look(crate::store::Look {
            themes: Vec::new(),
            choice,
            native: crate::store::NativeSettings {
                accent: "coral".into(),
                ..Default::default()
            },
            text: crate::store::TextSettings::default(),
            glass: GlassSettings {
                mode: crate::glass::Mode::Window,
                opacity: 60,
            },
        }))
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert_eq!(app.theme.name, "tokyo-night");
            assert_eq!(app.theme.glass.area, crate::glass::Area::Window);
            assert!((app.theme.glass.opacity - 0.6).abs() < 1e-6);
        });

        tx.unbounded_send(Update::Stopped).unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| assert_eq!(app.store.screen(), Screen::Stopped));
    }
}
