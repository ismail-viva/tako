//! The navigation shell: the frame every screen lives in. A sidebar with the destinations and
//! the project switcher, no title bar (the sidebar's top holds the window buttons; a hidden
//! sidebar leaves the screen the whole window), an optional side panel, the native menu bar and the keys that move between them (⌘1 to ⌘8, ⌘, for Settings, ⌘B and ⌥⌘B).
//!
//! Each destination shows a placeholder until its screen is built (phase 7); the Dashboard is
//! built (7.1).

pub(crate) mod actions;
pub(crate) mod chrome;
pub(crate) mod nav;
pub(crate) mod sidebar;
pub(crate) mod state;
pub(crate) mod status_bar;

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use tako_client::paths::Paths;

use self::actions::{
    About, AttachAgents, CloseWindow, ColumnNext, ColumnPrev, CycleSidePanel, CycleSidebar,
    CycleSort, Dismiss, FilterList, FocusNext, FocusPrev, GoActivity, GoAgents, GoDashboard,
    GoInbox, GoNeedsYou, GoProjects, GoSessions, GoSettings, GoTasks, GoUsage, ListFirst, ListLast,
    ListNext, ListPrev, Minimize, NewTask, OpenLeader, OpenPalette, OpenShell, OpenTask,
    PriorityDown, PriorityUp, QueueDown, QueueUp, StartDaemon, SwitchProject, ToggleActiveOnly,
    ToggleBoardView, Zoom,
};
use self::actions::{
    Approve, Deny, OpenApproval, PageKey, PaneDetach, PaneReadOnly, PickOption1, PickOption2,
    RequestChanges, SessionWatch, TerminalCopy, TerminalInsert, TerminalLeave, TerminalPaste,
    TerminalSearch, WriteNote,
};
use self::actions::{
    ArchiveSelected, EditField, GoBack, GoForward, OpenInEditor, PickTheme, RevealWorktree,
    ToggleArchived,
};
use self::nav::Destination;
use self::state::PanelMode;
use crate::app::TakoApp;
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::Icon;
use crate::components::menu::{Menu, MenuItem};
use crate::components::toast::{Toast, ToastKind};
use crate::keys::{FIRST, LAST};
use crate::needs::model::Act;
use crate::parts::Part;
use crate::selection::SelectText as _;
use crate::store::ProjectInfo;

/// How long a toast stays.
const TOAST_FOR: Duration = Duration::from_millis(2500);

/// Where the shell state lives: beside the window state.
#[must_use]
pub(crate) fn state_file(paths: &Paths) -> PathBuf {
    paths.data_dir.join("app").join("shell.json")
}

/// The side panel's width; the Dashboard's is wider.
fn side_panel_width(mode: PanelMode) -> f32 {
    match mode {
        PanelMode::Full => 280.0,
        PanelMode::Icons => 52.0,
        PanelMode::Hidden => 0.0,
    }
}

/// How the side panel shows: in a narrow window an open panel is its icons, so the screen
/// beside it keeps its width (at 800 px the open panel covered half the dashboard).
fn panel_mode(chosen: PanelMode, narrow: bool) -> PanelMode {
    match chosen {
        PanelMode::Full if narrow => PanelMode::Icons,
        other => other,
    }
}

impl TakoApp {
    /// Moves the selection of the screen on show (j, k, 0 and $).
    fn list_move(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.pane_reading() {
            self.watch_move(by, cx);
        } else if self.on_needs() {
            self.needs_move(by, cx);
        } else if self.on_tasks() {
            self.tasks_move(by, cx);
        } else if self.on_terminal() {
            // The cards sit side by side: h and l step through them.
            match by {
                FIRST | LAST => self.sessions_move(by, cx),
                _ => self.sessions_jump(cx),
            }
        } else {
            self.dashboard_move(by, cx);
        }
    }

    /// The project on show: the saved one, else the first.
    #[must_use]
    pub(crate) fn current_project(&self) -> Option<&ProjectInfo> {
        let projects = &self.store.projects;
        self.shell
            .project
            .as_deref()
            .and_then(|id| projects.iter().find(|p| p.id == id))
            .or_else(|| projects.first())
    }

    /// Tells the connection whether a screen that reads the dashboard's summary is on show
    /// (called after every move): the Dashboard, Projects (its sessions) and Needs you (its
    /// clock). Off them takod isn't asked for it after every event.
    pub(crate) fn summary_sync(&mut self) {
        let off = !matches!(
            self.shell.destination,
            Destination::Dashboard | Destination::Projects | Destination::NeedsYou
        );
        if off != self.summary_off
            && self
                .control
                .as_ref()
                .is_some_and(|c| c.send(crate::connection::Request::ShowSummary(!off)))
        {
            self.summary_off = off;
        }
    }

