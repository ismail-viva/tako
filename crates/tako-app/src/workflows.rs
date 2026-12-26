//! Settings, Workflows: the list of workflows beside the one its row is on.
//!
//! Moving over the list shows each workflow at once, its three graphs under each other and what
//! is selected in them below ([`crate::workflow_editor`]). The built-in ones are read only: a
//! copy, global or for one project, is yours to change. Changes stay in the app until you save
//! them (Ctrl+Enter), which stores the draft through takod's `workflow.save`; Publish (Ctrl+
//! Shift+Enter) saves what isn't saved and makes the draft an immutable version that new runs
//! use, while running tracks keep the version they started on. What isn't saved is kept while
//! Tako is open, and closing Tako asks about it.
//!
//! The list's last two rows are the roles and the stage types a graph may name
//! ([`crate::workflow_editor::lists`]): Tako's own are read only, yours are made, copied,
//! changed and archived here.
//!
//! Keys in the list: j k move, Enter goes into the graphs (or the roles), d and D make a global
//! or project copy of a workflow, t runs the dry run, x archives. In the roles and stage types
//! j k move, n makes one, d copies one, Enter changes one of yours, Esc goes back; in their
//! form Tab moves, Ctrl+Enter saves and Esc closes. The editor's keys are in
//! [`crate::workflow_editor::keys`].

use std::collections::HashMap;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use tako_core::workflow::{Profile, templates};
use tako_proto::setup::{DryRun, WorkflowDuplicateParams, WorkflowSaveParams, WorkflowView};

use crate::app::TakoApp;
use crate::components::badge::{Kbd, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::card::Card;
use crate::components::hsla;
use crate::components::icon::{Icon, path};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::connection::SetupCall;
use crate::keys::TextForm;
use crate::new_task::text_box;
use crate::selection::SelectText as _;
use crate::theme::Theme;
use crate::workflow_editor::keys::{GAP, LIST};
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

/// Which call takod answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Done {
    /// A save of this definition's draft.
    Save(String),
    /// Its publishing.
    Publish(String),
    /// Its draft was dropped.
    Discard(String),
    /// A copy was made.
    Duplicate,
}

impl Call {
    /// What its answer is an answer to.
    pub(crate) fn done(&self) -> Done {
        match self {
            Self::Save(p) => Done::Save(p.id.clone()),
            Self::Publish(id) => Done::Publish(id.clone()),
            Self::Discard(id) => Done::Discard(id.clone()),
            Self::Duplicate(_) => Done::Duplicate,
        }
    }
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
    /// The definition and profile a dry run was asked of, until it is answered.
    pub(crate) dry_of: Option<(String, Profile)>,
    /// The node a new edge starts from, while its end is picked.
    pub(crate) edge_from: Option<String>,
    /// The stages marked to become a group.
    pub(crate) marked: Vec<String>,
    /// The selected template is shown as its receiver reads it.
    pub(crate) preview: bool,
    /// Which thing that blocks publishing the bar shows.
    pub(crate) blocker: usize,
    /// The definition whose next read replaces what is being edited (after a dropped draft).
    pub(crate) reload: Option<String>,
    /// The workflows shown before, as they were left: their unsaved changes and what undo has.
    pub(crate) kept: HashMap<String, (WorkflowView, Editor)>,
    /// The definition last asked for, so each is asked for once.
    pub(crate) asked: Option<String>,
    /// Why the one asked for can't be read.
    pub(crate) failed: Option<String>,
    /// The copy just made, to show once takod has it.
    pub(crate) made: Option<String>,
    /// The definition to publish once its save is stored.
    pub(crate) publish_next: Option<String>,
    /// Close Tako once every save is stored.
    pub(crate) closing: bool,
    /// The menu that adds a stage is open, on this row.
    pub(crate) adding: Option<usize>,
    /// The list is open over the workflow, where a narrow window shows it as one line.
    pub(crate) menu: bool,
    /// The row of the open list of roles or stage types.
    pub(crate) item: usize,
    /// That list has the keys (else the list of workflows does).
    pub(crate) in_items: bool,
    /// The list of what the focused field can be is open, on this row.
    pub(crate) choosing: Option<usize>,
    /// Keeps that list's row in view.
    pub(crate) options: crate::components::reveal::Reveal,
    /// Keeps the list's row in view.
    pub(crate) list: crate::components::reveal::Reveal,
    /// Keeps what is selected in view, down the page.
    pub(crate) canvas: crate::components::reveal::Reveal,
    /// The same along its graph, where that is wider than the page.
    pub(crate) lane: crate::components::reveal::Reveal,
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
    /// The project it is for, when it is for one.
    project: Option<String>,
    /// The one a task gets when nothing else says which.
    generic: bool,
    /// Its place among the built-in ones.
    rank: usize,
}

