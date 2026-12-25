//! Settings, Workflows: the list of workflows and the editor of the open one.
//!
//! The list has the built-in workflows (read only; Duplicate makes a global or project copy) and
//! yours. Enter opens one in the editor ([`crate::workflow_editor`]): its three graphs, one per
//! profile, with stages, groups and edges. Every change saves the draft at once through takod's
//! `workflow.save`; Publish makes it an immutable version that new runs use, while running
//! tracks keep the version they started on. The dry run walks the graph on show as a sample
//! task would.
//!
//! Under the workflows the list has the roles and the stage types a graph may name
//! ([`crate::workflow_editor::lists`]): Tako's own are read only, yours are made, copied,
//! changed and archived here.
//!
//! Keys in the list: j k move, Enter opens a workflow or one of your roles or stage types, u
//! and U make a global or project copy of a workflow, u a copy of a role or stage type, n a new
//! one, x archives. In the form Tab moves, Ctrl+Enter saves and Esc closes. The editor's keys
//! are in [`crate::workflow_editor::keys`].

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use tako_proto::setup::{DryRun, WorkflowDuplicateParams, WorkflowSaveParams, WorkflowView};

use crate::app::TakoApp;
use crate::components::badge::{StatusBadge, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::card::Card;
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::connection::SetupCall;
use crate::keys::TextForm;
use crate::new_task::text_box;
use crate::selection::SelectText as _;
use crate::theme::Theme;
use crate::workflow_editor::lists::{self, Item, ItemForm, What};
use crate::workflow_editor::model::Editor;

/// A call the pane sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    /// Save the draft document.
    Save(WorkflowSaveParams),
    /// Publish the draft.
    Publish(String),
    /// Drop the draft.
    Discard(String),
    /// Copy a definition.
    Duplicate(WorkflowDuplicateParams),
}

/// What the Workflows pane remembers.
#[derive(Debug, Default)]
pub(crate) struct WorkflowsUi {
    /// The list row.
    pub(crate) row: usize,
    /// The open definition's read.
    pub(crate) open: Option<WorkflowView>,
    /// The open definition, as it is edited.
    pub(crate) ed: Option<Editor>,
    /// The editor has the keys (else the list does).
    pub(crate) editing: bool,
    /// In the editor, the inspector has the keys (else the graph does).
    pub(crate) inspecting: bool,
    /// The inspector's focused field.
    pub(crate) field: usize,
    /// The text being typed into a text field.
    pub(crate) typing: Option<String>,
    /// The last dry run.
    pub(crate) dry: Option<DryRun>,
    /// The node a new edge starts from, while its end is picked.
    pub(crate) edge_from: Option<String>,
    /// The stages marked to become a group.
    pub(crate) marked: Vec<String>,
    /// The selected template is shown as its receiver reads it.
    pub(crate) preview: bool,
    /// Which thing that blocks publishing the bar shows.
    pub(crate) blocker: usize,
    /// takod's next read replaces what is being edited (after a refused save or a dropped
    /// draft).
    pub(crate) reload: bool,
    /// How wide the graph's room was when it was last drawn, to fit the graph into it.
    pub(crate) fit: std::rc::Rc<std::cell::Cell<f32>>,
    /// How wide the editor was when it was last drawn, to lay it out in columns or stacked.
    pub(crate) page: std::rc::Rc<std::cell::Cell<f32>>,
    /// Keeps what is selected in the graph in view.
    pub(crate) canvas: crate::components::reveal::Reveal,
    /// Keeps the end of a template being typed in view.
    pub(crate) text: crate::components::reveal::Reveal,
    /// The open form of a role or stage type.
    pub(crate) form: Option<ItemForm>,
    /// The role or stage type to select once takod's rows have it (the one just made).
    pub(crate) pick: Option<(What, String)>,
}

/// A text field of one line, for the clipboard keys.
struct OneLine<'a>(&'a mut String);

impl TextForm for OneLine<'_> {
    fn type_text(&mut self, text: &str) {
        self.0.push_str(&text.replace(['\n', '\r'], " "));
    }
    fn field_text(&self) -> Option<String> {
        Some(self.0.clone())
    }
    fn clear_field(&mut self) {
        self.0.clear();
    }
}

/// Text of several lines being typed, for the clipboard keys and the editor.
pub(crate) struct Typing<'a>(pub(crate) &'a mut String);

