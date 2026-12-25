//! Opening a project folder: what the app shows while there is no project (the first run), and
//! from Projects, the project switcher and the palette later on. o asks the system for the
//! folder, p takes a typed path; either goes to takod's `project.open`, which sets the rest up.
//!
//! A folder that wasn't a project yet then shows what was picked for it, with the box for its
//! first task ([`Ready`]). That page stands in for the Dashboard until a task is started there
//! or Esc.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    StatefulInteractiveElement as _, Styled as _, Task, div, px,
};
use tako_proto::setup::ProjectOpened;

use self::model::{Change, Row};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::connection::Request;
use crate::new_task::model::{Field, NewTaskForm};
use crate::new_task::{Editing, text_box_at};
use crate::projects::Picked;
use crate::projects::model::{Field as ProjectField, clean_path};
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::store::{Link, ProjectInfo};
use crate::textedit::Caret;

/// How often takod is asked again for the agent CLIs while none is there.
const LOOK_AGAIN: Duration = Duration::from_secs(4);
/// Windows lower than this give the page's top less room.
const LOW: f32 = 760.0;

/// The path being typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PathField {
    /// As typed.
    pub(crate) text: String,
    /// Its caret.
    pub(crate) caret: Caret,
}

impl crate::keys::TextForm for PathField {
    fn type_text(&mut self, text: &str) {
        self.caret.insert(&mut self.text, text, None);
    }

    fn field_text(&self) -> Option<String> {
        let text = self.caret.selected(&self.text).unwrap_or(&self.text);
        Some(text.to_owned())
    }

    fn clear_field(&mut self) {
        self.caret.cut(&mut self.text);
    }
}

/// The page of a project just opened.
#[derive(Debug)]
pub(crate) struct Ready {
    /// takod's answer.
    pub(crate) opened: Box<ProjectOpened>,
    /// The box for its first task.
    pub(crate) form: NewTaskForm,
    /// The row with the keys; the box has them when none has.
    pub(crate) row: Option<usize>,
}

/// Opening a folder, and what came of it.
#[derive(Debug, Default)]
pub(crate) struct StartState {
    /// You asked for it, though there are projects.
    asked: bool,
    /// The path, while you type one.
    pub(crate) path: Option<PathField>,
    /// takod is looking at the folder.
    opening: bool,
    /// Why the last folder couldn't be opened.
    pub(crate) error: Option<String>,
    /// There is no folder picker here, so the path is typed.
    no_picker: bool,
    /// The project it became.
    ready: Option<Ready>,
    /// Asks takod again for the agent CLIs.
    look: Option<Task<()>>,
}

impl StartState {
    /// You went to another screen: opening a folder is over, a new project's page stays.
    pub(crate) fn left(&mut self) {
        self.asked = false;
        self.path = None;
        self.error = None;
    }
}

impl TakoApp {
    /// takod has answered and there is no project.
    pub(crate) fn no_projects(&self) -> bool {
        self.store.projects.is_empty()
            && self.store.counts.as_ref().is_some_and(|c| c.projects == 0)
    }

    /// Whether opening a folder is what shows.
    pub(crate) fn on_start(&self) -> bool {
        self.start.asked
            || (self.no_projects()
                && self.start.ready.is_none()
                && self.shell.destination == Destination::Dashboard
                && !self.on_detail())
    }

    /// The page of a project just opened, while it shows.
    pub(crate) fn ready(&self) -> Option<&Ready> {
        self.start.ready.as_ref().filter(|_| {
            !self.start.asked
                && self.shell.destination == Destination::Dashboard
                && !self.on_detail()
        })
    }

    /// Whether that page shows.
    pub(crate) fn on_ready(&self) -> bool {
        self.ready().is_some()
    }

    /// Its box.
    pub(crate) fn ready_form(&self) -> Option<&NewTaskForm> {
        self.ready().map(|r| &r.form)
    }

    /// Its box, to change.
    pub(crate) fn ready_form_mut(&mut self) -> Option<&mut NewTaskForm> {
        if !self.on_ready() {
            return None;
        }
        self.start.ready.as_mut().map(|r| &mut r.form)
    }

    /// Shows how to open a folder, and asks the system for one.
    pub(crate) fn open_start(&mut self, cx: &mut Context<Self>) {
        self.palette = None;
        self.leader = None;
        self.switcher_open = false;
        if self.no_projects() {
            self.go_main(Destination::Dashboard, cx);
        } else {
            self.start.left();
            self.start.asked = true;
        }
        self.start_pick(cx);
        cx.notify();
    }

