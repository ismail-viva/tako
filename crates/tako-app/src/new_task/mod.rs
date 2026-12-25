//! New task (⌘N or Space n, from anywhere): one text box, and chips for what else can be said
//! about it. The same box is on the page a project shows once its folder is opened
//! ([`crate::start`]). ⌘⏎ sends it to takod's `task.create`, the call `tako task new` makes.
//!
//! Keys stay in the form while it's open: typing fills the text, Tab and Shift-Tab go through the
//! chips, each showing its choices while it has the keys. There ↑ ↓ (or j k) and the digits pick,
//! Space toggles, Enter goes back to the text and Esc closes.

pub(crate) mod model;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};

use self::model::{Field, NewTaskForm};
use crate::app::TakoApp;
use crate::autonomy::{LEVELS, Level, of_project, what_next};
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::segmented::Segmented;
use crate::components::{hsla, pop_shadow};
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::shell::actions::key;
use crate::store::Link;
use crate::theme::Theme;

/// How wide the panel is, and how far from the window's top.
const WIDTH: f32 = 640.0;
const TOP: f32 = 92.0;

impl TakoApp {
    /// The form with the keys: the panel's, else the one on a new project's page.
    pub(crate) fn task_form(&self) -> Option<&NewTaskForm> {
        self.new_task.as_ref().or_else(|| self.ready_form())
    }

    /// [`Self::task_form`], to change.
    pub(crate) fn task_form_mut(&mut self) -> Option<&mut NewTaskForm> {
        if self.new_task.is_some() {
            return self.new_task.as_mut();
        }
        self.ready_form_mut()
    }

    /// Opens the panel on the project last used (does nothing while it's open). Without a
    /// project there is nothing to make a task in: a folder is opened first.
    pub(crate) fn open_new_task(&mut self, cx: &mut Context<Self>) {
        if self.new_task.is_some() {
            return;
        }
        self.palette = None;
        self.leader = None;
        self.switcher_open = false;
        if self.no_projects() {
            self.open_start(cx);
            return;
        }
        // The page of a project just opened has the box already.
        if self.ready_form().is_some() {
            return;
        }
        let last = self
            .shell
            .task_project
            .clone()
            .filter(|id| self.store.projects.iter().any(|p| p.id == *id))
            .or_else(|| self.current_project().map(|p| p.id.clone()));
        self.new_task = Some(NewTaskForm::new(
            self.store.projects.clone(),
            last.as_deref(),
        ));
        cx.notify();
    }

    /// Closes the form unless it's waiting for takod.
    pub(crate) fn close_new_task(&mut self, cx: &mut Context<Self>) {
        if self.task_form().is_some_and(|f| !f.submitting) {
            if self.new_task.take().is_none() {
                self.start = crate::start::StartState::default();
            }
            cx.notify();
        }
    }

    /// The task keys the dependency field accepts: those the app knows of.
    fn known_task_keys(&self) -> Vec<String> {
        self.store
            .finder
            .tasks
            .iter()
            .filter_map(|t| t.label.split_whitespace().next())
            .map(str::to_uppercase)
            .collect()
    }