/// The definitions, yours by name, then the built-in ones in their own order; task-level copies
/// left out, archived ones too unless asked for.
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
        .filter_map(|r| {
            let code = r.get("template_code").and_then(Value::as_str);
            Some(Entry {
                rank: templates::ALL
                    .iter()
                    .position(|t| Some(t.code) == code)
                    .unwrap_or(usize::MAX),
                generic: code == Some(templates::GENERIC),
                project: (r.get("scope").and_then(Value::as_str) == Some("project"))
                    .then(|| r.get("scope_id")?.as_str().map(str::to_owned))
                    .flatten(),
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
    out.sort_by(|a, b| {
        let rank = |e: &Entry| e.builtin.then_some(e.rank);
        rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name))
    });
    out
}

impl TakoApp {
    pub(crate) fn wf_send(&mut self, req: Request, cx: &mut Context<Self>) -> bool {
        let sent = self.control.as_ref().is_some_and(|c| c.send(req));
        if !sent {
            self.toast_error("Can't reach takod".into(), cx);
        }
        sent
    }

    /// Sends the changes of the workflow `id` to be stored; they stay unsaved when that fails.
    pub(crate) fn wf_store(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(save) = self.wf_editor(id).map(Editor::save) else {
            return;
        };
        let sent = match save {
            Ok(params) => {
                let sent = self.wf_send(Request::Workflow(Call::Save(params)), cx);
                if !sent && let Some(ed) = self.wf_editor(id) {
                    ed.answered(false);
                }
                sent
            }
            Err(e) => {
                self.toast_error(e, cx);
                false
            }
        };
        if !sent {
            (self.workflows.closing, self.workflows.publish_next) = (false, None);
        }
        cx.notify();
    }

    /// The list, from the setup rows.
    pub(crate) fn wf_entries(&self) -> Vec<Entry> {
        self.store
            .setup
            .as_ref()
            .map(|s| entries(&s.workflows, self.show_archived))
            .unwrap_or_default()
    }

    /// Which list the row under the workflows opens, when the row is on one of the two.
    pub(crate) fn wf_what(&self) -> Option<What> {
        match self.wf_row().checked_sub(self.wf_entries().len())? {
            0 => Some(What::Role),
            _ => Some(What::StageType),
        }
    }

    /// The roles or the stage types.
    pub(crate) fn wf_items(&self, what: What) -> Vec<Item> {
        self.store
            .setup
            .as_ref()
            .map_or_else(Vec::new, |s| match what {
                What::Role => lists::roles(s, self.show_archived),
                What::StageType => lists::stage_types(s, self.show_archived),
            })
    }

    /// The list's row: the workflow on show while its graphs have the keys, else the one moved
    /// to. After the workflows come the roles and the stage types.
    pub(crate) fn wf_row(&self) -> usize {
        let list = self.wf_entries();
        let w = &self.workflows;
        if w.editing
            && let Some(open) = &w.open
            && let Some(i) = list.iter().position(|e| e.id == open.id)
        {
            return i;
        }
        w.row.min(list.len() + 1)
    }

    /// The row of the open list of roles or stage types: the one just made once it is there,
    /// else the one moved to.
    pub(crate) fn wf_item_row(&self, what: What) -> usize {
        let items = self.wf_items(what);
        let made = self.workflows.pick.as_ref().and_then(|(kind, code)| {
            items
                .iter()
                .position(|i| *kind == what && i.what == what && &i.code == code)
        });
        made.unwrap_or(self.workflows.item)
            .min(items.len().saturating_sub(1))
    }

    /// The role or stage type its list's row is on.
    pub(crate) fn wf_item(&self) -> Option<Item> {
        let what = self.wf_what()?;
        self.wf_items(what).into_iter().nth(self.wf_item_row(what))
    }

    /// Moves the list to row `i`; what it is on is shown by the next frame.
    pub(crate) fn wf_go(&mut self, i: usize, cx: &mut Context<Self>) {
        self.wf_commit(cx);
        self.wf_settle();
        let w = &mut self.workflows;
        (w.row, w.item) = (i, 0);
        (w.editing, w.in_items, w.menu) = (false, false, false);
        w.pick = None;
        w.form = None;
        cx.notify();
    }

    /// Has the workflow the list's row is on read and shown. Each frame asks, so whatever moved
    /// the row (a key, a click, takod's rows) needs to do nothing else.
    pub(crate) fn wf_sync(&mut self, cx: &mut Context<Self>) {
        let list = self.wf_entries();
        // A copy is shown as soon as it is made, and its row once takod's list has it.
        if let Some(id) = self.workflows.made.clone()
            && let Some(i) = list.iter().position(|e| e.id == id)
        {
            self.workflows.made = None;
            self.workflows.row = i;
            self.workflows.list.follow(1);
        }
        let row = list.get(self.wf_row()).map(|e| e.id.clone());
        let Some(id) = self.workflows.made.clone().or(row) else {
            return;
        };
        let w = &mut self.workflows;
        if w.open.as_ref().is_some_and(|o| o.id == id) || w.asked.as_ref() == Some(&id) {
            return;
        }
        let editing = w.editing && w.made.as_ref() == Some(&id);
        self.wf_settle();
        let w = &mut self.workflows;
        if let (Some(open), Some(ed)) = (w.open.take(), w.ed.take()) {
            w.kept.insert(open.id.clone(), (open, ed));
        }
        if let Some((open, ed)) = w.kept.remove(&id) {
            (w.open, w.ed) = (Some(open), Some(ed));
        }
        w.editing = editing;
        w.canvas.top();
        w.lane.top();
        w.failed = None;
        w.asked = Some(id.clone());
        self.wf_send(Request::WorkflowGet(id), cx);
    }

    /// The workflow `id` as it is being edited, on show or not.
    fn wf_editor(&mut self, id: &str) -> Option<&mut Editor> {
        let w = &mut self.workflows;
        match &mut w.ed {
            Some(ed) if ed.id == id => Some(ed),
            _ => w.kept.get_mut(id).map(|(_, ed)| ed),
        }
    }

    /// Whether the workflow `id` has changes that aren't saved.
    pub(crate) fn wf_unsaved(&self, id: &str) -> bool {
        let w = &self.workflows;
        w.ed.as_ref()
            .filter(|ed| ed.id == id)
            .or_else(|| w.kept.get(id).map(|(_, ed)| ed))
            .is_some_and(Editor::dirty)
    }

    /// The names of the workflows with changes that aren't saved, or aren't stored yet.
    pub(crate) fn wf_unsaved_names(&self) -> Vec<String> {
        let w = &self.workflows;
        let shown = w.open.iter().zip(&w.ed);
        let mut out: Vec<String> = shown
            .chain(w.kept.values().map(|(open, ed)| (open, ed)))
            .filter(|(_, ed)| ed.dirty() || ed.saving())
            .map(|(open, _)| open.name.clone())
            .collect();
        out.sort();
        out
    }

    /// Opens the form of a new role or stage type: a copy of the row's when `copy`.
    pub(crate) fn wf_new_item(&mut self, copy: bool, cx: &mut Context<Self>) {
        let Some(item) = self.wf_item() else {
            self.toast(
                "Go to Roles or Stage types to make one; d copies a workflow".into(),
                cx,
            );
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
                    "{} is built in and read only: d makes your own copy",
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
    pub(crate) fn wf_archive_item(&mut self, cx: &mut Context<Self>) {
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
            "escape" => self.drop_form(crate::confirm::OpenForm::Workflow, cx),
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
        self.wf_entries().into_iter().nth(self.wf_row())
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
        (w.adding, w.choosing) = (None, None);
        w.dry = None;
    }

    /// Gives the graphs the keys, with something selected in them.
    pub(crate) fn wf_enter(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_mut() else {
            return;
        };
        ed.begin();
        self.workflows.menu = false;
        self.workflows.editing = true;
        cx.notify();
    }

    /// Gives the keys back to the list.
    pub(crate) fn wf_close(&mut self, cx: &mut Context<Self>) {
        self.workflows.row = self.wf_row();
        self.wf_settle();
        self.workflows.editing = false;
        self.workflows.list.follow(1);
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
                let force = self.workflows.reload.as_ref() == Some(&v.id);
                if force {
                    self.workflows.reload = None;
                }
                if self.workflows.asked.as_ref() != Some(&v.id) {
                    // One you have left since: only what is kept of it is brought up to date.
                    if let Some((open, ed)) = self.workflows.kept.get_mut(&v.id)
                        && ed.sync(&v, force).is_ok()
                    {
                        *open = *v;
                    }
                    return;
                }
                let read = match self.workflows.ed.as_mut().filter(|ed| ed.id == v.id) {
                    Some(ed) => ed.sync(&v, force),
                    None => Editor::open(&v).map(|mut ed| {
                        ed.begin();
                        self.workflows.ed = Some(ed);
                    }),
                };
                match read {
                    Ok(()) => self.workflows.open = Some(*v),
                    Err(e) => self.workflows.failed = Some(e),
                }
            }
            Err(e) => self.workflows.failed = Some(format!("Can't read the workflow: {e}")),
        }
        cx.notify();
    }

    /// takod's answer to a save, publish, discard or copy: a toast, then a fresh read.
    pub(crate) fn workflow_done(
        &mut self,
        what: &Done,
        result: Result<(String, String), String>,
        cx: &mut Context<Self>,
    ) {
        if let Done::Save(id) = what
            && let Some(ed) = self.wf_editor(id)
        {
            ed.answered(result.is_ok());
        }
        let publish = match what {
            Done::Save(id) => self.workflows.publish_next.take_if(|next| next == id),
            _ => None,
        };
        match result {
            Ok((id, text)) => {
                if !text.is_empty() {
                    self.toast(text, cx);
                }
                match what {
                    // A copy is shown in place of what it was made from.
                    Done::Duplicate => {
                        self.workflows.made = Some(id);
                        self.workflows.editing = true;
                    }
                    Done::Save(_) if publish.is_some() => {
                        self.wf_send(Request::Workflow(Call::Publish(id)), cx);
                    }
                    _ => {
                        self.wf_send(Request::WorkflowGet(id), cx);
                    }
                }
                if self.workflows.closing && self.wf_unsaved_names().is_empty() {
                    cx.quit();
                }
            }
            Err(e) => {
                // What you changed stays, to be saved again.
                let head = match what {
                    Done::Save(_) => "Not saved",
                    Done::Publish(_) => "Not published",
                    Done::Discard(_) => "Not dropped",
                    Done::Duplicate => "Not copied",
                };
                self.workflows.closing = false;
                self.workflows.reload = None;
                self.toast_error(format!("{head}: {e}"), cx);
                if let Done::Publish(id) = what {
                    // It may have been saved just before: that is news to the header.
                    self.wf_send(Request::WorkflowGet(id.clone()), cx);
                }
            }
        }
        cx.notify();
    }

    /// The dry run's answer.
    pub(crate) fn dry_run_result(
        &mut self,
        result: Result<DryRun, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(d) => {
                // You may look at something else by now, or have changed it.
                let w = &mut self.workflows;
                let now = w.ed.as_ref().map(|ed| (ed.id.clone(), ed.profile));
                if w.dry_of.take().is_some_and(|of| Some(of) == now) {
                    w.dry = Some(d);
                    w.canvas.follow(1);
                }
            }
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
        if self.wf_unsaved(&e.id) {
            self.toast(
                format!("Save {} first, so the copy has your changes", e.name),
                cx,
            );
            return;
        }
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
        let name = format!("{} copy", e.name);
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
        let typed = crate::keys::plain_key(ks).unwrap_or_else(|| ks.key.clone());
        if let (true, Some(what)) = (self.workflows.in_items, self.wf_what()) {
            // The row just made is where the keys go on from.
            self.workflows.item = self.wf_item_row(what);
            self.workflows.pick = None;
            if let Some(by) = crate::keys::list_step(ks) {
                let n = self.wf_items(what).len();
                self.workflows.item = crate::keys::wrap(self.workflows.item, by, n);
                self.workflows.canvas.follow(by);
            } else {
                match typed.as_str() {
                    "enter" => self.wf_edit_item(cx),
                    "escape" | "h" | "left" => self.workflows.in_items = false,
                    _ => return false,
                }
            }
            cx.notify();
            return true;
        }
        if let Some(by) = crate::keys::list_step(ks) {
            let n = self.wf_entries().len() + 2;
            let to = crate::keys::wrap(self.wf_row(), by, n);
            let menu = self.workflows.menu;
            self.wf_go(to, cx);
            self.workflows.menu = menu;
            self.workflows.list.follow(by);
            return true;
        }
        match typed.as_str() {
            "enter" | "tab" | "l" | "right" => {
                self.workflows.menu = false;
                if self.wf_what().is_some() {
                    self.workflows.in_items = true;
                } else {
                    self.wf_enter(cx);
                }
            }
            "escape" if self.workflows.menu => self.workflows.menu = false,
            "escape" if self.workflows.dry.take().is_some() => {}
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Asks before the changes since the published version go: the draft, and what isn't saved.
    pub(crate) fn wf_ask_discard(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.workflows.open.as_ref() else {
            return;
        };
        if !open.is_draft {
            // Nothing takod has goes: undo alone brings it back, so nothing is asked.
            let text = if self.workflows.ed.as_mut().is_some_and(Editor::revert) {
                format!(
                    "{} is as published again: undo brings your changes back",
                    open.name
                )
            } else {
                format!("{} has no changes to drop", open.name)
            };
            self.wf_settle();
            self.toast(text, cx);
            return;
        }
        let Some(v) = open.current_version else {
            self.toast(
                format!(
                    "{} was never published, so there is nothing to go back to",
                    open.name
                ),
                cx,
            );
            return;
        };
        let (id, name) = (open.id.clone(), open.name.clone());
        self.ask(
            Confirm {
                title: format!("Drop the changes to {name}?").into(),
                body: format!(
                    "It goes back to version {v}, the published one. Undo brings your changes \
                     back while Tako is open."
                )
                .into(),
                label: "Drop changes".into(),
                danger: true,
                action: ConfirmAction::DiscardDraft { id },
            },
            cx,
        );
    }

    /// Runs a confirmed discard.
    pub(crate) fn wf_discard(&mut self, id: String, cx: &mut Context<Self>) {
        self.wf_settle();
        self.workflows.reload = Some(id.clone());
        self.wf_send(Request::Workflow(Call::Discard(id)), cx);
    }

    /// Before Tako closes: true when nothing would be lost; else asks, and the window stays.
    pub(crate) fn wf_may_close(&mut self, cx: &mut Context<Self>) -> bool {
        // A field still being typed counts as a change.
        self.wf_commit(cx);
        let names = self.wf_unsaved_names();
        if names.is_empty() {
            return true;
        }
        let what = match names.as_slice() {
            [one] => one.clone(),
            all => format!("{} workflows", all.len()),
        };
        let has = if names.len() == 1 {
            "It has"
        } else {
            "They have"
        };
        self.ask(
            Confirm {
                title: format!("Save {what} before closing Tako?").into(),
                body: format!(
                    "{has} changes that are not saved. Your agents keep working either way."
                )
                .into(),
                label: "Save and close".into(),
                danger: false,
                action: ConfirmAction::SaveAndClose,
            },
            cx,
        );
        false
    }

    /// Saves every workflow with changes; Tako closes once takod has them all.
    pub(crate) fn wf_save_and_close(&mut self, cx: &mut Context<Self>) {
        let w = &mut self.workflows;
        w.closing = true;
        let ids: Vec<String> =
            w.ed.iter()
                .chain(w.kept.values().map(|(_, ed)| ed))
                .filter(|ed| ed.dirty())
                .map(|ed| ed.id.clone())
                .collect();
        for id in ids {
            self.wf_store(&id, cx);
        }
    }

    // ---------- drawing ----------

    /// The pane: the list beside what its row is on, or as one line over it in a narrow window.
    pub(crate) fn workflows_view(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let main = match self.wf_what() {
            Some(what) => self.wf_items_view(t, what, cx),
            None => match (&self.workflows.open, &self.workflows.ed) {
                (Some(open), Some(ed)) => self.editor_view(t, open, ed, cx),
                _ => div()
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg3))
                    .child(match &self.workflows.failed {
                        Some(why) => why.clone(),
                        None => "Reading the workflow…".to_owned(),
                    })
                    .into_any_element(),
            },
        };
        let heading = div()
            .flex_none()
            .text_size(px(20.0))
            .font_weight(FontWeight(650.0))
            .text_color(hsla(c.fg))
            .child("Workflows");
        let main = div().flex_1().min_w_0().min_h_0().child(main);
        if self.wf_room().1 {
            div()
                .size_full()
                .flex()
                .flex_row()
                .gap(px(GAP))
                .child(
                    div()
                        .w(px(LIST))
                        .flex_none()
                        .h_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(heading)
                        .child(
                            div()
                                .id("wf-list")
                                // As far out as its rows' own padding, so names line up with
                                // the heading.
                                .mx(px(-8.0))
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(self.workflows.list.handle())
                                .pb(px(22.0))
                                .child(self.wf_list(t, cx)),
                        ),
                )
                .child(main.h_full())
                .into_any_element()
        } else {
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(heading)
                .child(self.wf_picker(t, cx))
                .child(main)
                .into_any_element()
        }
    }

    /// The names of the task types whose tasks get the workflow `id` when nothing else says so.
    fn wf_types(&self, id: &str) -> Vec<String> {
        let setup = self.store.setup.as_deref();
        setup
            .map(|s| crate::settings::flow::type_rows(s, None))
            .unwrap_or_default()
            .into_iter()
            .filter(|r| !r.archived && r.workflow.as_deref() == Some(id))
            .map(|r| r.name)
            .collect()
    }

    /// Whether some task type gives its tasks the workflow `id`.
    pub(crate) fn wf_in_use(&self, id: &str) -> bool {
        !self.wf_types(id).is_empty()
    }

    /// Which tasks use a workflow, as its row says it.
    fn wf_used_by(&self, e: &Entry) -> String {
        if e.archived {
            return "Archived".to_owned();
        }
        let setup = self.store.setup.as_deref();
        let types = self.wf_types(&e.id);
        let types = types.join(", ");
        if e.builtin {
            return match (e.generic, types.is_empty()) {
                (true, _) => "Anything else".to_owned(),
                (false, true) => "When you pick it".to_owned(),
                (false, false) => types,
            };
        }
        let place = e.project.as_ref().and_then(|id| {
            let rows = &setup?.projects;
            let row = rows.iter().find(|p| p["id"].as_str() == Some(id))?;
            row["name"].as_str().map(str::to_owned)
        });
        match (types.is_empty(), place) {
            (true, None) => e.scope.clone(),
            (true, Some(place)) => format!("In {place}"),
            (false, None) => types,
            (false, Some(place)) => format!("{types} in {place}"),
        }
    }

    /// Every row: your workflows, the built-in ones, the roles and the stage types.
    fn wf_list(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> Div {
        let c = &t.c;
        let list = self.wf_entries();
        let at = self.wf_row();
        // Lit while it has the keys; dimmer once they are in what it shows.
        let held = !self.workflows.editing && !self.workflows.in_items;
        let row = |i: usize, name: String| {
            let on = i == at;
            div()
                .id(("wf", i))
                .role(gpui::Role::ListItem)
                .aria_label(name.clone())
                .aria_selected(on)
                .children(self.workflows.list.mark(on))
                .relative()
                .flex_none()
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .when(on, |d| d.bg(hsla(if held { c.sel } else { c.hover })))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .on_click(cx.listener(move |app, _, _, cx| app.wf_go(i, cx)))
        };
        let text = |s: String| {
            div()
                .truncate()
                .text_size(px(12.5))
                .text_color(hsla(c.fg))
                .child(s)
        };
        let flow = |(i, e): (usize, &Entry)| {
            row(i, e.name.clone())
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(text(e.name.clone()))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.0))
                                .text_color(hsla(c.fg3))
                                .child(self.wf_used_by(e)),
                        ),
                )
                .when(self.wf_unsaved(&e.id), |d| {
                    d.child(crate::workflow_editor::view::dot(c.orange, 7.0))
                })
        };
        let caption = |text: &'static str| {
            div()
                .flex_none()
                .px(px(8.0))
                .pt(px(8.0))
                .pb(px(2.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg3))
                .child(text)
        };
        let yours: Vec<(usize, &Entry)> = list
            .iter()
            .enumerate()
            .filter(|(_, e)| !e.builtin)
            .collect();
        let none = yours.is_empty();
        let built = list.iter().enumerate().filter(|(_, e)| e.builtin);
        let counted = |i: usize, name: &'static str, what: What| {
            row(i, name.to_owned())
                .flex()
                .flex_row()
                .items_center()
                .child(div().flex_1().child(text(name.to_owned())))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child(self.wf_items(what).len().to_string()),
                )
        };
        let mut out = div().flex().flex_col();
        if !none {
            out = out
                .child(caption("Yours"))
                .children(yours.into_iter().map(flow));
        }
        out = out.child(caption("Built-in")).children(built.map(flow));
        if none {
            out = out.child(caption("Yours")).child(
                div()
                    .px(px(8.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .whitespace_normal()
                    .child("None yet. Make a copy of one to change it."),
            );
        }
        out.child(
            div()
                .flex_none()
                .mx(px(8.0))
                .my(px(8.0))
                .h(px(1.0))
                .bg(hsla(c.line)),
        )
        .child(counted(list.len(), "Roles", What::Role))
        .child(counted(list.len() + 1, "Stage types", What::StageType))
    }

    /// The list as one line: the row it is on, and the whole list under it while it is open.
    fn wf_picker(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let list = self.wf_entries();
        let at = self.wf_row();
        let (name, sub) = match list.get(at) {
            Some(e) => (e.name.clone(), self.wf_used_by(e)),
            None if at == list.len() => ("Roles".to_owned(), String::new()),
            None => ("Stage types".to_owned(), String::new()),
        };
        let held = !self.workflows.editing && !self.workflows.in_items;
        let line = div()
            .id("wf-picker")
            .role(gpui::Role::Button)
            .aria_label(format!("Workflow: {name}"))
            .h(px(30.0))
            .px(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .rounded(px(t.radii.control))
            .border_1()
            .border_color(hsla(if held { c.accent_ring } else { c.line2 }))
            .bg(hsla(c.raised))
            .cursor_pointer()
            .hover(|s| s.bg(hsla(c.hover)))
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(name),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child(sub),
            )
            .when(at < list.len(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child(format!("{} of {}", at + 1, list.len())),
                )
            })
            .child(Kbd::new(t, "j"))
            .child(Kbd::new(t, "k"))
            .child(
                Icon::new(
                    if self.workflows.menu {
                        path::UP
                    } else {
                        path::DOWN
                    },
                    c.fg3,
                )
                .size(14.0),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.workflows.menu = !app.workflows.menu;
                app.workflows.list.follow(1);
                cx.notify();
            }));
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(line)
            .when(self.workflows.menu, |d| {
                d.child(
                    div()
                        .id("wf-list")
                        .max_h(px(300.0))
                        .overflow_y_scroll()
                        .track_scroll(self.workflows.list.handle())
                        .px(px(5.0))
                        .pb(px(6.0))
                        .rounded(px(10.0))
                        .border_1()
                        .border_color(hsla(c.line2))
                        .bg(hsla(c.raised))
                        .child(self.wf_list(t, cx)),
                )
            })
            .into_any_element()
    }

    /// The roles or the stage types, beside the card of the one the row is on, or its form.
    fn wf_items_view(&self, t: &Arc<Theme>, what: What, cx: &mut Context<Self>) -> AnyElement {
        let c = &t.c;
        let items = self.wf_items(what);
        let at = self.wf_item_row(what);
        let held = self.workflows.in_items;
        let mut list = div().flex().flex_col();
        for (i, item) in items.iter().enumerate() {
            let on = i == at;
            let lead = match item.what {
                What::Role => crate::workflow_editor::view::dot(
                    crate::workflow_editor::view::role_color(t, &item.code),
                    7.0,
                )
                .into_any_element(),
                What::StageType => Icon::new(path::GRIP, c.fg3).size(12.0).into_any_element(),
            };
            list = list.child(
                div()
                    .id(("wf-item", i))
                    .role(gpui::Role::ListItem)
                    .aria_label(item.name.clone())
                    .aria_selected(on)
                    .children(self.workflows.canvas.mark(on && held))
                    .relative()
                    .flex_none()
                    .h(px(30.0))
                    .px(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(on, |d| d.bg(hsla(if held { c.sel } else { c.hover })))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .child(lead)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(hsla(c.fg))
                            .child(item.name.clone()),
                    )
                    .child(div().text_size(px(11.0)).text_color(hsla(c.fg3)).child(
                        if item.archived {
                            "Archived"
                        } else if item.builtin {
                            "Built-in"
                        } else {
                            "Yours"
                        },
                    ))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let w = &mut app.workflows;
                        (w.item, w.in_items, w.pick, w.form) = (i, true, None, None);
                        cx.notify();
                    })),
            );
        }
        let card = match (&self.workflows.form, items.get(at)) {
            (Some(form), _) => self.wf_form_view(t, form, cx),
            (None, Some(item)) => self.wf_item_view(t, item, cx),
            (None, None) => div().into_any_element(),
        };
        let beside = self.wf_room().0 >= 520.0;
        let title = match what {
            What::Role => "Roles",
            What::StageType => "Stage types",
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex_none()
                    .min_h(px(28.0))
                    .flex()
                    .items_center()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(title),
            )
            .child(
                div()
                    .id("wf-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(self.workflows.canvas.handle())
                    .pb(px(22.0))
                    .child(if beside {
                        div()
                            .flex()
                            .flex_row()
                            .items_start()
                            .gap(px(16.0))
                            .child(list.w(px(210.0)).flex_none())
                            .child(div().flex_1().min_w_0().child(card))
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(12.0))
                            .child(card)
                            .child(list)
                    }),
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
                    .shortcut(self.keys_of("settings.duplicate@settings"))
                    .on_click(cx.listener(|app, _, _, cx| app.wf_new_item(true, cx))),
            )
            .child(
                Button::new(t, "wf-item-new", format!("New {noun}"))
                    .kind(ButtonKind::Secondary)
                    .icon(path::PLUS)
                    .shortcut(self.keys_of("settings.new@settings"))
                    .on_click(cx.listener(|app, _, _, cx| app.wf_new_item(false, cx))),
            );
        if !item.builtin && !item.archived {
            buttons = buttons.child(
                Button::new(t, "wf-item-archive", "Archive")
                    .kind(ButtonKind::Plain)
                    .shortcut(self.keys_of("settings.remove@settings"))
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn yours_come_first_and_task_copies_stay_out() {
        let rows = vec![
            json!({"id": "1", "name": "Zed", "scope": "global", "is_builtin": 0, "current_version_id": null}),
            json!({"id": "2", "name": "Bug Fix", "scope": "global", "is_builtin": 1, "template_code": "bug_fix", "current_version_id": "v"}),
            json!({"id": "6", "name": "Standard Development", "scope": "global", "is_builtin": 1, "template_code": "standard", "current_version_id": "v"}),
            json!({"id": "3", "name": "Mine", "scope": "task", "is_builtin": 0}),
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
            ["Zed", "Standard Development", "Bug Fix"],
            "the built-in ones in Tako's own order"
        );
        assert!(e[1].builtin && !e[0].published);
    }
}