impl TextForm for Typing<'_> {
    fn type_text(&mut self, text: &str) {
        self.0.push_str(text);
    }
    fn field_text(&self) -> Option<String> {
        Some(self.0.clone())
    }
    fn clear_field(&mut self) {
        self.0.clear();
    }
    fn multiline(&self) -> bool {
        true
    }
}

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// A built-in template.
    pub(crate) builtin: bool,
    /// `Global`, `Project`...
    pub(crate) scope: String,
    /// Has a published version.
    pub(crate) published: bool,
    /// Archived.
    pub(crate) archived: bool,
}

/// The definitions, templates first, then yours by name; task-level copies left out, archived
/// ones too unless asked for.
pub(crate) fn entries(rows: &[Value], archived: bool) -> Vec<Entry> {
    let live = |r: &Value| r.get("archived_at").is_none_or(Value::is_null);
    let mut out: Vec<Entry> = rows
        .iter()
        .filter(|r| archived || live(r))
        .filter(|r| {
            !matches!(
                r.get("scope").and_then(Value::as_str),
                Some("task" | "source" | "workspace")
            )
        })
        .filter(|r| r.get("template_code").and_then(Value::as_str) != Some("legacy"))
        .filter_map(|r| {
            Some(Entry {
                id: r.get("id")?.as_str()?.to_owned(),
                name: r.get("name")?.as_str()?.to_owned(),
                builtin: matches!(r.get("is_builtin"), Some(Value::Bool(true)))
                    || r.get("is_builtin").and_then(Value::as_i64) == Some(1),
                scope: status_label(r.get("scope").and_then(Value::as_str).unwrap_or("global")),
                published: r.get("current_version_id").is_some_and(|v| !v.is_null()),
                archived: !live(r),
            })
        })
        .collect();
    out.sort_by(|a, b| b.builtin.cmp(&a.builtin).then_with(|| a.name.cmp(&b.name)));
    out
}