    /// The level tasks of the form's project run at unless they say otherwise.
    fn form_level(&self) -> &'static Level {
        let id = self
            .task_form()
            .and_then(|f| f.project())
            .map_or("", |p| p.id.as_str());
        of_project(self.store.setup.as_deref(), id)
    }

    /// Validates the form and sends it to takod.
    pub(crate) fn submit_new_task(&mut self, cx: &mut Context<Self>) {
        let known = self.known_task_keys();
        let live = matches!(self.store.link, Link::Live { .. });
        let Some(form) = self.task_form() else {
            return;
        };
        if form.submitting {
            return;
        }
        let params = form.validate(&known);
        let sent = match &params {
            Ok(p) => {
                live && self
                    .control
                    .as_ref()
                    .is_some_and(|c| c.send(Request::CreateTask(p.clone())))
            }
            Err(_) => false,
        };
        let Some(form) = self.task_form_mut() else {
            return;
        };
        match params {
            Err(e) => {
                form.focus = e.field;
                form.error = Some(e);
            }
            Ok(_) if sent => {
                form.submitting = true;
                form.error = None;
            }
            Ok(_) => {
                form.error = Some(model::Invalid {
                    field: form.focus,
                    message: "takod isn't connected; try again once it is.".into(),
                });
            }
        }
        cx.notify();
    }

    /// takod's answer to the form: closes it with a toast, or shows why it was refused.
    pub(crate) fn task_created(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        let Some(form) = self.task_form_mut() else {
            return;
        };
        form.submitting = false;
        match result {
            Ok(key) => {
                let next = if form.ask {
                    "the Analyst asks you about it in Needs you"
                } else {
                    "the Writer is on it"
                };
                let project = form.project().map(|p| p.id.clone());
                self.close_new_task(cx);
                self.shell.task_project = project;
                self.save_shell();
                self.toast(format!("{key} started: {next}"), cx);
            }
            Err(message) => {
                form.error = Some(model::Invalid {
                    field: form.focus,
                    message,
                });
            }
        }
        cx.notify();
    }

    /// A keystroke while the form is open; true when it was used (nearly all are, so the
    /// screen behind doesn't react).
    pub(crate) fn new_task_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let command = m.platform || m.control;
        let k = ks.key.as_str();
        if command && k == "enter" {
            self.submit_new_task(cx);
            return true;
        }
        let own = self.form_level();
        let page = self.new_task.is_none();
        if k == "escape" {
            match self.task_form_mut().filter(|f| f.focus != Field::Goal) {
                Some(form) => form.open(form.focus),
                None => self.drop_form(crate::confirm::OpenForm::NewTask, cx),
            }
            cx.notify();
            return true;
        }
        let Some(form) = self.task_form_mut() else {
            return false;
        };
        if !form.submitting && crate::keys::form_clipboard(form, ks, cx) {
            cx.notify();
            return true;
        }
        // The caret's keys come before the shortcuts: Ctrl+Left is a word back, not a command.
        if !form.submitting && form.edit_key(ks) {
            cx.notify();
            return true;
        }
        if crate::keys::typed(ks).is_none() && (command || m.alt) {
            // Quit and close-window go on to their bindings; other shortcuts wait, but for a
            // project's page, which is a screen like any other.
            return !page && !matches!(k, "q" | "w");
        }
        if form.submitting {
            return true;
        }
        let typed = crate::keys::typed(ks);
        let digit = typed
            .and_then(|c| c.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1));
        match (k, form.focus) {
            ("tab", _) => form.tab(m.shift),
            ("enter", Field::Goal) => form.type_text("\n"),
            ("space" | "enter", Field::Ask) => form.step(1),
            ("space", Field::Workspaces) => form.toggle_workspace(),
            // The choice is made as you move: Enter only goes back to the text.
            ("enter", f) => form.open(f),
            (_, Field::Project) if digit.is_some() => form.pick_project(digit.unwrap_or(0)),
            (_, Field::Autonomy) if digit.is_some() => form.pick_level(digit.unwrap_or(0), own),
            ("up" | "k" | "left" | "h", Field::Autonomy) => form.step_level(-1, own),
            ("down" | "j" | "right" | "l", Field::Autonomy) => form.step_level(1, own),
            ("up" | "k", Field::Project) => form.step(-1),
            ("down" | "j", Field::Project) => form.step(1),
            ("left" | "h", f) if !f.takes_text() => form.step(-1),
            ("right" | "l", f) if !f.takes_text() => form.step(1),
            (_, Field::Priority) if typed.is_some_and(|c| ("0"..="4").contains(&c)) => {
                form.priority = typed.and_then(|c| c.parse().ok());
            }
            ("-", Field::Priority) => form.priority = None,
            ("space", f) if f.takes_text() => form.type_text(" "),
            (_, f) if f.takes_text() => {
                if let Some(c) = typed {
                    form.type_text(c);
                }
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// The focused text field's caret, and a click that moves it.
    fn new_task_editing(&self, form: &NewTaskForm, cx: &mut Context<Self>) -> Editing {
        Editing::of(
            form.caret,
            Some(cx.entity().downgrade()),
            |app, at, extend| {
                if let Some(f) = app.task_form_mut() {
                    f.place(at, extend);
                }
            },
        )
    }

    /// A click handler that runs `f` on the form, unless it is waiting for takod.
    fn form_click(&self, f: impl Fn(&mut NewTaskForm) + 'static, cx: &mut Context<Self>) -> OnPick {
        Box::new(cx.listener(move |app, _: &gpui::ClickEvent, _, cx| {
            if let Some(form) = app.task_form_mut()
                && !form.submitting
            {
                f(form);
                cx.notify();
            }
        }))
    }

    /// The box: the text and its chips, then the choices of the chip with the keys. `small`
    /// gives the text less room.
    pub(crate) fn task_box(&self, form: &NewTaskForm, small: bool, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let c = &t.c;
        let own = self.form_level();
        let on = |f: Field| form.focus == f;
        let (size, line, room) = if small {
            (15.0, 23.0, 48.0)
        } else {
            (16.0, 25.0, 100.0)
        };
        let text = if form.goal.is_empty() {
            div()
                .flex()
                .flex_row()
                .items_center()
                .when(on(Field::Goal), |d| {
                    d.child(div().w(px(1.5)).h(px(18.0)).bg(hsla(c.accent_fg)))
                })
                .child(
                    div()
                        .text_color(hsla(c.fg3))
                        .child("What should be done? Say it in your own words"),
                )
                .into_any_element()
        } else if on(Field::Goal) {
            edited_text(t, &form.goal, self.new_task_editing(form, cx))
        } else {
            gpui::ParentElement::child(div(), form.goal.clone()).into_any_element()
        };
        let goal = div()
            .id("new-task-goal")
            .debug_selector(|| "new-task-goal".to_owned())
            .role(gpui::Role::MultilineTextInput)
            .aria_label("What should be done")
            .min_h(px(room))
            .max_h(px((self.height - 420.0).max(room)))
            .overflow_y_scroll()
            .text_size(px(size))
            .line_height(px(line))
            .text_color(hsla(c.fg))
            .cursor_text()
            .on_click(self.form_click(
                |f| {
                    if f.focus != Field::Goal {
                        f.open(f.focus);
                    }
                },
                cx,
            ))
            .child(text);
        let chip = |field: Field, glyph: Glyph, label: String, set: bool, lit: bool| {
            pill(t, glyph, label, set, lit).debug_selector(move || format!("chip-{field:?}"))
        };
        let more = form.more_set();
        let mut chips = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0));
        if form.projects.len() > 1 {
            let name = form
                .project()
                .map_or("Project".to_owned(), |p| p.name.clone());
            chips = chips.child(
                chip(
                    Field::Project,
                    path::PROJECTS,
                    name,
                    false,
                    on(Field::Project),
                )
                .on_click(self.form_click(|f| f.open(Field::Project), cx)),
            );
        }
        let level = form.level(own);
        chips = chips
            .child(
                chip(
                    Field::Autonomy,
                    path::SHIELD,
                    level.chip.to_owned(),
                    form.autonomy.is_some(),
                    on(Field::Autonomy),
                )
                .on_click(self.form_click(|f| f.open(Field::Autonomy), cx)),
            )
            .child(
                chip(
                    Field::Ask,
                    if form.ask {
                        path::CHECK
                    } else {
                        path::QUESTION
                    },
                    "Ask me first".to_owned(),
                    form.ask,
                    on(Field::Ask),
                )
                .aria_selected(form.ask)
                .on_click(self.form_click(|f| f.ask = !f.ask, cx)),
            )
            .child(
                chip(
                    Field::Workspaces,
                    path::MORE,
                    if more.is_empty() {
                        "More".to_owned()
                    } else {
                        format!("More: {more}")
                    },
                    !more.is_empty(),
                    form.focus.is_more(),
                )
                .on_click(self.form_click(|f| f.open(Field::Workspaces), cx)),
            );
        let choices = match form.focus {
            Field::Goal | Field::Ask => None,
            Field::Project => Some(self.project_choices(form, cx)),
            Field::Autonomy => Some(self.level_choices(level, own, cx)),
            _ => Some(self.more_fields(form, cx)),
        };
        let pad = if small { 16.0 } else { 20.0 };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(pad))
                    .pt(px(if small { 14.0 } else { 0.0 }))
                    .child(goal),
            )
            .child(div().px(px(pad)).pt(px(10.0)).pb(px(14.0)).child(chips))
            .children(choices.map(|body| {
                div()
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .p(px(8.0))
                    .child(body)
            }))
    }

    /// The line on what happens next, or on what is wrong.
    pub(crate) fn task_note(&self, form: &NewTaskForm) -> Div {
        let t = &self.theme;
        let (text, tone) = match &form.error {
            Some(e) if e.field == Field::Goal => (e.message.clone(), t.c.red),
            Some(e) => (format!("{}: {}", e.field.label(), e.message), t.c.red),
            None => (what_next(form.ask, form.level(self.form_level())), t.c.fg2),
        };
        div()
            .text_size(px(12.0))
            .line_height(px(17.0))
            .text_color(hsla(tone))
            .child(text)
    }

    /// The button that starts the task.
    pub(crate) fn start_task_button(&self, form: &NewTaskForm, cx: &mut Context<Self>) -> Button {
        Button::new(
            &self.theme,
            "new-task-start",
            if form.submitting {
                "Starting…"
            } else {
                "Start"
            },
        )
        .kind(ButtonKind::Primary)
        .disabled(form.submitting)
        .shortcut(key("⌘⏎", "⌃⏎"))
        .on_click(cx.listener(|app, _, _, cx| app.submit_new_task(cx)))
    }

    /// The projects, one a row.
    fn project_choices(&self, form: &NewTaskForm, cx: &mut Context<Self>) -> AnyElement {
        let rows = form.projects.iter().enumerate().map(|(i, p)| {
            let keys = (i < 9).then(|| (i + 1).to_string());
            choice(&self.theme, i, &p.name, &p.key, i == form.project, keys).on_click(
                self.form_click(
                    move |f| {
                        f.pick_project(i);
                        f.open(Field::Project);
                    },
                    cx,
                ),
            )
        });
        let rows: Vec<_> = rows.collect();
        div()
            .id("new-task-projects")
            .flex()
            .flex_col()
            .max_h(px(260.0))
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    /// The three levels, one a row.
    fn level_choices(
        &self,
        now: &Level,
        own: &'static Level,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let mut list = div().flex().flex_col().child(
            div()
                .px(px(12.0))
                .pt(px(4.0))
                .pb(px(6.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg2))
                .child("When Tako asks you, for this task"),
        );
        for (i, l) in LEVELS.iter().enumerate() {
            let keys = Some((i + 1).to_string());
            list = list.child(choice(t, i, l.name, l.line, l == now, keys).on_click(
                self.form_click(
                    move |f| {
                        f.pick_level(i, own);
                        f.open(Field::Autonomy);
                    },
                    cx,
                ),
            ));
        }
        list.into_any_element()
    }

    /// The fields that are fine left alone.
    fn more_fields(&self, form: &NewTaskForm, cx: &mut Context<Self>) -> AnyElement {
        let t = &self.theme;
        let mut list = div().flex().flex_col().gap(px(10.0)).p(px(8.0));
        for field in Field::MORE {
            let focused = form.focus == field;
            let control: AnyElement = match field {
                Field::Workspaces => {
                    let auto = std::iter::once((
                        SharedString::from("The Writer picks"),
                        form.workspaces.is_empty(),
                        focused && form.ws_cursor == 0,
                        self.form_click(
                            |f| {
                                f.focus = Field::Workspaces;
                                f.ws_cursor = 0;
                                f.toggle_workspace();
                            },
                            cx,
                        ),
                    ));
                    let picks: Vec<_> = form
                        .workspace_picks()
                        .iter()
                        .enumerate()
                        .map(|(i, w)| {
                            (
                                SharedString::from(format!("{} · {}", w.code, w.name)),
                                form.workspaces.contains(&w.code),
                                focused && form.ws_cursor == i + 1,
                                self.form_click(
                                    move |f| {
                                        f.focus = Field::Workspaces;
                                        f.ws_cursor = i + 1;
                                        f.toggle_workspace();
                                    },
                                    cx,
                                ),
                            )
                        })
                        .collect();
                    chips(t, auto.chain(picks))
                }
                Field::Priority => {
                    let this = cx.entity().downgrade();
                    Segmented::new(
                        t,
                        "new-task-priority",
                        ["The Writer picks", "P0", "P1", "P2", "P3", "P4"],
                        form.priority.map_or(0, |p| usize::from(p) + 1),
                    )
                    .on_select(move |i, _, cx| {
                        let _gone = this.update(cx, |app, cx| {
                            if let Some(f) = app.task_form_mut() {
                                f.focus = Field::Priority;
                                f.priority = i.checked_sub(1).and_then(|p| p.try_into().ok());
                                cx.notify();
                            }
                        });
                    })
                    .into_any_element()
                }
                Field::Profile => {
                    let this = cx.entity().downgrade();
                    let at = form
                        .profile
                        .and_then(|p| model::PROFILES.iter().position(|(code, _)| *code == p))
                        .map_or(0, |i| i + 1);
                    let [economy, balanced, performance] = model::PROFILES.map(|(_, name)| name);
                    Segmented::new(
                        t,
                        "new-task-profile",
                        ["The project’s", economy, balanced, performance],
                        at,
                    )
                    .on_select(move |i, _, cx| {
                        let _gone = this.update(cx, |app, cx| {
                            if let Some(f) = app.task_form_mut() {
                                f.focus = Field::Profile;
                                f.profile = i
                                    .checked_sub(1)
                                    .and_then(|i| model::PROFILES.get(i))
                                    .map(|(code, _)| *code);
                                cx.notify();
                            }
                        });
                    })
                    .into_any_element()
                }
                _ => div()
                    .id("new-task-waits")
                    .w_full()
                    .cursor_text()
                    .on_click(self.form_click(|f| f.focus = Field::DependsOn, cx))
                    .child(text_box_at(
                        t,
                        &form.depends_on,
                        "No other task. Type keys, like SHOP-12",
                        focused,
                        false,
                        Some(self.new_task_editing(form, cx)),
                    ))
                    .into_any_element(),
            };
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .w(px(84.0))
                            .flex_none()
                            .text_size(px(12.5))
                            .text_color(hsla(if focused { t.c.accent_fg } else { t.c.fg2 }))
                            .child(field.label()),
                    )
                    .child(div().flex_1().min_w_0().flex().flex_row().child(control)),
            );
        }
        list.into_any_element()
    }

    /// The panel over the window, while open.
    pub(crate) fn new_task_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.new_task.as_ref()?;
        let t = &self.theme;
        let c = &t.c;
        // Over the page, not the sidebar, as long as it fits there.
        let left = if self.width - self.sidebar_width() >= WIDTH + 32.0 {
            self.sidebar_width()
        } else {
            0.0
        };
        let panel = div()
            .id("new-task")
            .debug_selector(|| "new-task".to_owned())
            .role(gpui::Role::Dialog)
            .aria_label("New task")
            .w(px(WIDTH.min(self.width - 32.0)))
            .max_h(px((self.height - 80.0).max(320.0)))
            .flex()
            .flex_col()
            .rounded(px(14.0))
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(20.0))
                    .pt(px(18.0))
                    .pb(px(10.0))
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child("New task"),
            )
            .child(
                div()
                    .id("new-task-body")
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.task_box(form, false, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .items_center()
                    .gap(px(12.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .pl(px(20.0))
                    .pr(px(16.0))
                    .py(px(12.0))
                    .child(div().flex_1().min_w_0().child(self.task_note(form)))
                    .child(
                        Button::new(t, "new-task-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.drop_form(crate::confirm::OpenForm::NewTask, cx);
                            })),
                    )
                    .child(self.start_task_button(form, cx)),
            );
        // A short window has no room to spare above it.
        let top = TOP.min((self.height - 480.0).max(24.0) / 2.0).max(12.0);
        Some(
            div()
                .id("new-task-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .pl(px(left))
                .pt(px(top))
                .flex()
                .flex_row()
                .justify_center()
                .items_start()
                .bg(hsla(c.scrim))
                .occlude()
                .on_click(cx.listener(|app, _, _, cx| {
                    app.drop_form(crate::confirm::OpenForm::NewTask, cx);
                }))
                .child(panel)
                .into_any_element(),
        )
    }
}