    /// The button that leads there, for a screen with nothing to show.
    pub(crate) fn open_folder_button(&self, id: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(&self.theme, id, "Open a project folder")
            .kind(ButtonKind::Primary)
            .icon(path::FOLDER_OPEN)
            .shortcut(self.keys_of("project.open"))
            .on_click(cx.listener(|app, _, _, cx| app.open_start(cx)))
    }

    /// The way on from a screen with nothing to show: New task, or a folder first when there is
    /// no project.
    pub(crate) fn first_step(&self, cx: &mut Context<Self>) -> Button {
        if self.no_projects() {
            return self.open_folder_button("empty-open", cx);
        }
        Button::new(&self.theme, "empty-new-task", "New task")
            .kind(ButtonKind::Primary)
            .icon(path::PLUS)
            .shortcut(self.keys_of("task.new"))
            .on_click(cx.listener(|app, _, _, cx| app.open_new_task(cx)))
    }

    /// Runs a `start.` command.
    pub(crate) fn start_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        match verb {
            "pick" => self.start_pick(cx),
            "path" => self.start_type(cx),
            _ => return false,
        }
        true
    }

    /// Asks the system for the folder; where it can't, the path is typed.
    fn start_pick(&mut self, cx: &mut Context<Self>) {
        if self.start.opening {
            return;
        }
        self.pick_path(false, "Open", cx, |app, picked, cx| match picked {
            Picked::Path(path) => app.start_open(&path, cx),
            Picked::Nothing => {}
            Picked::NoPicker => {
                if app.on_start() {
                    app.start_type(cx);
                    app.start.no_picker = true;
                }
            }
        });
    }

    /// Opens the path field.
    fn start_type(&mut self, cx: &mut Context<Self>) {
        self.start.path.get_or_insert_default();
        self.start.error = None;
        cx.notify();
    }

    /// Has takod open the folder at `typed`.
    fn start_open(&mut self, typed: &str, cx: &mut Context<Self>) {
        let path = clean_path(typed);
        if path.is_empty() {
            self.start.error = Some("Type the folder’s path, like ~/code/shop-api.".into());
        } else {
            let sent = matches!(self.store.link, Link::Live { .. })
                && self
                    .control
                    .as_ref()
                    .is_some_and(|c| c.send(Request::OpenProject(path)));
            self.start.opening = sent;
            self.start.error =
                (!sent).then(|| "takod isn’t connected. Try again once it is.".to_owned());
        }
        cx.notify();
    }

    /// takod's answer: the project's page, the project itself when it was there already, or why
    /// the folder can't be opened.
    pub(crate) fn project_opened(
        &mut self,
        result: Result<Box<ProjectOpened>, String>,
        cx: &mut Context<Self>,
    ) {
        self.start.opening = false;
        let opened = match result {
            Ok(opened) => opened,
            Err(message) => {
                self.start.error = Some(message);
                cx.notify();
                return;
            }
        };
        self.shell.project = Some(opened.project_id.clone());
        self.shell.task_project = None;
        self.projects_ui.selected = Some(opened.project_id.clone());
        self.start = StartState::default();
        self.go_main(Destination::Dashboard, cx);
        self.save_shell();
        if opened.existing {
            self.toast(format!("{} was a project already", opened.name), cx);
        } else {
            let project = ProjectInfo {
                id: opened.project_id.clone(),
                name: opened.name.clone(),
                key: opened.key_prefix.clone(),
                workspaces: 1,
                ..ProjectInfo::default()
            };
            self.start.ready = Some(Ready {
                form: NewTaskForm::new(vec![project], None),
                opened,
                row: None,
            });
        }
        cx.notify();
    }

    /// Before a frame: the new project's page follows the project, and while no agent CLI is
    /// there takod is asked again every few seconds.
    pub(crate) fn start_sync(&mut self, cx: &mut Context<Self>) {
        if let Some(ready) = &mut self.start.ready {
            let id = &ready.opened.project_id;
            if let Some(p) = self.store.projects.iter().find(|p| p.id == *id)
                && ready.form.projects.first() != Some(p)
            {
                ready.form.projects = vec![p.clone()];
            }
        }
        let shows = self.on_start() || self.on_ready();
        let none = self
            .store
            .setup
            .as_deref()
            .is_some_and(|s| model::clis(s).iter().all(|c| !c.found));
        if !(shows && none) {
            self.start.look = None;
        } else if self.start.look.is_none() {
            self.start.look = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LOOK_AGAIN).await;
                    let asked = this.update(cx, |app, _| {
                        if let Some(control) = &app.control {
                            control.send(Request::ReadSetup);
                        }
                    });
                    if asked.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    /// A key while opening a folder shows, before the screen's own; true when it was used.
    pub(crate) fn start_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let k = ks.key.as_str();
        let command = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        let opening = self.start.opening;
        let Some(field) = self.start.path.as_mut() else {
            if k == "escape" && self.start.asked {
                self.start.left();
                cx.notify();
                return true;
            }
            return false;
        };
        match k {
            "enter" => {
                let typed = field.text.clone();
                if !opening {
                    self.start_open(&typed, cx);
                }
            }
            "escape" => {
                self.start.path = None;
                self.start.error = None;
            }
            "o" if command => self.start_pick(cx),
            _ if opening => {}
            _ if crate::keys::form_clipboard(field, ks, cx) => self.start.error = None,
            _ if field.caret.key(&mut field.text, ks, false).is_some() => {}
            _ => {
                let Some(c) = crate::keys::typed(ks) else {
                    // Other shortcuts go on to their bindings.
                    return !(m.platform || m.control || m.alt);
                };
                crate::keys::TextForm::type_text(field, c);
                self.start.error = None;
            }
        }
        cx.notify();
        true
    }

    /// A key on the new project's page: its box has them, then the rows of what was picked.
    pub(crate) fn ready_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let back = ks.modifiers.shift;
        let last = self.ready_rows().len().saturating_sub(1);
        let Some(ready) = self.start.ready.as_mut() else {
            return false;
        };
        let k = ks.key.as_str();
        let Some(row) = ready.row else {
            // Past the box's last chip, or back from its text, are the rows.
            let edge = if back { Field::Goal } else { Field::Profile };
            if k == "tab" && ready.form.focus == edge {
                ready.form.focus = Field::Goal;
                ready.row = Some(if back { last } else { 0 });
                cx.notify();
                return true;
            }
            return self.new_task_key(ks, cx);
        };
        if crate::keys::typed(ks).is_none() && (ks.modifiers.control || ks.modifiers.platform) {
            return false;
        }
        ready.row = match k {
            "up" | "k" => Some(row.saturating_sub(1)),
            "down" | "j" => Some((row + 1).min(last)),
            "tab" if back => row.checked_sub(1),
            "tab" => (row < last).then_some(row + 1),
            "enter" | "space" => {
                self.ready_change(row, cx);
                return true;
            }
            "escape" => None,
            _ => return true,
        };
        cx.notify();
        true
    }

    /// What Tako picked for the project just opened.
    fn ready_rows(&self) -> Vec<Row> {
        self.start
            .ready
            .as_ref()
            .map(|r| model::rows(self.store.setup.as_deref(), &r.opened))
            .unwrap_or_default()
    }

    /// Goes where row `i` is changed. The page is still there when you come back.
    fn ready_change(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(change) = self.ready_rows().get(i).map(|r| r.change) else {
            return;
        };
        let Some(id) = self.ready().map(|r| r.opened.project_id.clone()) else {
            return;
        };
        match change {
            Change::Name => self.projects_change(&id, ProjectField::Name, cx),
            Change::Branch => self.projects_change(&id, ProjectField::Branch, cx),
            Change::Check => self.projects_change(&id, ProjectField::Verify, cx),
            Change::Agents => self.go_main(Destination::Agents, cx),
            Change::Clis => {
                self.open_section("clis", cx);
            }
            Change::Autonomy => {
                self.settings_ui.for_project = true;
                self.open_section("automation", cx);
            }
        }
        cx.notify();
    }

    /// Opening a folder.
    pub(crate) fn start_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let first = self.no_projects();
        let mark = div()
            .size(px(64.0))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(18.0))
            .bg(hsla(c.accent))
            .child(Icon::new(path::TAKO, crate::theme::ink_on(c.accent)).size(38.0));
        let buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .justify_center()
            .gap(px(10.0))
            .mt(px(10.0))
            .child(
                Button::new(
                    t,
                    "start-pick",
                    if self.start.opening {
                        "Opening…"
                    } else {
                        "Open folder"
                    },
                )
                .kind(ButtonKind::Primary)
                .icon(path::FOLDER_OPEN)
                .disabled(self.start.opening)
                .shortcut(self.keys_of("start.pick@start"))
                .on_click(cx.listener(|app, _, _, cx| app.start_pick(cx))),
            )
            .child(
                Button::new(t, "start-path", "Type a path")
                    .kind(ButtonKind::Secondary)
                    .disabled(self.start.opening)
                    .shortcut(self.keys_of("start.path@start"))
                    .on_click(cx.listener(|app, _, _, cx| app.start_type(cx))),
            )
            .when(self.start.asked, |d| {
                d.child(
                    Button::new(t, "start-cancel", "Cancel")
                        .shortcut("esc")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.start.left();
                            cx.notify();
                        })),
                )
            });
        let field = self.start.path.as_ref().map(|field| {
            let edit = Editing::of(
                field.caret,
                Some(cx.entity().downgrade()),
                |app, at, extend| {
                    if let Some(f) = app.start.path.as_mut() {
                        f.caret.place(&f.text, at, extend);
                    }
                },
            );
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .w_full()
                .max_w(px(520.0))
                .mt(px(10.0))
                .text_left()
                .child(
                    div()
                        .id("start-field")
                        .debug_selector(|| "start-field".to_owned())
                        .role(gpui::Role::TextInput)
                        .aria_label("The folder’s path")
                        .flex_1()
                        .min_w_0()
                        .font(t.fonts.mono.clone())
                        .text_size(px(12.5))
                        .child(text_box_at(
                            t,
                            &field.text,
                            "~/code/shop-api",
                            true,
                            false,
                            Some(edit),
                        )),
                )
                .child(
                    Button::new(
                        t,
                        "start-open",
                        if self.start.opening {
                            "Opening…"
                        } else {
                            "Open"
                        },
                    )
                    .kind(ButtonKind::Primary)
                    .disabled(self.start.opening)
                    .shortcut("⏎")
                    .on_click(cx.listener(|app, _, _, cx| {
                        let typed = app.start.path.as_ref().map(|f| f.text.clone());
                        app.start_open(&typed.unwrap_or_default(), cx);
                    })),
                )
                .child(
                    Button::new(t, "start-back", "Back")
                        .shortcut("esc")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.start.path = None;
                            app.start.error = None;
                            cx.notify();
                        })),
                )
        });
        let typing = field.is_some();
        let note = match &self.start.error {
            Some(e) => Some((e.clone(), t.readable(c.red))),
            None => (typing && self.start.no_picker).then(|| {
                let why = "There is no folder picker here. Type or paste the path.";
                (why.to_owned(), c.fg2)
            }),
        };
        let note = note.map(|(text, tone)| {
            div()
                .id("start-error")
                .debug_selector(|| "start-error".to_owned())
                .max_w(px(520.0))
                .text_size(px(12.5))
                .text_color(hsla(tone))
                .child(text)
        });
        let body = div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .gap(px(14.0))
            .p(px(40.0))
            .text_center()
            .child(mark)
            .child(
                div()
                    .mt(px(8.0))
                    .text_size(px(26.0))
                    .line_height(px(32.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child("Open a project folder"),
            )
            .child(
                div()
                    .max_w(px(440.0))
                    .text_size(px(14.0))
                    .line_height(px(21.0))
                    .text_color(hsla(c.fg2))
                    .child(
                        "Tako reads the repo, finds your tests and your agent CLI, and sets the \
                         rest up. Nothing starts until you type a task.",
                    ),
            )
            .when(!typing, |d| d.child(buttons))
            .children(field)
            .children(note)
            .children(self.start_clis());
        div()
            .size_full()
            .flex()
            .flex_col()
            // Without the sidebar nothing else has the window's buttons, or a place to drag it.
            .when(first, |d| {
                d.child(
                    crate::shell::chrome::drag(div().id("start-top"))
                        .h(px(crate::shell::sidebar::TOP))
                        .flex_none()
                        .flex()
                        .flex_row()
                        .items_center()
                        .px(px(18.0))
                        .children(crate::shell::chrome::traffic_lights("start-lights")),
                )
            })
            .child(
                div()
                    .id("start")
                    .debug_selector(|| "start".to_owned())
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            // The strip above, taken off again so the middle is the window's.
                            .when(first, |d| d.pb(px(crate::shell::sidebar::TOP)))
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    /// The agent CLIs on this computer, or what Tako looks for when there is none.
    fn start_clis(&self) -> Option<AnyElement> {
        let t = &self.theme;
        let c = &t.c;
        let all = model::clis(self.store.setup.as_deref()?);
        let (found, missing): (Vec<_>, Vec<_>) = all.iter().partition(|x| x.found);
        let names: Vec<&str> = missing.iter().map(|x| x.name.as_str()).collect();
        let row = div()
            .debug_selector(|| "start-clis".to_owned())
            .mt(px(20.0))
            .text_size(px(12.5));
        if found.is_empty() {
            return Some(
                row.max_w(px(480.0))
                    .px(px(16.0))
                    .py(px(12.0))
                    .rounded(px(t.radii.window))
                    .bg(hsla(c.raised))
                    .border_1()
                    .border_color(hsla(c.line))
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(t.readable(c.orange)))
                            .child("No agent CLI on this computer yet"),
                    )
                    .child(div().text_color(hsla(c.fg2)).child(format!(
                        "Tako looks for {}. Install one and sign in to it: it shows up here by \
                         itself. You can open your folder meanwhile.",
                        model::either(&names, "and")
                    )))
                    .into_any_element(),
            );
        }
        let mut row = row
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap_x(px(22.0))
            .gap_y(px(8.0))
            .child(div().text_color(hsla(c.fg3)).child("On this computer"));
        for x in found {
            row = row.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(Icon::new(path::CHECK, c.green).size(14.0))
                    .child(div().text_color(hsla(c.fg)).child(x.name.clone())),
            );
        }
        Some(
            row.when(!names.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(hsla(c.fg3))
                        .child(format!("{} not found", model::either(&names, "and"))),
                )
            })
            .into_any_element(),
        )
    }

    /// The page of a project just opened: the box for its first task, and what Tako picked.
    pub(crate) fn ready_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(ready) = self.ready() else {
            return div().into_any_element();
        };
        let t = &self.theme;
        let c = &t.c;
        let rows = self.ready_rows();
        let name = rows.first().map_or("", |r| r.value.as_str());
        let head = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(24.0))
                    .line_height(px(31.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(format!("{name} is ready")),
            )
            .child(
                div()
                    .text_color(hsla(c.fg2))
                    .child("Type your first task, or change anything Tako picked."),
            );
        let on = ready.row.is_none();
        let task = div()
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(if on { c.accent_ring } else { c.line2 }))
            .bg(hsla(c.raised))
            .when(on, |d| {
                d.shadow(vec![gpui::BoxShadow {
                    color: hsla(c.accent_soft),
                    offset: gpui::point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(3.0),
                    inset: false,
                }])
            })
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|app, _, _, cx| {
                    if let Some(r) = app.start.ready.as_mut() {
                        r.row = None;
                        cx.notify();
                    }
                }),
            )
            .child(self.task_box(&ready.form, true, cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .px(px(16.0))
                    .py(px(10.0))
                    .child(div().flex_1().min_w_0().child(self.task_note(&ready.form)))
                    .child(self.start_task_button(&ready.form, cx)),
            );
        let mut picked = div()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .px(px(16.0))
                    .pt(px(12.0))
                    .pb(px(10.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg2))
                    .child("Tako picked these"),
            );
        for (i, r) in rows.iter().enumerate() {
            picked = picked.child(self.ready_row(r, i, ready.row == Some(i), cx));
        }
        let top = if self.height < LOW { 28.0 } else { 56.0 };
        div()
            .id("ready")
            .debug_selector(|| "ready".to_owned())
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(top))
                    .px(px(if self.width < 900.0 { 20.0 } else { 40.0 }))
                    .pb(px(40.0))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(680.0))
                            .flex()
                            .flex_col()
                            .gap(px(18.0))
                            .child(head)
                            .child(task)
                            .child(picked),
                    ),
            )
            .into_any_element()
    }

    fn ready_row(&self, r: &Row, i: usize, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let ink = if r.missing {
            t.readable(c.orange)
        } else {
            c.fg
        };
        div()
            .id(("ready-row", i))
            .debug_selector(|| format!("ready-row-{i}"))
            .role(gpui::Role::Button)
            .aria_label(format!("{}: {}. Change", r.what, r.value))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .px(px(16.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .when(on, |d| d.bg(hsla(c.accent_soft)))
            .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
            .cursor_pointer()
            .on_click(cx.listener(move |app, _, _, cx| app.ready_change(i, cx)))
            .child(
                Icon::new(
                    if r.missing { path::ALERT } else { r.glyph },
                    if r.missing { ink } else { c.fg3 },
                )
                .size(16.0),
            )
            .child(
                div()
                    .w(px(108.0))
                    .flex_none()
                    .text_color(hsla(c.fg2))
                    .child(r.what),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(10.0))
                    .child(
                        div()
                            .max_w_full()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(ink))
                            .when(r.mono, |d| d.font(t.fonts.mono.clone()).text_size(px(12.5)))
                            .child(r.value.clone()),
                    )
                    .when(!r.note.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(hsla(c.fg3))
                                .child(r.note.clone()),
                        )
                    }),
            )
            .when(on, |d| d.child(Kbd::new(t, "⏎")))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(c.accent_fg))
                    .child("Change"),
            )
            .into_any_element()
    }
}
