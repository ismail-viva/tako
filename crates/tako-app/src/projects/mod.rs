//! Projects (step 7.10): the project list on the left, and the chosen project's settings, its
//! workspaces (one git checkout each) and the agents it tries first for each role. Changes go to
//! takod's `project.*`, `workspace.add`, `role_default.*` and `setting.set`, the calls the CLI
//! makes.
//!
//! Keys (fixed on this screen): j/k or ↓/↑ pick a project, a adds a project, w adds a
//! workspace, e edits the name and description, s steps the status, + and - change tasks at
//! once, [ and ] pick a workspace card and v edits its verify command, r picks the lead or a role
//! row and 1 to 9 toggle that row's agents, x archives (press it twice).

pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    ParentElement as _, PathPromptOptions, SharedString, StatefulInteractiveElement as _,
    Styled as _, div, px,
};
use serde_json::{Value, json};

use self::model::{Detail, Field, Form, FormKind, ListRow};
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::sheet::Sheet;
use crate::connection::{Request, SetupCall};
use crate::keys::plain_key;
use crate::new_task::text_box;
use crate::shell::actions::key;
use crate::shell::nav::Destination;
use crate::store::Link;
use crate::theme::Theme;

/// What the Projects screen remembers between frames.
#[derive(Debug, Default)]
pub(crate) struct ProjectsState {
    /// The chosen project's id.
    pub(crate) selected: Option<String>,
    /// A new project's key: chosen once takod's list has it.
    pub(crate) select_key: Option<String>,
    /// The chosen workspace card.
    pub(crate) workspace: usize,
    /// The focused agent row: 0 is the lead, then the roles.
    pub(crate) role: usize,
    /// The open form.
    pub(crate) form: Option<Form>,
    /// The project x was pressed on once.
    pub(crate) confirm_archive: Option<String>,
    /// The workspace whose × was clicked once.
    pub(crate) confirm_remove: Option<String>,
    /// The window's app, for click handlers.
    weak: Option<gpui::WeakEntity<TakoApp>>,
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

impl TakoApp {
    /// Whether Projects is what shows.
    pub(crate) fn on_projects(&self) -> bool {
        self.shell.destination == Destination::Projects && !self.on_detail() && !self.on_watch()
    }

    /// The project rows, once read.
    fn project_rows(&self) -> Vec<ListRow> {
        self.store
            .setup
            .as_deref()
            .map(model::list)
            .unwrap_or_default()
    }

    /// The chosen project: the one picked here, a new one once it shows, else the one on show.
    pub(crate) fn projects_detail(&mut self) -> Option<Detail> {
        let rows = self.project_rows();
        if let Some(key) = self.projects_ui.select_key.clone()
            && let Some(row) = rows.iter().find(|r| r.key == key)
        {
            self.projects_ui.selected = Some(row.id.clone());
            self.projects_ui.select_key = None;
        }
        let picked = self
            .projects_ui
            .selected
            .as_ref()
            .filter(|id| rows.iter().any(|r| &r.id == *id))
            .cloned()
            .or_else(|| {
                self.current_project()
                    .map(|p| p.id.clone())
                    .filter(|id| rows.iter().any(|r| &r.id == id))
            })
            .or_else(|| rows.first().map(|r| r.id.clone()))?;
        self.projects_ui.selected = Some(picked.clone());
        model::detail(self.store.setup.as_deref()?, &picked)
    }

    /// Sends a change to takod; false (with a toast) when it isn't connected.
    pub(crate) fn projects_send(&mut self, call: SetupCall, cx: &mut Context<Self>) -> bool {
        let live = matches!(self.store.link, Link::Live { .. });
        let sent = live
            && self
                .control
                .as_ref()
                .is_some_and(|c| c.send(Request::Setup(call)));
        if !sent {
            self.toast("takod isn't connected; try again once it is".into(), cx);
        }
        sent
    }