/// A chip of the box: `set` when it isn't at its default, `lit` while its choices show.
fn pill(t: &Theme, glyph: Glyph, label: String, set: bool, lit: bool) -> gpui::Stateful<Div> {
    let c = &t.c;
    let ink = if set || lit { c.accent_fg } else { c.fg };
    div()
        .id(SharedString::from(label.clone()))
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(6.0))
        .h(px(26.0))
        .px(px(10.0))
        .rounded(px(13.0))
        .border_1()
        .border_color(hsla(if lit { c.accent_ring } else { c.line2 }))
        .when(set || lit, |d| d.bg(hsla(c.accent_soft)))
        .hover(|s| s.border_color(hsla(if lit { c.accent_ring } else { c.fg3 })))
        .text_size(px(12.0))
        .text_color(hsla(ink))
        .cursor_pointer()
        .child(Icon::new(glyph, if set || lit { c.accent_fg } else { c.fg2 }).size(13.0))
        .child(label)
}

/// One choice of a chip: a check when it is the one, its name, a line on it and its key.
fn choice(
    t: &Arc<Theme>,
    id: usize,
    name: &str,
    line: &str,
    on: bool,
    keys: Option<String>,
) -> gpui::Stateful<Div> {
    let c = &t.c;
    div()
        .id(id)
        .role(gpui::Role::RadioButton)
        .aria_label(format!("{name}: {line}"))
        .aria_selected(on)
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .min_h(px(38.0))
        .px(px(12.0))
        .rounded(px(8.0))
        .when(on, |d| d.bg(hsla(c.accent_soft)))
        .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
        .cursor_pointer()
        .child(div().w(px(14.0)).flex_none().when(on, |d| {
            d.child(Icon::new(path::CHECK, c.accent_fg).size(14.0))
        }))
        .child(
            div()
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg))
                .child(name.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.5))
                .text_color(hsla(c.fg2))
                .child(line.to_owned()),
        )
        .children(keys.map(|k| Kbd::new(t, k)))
}