impl TakoApp {
    pub(crate) fn wf_send(&mut self, req: Request, cx: &mut Context<Self>) {
        if !self.control.as_ref().is_some_and(|c| c.send(req)) {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// The list, from the setup rows.
    pub(crate) fn wf_entries(&self) -> Vec<Entry> {
        self.store
            .setup
            .as_ref()
            .map(|s| entries(&s.workflows, self.show_archived))
            .unwrap_or_default()
    }

    /// The roles and stage types under the workflows, in list order.
    pub(crate) fn wf_items(&self) -> Vec<Item> {
        self.store.setup.as_ref().map_or_else(Vec::new, |s| {
            let mut all = lists::roles(s, self.show_archived);
            all.extend(lists::stage_types(s, self.show_archived));
            all
        })
    }

    /// The list's row: the one just made once it is there, else the one moved to.
    pub(crate) fn wf_row(&self) -> usize {
        let flows = self.wf_entries().len();
        let made = self.workflows.pick.as_ref().and_then(|(what, code)| {
            self.wf_items()
                .iter()
                .position(|i| i.what == *what && &i.code == code)
        });
        let rows = flows + self.wf_items().len();
        made.map_or(self.workflows.row, |i| flows + i)
            .min(rows.saturating_sub(1))
    }

    /// The role or stage type the list's row is on.
    pub(crate) fn wf_item(&self) -> Option<Item> {
        let at = self.wf_row().checked_sub(self.wf_entries().len())?;
        self.wf_items().into_iter().nth(at)
    }

    /// Opens the form of a new role or stage type: a copy of the row's when `copy`.
    fn wf_new_item(&mut self, copy: bool, cx: &mut Context<Self>) {
        let Some(item) = self.wf_item() else {
            self.toast("Move to a role or a stage type first".into(), cx);
            return;
        };
        self.workflows.form = Some(if copy {
            ItemForm::copy(&item)
        } else {
            ItemForm::new(item.what)
        });
        cx.notify();
    }

    /// Opens the form that changes the row's role or stage type, when it is yours.
    fn wf_edit_item(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.wf_item() else {
            return;
        };
        if item.builtin {
            self.toast(
                format!(
                    "{} is built in and read only: u makes your own copy",
                    item.name
                ),
                cx,
            );
        } else if item.archived {
            self.toast(format!("{} is archived", item.name), cx);
        } else {
            self.workflows.form = Some(ItemForm::edit(&item));
        }
        cx.notify();
    }

    /// Asks before archiving the row's role or stage type.
    fn wf_archive_item(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.wf_item() else {
            return;
        };
        if item.builtin {
            self.toast(format!("{} is built in and stays", item.name), cx);
            return;
        }
        if item.archived {
            self.toast(format!("{} is already archived", item.name), cx);
            return;
        }
        self.ask(
            Confirm {
                title: format!("Archive the {} {}?", item.what.noun(), item.name).into(),
                body: "Workflows can no longer pick it. takod refuses while an agent or a \
                       workflow still names it."
                    .into(),
                label: "Archive".into(),
                danger: true,
                action: ConfirmAction::Setup(lists::archive_call(&item)),
            },
            cx,
        );
    }

    /// Checks the open form and sends it.
    pub(crate) fn wf_form_save(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.workflows.form.as_mut().filter(|f| !f.sending) else {
            return;
        };
        match form.call() {
            Ok(call) => {
                form.error = None;
                let made = matches!(
                    call,
                    SetupCall::CreateRole(_) | SetupCall::CreateStageType(_)
                )
                .then(|| (form.what, form.code()));
                form.sending = true;
                if self.projects_send(call, cx) {
                    self.workflows.pick = made;
                } else if let Some(form) = self.workflows.form.as_mut() {
                    form.sending = false;
                }
            }
            Err((field, why)) => {
                if let Some(i) = form.fields.iter().position(|(f, _)| *f == field) {
                    form.focus = i;
                }
                form.error = Some(why);
            }
        }
        cx.notify();
    }

    /// takod's answer while the form waits for one; true when it was the form's.
    pub(crate) fn wf_form_done(
        &mut self,
        result: &Result<String, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = self.workflows.form.as_mut().filter(|f| f.sending) else {
            return false;
        };
        form.sending = false;
        match result {
            Ok(text) => {
                self.workflows.form = None;
                self.toast(text.clone(), cx);
            }
            Err(why) => {
                form.error = Some(why.clone());
                self.workflows.pick = None;
            }
        }
        cx.notify();
        true
    }

    /// A key while the form is open: all of them are the form's.
    fn wf_form_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let m = ks.modifiers;
        let Some(form) = self.workflows.form.as_mut() else {
            return;
        };
        if form.sending {
            return;
        }
        let several = form.focused().multiline();
        if let Some(text) = form.text_mut() {
            let used = if several {
                crate::keys::form_clipboard(&mut Typing(text), ks, cx)
            } else {
                crate::keys::form_clipboard(&mut OneLine(text), ks, cx)
            };
            if used {
                cx.notify();
                return;
            }
        }
        match ks.key.as_str() {
            "escape" => self.workflows.form = None,
            "enter" if m.control || m.platform => self.wf_form_save(cx),
            "tab" => form.step(if m.shift { -1 } else { 1 }),
            "up" if !several => form.step(-1),
            "down" if !several => form.step(1),
            "enter" if several => {
                if let Some(text) = form.text_mut() {
                    text.push('\n');
                }
            }
            "enter" => {
                if form.focus + 1 == form.fields.len() {
                    self.wf_form_save(cx);
                } else {
                    form.step(1);
                }
            }
            "backspace" => {
                if let Some(text) = form.text_mut() {
                    text.pop();
                }
            }
            _ => {
                if let Some(ch) = crate::keys::typed(ks) {
                    form.error = None;
                    if let Some(text) = form.text_mut() {
                        text.push_str(ch);
                    }
                }
            }
        }
        cx.notify();
    }

    /// The workflow the archive key acts on: the open one in the editor, else the list's row.
    pub(crate) fn wf_chosen(&self) -> Option<Entry> {
        let list = self.wf_entries();
        match self.workflows.open.as_ref() {
            Some(open) if self.workflows.editing => list.into_iter().find(|e| e.id == open.id),
            _ => list.into_iter().nth(self.wf_row()),
        }
    }

    /// Forgets what the editor was in the middle of.
    pub(crate) fn wf_settle(&mut self) {
        let w = &mut self.workflows;
        w.typing = None;
        w.inspecting = false;
        w.field = 0;
        w.edge_from = None;
        w.marked.clear();
        w.preview = false;
        w.blocker = 0;
    }

    fn wf_open(&mut self, cx: &mut Context<Self>) {
        let list = self.wf_entries();
        let Some(e) = list.get(self.workflows.row) else {
            return;
        };
        self.wf_settle();
        self.workflows.editing = true;
        self.workflows.dry = None;
        self.workflows.reload = true;
        self.wf_send(Request::WorkflowGet(e.id.clone()), cx);
        cx.notify();
    }

    /// Leaves the editor for the list.
    pub(crate) fn wf_close(&mut self, cx: &mut Context<Self>) {
        self.wf_settle();
        self.workflows.editing = false;
        self.workflows.dry = None;
        cx.notify();
    }

    /// takod's read of a definition.
    pub(crate) fn workflow_result(
        &mut self,
        result: Result<Box<WorkflowView>, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(v) => {
                if let Some(i) = self.wf_entries().iter().position(|e| e.id == v.id) {
                    self.workflows.row = i;
                }
                let force = std::mem::take(&mut self.workflows.reload);
                let read = match self.workflows.ed.as_mut().filter(|ed| ed.id == v.id) {
                    Some(ed) => ed.sync(&v, force),
                    None => Editor::open(&v).map(|ed| self.workflows.ed = Some(ed)),
                };
                match read {
                    Ok(()) => {
                        self.workflows.open = Some(*v);
                        self.workflows.editing = true;
                    }
                    Err(e) => self.toast_error(e, cx),
                }
            }
            Err(e) => self.toast_error(format!("Can't read the workflow: {e}"), cx),
        }
        cx.notify();
    }

