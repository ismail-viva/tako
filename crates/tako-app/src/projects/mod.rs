//! Projects (step 7.10): the project list on the left, and the chosen project in three tabs.
//! Overview has its settings, its workspaces (one git checkout each) and the agents it tries first
//! for each role; Sources is where its tasks come from and Delivery what happens when one is done.
//! Changes go to takod's `project.*`, `workspace.add`, `role_default.*`, `source.*` and
//! `setting.set`, the calls the CLI makes. Settings draws Sources and Delivery and takes their
//! keys.
//!
//! Keys (the `projects` rows of Settings, Keybindings, but for moving and digits): t shows the next tab, and [ and ] pick a project on Sources and
//! Delivery, where j/k move through their rows. On Overview j/k or ↓/↑ pick a project, n adds a project, w adds a
//! workspace, e edits the name and description, + and - change tasks at
//! once, [ and ] pick a workspace card and v edits its verify command, r picks the lead or a role
//! row and 1 to 9 toggle that row's agents, x archives (after a confirmation popup).

pub(crate) mod model;
#[cfg(test)]
mod tests;
mod view;

use crate::components::reveal::Reveal;
use crate::confirm::{Confirm, ConfirmAction};
use crate::selection::SelectText as _;
use std::sync::Arc;

use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, IntoElement, Keystroke, PathPromptOptions,
    Styled as _, div, px,
};
use serde_json::{Value, json};

use self::model::{Detail, Field, Form, FormKind, ListRow};
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::connection::{Request, SetupCall};
use crate::keys::{list_step, plain_key};
use crate::parts::Part;
use crate::shell::nav::Destination;
use crate::store::Link;
use crate::theme::Theme;

/// A chosen project's tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// Its fields, workspaces and default agents.
    #[default]
    Overview,
    /// Where its tasks come from.
    Sources,
    /// What happens once a task is done.
    Delivery,
}

impl Tab {
    /// Every tab, in order.
    pub(crate) const ALL: [Self; 3] = [Self::Overview, Self::Sources, Self::Delivery];

    /// Its label.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Sources => "Sources",
            Self::Delivery => "Delivery",
        }
    }
}

/// What the Projects screen remembers between frames.
#[derive(Debug, Default)]
pub(crate) struct ProjectsState {
    /// The chosen project's id.
    pub(crate) selected: Option<String>,
    /// Keeps that project's row in view.
    reveal: Reveal,
    /// A new project's key: chosen once takod's list has it.
    pub(crate) select_key: Option<String>,
    /// The tab on show.
    pub(crate) tab: Tab,
    /// The chosen workspace card.
    pub(crate) workspace: usize,
    /// The focused agent row: 0 is the lead, then the roles.
    pub(crate) role: usize,
    /// The workspace cards show their merge, deploy and workflow settings too.
    pub(crate) more: bool,
    /// The open form.
    pub(crate) form: Option<Form>,
    /// The window's app, for click handlers.
    weak: Option<gpui::WeakEntity<TakoApp>>,
}

type OnClick = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

impl TakoApp {
    /// Whether Projects is what shows.
    pub(crate) fn on_projects(&self) -> bool {
        self.shell.destination == Destination::Projects && !self.on_detail()
    }

    /// The project rows, once read.
    fn project_rows(&self) -> Vec<ListRow> {
        self.store
            .setup
            .as_deref()
            .map(|s| model::list(s, self.show_archived))
            .unwrap_or_default()
    }

    /// Where a project's tasks and agents stand now.
    fn project_progress(&self, id: &str) -> model::Progress {
        model::progress(
            id,
            self.store.board.as_ref().map_or(&[], |b| &b.tasks),
            self.store.summary.as_ref().map_or(&[], |s| &s.sessions),
        )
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
        model::detail_with(self.store.setup.as_deref()?, &picked, self.show_archived)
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
        if self.usage_prices_done(&result, cx)
            || self.agents_done(&result, cx)
            || self.wf_form_done(&result, cx)
            || self.settings_done(&result, cx)
        {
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
            Err(e) => self.toast_error(format!("Not saved: {e}"), cx),
        }
    }