type OnPick = Box<dyn Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

/// Chips: (label, chosen, highlighted by the keys, on click).
pub(crate) fn chips(
    t: &Arc<Theme>,
    items: impl Iterator<
        Item = (
            SharedString,
            bool,
            bool,
            impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
        ),
    >,
) -> AnyElement {
    let c = &t.c;
    let mut out = div().flex().flex_row().flex_wrap().gap(px(6.0));
    for (i, (label, on, cursor, pick)) in items.enumerate() {
        let pick: OnPick = Box::new(pick);
        out = out.child(
            div()
                .id(i)
                .debug_selector(|| format!("chip-{label}"))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(hsla(if cursor {
                    c.accent
                } else if on {
                    c.accent_ring
                } else {
                    c.line2
                }))
                .bg(hsla(if on { c.accent_soft } else { c.raised2 }))
                .text_size(px(12.0))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
                .when(!on, |d| {
                    d.hover(|s| s.bg(hsla(c.hover)).text_color(hsla(c.fg)))
                })
                .cursor_pointer()
                .on_click(pick)
                .child(label),
        );
    }
    out.into_any_element()
}

/// A text box drawn from `text` (the overlay takes the keys itself): a caret at the end while
/// `focused`, the placeholder while empty, several lines when `multi`.
pub(crate) fn text_box(
    t: &Arc<Theme>,
    text: &str,
    placeholder: &'static str,
    focused: bool,
    multi: bool,
) -> AnyElement {
    text_box_at(t, text, placeholder, focused, multi, None)
}