    /// takod's answer to a save, publish, discard or copy: a toast, then a fresh read.
    pub(crate) fn workflow_done(
        &mut self,
        result: Result<(String, String), String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(ed) = self.workflows.ed.as_mut() {
            ed.answered();
        }
        match result {
            Ok((id, text)) => {
                if !text.is_empty() {
                    self.toast(text, cx);
                }
                // A copy is opened in place of what it was made from.
                if self.workflows.ed.as_ref().is_some_and(|ed| ed.id != id) {
                    self.wf_settle();
                    self.workflows.dry = None;
                }
                self.wf_send(Request::WorkflowGet(id), cx);
            }
            Err(e) => {
                self.toast_error(format!("Not saved: {e}"), cx);
                self.workflows.reload = true;
                if let Some(id) = self.workflows.open.as_ref().map(|o| o.id.clone()) {
                    self.wf_send(Request::WorkflowGet(id), cx);
                }
            }
        }
    }

    /// The dry run's answer.
    pub(crate) fn dry_run_result(
        &mut self,
        result: Result<DryRun, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(d) => self.workflows.dry = Some(d),
            Err(e) => self.toast_error(format!("Can't run it: {e}"), cx),
        }
        cx.notify();
    }

    /// Copies the open workflow (in the editor) or the list's row: a global copy, or one for
    /// the current project.
    pub(crate) fn wf_use_template(&mut self, project: bool, cx: &mut Context<Self>) {
        let Some(e) = self.wf_chosen() else {
            return;
        };
        let scope_id = if project {
            match self.current_project_id() {
                Some(p) => p,
                None => {
                    self.toast("Pick a project first".into(), cx);
                    return;
                }
            }
        } else {
            String::new()
        };
        let name = if e.builtin {
            e.name.clone()
        } else {
            format!("{} copy", e.name)
        };
        self.wf_send(
            Request::Workflow(Call::Duplicate(WorkflowDuplicateParams {
                id: e.id,
                name,
                scope: if project { "project" } else { "global" }.into(),
                scope_id,
            })),
            cx,
        );
    }

    /// The current project's id, if one is picked.
    fn current_project_id(&self) -> Option<String> {
        self.current_project().map(|p| p.id.clone())
    }

    /// A key on the Workflows pane; true when it was used.
    pub(crate) fn workflows_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.workflows.editing {
            return self.editor_key(ks, cx);
        }
        if self.workflows.form.is_some() {
            self.wf_form_key(ks, cx);
            return true;
        }
        let m = ks.modifiers;
        if m.platform || m.control {
            return false;
        }
        // The row just made is where the keys go on from.
        self.workflows.row = self.wf_row();
        self.workflows.pick = None;
        if let Some(by) = crate::keys::list_step(ks) {
            let n = self.wf_entries().len() + self.wf_items().len();
            self.workflows.row = crate::keys::wrap(self.workflows.row, by, n);
            self.settings_ui.reveal.follow(by);
            cx.notify();
            return true;
        }
        let typed = crate::keys::plain_key(ks).unwrap_or_else(|| ks.key.clone());
        let item = self.wf_item().is_some();
        match typed.as_str() {
            "enter" | "l" | "right" if item => self.wf_edit_item(cx),
            "u" if item => self.wf_new_item(true, cx),
            "x" if item => self.wf_archive_item(cx),
            "n" => self.wf_new_item(false, cx),
            "enter" | "l" | "right" => self.wf_open(cx),
            "u" => self.wf_use_template(false, cx),
            "U" => self.wf_use_template(true, cx),
            "x" => self.archive_selected(cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn wf_ask_discard(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.workflows.open.as_ref() else {
            return;
        };
        if !open.is_draft {
            self.toast(format!("{} has no draft", open.name), cx);
            return;
        }
        let (id, name) = (open.id.clone(), open.name.clone());
        let back = open.current_version.map_or_else(
            || "It has no published version, so it is left empty.".to_owned(),
            |v| format!("It goes back to v{v}, the published version."),
        );
        self.ask(
            Confirm {
                title: format!("Drop the draft of {name}?").into(),
                body: format!("Every unpublished change is lost. {back}").into(),
                label: "Drop draft".into(),
                danger: true,
                action: ConfirmAction::DiscardDraft { id },
            },
            cx,
        );
    }

    /// Runs a confirmed discard.
    pub(crate) fn wf_discard(&mut self, id: String, cx: &mut Context<Self>) {
        self.wf_send(Request::Workflow(Call::Discard(id)), cx);
    }

    // ---------- drawing ----------

    /// The pane.
    pub(crate) fn workflows_view(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> AnyElement {
        let list = self.wf_entries();
        let c = &t.c;
        let focused_list = !self.workflows.editing;
        let at = self.wf_row();
        let row = |i: usize, e: &Entry| {
            let on = i == at;
            div()
                .id(("wf", i))
                .children(self.settings_ui.reveal.mark(on && focused_list))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
                .flex_none()
                .px(px(8.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .when(on, |d| {
                    d.bg(hsla(if focused_list { c.sel } else { c.hover }))
                })
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .child(
                    Icon::new(if e.builtin { path::BOOK } else { path::RULES }, c.fg3).size(13.0),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg))
                        .child(e.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child(if e.archived {
                            "Archived".to_owned()
                        } else if e.builtin {
                            "Built-in".to_owned()
                        } else if e.published {
                            e.scope.clone()
                        } else {
                            format!("{} · draft", e.scope)
                        }),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.workflows.row = i;
                    app.workflows.pick = None;
                    app.workflows.form = None;
                    app.wf_open(cx);
                }))
        };
        let items = self.wf_items();
        let first_item = list.len();
        let item_row = |n: usize, item: &Item| {
            let i = first_item + n;
            let on = i == at;
            div()
                .id(("wf-item", i))
                .children(self.settings_ui.reveal.mark(on && focused_list))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
                .flex_none()
                .px(px(8.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .when(on, |d| d.bg(hsla(c.sel)))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .child(match item.what {
                    What::Role => div()
                        .w(px(13.0))
                        .flex()
                        .justify_center()
                        .child(div().size(px(7.0)).rounded_full().bg(hsla(
                            crate::workflow_editor::view::role_color(t, &item.code),
                        )))
                        .into_any_element(),
                    What::StageType => Icon::new(path::GRIP, c.fg3).size(13.0).into_any_element(),
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg))
                        .child(item.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child(if item.archived {
                            "Archived"
                        } else if item.builtin {
                            "Built-in"
                        } else {
                            "Yours"
                        }),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.workflows.row = i;
                    app.workflows.pick = None;
                    app.workflows.form = None;
                    cx.notify();
                }))
        };
        let templates = list.iter().enumerate().filter(|(_, e)| e.builtin);
        let yours: Vec<(usize, &Entry)> = list
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.builtin)
            .collect();
        let caption = |text: &'static str| {
            div()
                .flex_none()
                .px(px(8.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg3))
                .child(text)
        };
        if self.workflows.editing
            && let (Some(open), Some(ed)) = (&self.workflows.open, &self.workflows.ed)
        {
            return self.editor_view(t, open, ed, cx);
        }
        let left = div()
            .id("wf-list")
            .w(px(260.0))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(self.settings_ui.reveal.handle())
            .pb(px(22.0))
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(caption("Built-in"))
            .children(templates.map(|(i, e)| row(i, e)))
            .child(caption("Your workflows"))
            .when(yours.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(8.0))
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .whitespace_normal()
                        .child(
                            "None yet. Pick a built-in workflow and press u to make your own copy.",
                        ),
                )
            })
            .children(yours.into_iter().map(|(i, e)| row(i, e)))
            .child(caption("Roles"))
            .children(
                items
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| i.what == What::Role)
                    .map(|(n, i)| item_row(n, i)),
            )
            .child(caption("Stage types"))
            .children(
                items
                    .iter()
                    .enumerate()
                    .filter(|(_, i)| i.what == What::StageType)
                    .map(|(n, i)| item_row(n, i)),
            );
        let right = match (&self.workflows.form, self.wf_item()) {
            (Some(form), _) => self.wf_form_view(t, form, cx),
            (None, Some(item)) => self.wf_item_view(t, &item, cx),
            (None, None) => Card::new(t)
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg2))
                        .whitespace_normal()
                        .child("Press Enter on a workflow to open it. Built-in workflows are read only: u makes a global copy, U one for the current project."),
                )
                .into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(left)
            .child(
                div()
                    .id("wf-detail")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .pb(px(22.0))
                    .child(right),
            )
            .into_any_element()
    }
}

