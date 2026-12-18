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

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    ParentElement as _, PathPromptOptions, SharedString, StatefulInteractiveElement as _,
    Styled as _, div, px,
};
use serde_json::{Value, json};

use self::model::{Detail, Field, Form, FormKind, ListRow, WorkspaceCard};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::sheet::Sheet;
use crate::components::{hsla, wash};
use crate::connection::{Request, SetupCall};
use crate::keys::plain_key;
use crate::new_task::{chips, text_box};
use crate::shell::actions::key;
use crate::shell::nav::Destination;
use crate::store::Link;
use crate::theme::{Theme, parse_color};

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

    /// Asks for the workspace's folder with the system's folder picker (⌘O or Choose…).
    pub(crate) fn projects_choose_folder(&mut self, cx: &mut Context<Self>) {
        let adding = self
            .projects_ui
            .form
            .as_ref()
            .is_some_and(|f| !f.submitting && matches!(f.kind, FormKind::AddWorkspace { .. }));
        if !adding || self.native.is_none() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add Workspace".into()),
        });
        cx.spawn(async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                _ => {
                    let _gone = this.update(cx, |app, cx| {
                        app.toast(
                            "The folder picker isn't available here. Type or paste the path."
                                .into(),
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
                if let Some(form) = app.projects_ui.form.as_mut() {
                    form.set(Field::Path, &path.to_string_lossy());
                    form.focus_on(Field::Name);
                    cx.notify();
                }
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
                    if confirm.as_deref() == Some(d.id.as_str()) {
                        self.projects_send(
                            SetupCall::ArchiveProject(tako_proto::setup::IdParams {
                                id: d.id.clone(),
                            }),
                            cx,
                        );
                        self.projects_ui.selected = None;
                    } else {
                        self.projects_ui.confirm_archive = Some(d.id.clone());
                        self.toast(format!("Press x again to archive {}", d.name), cx);
                    }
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
        let nav = self.projects_nav(&t, &rows, detail.as_ref(), cx);
        let main = match (&self.store.setup, &detail) {
            (None, _) => StateView::loading(&t, "Reading projects…").into_any_element(),
            (Some(_), None) => StateView::empty(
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
            (Some(_), Some(d)) => self.projects_main(&t, d, cx),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(hsla(t.c.content))
            .child(nav)
            .child(div().flex_1().min_w_0().h_full().child(main))
            .children(self.projects_form_view(&t, cx))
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

    fn projects_nav(
        &self,
        t: &Arc<Theme>,
        rows: &[ListRow],
        detail: Option<&Detail>,
        _cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, r) in rows.iter().enumerate() {
            let on = detail.is_some_and(|d| d.id == r.id);
            let id = r.id.clone();
            let pick = self.projects_click(move |app, _| {
                app.projects_ui.selected = Some(id.clone());
                app.projects_ui.workspace = 0;
            });
            let dot = match r.status_code.as_str() {
                "in_progress" => c.green,
                "planned" => c.blue,
                "completed" => c.fg3,
                "cancelled" => c.red,
                _ => c.orange,
            };
            let plural = if r.workspaces == 1 { "" } else { "s" };
            list = list.child(
                div()
                    .id(("project-row", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .min_h(px(44.0))
                    .px(px(8.0))
                    .rounded(px(t.radii.control))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(key_badge(t, &r.key, on))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                                    .truncate()
                                    .child(r.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(t.sizes.small))
                                    .text_color(hsla(c.fg2))
                                    .truncate()
                                    .child(format!(
                                        "{} workspace{plural} · {}",
                                        r.workspaces, r.status
                                    )),
                            ),
                    )
                    .child(div().size(px(7.0)).rounded_full().bg(hsla(dot))),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(236.0))
            .h_full()
            .bg(hsla(c.win))
            .border_r_1()
            .border_color(hsla(c.line))
            .px(px(10.0))
            .py(px(14.0))
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Projects"),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(rows.len().to_string()),
                    ),
            )
            .child(
                div()
                    .id("project-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                Button::new(t, "projects-add", "Add project")
                    .kind(ButtonKind::Primary)
                    .shortcut("a")
                    .on_click(self.projects_click(|app, cx| {
                        app.projects_open(Form::new_project(), cx);
                    })),
            )
            .child(
                div()
                    .px(px(4.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(
                        "Agents are global. A project only picks which agents it tries first \
                         for each role.",
                    ),
            )
            .into_any_element()
    }

    fn projects_main(&self, t: &Arc<Theme>, d: &Detail, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let banner = d.workspaces.is_empty().then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(t.radii.panel))
                .bg(wash(c.orange, 0.10))
                .border_1()
                .border_color(wash(c.orange, 0.35))
                .child(div().size(px(7.0)).rounded_full().bg(hsla(c.orange)))
                .child(div().flex_1().text_color(hsla(c.fg)).child(
                    "Add a workspace before this project's first task. Tako checks for one when \
                     a task is created.",
                ))
                .child(Kbd::new(t, "w"))
        });
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(key_badge(t, &d.key, false))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(d.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg2))
                            .font(t.fonts.mono.clone())
                            .child(format!("Task keys look like {}-12", d.key)),
                    ),
            )
            .child(
                Button::new(t, "project-edit", "Edit")
                    .kind(ButtonKind::Secondary)
                    .shortcut("e")
                    .on_click(self.projects_click(|app, cx| {
                        if let Some(d) = app.projects_detail() {
                            app.projects_open(Form::edit_project(&d), cx);
                        }
                    })),
            )
            .child(
                Button::new(t, "project-archive", "Archive")
                    .kind(ButtonKind::Secondary)
                    .shortcut("x")
                    .on_click(self.projects_click(|app, cx| {
                        if let Some(d) = app.projects_detail() {
                            app.projects_ui.confirm_archive = Some(d.id.clone());
                            app.toast(format!("Press x again to archive {}", d.name), cx);
                        }
                    })),
            );
        let description = div()
            .text_color(hsla(if d.description.is_empty() {
                c.fg3
            } else {
                c.fg2
            }))
            .child(if d.description.is_empty() {
                "What the planner should know about this project · press e to add it".to_owned()
            } else {
                d.description.clone()
            });
        let status = chips(
            t,
            model::STATUSES.iter().map(|&(code, label)| {
                let id = d.id.clone();
                let set = self.projects_click(move |app, cx| {
                    app.projects_send(model::update(&id, "status", json!(code)), cx);
                });
                (SharedString::from(label), d.status == code, false, set)
            }),
        );
        let stepper = |label: &'static str, n: u32, ix: &'static str| {
            let id = d.id.clone();
            let set = self.projects_click(move |app, cx| {
                app.projects_send(model::update(&id, "max_parallel_tasks", json!(n)), cx);
            });
            div()
                .id(ix)
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .rounded(px(t.radii.input))
                .bg(hsla(c.raised2))
                .border_1()
                .border_color(hsla(c.line))
                .text_color(hsla(c.fg))
                .hover(|s| s.bg(hsla(c.hover)))
                .cursor_pointer()
                .on_click(set)
                .child(label)
        };
        let settings = div()
            .flex()
            .flex_row()
            .gap(px(14.0))
            .child(
                section_card(t)
                    .flex_1()
                    .child(caption(t, "Status", "s"))
                    .child(status),
            )
            .child(
                section_card(t)
                    .w(px(250.0))
                    .flex_none()
                    .child(caption(t, "Tasks at once", "+ −"))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(stepper(
                                "−",
                                d.parallel.saturating_sub(1).max(1),
                                "par-less",
                            ))
                            .child(
                                div()
                                    .min_w(px(22.0))
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .flex()
                                    .justify_center()
                                    .child(d.parallel.to_string()),
                            )
                            .child(stepper("+", (d.parallel + 1).min(50), "par-more"))
                            .child(
                                div()
                                    .text_size(px(t.sizes.small))
                                    .text_color(hsla(c.fg3))
                                    .child("the rest wait in the queue"),
                            ),
                    ),
            );
        div()
            .id("project-detail")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.0))
                    .max_w(px(940.0))
                    .px(px(28.0))
                    .pt(px(22.0))
                    .pb(px(30.0))
                    .children(banner)
                    .child(header)
                    .child(description)
                    .child(settings)
                    .child(section_title(
                        t,
                        "Workspaces",
                        "one git checkout each",
                        "[ ] pick · v verify",
                    ))
                    .child(self.workspace_grid(t, d, cx))
                    .child(section_title(
                        t,
                        "Default agents for this project",
                        "tried in this order",
                        "r row · 1–9 toggle",
                    ))
                    .child(self.agent_rows(t, d))
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(
                                "Changing an agent here changes it in every project. Edit \
                                 agents under Agents.",
                            ),
                    ),
            )
            .into_any_element()
    }

    fn workspace_grid(&self, t: &Arc<Theme>, d: &Detail, _cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let picked = self
            .projects_ui
            .workspace
            .min(d.workspaces.len().saturating_sub(1));
        let agent = d.agents.first().map_or("nova", |a| a.code.as_str());
        let mut tiles: Vec<AnyElement> = d
            .workspaces
            .iter()
            .enumerate()
            .map(|(i, w)| self.workspace_card(t, d, w, i, i == picked, agent))
            .collect();
        let id = d.id.clone();
        let add = self.projects_click(move |app, cx| {
            if let Some(d) = app.projects_detail().filter(|d| d.id == id) {
                app.projects_open(Form::add_workspace(&d), cx);
            }
        });
        tiles.push(
            div()
                .id("ws-add")
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.0))
                .min_h(px(96.0))
                .rounded(px(t.radii.window))
                .border_1()
                .border_dashed()
                .border_color(hsla(c.line2))
                .hover(|s| s.bg(hsla(c.hover)))
                .cursor_pointer()
                .on_click(add)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.fg))
                        .child("Add workspace")
                        .child(Kbd::new(t, "w")),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg3))
                        .child("Another repo: a service, the docs, infra"),
                )
                .into_any_element(),
        );
        let mut grid = div().flex().flex_col().gap(px(14.0));
        let mut tiles = tiles.into_iter();
        while let Some(first) = tiles.next() {
            let second = tiles
                .next()
                .unwrap_or_else(|| div().flex_1().into_any_element());
            grid = grid.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(14.0))
                    .child(first)
                    .child(second),
            );
        }
        grid.into_any_element()
    }

    fn workspace_card(
        &self,
        t: &Arc<Theme>,
        d: &Detail,
        w: &WorkspaceCard,
        i: usize,
        picked: bool,
        agent: &str,
    ) -> AnyElement {
        let c = &t.c;
        let colour = parse_color(&w.color).unwrap_or(c.accent);
        let (pill, pill_fg) = match w.status.as_str() {
            "active" => ("Active", c.green),
            "missing" => ("Missing", c.orange),
            _ => ("Archived", c.fg3),
        };
        let field = |label: &'static str, value: String, mono: bool, dim: bool| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(74.0))
                        .flex_none()
                        .text_color(hsla(c.fg3))
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(mono, |d| d.font(t.fonts.mono.clone()).text_size(px(11.5)))
                        .text_color(hsla(if dim { c.fg3 } else { c.fg }))
                        .truncate()
                        .child(value),
                )
        };
        let wi = i;
        let pick = self.projects_click(move |app, _| app.projects_ui.workspace = wi);
        let card = w.clone();
        let edit_verify = self.projects_click(move |app, cx| {
            app.projects_ui.workspace = wi;
            app.projects_open(Form::verify(&card), cx);
        });
        let verify_note = if w.verify_own { "" } else { " (default)" };
        div()
            .id(("ws-card", i))
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .p(px(14.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(if picked { c.accent_ring } else { c.line }))
            .text_size(px(12.0))
            .on_click(pick)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .mb(px(3.0))
                    .child(div().size(px(12.0)).rounded(px(4.0)).bg(hsla(colour)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(t.sizes.ui))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(w.name.clone()),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .h(px(18.0))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .bg(wash(pill_fg, 0.14))
                            .text_size(px(11.0))
                            .text_color(hsla(pill_fg))
                            .child(pill),
                    ),
            )
            .child(field("Short code", w.short_code.clone(), true, false))
            .child(field("Path", w.path.clone(), true, false))
            .child(field("Branch", w.branch.clone(), true, false))
            .child(
                div()
                    .id(("ws-verify", i))
                    .rounded(px(t.radii.chip))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(edit_verify)
                    .child(field(
                        "Verify",
                        format!("{}{verify_note}", w.verify),
                        true,
                        !w.verify_own,
                    )),
            )
            .child(field(
                "About",
                if w.about.is_empty() {
                    "The planner reads this to pick workspaces".to_owned()
                } else {
                    w.about.clone()
                },
                false,
                w.about.is_empty(),
            ))
            .child(
                div()
                    .mt(px(3.0))
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child(format!(
                        "Handles look like {agent}@{}-12.{}",
                        d.key, w.short_code
                    )),
            )
            .into_any_element()
    }

    fn agent_rows(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let focused = self.projects_ui.role;
        let row =
            |ix: usize, label: &'static str, items: AnyElement, note: Option<&'static str>| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .py(px(9.0))
                    .when(ix > 0, |d| d.border_t_1().border_color(hsla(c.line)))
                    .child(
                        div()
                            .w(px(110.0))
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(if focused == ix { c.accent_fg } else { c.fg2 }))
                            .child(label),
                    )
                    .child(div().flex_1().min_w_0().child(items))
                    .children(note.map(|n| {
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(n)
                    }))
            };
        let lead = chips(
            t,
            d.agents.iter().enumerate().map(|(i, a)| {
                let id = d.id.clone();
                let on = d.lead.as_deref() == Some(a.id.as_str());
                let agent = a.id.clone();
                let set = self.projects_click(move |app, cx| {
                    let value = if on { Value::Null } else { json!(agent) };
                    app.projects_send(model::update(&id, "lead_agent_id", value), cx);
                });
                let label = if focused == 0 && i < 9 {
                    format!("{}  {}", i + 1, a.name)
                } else {
                    a.name.clone()
                };
                (SharedString::from(label), on, false, set)
            }),
        );
        let mut card = section_card(t)
            .gap(px(0.0))
            .py(px(4.0))
            .child(row(0, "Lead", lead, None));
        for (ri, r) in d.roles.iter().enumerate() {
            let ix = ri + 1;
            let items = chips(
                t,
                r.offered.iter().enumerate().map(|(i, a)| {
                    let order = r.chosen.iter().position(|(_, id)| *id == a.id);
                    let agent = a.id.clone();
                    let detail = d.clone();
                    let set = self.projects_click(move |app, cx| {
                        if let Some(call) = model::toggle_role(&detail, ri, &agent) {
                            app.projects_send(call, cx);
                        }
                    });
                    let label = match order {
                        Some(n) => format!("{}. {}", n + 1, a.name),
                        None if focused == ix && i < 9 => format!("{}  {}", i + 1, a.name),
                        None => a.name.clone(),
                    };
                    (SharedString::from(label), order.is_some(), false, set)
                }),
            );
            let note = if r.chosen.is_empty() {
                Some("any agent with this role")
            } else {
                None
            };
            card = card.child(row(ix, r.label, items, note));
        }
        card.into_any_element()
    }

    /// The open form, as a sheet over the screen.
    fn projects_form_view(&self, t: &Arc<Theme>, _cx: &mut Context<Self>) -> Option<AnyElement> {
        let form = self.projects_ui.form.as_ref()?;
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
                                    Button::new(t, "projects-form-choose", "Choose…")
                                        .kind(ButtonKind::Secondary)
                                        .shortcut(key("⌘O", "Ctrl+O"))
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
        let cancel_sheet = self.projects_click(|app, cx| app.projects_close(cx));
        let cancel_button = self.projects_click(|app, cx| app.projects_close(cx));
        let submit = self.projects_click(|app, cx| app.projects_submit(cx));
        let sheet = Sheet::new(t, form.title())
            .width(600.0)
            .on_dismiss(move |e, w, cx| cancel_sheet(e, w, cx))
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
        Some(
            div()
                .id("projects-form")
                .absolute()
                .inset_0()
                .child(sheet)
                .into_any_element(),
        )
    }
}

/// The project's key in a small rounded badge (the design's `.pjic`).
fn key_badge(t: &Arc<Theme>, key: &str, on: bool) -> impl IntoElement {
    let c = &t.c;
    let short: String = key.chars().take(2).collect();
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(px(t.radii.control))
        .bg(hsla(if on { c.accent } else { c.raised2 }))
        .border_1()
        .border_color(hsla(if on { c.accent } else { c.line }))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if on { gpui::white() } else { hsla(c.fg2) })
        .child(short)
}

/// A raised panel the settings and agent rows sit in.
pub(crate) fn section_card(t: &Arc<Theme>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(14.0))
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

/// A card's small caption with its key.
fn caption(t: &Arc<Theme>, text: &'static str, keys: &'static str) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(t.sizes.small))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg2))
                .child(text),
        )
        .child(Kbd::new(t, keys))
}

/// A section heading with a dim note and its keys at the right.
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