/// The text of a focused box with its caret where it is and its selection marked. The text is
/// laid out once, wrapped, and the caret is drawn where that layout puts its byte.
pub(crate) fn edited_text(t: &Theme, text: &str, edit: Editing) -> AnyElement {
    let c = &t.c;
    let Editing { caret, place } = edit;
    let at = caret.at(text);
    let marked = caret.selection(text).map(|range| {
        let style = gpui::HighlightStyle {
            background_color: Some(hsla(c.accent).opacity(0.3)),
            ..Default::default()
        };
        (range, style)
    });
    // A last line that is empty has no glyph to stand the caret on; a space gives it one.
    let shown = if text.ends_with('\n') {
        format!("{text} ")
    } else {
        text.to_owned()
    };
    let styled = gpui::StyledText::new(shown).with_highlights(marked);
    let layout = styled.layout().clone();
    let clicked = layout.clone();
    let colour = hsla(c.accent_fg);
    let mark = gpui::canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            if let Some(origin) = layout.position_for_index(at) {
                let size = gpui::size(px(1.5), layout.line_height());
                window.paint_quad(gpui::fill(gpui::Bounds { origin, size }, colour));
            }
        },
    )
    .absolute()
    .size_full();
    // GPUI's own `child`: this text is edited, not selected with the mouse.
    let field = div()
        .relative()
        .w_full()
        .min_h(px(20.0))
        .cursor_text()
        .on_mouse_down(gpui::MouseButton::Left, move |e, _, cx| {
            // The nearest character when the click is beside the text.
            let (Ok(at) | Err(at)) = clicked.index_for_position(e.position);
            place(at, e.modifiers.shift, cx);
        });
    let body = gpui::ParentElement::child(field, styled);
    gpui::ParentElement::child(body, mark).into_any_element()
}