impl TakoApp {
    /// A role or stage type, read only, with what can be done to it.
    fn wf_item_view(&self, t: &Arc<Theme>, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let part = |label: &'static str, body: &str, mono: bool| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg3))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(if body.is_empty() { c.fg3 } else { c.fg }))
                        .when(mono, |d| d.font(t.fonts.mono.clone()))
                        .whitespace_normal()
                        .child(if body.is_empty() {
                            "Nothing written".to_owned()
                        } else {
                            body.to_owned()
                        }),
                )
        };
        let noun = item.what.noun();
        let note = match (item.builtin, item.what) {
            (true, What::Role) => {
                "A built-in role: read only. Duplicate it to start a role of your own."
            }
            (true, What::StageType) => {
                "A built-in stage type: read only. Duplicate it to start one of your own."
            }
            (false, What::Role) => {
                "Your role. A stage or group picks it, and the agent with this role does the work."
            }
            (false, What::StageType) => {
                "Your stage type. It is in the editor's palette under Stages."
            }
        };
        let mut buttons = div().flex().flex_row().flex_wrap().gap(px(8.0));
        if !item.builtin && !item.archived {
            buttons = buttons.child(
                Button::new(t, "wf-item-edit", "Edit")
                    .kind(ButtonKind::Primary)
                    .icon(path::EDIT)
                    .shortcut("⏎")
                    .on_click(cx.listener(|app, _, _, cx| app.wf_edit_item(cx))),
            );
        }
        buttons = buttons
            .child(
                Button::new(t, "wf-item-copy", "Duplicate")
                    .kind(ButtonKind::Secondary)
                    .icon(path::LAYERS)
                    .shortcut("u")
                    .on_click(cx.listener(|app, _, _, cx| app.wf_new_item(true, cx))),
            )
            .child(
                Button::new(t, "wf-item-new", format!("New {noun}"))
                    .kind(ButtonKind::Secondary)
                    .icon(path::PLUS)
                    .shortcut("n")
                    .on_click(cx.listener(|app, _, _, cx| app.wf_new_item(false, cx))),
            );
        if !item.builtin && !item.archived {
            buttons = buttons.child(
                Button::new(t, "wf-item-archive", "Archive")
                    .kind(ButtonKind::Plain)
                    .shortcut("x")
                    .on_click(cx.listener(|app, _, _, cx| app.wf_archive_item(cx))),
            );
        }
        let mut card = Card::new(t)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(item.name.clone()),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .rounded(px(4.0))
                            .bg(hsla(c.hover))
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg2))
                            .child(item.code.clone()),
                    )
                    .child(div().text_size(px(11.0)).text_color(hsla(c.fg3)).child(
                        if item.archived {
                            "Archived"
                        } else if item.builtin {
                            "Built-in, read only"
                        } else {
                            "Yours"
                        },
                    )),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .whitespace_normal()
                    .child(note),
            );
        match item.what {
            What::Role => card = card.child(part("DESCRIPTION", &item.about, false)),
            What::StageType if !item.builtin => {
                card = card.child(part("GUIDANCE", &item.about, false)).child(part(
                    "PASSES ON",
                    &item.passes,
                    true,
                ));
            }
            What::StageType => {}
        }
        card.child(buttons).into_any_element()
    }

    /// The form of a new or changed role or stage type.
    fn wf_form_view(&self, t: &Arc<Theme>, form: &ItemForm, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let rows = form.fields.iter().enumerate().map(|(i, (field, text))| {
            let on = i == form.focus;
            let (label, hint) = form.label(*field);
            let note = match field {
                lists::Field::Code => "Workflows store it, so it never changes",
                lists::Field::Passes => {
                    "One field a line, as key: what to write in it. A ! after the key makes it \
                     required."
                }
                _ => "",
            };
            div()
                .id(("wf-form-field", i))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .cursor_pointer()
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(form) = app.workflows.form.as_mut() {
                        form.focus = i;
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(if on { c.fg2 } else { c.fg3 }))
                                .child(label.to_uppercase()),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(hsla(c.fg3))
                                .child(note),
                        ),
                )
                .child(
                    div()
                        .when(
                            matches!(field, lists::Field::Code | lists::Field::Passes),
                            |d| d.font(t.fonts.mono.clone()),
                        )
                        .child(text_box(t, text, hint, on, field.multiline())),
                )
        });
        let saving = form.sending;
        Card::new(t)
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(form.title()),
            )
            .children(rows)
            .children(form.error.as_ref().map(|e| {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.red))
                    .whitespace_normal()
                    .child(SharedString::from(e.clone()))
            }))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Button::new(t, "wf-form-save", if saving { "Saving…" } else { "Save" })
                            .kind(ButtonKind::Primary)
                            .disabled(saving)
                            .shortcut("Ctrl+⏎")
                            .on_click(cx.listener(|app, _, _, cx| app.wf_form_save(cx))),
                    )
                    .child(
                        Button::new(t, "wf-form-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.workflows.form = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg3))
                            .child("Tab moves between fields"),
                    ),
            )
            .into_any_element()
    }
}