    /// Goes to `to`.
    pub(crate) fn go(&mut self, to: Destination, cx: &mut Context<Self>) {
        self.switcher_open = false;
        self.picked = None;
        self.start.left();
        self.parts.reset();
        // A half-typed workflow field never follows you to another screen: it would take
        // every key there, with nothing on show to say so.
        self.workflows.typing = None;
        self.sessions.from = None;
        if self.shell.go(to) {
            self.save_shell();
        }
        self.needs_left();
        self.activity_sync();
        self.usage_sync();
        self.summary_sync();
        self.inbox_refresh(cx);
        cx.notify();
    }

    /// Goes to `to`'s main screen, as the menu does: a task detail left open
    /// anywhere closes, so it doesn't show again on return.
    pub(crate) fn go_main(&mut self, to: Destination, cx: &mut Context<Self>) {
        if self.detail.is_some() {
            self.close_detail(cx);
        }
        self.go(to, cx);
    }

    /// The title bar's ‹ and ›: the screen before or after this one.
    pub(crate) fn go_history(&mut self, back: bool, cx: &mut Context<Self>) {
        if back && self.on_detail() {
            self.close_detail(cx);
            return;
        }
        let moved = if back {
            self.shell.go_back()
        } else {
            self.shell.go_forward()
        };
        if moved {
            self.switcher_open = false;
            self.workflows.typing = None;
            self.sessions.from = None;
            self.start.left();
            self.detail = None;
            self.parts.reset();
            self.save_shell();
            self.needs_left();
            self.activity_sync();
            self.usage_sync();
            self.summary_sync();
            cx.notify();
        }
    }

    /// ⌘B.
    pub(crate) fn cycle_sidebar(&mut self, cx: &mut Context<Self>) {
        if self.on_needs() && self.width < crate::needs::page::PHONE {
            self.needs_menu(!self.needs.menu, cx);
            return;
        }
        let mode = self.shell.cycle_sidebar();
        if mode == PanelMode::Hidden {
            self.switcher_open = false;
        }
        self.save_shell();
        self.toast(format!("Sidebar: {}", mode.label()), cx);
    }

    /// ⌥⌘B.
    pub(crate) fn cycle_side_panel(&mut self, cx: &mut Context<Self>) {
        if self.dashboard_unfold(cx) {
            return;
        }
        match self.shell.cycle_side_panel() {
            Some(mode) => {
                self.save_shell();
                self.toast(format!("Side panel: {}", mode.label()), cx);
            }
            None => self.toast("This screen has no side panel".into(), cx),
        }
    }

    /// Shows the side panel in `mode`.
    pub(crate) fn set_side_panel(&mut self, mode: PanelMode, cx: &mut Context<Self>) {
        self.shell.side_panel = mode;
        self.save_shell();
        cx.notify();
    }

    /// Picks the project at `index` in the switcher.
    pub(crate) fn pick_project(&mut self, index: usize, cx: &mut Context<Self>) {
        self.switcher_open = false;
        if self.store.projects.is_empty() {
            self.open_start(cx);
        } else if let Some(p) = self.store.projects.get(index) {
            self.shell.project = Some(p.id.clone());
            self.shell.task_project = None;
            self.save_shell();
        }
        cx.notify();
    }

    /// Puts `text` on the clipboard and says so.
    pub(crate) fn copy_text(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.toast("Copied".into(), cx);
    }