    /// takod's answer to a change: closes the form with a toast, or shows why it was refused.
    pub(crate) fn setup_done(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        self.settings_refresh_daemon();
        if self.agents_done(&result, cx) || self.settings_done(&result, cx) {
            return;
        }
        if let Some(form) = self.projects_ui.form.as_mut()
            && form.submitting
        {
            form.submitting = false;
            match result {
                Ok(text) => {
                    self.projects_ui.form = None;
                    self.toast(text, cx);
                }
                Err(message) => {
                    form.error = Some(model::Invalid {
                        field: form.focused(),
                        message,
                    });
                }
            }
            cx.notify();
            return;
        }
        match result {
            Ok(text) => self.toast(text, cx),
            Err(e) => self.toast(format!("Not saved: {e}"), cx),
        }
    }

    /// Opens `form` (closes any other).
    fn projects_open(&mut self, form: Form, cx: &mut Context<Self>) {
        self.projects_ui.form = Some(form);
        self.projects_ui.confirm_archive = None;
        cx.notify();
    }

    /// Validates the open form and sends it.
    pub(crate) fn projects_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.projects_ui.form.as_ref() else {
            return;
        };
        if form.submitting {
            return;
        }
        match form.validate() {
            Err(e) => {
                if let Some(form) = self.projects_ui.form.as_mut() {
                    form.focus_on(e.field);
                    form.error = Some(e);
                }
            }
            Ok(call) => {
                let new_key = match (&form.kind, &call) {
                    (FormKind::NewProject, SetupCall::CreateProject(p)) => p
                        .fields
                        .get("key_prefix")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    _ => None,
                };
                if self.projects_send(call, cx) {
                    if new_key.is_some() {
                        self.projects_ui.select_key = new_key;
                    }
                    if let Some(form) = self.projects_ui.form.as_mut() {
                        form.submitting = true;
                        form.error = None;
                    }
                }
            }
        }
        cx.notify();
    }

    /// Closes the form unless it's waiting for takod.
    fn projects_close(&mut self, cx: &mut Context<Self>) {
        if self
            .projects_ui
            .form
            .as_ref()
            .is_some_and(|f| !f.submitting)
        {
            self.projects_ui.form = None;
            cx.notify();
        }
    }

    /// Asks for the workspace's folder with the system's folder picker (⌘O or Browse…).
    pub(crate) fn projects_choose_folder(&mut self, cx: &mut Context<Self>) {
        let adding = self
            .projects_ui
            .form
            .as_ref()
            .is_some_and(|f| !f.submitting && matches!(f.kind, FormKind::AddWorkspace { .. }));
        if !adding || self.native.is_none() {
            return;
        }
        self.browse(false, "Add Workspace", cx, |app, path| {
            if let Some(form) = app.projects_ui.form.as_mut() {
                form.set(Field::Path, &path);
                form.focus_on(Field::Name);
            }
        });
    }