    /// Shows `tab`; a form left open on another one closes.
    pub(crate) fn projects_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.projects_ui.tab != tab {
            self.settings_close(cx);
            self.settings_ui.row = 0;
            self.projects_ui.tab = tab;
        }
        cx.notify();
    }

    /// Opens `form` (closes any other), on the tab it belongs to.
    fn projects_open(&mut self, form: Form, cx: &mut Context<Self>) {
        self.projects_ui.tab = Tab::Overview;
        self.projects_ui.form = Some(form.opened());
        cx.notify();
    }

    /// Goes to Projects with the form for a new one open.
    pub(crate) fn add_project(&mut self, cx: &mut Context<Self>) {
        self.go_main(Destination::Projects, cx);
        self.projects_open(Form::new_project(), cx);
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
    pub(crate) fn projects_close(&mut self, cx: &mut Context<Self>) {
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
        self.browse(false, "Add Workspace", cx, |app, path, _| {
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
        fill: impl FnOnce(&mut Self, String, &mut Context<Self>) + 'static,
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
                fill(app, path.to_string_lossy().into_owned(), cx);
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
            self.drop_form(crate::confirm::OpenForm::Project, cx);
            return true;
        }
        if let Some(form) = self.projects_ui.form.as_mut()
            && !form.submitting
            && crate::keys::form_clipboard(form, ks, cx)
        {
            cx.notify();
            return true;
        }
        if let Some(form) = self.projects_ui.form.as_mut()
            && !form.submitting
            && form.edit_key(ks)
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

    /// Whether a project's own page shows, not its Sources or Delivery.
    pub(crate) fn on_projects_overview(&self) -> bool {
        self.on_projects() && self.projects_ui.tab == Tab::Overview
    }

    /// Picks the project `by` rows down the list.
    pub(crate) fn projects_move(&mut self, by: isize) {
        let rows = self.project_rows();
        let at = self
            .projects_detail()
            .and_then(|d| rows.iter().position(|r| r.id == d.id))
            .unwrap_or(0);
        if let Some(r) = rows.get(crate::keys::wrap(at, by, rows.len())) {
            self.projects_pick(&r.id);
            self.projects_ui.reveal.follow(by);
        }
    }

    /// One of Projects' fixed keys; true when it was used.
    pub(crate) fn projects_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        let detail = self.projects_detail();
        let overview = self.projects_ui.tab == Tab::Overview;
        // On the other tabs the list keys move in the tab's own list.
        let step = match key.as_str() {
            _ if overview => list_step(ks),
            "]" => Some(1),
            "[" => Some(-1),
            _ => None,
        };
        if let Some(by) = step {
            self.projects_move(by);
            cx.notify();
            return true;
        }
        match key.as_str() {
            // The digits pick a section in Settings; here only 0 does something.
            n if !overview => {
                let section = n != "0" && n.chars().all(|c| c.is_ascii_digit());
                return !section && self.settings_key(ks, cx);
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

    /// Runs a `projects.` command; false for one the tab on show doesn't have.
    pub(crate) fn projects_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        let detail = self.projects_detail();
        match (verb, self.projects_ui.tab) {
            ("next_tab", _) => {
                let at = Tab::ALL.iter().position(|t| *t == self.projects_ui.tab);
                let next = Tab::ALL[(at.unwrap_or(0) + 1) % Tab::ALL.len()];
                if detail.is_some() {
                    self.projects_tab(next, cx);
                }
            }
            (_, Tab::Sources) => return self.sources_run(verb, cx),
            (_, Tab::Delivery) => return false,
            ("new", _) => self.projects_open(Form::new_project(), cx),
            ("workspace", _) => {
                if let Some(d) = &detail {
                    self.projects_open(Form::add_workspace(d), cx);
                }
            }
            ("edit", _) => {
                if let Some(d) = &detail {
                    self.projects_open(Form::edit_project(d), cx);
                }
            }
            ("more" | "fewer", _) => {
                if let Some(d) = &detail {
                    let n = if verb == "fewer" {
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
            ("verify", _) => {
                let card = detail
                    .as_ref()
                    .and_then(|d| d.workspaces.get(self.projects_ui.workspace));
                if let Some(card) = card {
                    let form = Form::workspace(card, model::Field::Verify);
                    self.projects_open(form, cx);
                }
            }
            ("agents", _) => {
                self.projects_ui.role = (self.projects_ui.role + 1) % (model::ROWS + 1)
            }
            ("archive", _) => self.archive_selected(cx),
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
    pub(crate) fn projects_view(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.projects_ui.weak = Some(cx.entity().downgrade());
        self.settings_ui.weak = Some(cx.entity().downgrade());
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
        let width = f32::from(window.viewport_size().width);
        let small = width < view::NAV_ROOM;
        let room = width - self.sidebar_width() - view::nav_width(small);
        let nav = self.projects_nav(&t, &rows, picked, small);
        let main = match (&self.store.setup, &detail, new_project) {
            (None, _, _) => StateView::loading(&t, "Reading projects…").into_any_element(),
            (Some(_), _, Some(_)) => self.projects_main(&t, &Detail::blank(), room),
            (Some(_), None, None) => StateView::empty(
                &t,
                "No projects yet",
                "A project holds tasks and the git repos they change.",
            )
            .action(
                Button::new(&t, "projects-empty-add", "Add project")
                    .kind(ButtonKind::Primary)
                    .shortcut(self.keys_of("projects.new@projects"))
                    .on_click(self.projects_click(|app, cx| {
                        app.projects_open(Form::new_project(), cx);
                    })),
            )
            .into_any_element(),
            (Some(_), Some(d), None) => match self.projects_ui.tab {
                Tab::Overview => self.projects_main(&t, d, room),
                Tab::Sources => self.projects_pane(&t, self.sources_view(&t)),
                Tab::Delivery => {
                    let rows = self.settings_keys_view(&t, crate::settings::model::DELIVERY);
                    self.projects_pane(&t, rows)
                }
            },
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .child(self.part(Part::List, div().flex_none().h_full().child(nav)))
            .child(self.part(Part::Detail, div().flex_1().min_w_0().h_full().child(main)))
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
        self.settings_ui.row = 0;
        if self.pane_form().is_some_and(|f| !f.submitting) {
            self.settings_ui.form = None;
        }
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
        if let Some(form) = self
            .projects_ui
            .form
            .as_mut()
            .filter(|f| f.kind == FormKind::NewProject)
        {
            form.focus_on(field);
            return;
        }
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

    /// Asks before archiving the workspace `id`, or brings an archived one back.
    pub(crate) fn projects_archive_workspace(
        &mut self,
        id: &str,
        name: &str,
        archived: bool,
        cx: &mut Context<Self>,
    ) {
        let call = SetupCall::SetArchived(tako_proto::setup::ArchiveSetParams {
            table: "workspace".into(),
            id: id.to_owned(),
            archived: !archived,
        });
        if archived {
            self.projects_send(call, cx);
            return;
        }
        self.ask(
            Confirm {
                title: format!("Archive {name}?").into(),
                body: "New tasks can't pick it. Its folder and branches stay on disk, and you can \
                       un-archive it later."
                    .into(),
                label: "Archive workspace".into(),
                danger: true,
                action: ConfirmAction::Setup(call),
            },
            cx,
        );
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