/// The dry run's two walks and what it found wrong.
pub(crate) fn dry_view(t: &Arc<Theme>, d: &DryRun) -> AnyElement {
    let c = &t.c;
    let path_row = |title: &'static str, steps: &[String]| {
        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for (i, s) in steps.iter().enumerate() {
            if i > 0 {
                row = row.child(Icon::new(path::FORWARD, c.fg3).size(11.0));
            }
            let col = if s.ends_with(" fails") || s.starts_with("Blocked") {
                c.red
            } else if s == "Done" {
                c.green
            } else {
                c.fg2
            };
            row = row.child(
                div()
                    .px(px(7.0))
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .rounded(px(5.0))
                    .bg(wash(col, 0.12))
                    .text_size(px(11.5))
                    .text_color(hsla(col))
                    .child(s.clone()),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child(title),
            )
            .child(row)
    };
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .pt(px(10.0))
        .border_t_1()
        .border_color(hsla(c.line))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg))
                        .child("Dry run"),
                )
                .child(if d.problems.is_empty() {
                    StatusBadge::new(t, "passed")
                        .label("Ready to publish")
                        .into_any_element()
                } else {
                    StatusBadge::new(t, "failed")
                        .label(format!("{} problems", d.problems.len()))
                        .into_any_element()
                }),
        )
        .children(d.problems.iter().map(|p| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .whitespace_normal()
                .child(SharedString::from(p.clone()))
        }))
        .child(path_row("Every stage passes", &d.happy))
        .child(path_row(
            "The first stage that can fail fails once",
            &d.with_failure,
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn templates_come_first_and_task_copies_stay_out() {
        let rows = vec![
            json!({"id": "1", "name": "Zed", "scope": "global", "is_builtin": 0, "current_version_id": null}),
            json!({"id": "2", "name": "TDD", "scope": "global", "is_builtin": 1, "current_version_id": "v"}),
            json!({"id": "3", "name": "Mine", "scope": "task", "is_builtin": 0}),
            json!({"id": "4", "name": "Legacy pipeline", "scope": "global", "is_builtin": 1, "template_code": "legacy"}),
            json!({"id": "5", "name": "Old", "scope": "global", "is_builtin": 0, "archived_at": 5}),
        ];
        assert!(
            entries(&rows, true)
                .iter()
                .any(|e| e.name == "Old" && e.archived)
        );
        let e = entries(&rows, false);
        assert_eq!(
            e.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["TDD", "Zed"]
        );
        assert!(e[0].builtin && !e[1].published);
    }
}