    /// Opens the system's file (or with `files` false, folder) picker, then gives the picked
    /// path to `fill`. Where there's no picker (tests, some Linux desktops) it says so.
    pub(crate) fn browse(
        &mut self,
        files: bool,
        prompt: &str,
        cx: &mut Context<Self>,
        fill: impl FnOnce(&mut Self, String) + 'static,
    ) {
        if self.native.is_none() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: false,
            prompt: Some(prompt.to_owned().into()),
        });
        cx.spawn(async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                _ => {
                    let _gone = this.update(cx, |app, cx| {
                        app.toast(
                            "The file picker isn't available here. Type or paste the path.".into(),
                            cx,
                        );
                    });
                    return;
                }
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _gone = this.update(cx, |app, cx| {
                fill(app, path.to_string_lossy().into_owned());
                cx.notify();
            });
        })
        .detach();
    }

    /// A keystroke while a form is open; nearly all are used.
    pub(crate) fn projects_form_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let k = ks.key.as_str();
        let command = if cfg!(target_os = "macos") {
            m.platform
        } else {
            m.control
        };
        if command && k == "o" {
            self.projects_choose_folder(cx);
            return true;
        }
        if k == "enter" && !m.shift {
            self.projects_submit(cx);
            return true;
        }
        if k == "escape" {
            self.projects_close(cx);
            return true;
        }
        if let Some(form) = self.projects_ui.form.as_mut()
            && !form.submitting
            && crate::keys::form_clipboard(form, ks, cx)
        {
            cx.notify();
            return true;
        }
        if crate::keys::typed(ks).is_none() && (m.platform || m.control || m.alt) {
            return matches!(k, "q" | "w");
        }
        let Some(form) = self.projects_ui.form.as_mut() else {
            return false;
        };
        if form.submitting {
            return true;
        }
        let typed = crate::keys::typed(ks);
        match k {
            "tab" => form.tab(m.shift),
            "backspace" => form.backspace(),
            "space" => form.type_text(" "),
            _ => {
                if let Some(c) = typed {
                    form.type_text(c);
                }
            }
        }
        cx.notify();
        true
    }

    /// A key on Projects; true when it was used.
    pub(crate) fn projects_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        let rows = self.project_rows();
        let detail = self.projects_detail();
        let confirm = self.projects_ui.confirm_archive.take();
        match key.as_str() {
            "j" | "down" | "k" | "up" => {
                let at = detail
                    .as_ref()
                    .and_then(|d| rows.iter().position(|r| r.id == d.id))
                    .unwrap_or(0);
                let to = if matches!(key.as_str(), "j" | "down") {
                    (at + 1).min(rows.len().saturating_sub(1))
                } else {
                    at.saturating_sub(1)
                };
                if let Some(r) = rows.get(to) {
                    self.projects_ui.selected = Some(r.id.clone());
                    self.projects_ui.workspace = 0;
                }
            }
            "a" => self.projects_open(Form::new_project(), cx),
            "w" => {
                if let Some(d) = &detail {
                    self.projects_open(Form::add_workspace(d), cx);
                }
            }
            "e" => {
                if let Some(d) = &detail {
                    self.projects_open(Form::edit_project(d), cx);
                }
            }
            "s" => {
                if let Some(d) = &detail {
                    let next = model::next_status(&d.status);
                    self.projects_send(model::update(&d.id, "status", json!(next)), cx);
                }
            }
            "+" | "=" | "-" => {
                if let Some(d) = &detail {
                    let n = if key == "-" {
                        d.parallel.saturating_sub(1).max(1)
                    } else {
                        (d.parallel + 1).min(50)
                    };
                    if n != d.parallel {
                        self.projects_send(
                            model::update(&d.id, "max_parallel_tasks", json!(n)),
                            cx,
                        );
                    }
                }
            }
            "[" | "]" => {
                let n = detail.as_ref().map_or(0, |d| d.workspaces.len());
                let at = self.projects_ui.workspace.min(n.saturating_sub(1));
                self.projects_ui.workspace = if key == "]" {
                    (at + 1).min(n.saturating_sub(1))
                } else {
                    at.saturating_sub(1)
                };
            }
            "v" => {
                let card = detail
                    .as_ref()
                    .and_then(|d| d.workspaces.get(self.projects_ui.workspace));
                if let Some(card) = card {
                    let form = Form::verify(card);
                    self.projects_open(form, cx);
                }
            }
            "r" => self.projects_ui.role = (self.projects_ui.role + 1) % (model::ROLES.len() + 1),
            "x" => {
                if let Some(d) = &detail {
                    let confirmed = confirm.as_deref() == Some(d.id.as_str());
                    self.projects_archive(d, confirmed, cx);
                }
            }
            n if n.len() == 1 && ("1"..="9").contains(&n) => {
                let Some(d) = &detail else {
                    return true;
                };
                let i = n.parse::<usize>().unwrap_or(1) - 1;
                self.projects_pick_agent(d, self.projects_ui.role, i, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The `i`th agent chip on agent row `row` (0 is the lead): sets or clears the lead, or
    /// adds or removes a role default.
    fn projects_pick_agent(&mut self, d: &Detail, row: usize, i: usize, cx: &mut Context<Self>) {
        if row == 0 {
            let Some(agent) = d.agents.get(i) else {
                return;
            };
            let lead = if d.lead.as_deref() == Some(agent.id.as_str()) {
                Value::Null
            } else {
                json!(agent.id)
            };
            self.projects_send(model::update(&d.id, "lead_agent_id", lead), cx);
            return;
        }
        let agent = d
            .roles
            .get(row - 1)
            .and_then(|r| r.offered.get(i))
            .map(|a| a.id.clone());
        if let Some(call) = agent.and_then(|a| model::toggle_role(d, row - 1, &a)) {
            self.projects_send(call, cx);
        }
    }

    /// The Projects screen.
    pub(crate) fn projects_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.projects_ui.weak = Some(cx.entity().downgrade());
        let t = Arc::clone(&self.theme);
        let rows = self.project_rows();
        let detail = self.projects_detail();
        // A new project is filled in where a project's details show, like an edit.
        let new_project = self
            .projects_ui
            .form
            .as_ref()
            .filter(|f| f.kind == FormKind::NewProject);
        let picked = detail.as_ref().filter(|_| new_project.is_none());
        let nav = self.projects_nav(&t, &rows, picked);
        let main = match (&self.store.setup, &detail, new_project) {
            (None, _, _) => StateView::loading(&t, "Reading projects…").into_any_element(),
            (Some(_), _, Some(form)) => self.new_project_main(&t, form),
            // Add workspace shows in place of the project's details.
            (Some(_), _, None) if let Some(form) = self.projects_form_view(&t, cx) => form,
            (Some(_), None, None) => StateView::empty(
                &t,
                "No projects yet",
                "A project holds tasks and the git repos they change. Press a to add one.",
            )
            .action(
                Button::new(&t, "projects-empty-add", "Add project")
                    .kind(ButtonKind::Primary)
                    .shortcut("a")
                    .on_click(self.projects_click(|app, cx| {
                        app.projects_open(Form::new_project(), cx);
                    })),
            )
            .into_any_element(),
            (Some(_), Some(d), None) => self.projects_main(&t, d),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(hsla(t.c.content))
            .child(nav)
            .child(div().flex_1().min_w_0().h_full().child(main))
            .into_any_element()
    }

    /// A click handler that runs `f` on the app.
    fn projects_click(&self, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> OnClick {
        let this = self.projects_ui.weak.clone();
        Box::new(move |_, _, cx| {
            let Some(this) = &this else {
                return;
            };
            let _gone = this.update(cx, |app, cx| {
                f(app, cx);
                cx.notify();
            });
        })
    }

    /// Picks project `id` from the list; an edit in place on another project is dropped.
    fn projects_pick(&mut self, id: &str) {
        self.projects_ui.selected = Some(id.to_owned());
        self.projects_ui.workspace = 0;
        self.projects_ui.confirm_archive = None;
        self.projects_ui.confirm_remove = None;
        if self
            .projects_ui
            .form
            .as_ref()
            .is_some_and(|f| !f.submitting)
        {
            self.projects_ui.form = None;
        }
    }

    /// A click on the project's name or description: edits them in place there.
    fn projects_edit(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(d) = self.projects_detail() else {
            return;
        };
        let editing = self
            .projects_ui
            .form
            .as_ref()
            .is_some_and(|f| matches!(&f.kind, FormKind::EditProject { id } if *id == d.id));
        if !editing {
            if self.projects_ui.form.as_ref().is_some_and(|f| f.submitting) {
                return;
            }
            self.projects_open(Form::edit_project(&d), cx);
        }
        if let Some(form) = self.projects_ui.form.as_mut() {
            form.focus_on(field);
        }
    }

    /// Archives `d` when `confirmed`, else asks for a second press.
    fn projects_archive(&mut self, d: &Detail, confirmed: bool, cx: &mut Context<Self>) {
        if confirmed {
            self.projects_send(
                SetupCall::ArchiveProject(tako_proto::setup::IdParams { id: d.id.clone() }),
                cx,
            );
            self.projects_ui.selected = None;
        } else {
            self.projects_ui.confirm_archive = Some(d.id.clone());
            self.toast(format!("Press x again to archive {}", d.name), cx);
        }
    }

    /// A workspace change takod has no call for yet (colour, worktree mode, archive): says so
    /// instead of pretending it was saved.
    fn projects_workspace_change(&mut self, name: &str, what: &str, cx: &mut Context<Self>) {
        self.toast(
            format!("Not saved: takod can't change {name}'s {what} yet"),
            cx,
        );
    }

    /// The open form, as a sheet over the screen (new project, name, description and verify
    /// edit in place).
    fn projects_form_view(&self, t: &Arc<Theme>, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self
            .projects_ui
            .form
            .as_ref()
            .filter(|f| matches!(f.kind, FormKind::AddWorkspace { .. }))?;
        let c = &t.c;
        let focus = form.focused();
        let mut grid = div().flex().flex_col().gap(px(10.0)).py(px(4.0));
        for (field, value) in &form.fields {
            let f = *field;
            let focus_it = self.projects_click(move |app, _| {
                if let Some(form) = app.projects_ui.form.as_mut() {
                    form.focus_on(f);
                }
            });
            grid = grid.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(
                        div()
                            .w(px(96.0))
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(if focus == f { c.accent_fg } else { c.fg2 }))
                            .child(f.label()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("form-{}", f.label())))
                            .flex_1()
                            .min_w_0()
                            .when(f.mono(), |d| d.font(t.fonts.mono.clone()))
                            .on_click(focus_it)
                            .child(text_box(t, value, f.placeholder(), focus == f, false)),
                    )
                    .when(
                        f == Field::Path && matches!(form.kind, FormKind::AddWorkspace { .. }),
                        |d| {
                            let choose =
                                self.projects_click(|app, cx| app.projects_choose_folder(cx));
                            d.child(
                                div().ml(px(8.0)).flex_none().child(
                                    Button::new(t, "projects-form-choose", "Browse…")
                                        .kind(ButtonKind::Secondary)
                                        .shortcut(key("⌘O", "⌃O"))
                                        .on_click(move |e, w, cx| choose(e, w, cx)),
                                ),
                            )
                        },
                    ),
            );
        }
        let error = form.error.as_ref().map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .child(format!("{}: {}", e.field.label(), e.message))
        });
        let hint = match form.kind {
            FormKind::NewProject => {
                "Tasks get keys from the prefix, like SHOP-12. It never changes."
            }
            FormKind::EditProject { .. } => "The key prefix never changes.",
            FormKind::AddWorkspace { .. } => {
                "Tako works in worktrees beside the checkout, so its own branch is left alone."
            }
            FormKind::Verify { .. } => {
                "Runs in the task's worktree before a merge, without a shell."
            }
        };
        let save = match form.kind {
            FormKind::NewProject => "Create project",
            FormKind::AddWorkspace { .. } => "Add workspace",
            _ => "Save",
        };
        let cancel_button = self.projects_click(|app, cx| app.projects_close(cx));
        let submit = self.projects_click(|app, cx| app.projects_submit(cx));
        let sheet = Sheet::new(t, form.title())
            .width(600.0)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(hint),
            )
            .child(grid)
            .children(error)
            .footer(
                div()
                    .flex_1()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child("Tab moves between fields"),
            )
            .footer(
                Button::new(t, "projects-form-cancel", "Cancel")
                    .kind(ButtonKind::Secondary)
                    .shortcut("esc")
                    .on_click(move |e, w, cx| cancel_button(e, w, cx)),
            )
            .footer(
                Button::new(
                    t,
                    "projects-form-save",
                    if form.submitting { "Saving…" } else { save },
                )
                .kind(ButtonKind::Primary)
                .disabled(form.submitting)
                .shortcut(key("⏎", "⏎"))
                .on_click(move |e, w, cx| submit(e, w, cx)),
            );
        Some(sheet.into_any_element())
    }
}

/// A section heading with a dim note and its keys at the right (Settings uses it).
pub(crate) fn section_title(
    t: &Arc<Theme>,
    title: &'static str,
    note: &'static str,
    keys: &'static str,
) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(8.0))
        .mt(px(6.0))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg))
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .text_size(px(t.sizes.small))
                .text_color(hsla(t.c.fg3))
                .child(note),
        )
        .child(
            div()
                .text_size(px(t.sizes.small))
                .text_color(hsla(t.c.fg3))
                .font(t.fonts.mono.clone())
                .child(keys),
        )
}