/// What a click in a field's text does: the byte clicked, and whether Shift was down.
pub(crate) type Place = std::rc::Rc<dyn Fn(usize, bool, &mut gpui::App)>;

/// A field's caret, and what a click in its text does with the byte clicked (and Shift).
pub(crate) struct Editing {
    pub(crate) caret: crate::textedit::Caret,
    pub(crate) place: Place,
}

impl Editing {
    /// `caret`, with a click handed to `place` on the app `this` (the byte clicked, and Shift).
    pub(crate) fn of(
        caret: crate::textedit::Caret,
        this: Option<gpui::WeakEntity<TakoApp>>,
        place: fn(&mut TakoApp, usize, bool),
    ) -> Self {
        Self {
            caret,
            place: std::rc::Rc::new(move |at, extend, cx| {
                let Some(this) = &this else {
                    return;
                };
                let _gone = this.update(cx, |app, cx| {
                    place(app, at, extend);
                    cx.notify();
                });
            }),
        }
    }
}

/// [`text_box`] with the caret and selection of a field that has them (`None`: at the end).
pub(crate) fn text_box_at(
    t: &Arc<Theme>,
    text: &str,
    placeholder: &'static str,
    focused: bool,
    multi: bool,
    edit: Option<Editing>,
) -> AnyElement {
    let c = &t.c;
    let caret = || div().w(px(1.5)).h(px(15.0)).bg(hsla(c.accent_fg));
    let mut body = div().flex().flex_col().w_full();
    if text.is_empty() {
        body = body.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .when(focused, |d| d.child(caret()))
                .child(div().text_color(hsla(c.fg3)).child(placeholder)),
        );
    } else if let Some(edit) = edit.filter(|_| focused) {
        body = gpui::ParentElement::child(body, edited_text(t, text, edit));
    } else {
        let lines: Vec<&str> = text.split('\n').collect();
        let last = lines.len() - 1;
        for (i, line) in lines.into_iter().enumerate() {
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .min_h(px(20.0))
                    .min_w_0()
                    // Long lines wrap inside the box instead of running past it.
                    .child(div().min_w_0().flex_shrink(1.0).child(line.to_owned()))
                    .when(focused && i == last, |d| d.child(caret())),
            );
        }
    }
    div()
        .w_full()
        .when(multi, |d| d.min_h(px(96.0)).text_size(px(14.0)))
        .px(px(12.0))
        .py(px(if multi { 10.0 } else { 5.0 }))
        .rounded(px(t.radii.input))
        .bg(hsla(c.content))
        .border_1()
        .border_color(hsla(if focused { c.accent_ring } else { c.line2 }))
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;
    use tako_proto::setup::TaskCreateParams;

    use super::*;
    use crate::connection::Control;
    use crate::keys::bindings::platform_keys;
    use crate::store::{Finder, Found, Pick, ProjectInfo, Update};

    fn shop() -> ProjectInfo {
        ProjectInfo {
            id: "p1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            workspaces: 2,
            workspace_picks: vec![
                Pick {
                    code: "be".into(),
                    name: "Backend".into(),
                },
                Pick {
                    code: "fe".into(),
                    name: "Frontend".into(),
                },
            ],
        }
    }

    /// Space n (the default preset; ⌘N in the mac one) opens the overlay; the keys fill it in; ⌘⏎ sends `task.create` with
    /// every field, and takod's answer closes it with a toast. A refusal keeps it open.
    #[gpui::test]
    fn the_overlay_sends_the_task_to_intake(cx: &mut TestAppContext) {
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
        tx.unbounded_send(Update::Projects(vec![shop()])).unwrap();
        tx.unbounded_send(Update::Finder(Finder {
            tasks: vec![Found {
                label: "SHOP-42 Add CSV export".into(),
                hint: "Done".into(),
                ..Found::default()
            }],
            ..Finder::default()
        }))
        .unwrap();
        cx.run_until_parked();

        cx.simulate_keystrokes("space n");
        view.read_with(cx, |app, _| assert!(app.new_task.is_some()));
        // An empty goal is refused and named.
        cx.simulate_keystrokes(&platform_keys("cmd-enter"));
        view.read_with(cx, |app, _| {
            let form = app.new_task.as_ref().unwrap();
            assert_eq!(form.error.as_ref().map(|e| e.field), Some(Field::Goal));
        });
        // Goal, then the backend workspace, P1 and a dependency. The goal is typed out of
        // order and put right with the caret's keys: Home, a word deleted, typing over a
        // selection.
        cx.simulate_keystrokes("C S V space n o w home E x p o r t space end");
        cx.simulate_keystrokes("shift-left shift-left shift-left backspace backspace");
        view.read_with(cx, |app, _| {
            assert_eq!(app.new_task.as_ref().unwrap().goal, "Export CSV");
        });
        cx.simulate_keystrokes("shift-left shift-left shift-left X Y Z left left left");
        cx.simulate_keystrokes("shift-end C S V");
        // Tab goes through the chips: when to ask (3, at every step), Ask me first, then what
        // is under More.
        cx.simulate_keystrokes("tab 3 tab space tab right space tab 1 tab s h o p - 4 2");
        cx.simulate_keystrokes(&platform_keys("cmd-enter"));
        let sent = asked.try_recv().unwrap();
        assert_eq!(
            sent,
            Request::CreateTask(TaskCreateParams {
                autonomy: Some("every_step".into()),
                project: Some("SHOP".into()),
                goal: "Export CSV".into(),
                mode: Some("goal".into()),
                priority: Some(1),
                workspaces: vec!["be".into()],
                depends_on: vec!["SHOP-42".into()],
                profile: None,
            })
        );
        view.read_with(cx, |app, _| {
            assert!(app.new_task.as_ref().is_some_and(|f| f.submitting));
        });
        // Esc waits while takod is asked; a refusal shows and keeps the form.
        cx.simulate_keystrokes("escape");
        tx.unbounded_send(Update::TaskCreated(Err("no such task".into())))
            .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            let form = app.new_task.as_ref().unwrap();
            assert!(!form.submitting);
            assert_eq!(
                form.error.as_ref().map(|e| e.message.as_str()),
                Some("no such task")
            );
        });
        cx.simulate_keystrokes(&platform_keys("cmd-enter"));
        assert!(asked.try_recv().is_ok());
        tx.unbounded_send(Update::TaskCreated(Ok("SHOP-43".into())))
            .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert!(app.new_task.is_none());
            assert!(
                app.toast
                    .as_deref()
                    .is_some_and(|t| t.starts_with("SHOP-43 started"))
            );
        });
        // Esc closes an open form without sending.
        cx.simulate_keystrokes("space n");
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |app, _| assert!(app.new_task.is_none()));
        assert!(asked.try_recv().is_err());
    }
}