    /// Shows `text` briefly at the bottom of the window.
    pub(crate) fn toast(&mut self, text: String, cx: &mut Context<Self>) {
        self.toast = Some(text.into());
        self.toast_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_FOR).await;
            let _gone = this.update(cx, |app, cx| {
                app.toast = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Shows what went wrong at the bottom of the window until it is dismissed.
    pub(crate) fn toast_error(&mut self, text: String, cx: &mut Context<Self>) {
        self.toast_error = Some(text.into());
        cx.notify();
    }

    /// Puts the Needs you count in the menu bar's Go menu when it changed.
    pub(crate) fn update_menu_count(&mut self, cx: &mut Context<Self>) {
        let n = self.needs_you();
        if self.menu_count != Some(n) {
            self.menu_count = Some(n);
            cx.set_menus(actions::menus(n));
        }
        // The app icon's badge and menu, unless `ui.menu_bar` is off.
        let shown = if self.store.look.as_ref().is_none_or(|l| l.native.menu_bar) {
            n
        } else {
            0
        };
        if let Some(native) = self.native
            && self.badge != Some(shown)
        {
            self.badge = Some(shown);
            native.set_badge(shown);
            cx.set_dock_menu(actions::dock_menu(shown));
        }
    }

    pub(crate) fn save_shell(&self) {
        if let Some(path) = &self.shell_file
            && let Err(e) = self.shell.save(path)
        {
            tracing::warn!(%e, "can't save the shell state");
        }
    }

    /// a, c or x: on Needs you its selected approval, on the Dashboard the selected task's, on a
    /// task its stage that waits.
    fn decide_key(&mut self, act: Act, cx: &mut Context<Self>) {
        if self.on_detail() {
            // Only the Run tab's stage has something to decide here.
            if act != Act::Changes {
                self.detail_decide(act == Act::Approve, cx);
            }
        } else if self.on_needs() {
            self.needs_decide(act, cx);
        } else if self.shell.destination == Destination::Dashboard && !self.on_detail() {
            self.dashboard_decide(act, cx);
        }
    }

    /// The main area for destinations other than the Dashboard.
    pub(crate) fn placeholder(&self, to: Destination) -> AnyElement {
        StateView::empty(
            &self.theme,
            to.label(),
            "This screen is built in a later step.",
        )
        .into_any_element()
    }

    /// The whole window: sidebar, title bar, banner, `main`, side panel and toasts, with the
    /// shell's actions.
    pub(crate) fn frame(
        &mut self,
        banner: Option<AnyElement>,
        main: AnyElement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = std::sync::Arc::clone(&self.theme);
        self.parts.begin();
        crate::selection::begin_frame(hsla(t.c.accent).opacity(0.35), cx);
        let to = self.shell.destination;
        // Terminals need a small window's width more than the panel does.
        let width = f32::from(window.viewport_size().width);
        let narrow = width < crate::terminal::chrome::PANEL_ROOM;
        self.dash.folded =
            (crate::terminal::chrome::PANEL_ROOM..crate::dashboard::PANEL_ROOM).contains(&width);
        let crowded = self.on_terminal() && narrow;
        let side_panel = (to.has_side_panel()
            && !crowded
            && !self.on_detail()
            && !self.on_start()
            && !self.on_ready()
            && !(self.on_terminal() && self.no_sessions())
            && self.shell.side_panel != PanelMode::Hidden)
            .then(|| {
                let panel = div()
                    .flex_none()
                    .h_full()
                    .child(self.side_panel(to, narrow));
                self.part(Part::Panel, panel).into_any_element()
            });
        let column = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(t.glass.content(t.c.content))
            .children(banner)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    // Clipped, or a screen too wide for its room shows through a glass side panel.
                    .child(self.part(
                        Part::Page,
                        div().flex_1().min_w_0().overflow_hidden().child(main),
                    ))
                    .children(side_panel),
            );
        let mut root = div()
            .id("tako-app")
            .key_context(
                format!(
                    "TakoApp {}",
                    if self.embedded().is_some() {
                        // Over any screen, whose own keys must not run.
                        "terminal_insert"
                    } else if self.on_start() || self.on_ready() {
                        "start"
                    } else if self.on_detail() {
                        "task"
                    } else if self.term_typing() {
                        "terminal_insert"
                    } else {
                        to.key_context()
                    }
                )
                .as_str(),
            )
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .font(t.fonts.ui.clone())
            .text_size(px(t.sizes.ui))
            .when(!t.glass.on(), |d| d.bg(hsla(t.c.content)))
            .text_color(hsla(t.c.fg))
            .on_action(
                cx.listener(|app, _: &GoDashboard, _, cx| app.go_main(Destination::Dashboard, cx)),
            )
            .on_action(
                cx.listener(|app, _: &GoNeedsYou, _, cx| app.go_main(Destination::NeedsYou, cx)),
            )
            .on_action(cx.listener(|app, _: &GoTasks, _, cx| app.go_main(Destination::Tasks, cx)))
            .on_action(
                cx.listener(|app, _: &GoSessions, _, cx| app.go_main(Destination::Sessions, cx)),
            )
            .on_action(
                cx.listener(|app, _: &GoActivity, _, cx| app.go_main(Destination::Activity, cx)),
            )
            .on_action(cx.listener(|app, _: &GoUsage, _, cx| app.go_main(Destination::Usage, cx)))
            .on_action(cx.listener(|app, _: &GoInbox, _, cx| app.go_main(Destination::Inbox, cx)))
            .on_action(
                cx.listener(|app, _: &GoProjects, _, cx| app.go_main(Destination::Projects, cx)),
            )
            .on_action(cx.listener(|app, _: &GoAgents, _, cx| app.go_main(Destination::Agents, cx)))
            .on_action(
                cx.listener(|app, _: &GoSettings, _, cx| app.go_main(Destination::Settings, cx)),
            )
            .on_action(cx.listener(|app, _: &GoBack, _, cx| app.go_history(true, cx)))
            .on_action(cx.listener(|app, _: &GoForward, _, cx| app.go_history(false, cx)))
            .on_action(cx.listener(|app, _: &PickTheme, _, cx| app.open_themes(cx)))
            .on_action(cx.listener(|app, _: &CycleSidebar, _, cx| app.cycle_sidebar(cx)))
            .on_action(cx.listener(|app, _: &CycleSidePanel, _, cx| app.cycle_side_panel(cx)))
            .on_action(cx.listener(|app, _: &ToggleArchived, _, cx| app.toggle_archived(cx)))
            .on_action(cx.listener(|app, _: &ArchiveSelected, _, cx| app.archive_selected(cx)))
            .on_action(cx.listener(|app, _: &SwitchProject, _, cx| {
                if app.on_needs() && app.width < crate::needs::page::PHONE {
                    app.needs.menu = true;
                } else if app.shell.sidebar == PanelMode::Hidden {
                    app.shell.sidebar = PanelMode::Full;
                    app.save_shell();
                }
                app.palette = None;
                app.leader = None;
                app.switcher_open = true;
                cx.notify();
            }))
            .on_action(cx.listener(|app, _: &OpenPalette, _, cx| app.toggle_palette(cx)))
            .on_action(cx.listener(|app, _: &NewTask, _, cx| app.open_new_task(cx)))
            .on_action(cx.listener(|app, _: &RevealWorktree, _, cx| app.detail_reveal(cx)))
            .on_action(cx.listener(|app, _: &OpenInEditor, _, cx| app.detail_editor(cx)))
            .on_action(cx.listener(|app, _: &EditField, window, cx| {
                app.field_edit_open(window, cx);
            }))
            .on_action(cx.listener(|app, _: &OpenLeader, _, cx| app.open_leader(cx)))
            .on_action(cx.listener(|app, _: &StartDaemon, _, cx| {
                if let Some(control) = &app.control {
                    control.start();
                } else {
                    app.toast("takod isn't stopped".into(), cx);
                }
            }))
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrev, window, cx| window.focus_prev(cx))
            .on_action(cx.listener(|app, _: &Dismiss, _, cx| {
                if app.toast_error.take().is_some() {
                    cx.notify();
                } else if app.switcher_open {
                    app.switcher_open = false;
                    cx.notify();
                } else if app.needs_back(cx) || app.watch_back(cx) {
                    // One of them went back.
                } else if app.on_detail() {
                    app.close_detail(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &About, _, cx| {
                app.toast(format!("Tako {}", env!("CARGO_PKG_VERSION")), cx);
            }))
            .on_action(cx.listener(|app, a: &PageKey, _, cx| {
                app.page_run(a.command, a.arg, cx);
            }))
            .on_action(cx.listener(|app, _: &ListNext, _, cx| app.list_move(1, cx)))
            .on_action(cx.listener(|app, _: &ListPrev, _, cx| app.list_move(-1, cx)))
            .on_action(cx.listener(|app, _: &ListFirst, _, cx| app.list_move(FIRST, cx)))
            .on_action(cx.listener(|app, _: &ListLast, _, cx| app.list_move(LAST, cx)))
            .on_action(cx.listener(|app, _: &OpenTask, _, cx| {
                if app.on_needs() {
                    app.needs_open_task(cx);
                } else if app.on_tasks() {
                    app.tasks_open(cx);
                } else {
                    app.dashboard_open(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &ToggleActiveOnly, _, cx| {
                if app.on_tasks() {
                    app.tasks_toggle_active(cx);
                } else {
                    app.dashboard_toggle_active(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &ToggleBoardView, _, cx| app.tasks_toggle_view(cx)))
            .on_action(cx.listener(|app, _: &FilterList, _, cx| app.tasks_start_filter(cx)))
            .on_action(cx.listener(|app, _: &CycleSort, _, cx| app.tasks_cycle_sort(cx)))
            .on_action(cx.listener(|app, _: &ColumnPrev, _, cx| app.tasks_column(-1, cx)))
            .on_action(cx.listener(|app, _: &ColumnNext, _, cx| app.tasks_column(1, cx)))
            .on_action(cx.listener(|app, _: &QueueUp, _, cx| app.tasks_queue_step(true, cx)))
            .on_action(cx.listener(|app, _: &QueueDown, _, cx| app.tasks_queue_step(false, cx)))
            .on_action(cx.listener(|app, _: &PriorityUp, _, cx| app.tasks_priority(true, cx)))
            .on_action(cx.listener(|app, _: &PriorityDown, _, cx| app.tasks_priority(false, cx)))
            .on_action(cx.listener(|app, _: &AttachAgents, _, cx| app.attach_key(cx)))
            .on_action(cx.listener(|app, _: &OpenShell, _, cx| app.terminal_key_task(cx)))
            .on_action(cx.listener(|app, _: &Approve, _, cx| app.decide_key(Act::Approve, cx)))
            .on_action(
                cx.listener(|app, _: &RequestChanges, _, cx| app.decide_key(Act::Changes, cx)),
            )
            .on_action(cx.listener(|app, _: &Deny, _, cx| app.decide_key(Act::Reject, cx)))
            .on_action(cx.listener(|app, _: &PickOption1, _, cx| {
                if app.on_needs() {
                    app.needs_pick(1, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &PickOption2, _, cx| {
                if app.on_needs() {
                    app.needs_pick(2, cx);
                }
            }))
            .on_action(cx.listener(|app, _: &WriteNote, _, cx| {
                if app.on_needs() {
                    app.needs_start_note(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &TerminalInsert, _, cx| {
                if app.on_terminal() {
                    app.term_insert(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &TerminalLeave, _, cx| {
                if app.on_terminal() {
                    app.term_leave(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &SessionWatch, _, cx| app.watch_key(cx)))
            .on_action(cx.listener(|app, _: &PaneReadOnly, _, cx| {
                if app.on_terminal() {
                    app.term_toggle_watch(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &PaneDetach, _, cx| {
                if app.on_terminal() {
                    app.close_terminal(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &TerminalSearch, _, cx| {
                if app.on_terminal() {
                    app.term_search(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &TerminalCopy, _, cx| {
                if app.on_terminal() {
                    app.term_copy(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &TerminalPaste, _, cx| {
                if app.on_terminal() {
                    app.term_paste(cx);
                }
            }))
            .on_action(cx.listener(|app, _: &OpenApproval, _, cx| {
                app.needs_open_from_detail(cx);
            }))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &CloseWindow, window, _| window.remove_window());
        // Before the click reaches what is under it, which may select another.
        root = root.capture_any_mouse_down(cx.listener(|app, _, _, cx| {
            if app.picked.take().is_some() | app.parts.on.take().is_some() {
                cx.notify();
            }
        }));
        root = self.session_actions(root, cx);
        root = self.watch_actions(root, cx);
        root = self.workflow_actions(root, cx);
        let over = self.sidebar_over();
        let body = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_row()
            .when(!over && self.sidebar_mode() != PanelMode::Hidden, |d| {
                d.child(self.sidebar(cx))
            })
            .child(column)
            .when(over, |d| {
                d.relative().child(
                    div()
                        .id("sidebar-over")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .bg(gpui::black().opacity(0.45))
                        .on_click(cx.listener(|app, _, _, cx| app.needs_menu(false, cx)))
                        .child(
                            div()
                                .id("sidebar-over-side")
                                .h_full()
                                .w(px(self.sidebar_width()))
                                .occlude()
                                .bg(hsla(t.c.content))
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .child(self.sidebar(cx)),
                        ),
                )
            });
        root = root
            .child(body)
            .child(self.status_bar(cx))
            .children(chrome::resize_edges(window));
        if let Some(panel) = self.new_task_view(cx) {
            root = root.child(panel);
        }
        if self.switcher_open {
            root = root.child(self.switcher(cx));
        }
        if let Some(panel) = self.leader_panel(window.viewport_size(), cx) {
            root = root.child(panel);
        }
        if let Some(palette) = self.palette_view(cx) {
            root = root.child(palette);
        }
        if self.on_inbox()
            && let Some(sheet) = self.edit_view(cx)
        {
            root = root.child(sheet);
        }
        if let Some(sheet) = self.avatar_view(window) {
            root = root.child(sheet);
        }
        if let Some(picker) = self.agent_picker_view(window, cx) {
            root = root.child(picker);
        }
        if self.on_usage()
            && let Some(sheet) = self.usage_prices_view(cx)
        {
            root = root.child(sheet);
        }
        if let Some(sheet) = self.field_edit_view(window, cx) {
            root = root.child(sheet);
        }
        if let Some(confirm) = self.confirm_view(cx) {
            root = root.child(confirm);
        }
        let notes = [
            self.toast_error.clone().map(|text| {
                div()
                    .id("toast-error")
                    .cursor_pointer()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.toast_error = None;
                        cx.notify();
                    }))
                    .child(Toast::new(&t, ToastKind::Error, text))
                    .into_any_element()
            }),
            self.toast
                .clone()
                .map(|text| Toast::new(&t, ToastKind::Info, text).into_any_element()),
        ];
        if notes.iter().any(Option::is_some) {
            root = root.child(
                div()
                    .absolute()
                    // Over the terminals the notes sit above the pane's row of keys, which
                    // they covered.
                    .bottom(px(if self.on_terminal() { 80.0 } else { 44.0 }))
                    .left_0()
                    .right_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(8.0))
                    .children(notes.into_iter().flatten()),
            );
        }
        root.child(crate::selection::tracker(cx.entity()))
    }

    /// How much of the window's width the sidebar and the side panel take.
    pub(crate) fn sides_width(&self) -> f32 {
        self.sidebar_width() + side_panel_width(self.shell.side_panel)
    }

    fn side_panel(&self, to: Destination, narrow: bool) -> impl IntoElement {
        let t = &self.theme;
        // The Dashboard needs more room beside its panel than the other screens do.
        let folded = to == Destination::Dashboard && self.dash.folded && !self.dash.panel_open;
        let mode = panel_mode(self.shell.side_panel, narrow || folded);
        let full = mode == PanelMode::Full;
        div()
            .id("side-panel")
            .w(px(side_panel_width(mode)))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(if full { 16.0 } else { 10.0 }))
            .items_center()
            .bg(t.glass.pane(t.c.win))
            .border_l_1()
            .border_color(hsla(t.c.line))
            .when(to == Destination::Dashboard, |d| {
                d.when(full, |d| d.items_start().w(px(300.0)))
                    .child(self.dashboard_panel(full))
            })
            .when(full && to != Destination::Dashboard, |d| {
                d.items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(hsla(t.c.fg2))
                            .child(if self.pane_reading() {
                                "Watched session"
                            } else {
                                to.side_panel_title()
                            }),
                    )
                    .child(self.sessions_panel())
            })
            .when(!full && to != Destination::Dashboard, |d| {
                d.child(Icon::new(to.icon(), t.c.fg2))
            })
    }

    fn switcher(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.theme;
        let current = self.current_project().map(|p| p.id.clone());
        let items: Vec<MenuItem> = if self.store.projects.is_empty() {
            vec![MenuItem::action("Open a project folder…")]
        } else {
            self.store
                .projects
                .iter()
                .map(|p| {
                    let label: SharedString = p.name.clone().into();
                    if current.as_deref() == Some(p.id.as_str()) {
                        MenuItem::with_shortcut(label, "✓")
                    } else {
                        MenuItem::with_shortcut(label, p.key.clone())
                    }
                })
                .collect()
        };
        let menu = Menu::new(t, items).on_pick({
            let this = cx.entity().downgrade();
            move |i, _, cx| {
                let _gone = this.update(cx, |app, cx| app.pick_project(i, cx));
            }
        });
        div()
            .id("switcher-scrim")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    app.switcher_open = false;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .id("switcher")
                    .absolute()
                    .top(px(98.0))
                    .left(px(10.0))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(menu),
            )
    }
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::{TestAppContext, VisualTestContext};
    use tako_proto::setup::Counts;

    use super::state::ShellState;
    use super::*;
    use crate::keys::bindings::platform_keys;
    use crate::store::Update;

    fn destination_key(d: Destination) -> String {
        platform_keys(match d {
            Destination::Dashboard => "cmd-1",
            Destination::NeedsYou => "cmd-2",
            Destination::Tasks => "cmd-3",
            Destination::Inbox => "",
            Destination::Sessions => "cmd-4",
            Destination::Activity => "cmd-5",
            Destination::Usage => "cmd-6",
            Destination::Projects => "cmd-7",
            Destination::Agents => "cmd-8",
            Destination::Settings => "cmd-,",
        })
    }

    fn counts(waiting: u64) -> Counts {
        Counts {
            projects: 1,
            agents: 1,
            tasks: [("backlog".to_owned(), 1)].into_iter().collect(),
            live_sessions: 0,
            pending_approvals: waiting,
            seq: 1,
        }
    }

    fn open(
        cx: &mut TestAppContext,
        file: Option<PathBuf>,
    ) -> (
        gpui::Entity<TakoApp>,
        &mut VisualTestContext,
        futures::channel::mpsc::UnboundedSender<Update>,
    ) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.shell_file = file;
            app
        });
        (view, cx, tx)
    }

    /// Every destination opens by its key, and by the sidebar's action.
    #[gpui::test]
    fn every_destination_opens_by_key(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx, None);
        for d in Destination::ALL.iter().rev() {
            if *d == Destination::Inbox {
                view.update(cx, |app, cx| app.go(Destination::Inbox, cx));
                view.read_with(cx, |app, _| assert_eq!(app.shell.destination, *d));
                continue;
            }
            cx.simulate_keystrokes(&destination_key(*d));
            view.read_with(cx, |app, _| assert_eq!(app.shell.destination, *d, "{d:?}"));
        }
        view.update(cx, |app, cx| app.go(Destination::Agents, cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.destination, Destination::Agents);
        });
    }

    /// The menu opens a screen itself, not the task detail left open on it.
    #[gpui::test]
    fn the_menu_opens_main_screens(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(20, cx);
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| assert!(app.on_detail()));
        // Its own menu item closes it, and so does leaving and coming back.
        cx.simulate_keystrokes(&destination_key(Destination::Tasks));
        view.read_with(cx, |app, _| assert!(app.on_tasks() && !app.on_detail()));
        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes(&destination_key(Destination::Dashboard));
        cx.simulate_keystrokes(&destination_key(Destination::Tasks));
        view.read_with(cx, |app, _| assert!(app.on_tasks() && !app.on_detail()));
    }

    /// The connection hears when the screens that read the dashboard's summary go and come.
    #[gpui::test]
    fn the_summary_is_asked_for_only_where_it_shows(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(1, cx);
        for (to, off) in [
            (Destination::Sessions, true),
            (Destination::Tasks, true),
            (Destination::NeedsYou, false),
            (Destination::Projects, false),
            (Destination::Settings, true),
            (Destination::Dashboard, false),
        ] {
            view.update(cx, |app, cx| app.go(to, cx));
            view.read_with(cx, |app, _| assert_eq!(app.summary_off, off, "{to:?}"));
        }
    }

    /// A narrow window shows an open side panel as its icons; a hidden one stays hidden.
    #[test]
    fn a_narrow_window_shows_the_panel_as_icons() {
        assert_eq!(panel_mode(PanelMode::Full, true), PanelMode::Icons);
        assert_eq!(panel_mode(PanelMode::Full, false), PanelMode::Full);
        assert_eq!(panel_mode(PanelMode::Hidden, true), PanelMode::Hidden);
        assert_eq!(panel_mode(PanelMode::Icons, false), PanelMode::Icons);
    }

    /// What went wrong stays to be read: a later note shows with it, time doesn't clear it,
    /// and Escape does.
    #[gpui::test]
    fn an_error_stays_until_it_is_dismissed(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx, None);
        view.update(cx, |app, cx| {
            app.task_changed(Err("SHOP-1 is archived".into()), cx);
            app.copy_text("x".into(), cx);
        });
        cx.executor().advance_clock(TOAST_FOR * 2);
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert_eq!(app.toast, None, "the note cleared itself");
            assert_eq!(
                app.toast_error.as_deref(),
                Some("Not changed: SHOP-1 is archived")
            );
        });
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |app, _| assert_eq!(app.toast_error, None));
    }

    /// A sidebar row gives the keys back once it has opened its screen: Enter then opens the
    /// screen's selection, not the row again.
    #[gpui::test]
    fn a_sidebar_row_gives_the_keys_back(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(20, cx);
        let row = super::nav::SECTIONS
            .iter()
            .flat_map(|s| s.items.iter())
            .position(|d| *d == Destination::Tasks)
            .unwrap();
        view.update_in(cx, |app, window, cx| {
            app.go(Destination::Dashboard, cx);
            window.focus(&app.nav_focus[row], cx);
        });
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| assert!(app.on_tasks() && !app.on_detail()));
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| {
            assert!(app.on_detail(), "Enter opens the task")
        });
    }

    /// A press on a window button never asks the window to move or zoom, which makes a tiling
    /// compositor such as Hyprland re-tile and flicker. A press on the bare sidebar top moves the
    /// window only once dragged; a double click zooms. A hidden sidebar
    /// takes the window buttons with it.
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    #[gpui::test]
    fn window_buttons_never_move_or_zoom_the_window(cx: &mut TestAppContext) {
        use gpui::{Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, point, px};

        use super::chrome::{GESTURES, Gesture};
        let none = Modifiers::none();
        let (view, cx, _tx) = open(cx, None);
        assert!(cx.debug_bounds("titlebar").is_none(), "no title bar");
        GESTURES.take();

        // A press, a drag off the button and a double press: none reach the drag area. (The
        // button's own click isn't sent: the test window can't minimise.)
        let p = cx.debug_bounds("tl-min").expect("minimise button").center();
        cx.simulate_mouse_down(p, MouseButton::Left, none);
        cx.simulate_mouse_move(point(p.x, p.y + px(20.0)), MouseButton::Left, none);
        cx.simulate_mouse_up(point(p.x, p.y + px(20.0)), MouseButton::Left, none);
        cx.simulate_event(MouseDownEvent {
            position: p,
            modifiers: none,
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_mouse_up(point(p.x, p.y + px(20.0)), MouseButton::Left, none);
        assert_eq!(
            GESTURES.take(),
            Vec::<Gesture>::new(),
            "buttons keep their presses"
        );

        let bar = cx.debug_bounds("sidebar-top").expect("sidebar top");
        let lights = cx.debug_bounds("tl-zoom").expect("zoom button");
        let blank = point(lights.right() + px(24.0), bar.center().y);
        cx.simulate_click(blank, none);
        assert_eq!(
            GESTURES.take(),
            Vec::<Gesture>::new(),
            "a click doesn't move"
        );
        cx.simulate_mouse_down(blank, MouseButton::Left, none);
        cx.simulate_mouse_move(point(blank.x + px(8.0), blank.y), MouseButton::Left, none);
        cx.simulate_mouse_up(point(blank.x + px(8.0), blank.y), MouseButton::Left, none);
        assert_eq!(GESTURES.take(), [Gesture::Move]);
        cx.simulate_event(MouseDownEvent {
            position: blank,
            modifiers: none,
            button: MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: blank,
            modifiers: none,
            button: MouseButton::Left,
            click_count: 2,
        });
        assert_eq!(GESTURES.take(), [Gesture::Zoom]);

        // A hidden sidebar takes the window buttons with it: nothing is left at the top.
        view.update(cx, |app, cx| {
            app.shell.sidebar = PanelMode::Hidden;
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("sidebar-top").is_none());
        assert!(cx.debug_bounds("tl-zoom").is_none(), "no window buttons");
    }

    /// ⌘B cycles full, icons, hidden; ⌥⌘B cycles the side panel only where there is one.
    #[gpui::test]
    fn the_sidebar_and_side_panel_keys_cycle(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx, None);
        let mut seen = Vec::new();
        for _ in 0..3 {
            cx.simulate_keystrokes(&platform_keys("cmd-b"));
            seen.push(view.read_with(cx, |app, _| app.shell.sidebar));
        }
        assert_eq!(seen, [PanelMode::Icons, PanelMode::Hidden, PanelMode::Full]);
        view.read_with(cx, |app, _| {
            assert_eq!(app.toast.as_deref(), Some("Sidebar: Full"));
        });

        cx.simulate_keystrokes(&platform_keys("alt-cmd-b"));
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.side_panel, PanelMode::Icons);
        });
        cx.simulate_keystrokes(&destination_key(Destination::Tasks));
        cx.simulate_keystrokes(&platform_keys("alt-cmd-b"));
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.side_panel, PanelMode::Icons, "unchanged");
            assert_eq!(app.toast.as_deref(), Some("This screen has no side panel"));
        });
        cx.executor().advance_clock(TOAST_FOR * 2);
        cx.run_until_parked();
        view.read_with(cx, |app, _| assert_eq!(app.toast, None));
    }

    /// The Needs you count follows takod's counts.
    #[gpui::test]
    fn the_needs_you_count_is_live(cx: &mut TestAppContext) {
        let (view, cx, tx) = open(cx, None);
        view.read_with(cx, |app, _| assert_eq!(app.needs_you(), 0));
        for n in [3, 1] {
            tx.unbounded_send(Update::Connected {
                daemon_version: "0.1.0".into(),
                counts: counts(n),
            })
            .unwrap();
            cx.run_until_parked();
            view.read_with(cx, |app, _| assert_eq!(app.needs_you(), n));
        }
    }

    /// The project switcher picks a project; the state is saved and read back.
    #[gpui::test]
    fn the_switcher_picks_a_project_and_the_state_is_saved(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app").join("shell.json");
        let (view, cx, tx) = open(cx, Some(path.clone()));
        let project = |id: &str, name: &str| ProjectInfo {
            id: id.into(),
            name: name.into(),
            key: name[..3].to_uppercase(),
            workspaces: 1,
            ..ProjectInfo::default()
        };
        tx.unbounded_send(Update::Projects(vec![
            project("p1", "Shop"),
            project("p2", "Blog"),
        ]))
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert_eq!(app.current_project().map(|p| p.name.as_str()), Some("Shop"));
        });

        cx.dispatch_action(super::actions::SwitchProject);
        view.read_with(cx, |app, _| assert!(app.switcher_open));
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |app, _| assert!(!app.switcher_open));

        view.update(cx, |app, cx| app.pick_project(1, cx));
        cx.simulate_keystrokes(&platform_keys("cmd-b"));
        cx.simulate_keystrokes(&destination_key(Destination::Usage));
        view.read_with(cx, |app, _| {
            assert_eq!(app.current_project().map(|p| p.name.as_str()), Some("Blog"));
        });
        let saved = ShellState::load(&path);
        assert_eq!(saved.destination, Destination::Usage);
        assert_eq!(saved.sidebar, PanelMode::Icons);
        assert_eq!(saved.project.as_deref(), Some("p2"));
    }
}
