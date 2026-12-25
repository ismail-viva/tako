//! Settings, Workflows (step 11.5): the sequential workflow builder.
//!
//! The left column lists the built-in templates (read only; Use template makes a global or
//! project copy) and your workflows. The builder shows a definition's name, its version badge
//! (Draft, vN published), a vertical list of stage cards and a panel for the selected stage.
//! Every edit saves the draft at once through takod's `workflow.save`; Publish (⌘⏎) makes it
//! an immutable version that new runs use, while running tracks keep the version they started
//! on. The dry run walks the graph as a sample task would.
//!
//! Keys: j k move, Enter opens a workflow, Esc goes back to the list; in the builder Tab and
//! Shift+Tab pick a field, ← → change it, Enter edits a text field, a adds a stage, c copies it,
//! x deletes it (asks first), o marks it optional, Alt+↑ Alt+↓ reorder, t runs the dry run,
//! Ctrl+Shift+H shows the handoffs, x in the list archives a workflow or brings it back, D duplicates the workflow, X drops the draft (asks first), u and U use a template.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use tako_core::workflow::handoff;
use tako_core::workflow::{ExecutionMode, FailureAction, Stage, StageType, WorkflowGraph};
use tako_proto::setup::{DryRun, WorkflowDuplicateParams, WorkflowSaveParams, WorkflowView};

use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::card::Card;
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::new_task::text_box;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// A call the builder sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Call {
    /// Save the draft graph.
    Save(WorkflowSaveParams),
    /// Publish the draft.
    Publish(String),
    /// Drop the draft.
    Discard(String),
    /// Copy a definition.
    Duplicate(WorkflowDuplicateParams),
}

/// The stage panel's fields, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    Name,
    Type,
    Role,
    Mode,
    Optional,
    Instructions,
    Criteria,
    Retries,
    Timeout,
    OnFailure,
    Passes,
}

impl Field {
    const ALL: [Self; 11] = [
        Self::Name,
        Self::Type,
        Self::Role,
        Self::Mode,
        Self::Optional,
        Self::Instructions,
        Self::Criteria,
        Self::Retries,
        Self::Timeout,
        Self::OnFailure,
        Self::Passes,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Type => "Type",
            Self::Role => "Agent role",
            Self::Mode => "Start",
            Self::Optional => "Optional",
            Self::Instructions => "Instructions",
            Self::Criteria => "Success criteria",
            Self::Retries => "Retry limit",
            Self::Timeout => "Timeout",
            Self::OnFailure => "On failure",
            Self::Passes => "Passes on",
        }
    }

    const fn text(self) -> bool {
        matches!(
            self,
            Self::Name | Self::Role | Self::Instructions | Self::Criteria | Self::Passes
        )
    }
}

/// How the builder shows a workflow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    /// The stage list.
    #[default]
    List,
    /// The graph (step 11.6).
    Graph,
    /// What each stage receives ([`crate::workflow_handoffs`]).
    Handoffs,
}

/// What the Workflows pane remembers.
#[derive(Debug, Default)]
pub(crate) struct WorkflowsUi {
    /// The list row.
    pub(crate) row: usize,
    /// The open definition's read.
    pub(crate) open: Option<WorkflowView>,
    /// Its editable graph.
    pub(crate) graph: Option<WorkflowGraph>,
    /// The builder has the keys (else the list does).
    pub(crate) editing: bool,
    /// The selected stage.
    pub(crate) stage: usize,
    /// The focused field.
    pub(crate) field: usize,
    /// The text being typed into a text field.
    pub(crate) typing: Option<String>,
    /// The last dry run.
    pub(crate) dry: Option<DryRun>,
    /// The stage list, the graph or the handoffs.
    pub(crate) mode: Mode,
    /// Where Handoffs mode is.
    pub(crate) hand: crate::workflow_handoffs::HandoffsUi,
    /// The handoff change to make once your copy of a built-in workflow is open.
    pub(crate) after: Option<crate::workflow_handoffs::After>,
    /// The focused node in graph mode.
    pub(crate) node: usize,
    /// The focused edge of that node, if any.
    pub(crate) edge: Option<usize>,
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

/// A fresh stage key not used in `g`.
fn fresh_key(g: &WorkflowGraph, base: &str) -> String {
    let used =
        |k: &str| g.stages.iter().any(|s| s.key == k) || g.parallel.iter().any(|p| p.key == k);
    if !used(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|k| !used(k))
        .unwrap_or_default()
}

/// The value a field shows.
fn shown(s: &Stage, f: Field) -> String {
    match f {
        Field::Name => s.name.clone(),
        Field::Type => status_label(s.stage_type.as_str()),
        Field::Role => s.role.clone().unwrap_or_default(),
        Field::Mode => match s.mode {
            ExecutionMode::Automatic => "Automatically".into(),
            ExecutionMode::Manual => "When you start it".into(),
        },
        Field::Optional => if s.optional { "Yes" } else { "No" }.into(),
        Field::Instructions => s.instructions.clone(),
        Field::Criteria => s.success_criteria.join("; "),
        Field::Retries => match s.max_retries {
            0 => "No retries".into(),
            1 => "1 retry".into(),
            n => format!("{n} retries"),
        },
        Field::Timeout => s
            .timeout_minutes
            .map_or_else(|| "None".into(), |m| format!("{m} min")),
        Field::OnFailure => match s.on_failure {
            FailureAction::Block => "Block the task".into(),
            FailureAction::Skip => "Skip and go on".into(),
        },
        Field::Passes => handoff::passes_text(&handoff::passes(s)),
    }
}

/// Steps a choice field one way.
fn step(s: &mut Stage, f: Field, back: bool) {
    match f {
        Field::Type => {
            let all = StageType::ALL;
            let at = all.iter().position(|t| *t == s.stage_type).unwrap_or(0);
            let n = all.len();
            s.stage_type = all[if back { (at + n - 1) % n } else { (at + 1) % n }];
        }
        Field::Mode => {
            s.mode = match s.mode {
                ExecutionMode::Automatic => ExecutionMode::Manual,
                ExecutionMode::Manual => ExecutionMode::Automatic,
            };
        }
        Field::Optional => {
            s.optional = !s.optional;
            if !s.optional {
                s.on_failure = FailureAction::Block;
            }
        }
        Field::Retries => {
            s.max_retries = if back {
                s.max_retries.saturating_sub(1)
            } else {
                (s.max_retries + 1).min(tako_core::workflow::MAX_STAGE_RETRIES)
            };
        }
        Field::Timeout => {
            let m = s.timeout_minutes.unwrap_or(0);
            let next = if back { m.saturating_sub(15) } else { m + 15 };
            s.timeout_minutes = (next > 0).then_some(next);
        }
        Field::OnFailure if s.optional => {
            s.on_failure = match s.on_failure {
                FailureAction::Block => FailureAction::Skip,
                FailureAction::Skip => FailureAction::Block,
            };
        }
        _ => {}
    }
}

/// Writes typed text into a text field.
fn write(s: &mut Stage, f: Field, text: &str) {
    let text = text.trim();
    match f {
        Field::Name if !text.is_empty() => text.clone_into(&mut s.name),
        Field::Role => s.role = (!text.is_empty()).then(|| text.to_lowercase()),
        Field::Instructions => text.clone_into(&mut s.instructions),
        Field::Criteria => {
            s.success_criteria = text
                .split(';')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect();
        }
        Field::Passes => {
            // The type's own list stays the type's, so it follows a change of type.
            s.passes = None;
            let typed = handoff::parse_passes(text);
            if *handoff::passes(s) != *typed {
                s.passes = Some(typed);
            }
        }
        _ => {}
    }
}

/// Moves stage `at` up or down, taking it out of its parallel group (a sequential move).
/// Returns its new index.
pub(crate) fn reorder(g: &mut WorkflowGraph, at: usize, up: bool) -> usize {
    let to = if up {
        at.saturating_sub(1)
    } else {
        (at + 1).min(g.stages.len().saturating_sub(1))
    };
    if to != at {
        g.stages.swap(at, to);
    }
    to
}

/// Deletes stage `at` and every edge, input and group membership that named it.
pub(crate) fn remove(g: &mut WorkflowGraph, at: usize) {
    if at >= g.stages.len() || g.stages.len() <= 1 {
        return;
    }
    let key = g.stages.remove(at).key;
    g.transitions.retain(|t| t.from != key && t.to != key);
    for s in &mut g.stages {
        s.inputs.retain(|i| *i != key);
    }
    for p in &mut g.parallel {
        p.stages.retain(|s| *s != key);
    }
    let gone: Vec<String> = g
        .parallel
        .iter()
        .filter(|p| p.stages.len() < 2)
        .map(|p| p.key.clone())
        .collect();
    g.parallel.retain(|p| p.stages.len() >= 2);
    g.transitions
        .retain(|t| !gone.contains(&t.from) && !gone.contains(&t.to));
    g.handoffs
        .retain(|h| h.from != key && h.to != key && !gone.contains(&h.from));
}

impl TakoApp {
    pub(crate) fn wf_send(&mut self, req: Request, cx: &mut Context<Self>) {
        if !self.control.as_ref().is_some_and(|c| c.send(req)) {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// A click on stage `i`: it gets the focus, and a field being typed is dropped (as Esc
    /// does), so the text never lands on another stage and never keeps the keyboard.
    pub(crate) fn wf_pick_stage(&mut self, i: usize, cx: &mut Context<Self>) {
        self.workflows.typing = None;
        self.workflows.editing = true;
        self.workflows.stage = i;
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

    /// The workflow the archive key acts on: the open one in the builder, else the list's row.
    pub(crate) fn wf_chosen(&self) -> Option<Entry> {
        let list = self.wf_entries();
        match self.workflows.open.as_ref() {
            Some(open) if self.workflows.editing => list.into_iter().find(|e| e.id == open.id),
            _ => list.into_iter().nth(self.workflows.row),
        }
    }

    /// Shows the open workflow as `mode`. Graph mode and the list keep the same stage focused.
    pub(crate) fn wf_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if mode == self.workflows.mode {
            return;
        }
        if mode == Mode::Graph || self.workflows.mode == Mode::Graph {
            self.wf_toggle_graph(cx);
        }
        self.workflows.typing = None;
        self.workflows.mode = mode;
        cx.notify();
    }

    fn wf_open(&mut self, cx: &mut Context<Self>) {
        let list = self.wf_entries();
        let Some(e) = list.get(self.workflows.row) else {
            return;
        };
        self.workflows.typing = None;
        self.workflows.editing = true;
        self.workflows.stage = 0;
        self.workflows.field = 0;
        self.workflows.hand = crate::workflow_handoffs::HandoffsUi::default();
        self.workflows.dry = None;
        self.wf_send(Request::WorkflowGet(e.id.clone()), cx);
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
                let graph = serde_json::from_value::<WorkflowGraph>(v.graph.clone()).ok();
                if let Some(g) = &graph {
                    self.workflows.stage =
                        self.workflows.stage.min(g.stages.len().saturating_sub(1));
                }
                if let Some(i) = self.wf_entries().iter().position(|e| e.id == v.id) {
                    self.workflows.row = i;
                }
                let own = !v.is_builtin;
                self.workflows.graph = graph;
                self.workflows.open = Some(*v);
                self.workflows.editing = true;
                if own && let Some(after) = self.workflows.after.take() {
                    self.hand_after(after, cx);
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
        match result {
            Ok((id, text)) => {
                if !text.is_empty() {
                    self.toast(text, cx);
                }
                self.wf_send(Request::WorkflowGet(id), cx);
            }
            Err(e) => {
                self.workflows.after = None;
                self.toast_error(format!("Not saved: {e}"), cx);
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

    /// Changes the open graph and saves the draft.
    pub(crate) fn wf_edit(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut WorkflowGraph, &mut usize),
    ) {
        let Some(open) = self.workflows.open.as_ref() else {
            return;
        };
        if open.is_builtin {
            self.toast(
                format!(
                    "{} is a built-in template: press u to make your own copy",
                    open.name
                ),
                cx,
            );
            return;
        }
        let id = open.id.clone();
        let Some(g) = self.workflows.graph.as_mut() else {
            return;
        };
        let mut stage = self.workflows.stage;
        f(g, &mut stage);
        self.workflows.stage = stage.min(g.stages.len().saturating_sub(1));
        let graph = serde_json::to_value(&*g).unwrap_or(Value::Null);
        if let Some(o) = self.workflows.open.as_mut() {
            o.is_draft = true;
        }
        self.workflows.dry = None;
        self.wf_send(
            Request::Workflow(Call::Save(WorkflowSaveParams { id, graph })),
            cx,
        );
        cx.notify();
    }

    fn wf_use_template(&mut self, project: bool, cx: &mut Context<Self>) {
        let list = self.wf_entries();
        let Some(e) = list.get(self.workflows.row).cloned() else {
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
        let m = ks.modifiers;
        let k = ks.key.as_str();
        if self.workflows.mode == Mode::Handoffs && self.hand_typing_key(ks, cx) {
            return true;
        }
        // Typing into a text field takes every key but the shortcuts (Ctrl or Cmd with a key
        // that types nothing): those end the typing and go on as usual, so a field left open
        // never holds the keyboard.
        if self.workflows.typing.is_some()
            && (m.platform || m.control)
            && crate::keys::typed(ks).is_none()
        {
            self.workflows.typing = None;
            cx.notify();
        }
        if let Some(text) = self.workflows.typing.as_mut() {
            match k {
                "escape" => self.workflows.typing = None,
                "enter" => {
                    let text = self.workflows.typing.take().unwrap_or_default();
                    let f = Field::ALL[self.workflows.field];
                    self.wf_edit(cx, |g, at| {
                        if let Some(s) = g.stages.get_mut(*at) {
                            write(s, f, &text);
                        }
                    });
                }
                "backspace" => {
                    text.pop();
                }
                _ => {
                    if let Some(ch) = crate::keys::typed(ks) {
                        text.push_str(ch);
                    }
                }
            }
            cx.notify();
            return true;
        }
        if (m.platform || m.control) && m.shift && k == "g" {
            if self.workflows.open.is_some() {
                self.workflows.editing = true;
                self.wf_toggle_graph(cx);
            }
            return true;
        }
        if (m.platform || m.control) && m.shift && k == "h" {
            if self.workflows.open.is_some() {
                self.workflows.editing = true;
                self.wf_toggle_handoffs(cx);
            }
            return true;
        }
        if (m.platform || m.control) && k == "enter" {
            if let Some(id) = self.workflows.open.as_ref().map(|o| o.id.clone()) {
                self.wf_send(Request::Workflow(Call::Publish(id)), cx);
            }
            return true;
        }
        if m.platform || m.control {
            return false;
        }
        if !self.workflows.editing {
            if let Some(by) = crate::keys::list_step(ks) {
                let n = self.wf_entries().len();
                self.workflows.row = crate::keys::wrap(self.workflows.row, by, n);
                self.settings_ui.reveal.follow(by);
                cx.notify();
                return true;
            }
            match k {
                "enter" | "l" | "right" => self.wf_open(cx),
                "u" => self.wf_use_template(false, cx),
                "U" => self.wf_use_template(true, cx),
                "x" => self.archive_selected(cx),
                _ => return false,
            }
            cx.notify();
            return true;
        }
        if self.workflows.mode != Mode::List {
            let used = match self.workflows.mode {
                Mode::Graph => self.graph_key(ks, cx),
                _ => self.hand_key(ks, cx),
            };
            if used {
                return true;
            }
            if !matches!(k, "t" | "D" | "u" | "U" | "X") {
                return false;
            }
        }
        let stages = self.workflows.graph.as_ref().map_or(0, |g| g.stages.len());
        if let Some(by) = crate::keys::list_step(ks) {
            self.workflows.stage = crate::keys::wrap(self.workflows.stage, by, stages);
            self.settings_ui.reveal.follow(by);
            cx.notify();
            return true;
        }
        let field = Field::ALL[self.workflows.field];
        match (k, m.alt, m.shift) {
            ("escape", _, _) => {
                self.workflows.editing = false;
                self.workflows.dry = None;
            }
            ("up", true, _) => self.wf_edit(cx, |g, at| *at = reorder(g, *at, true)),
            ("down", true, _) => self.wf_edit(cx, |g, at| *at = reorder(g, *at, false)),
            ("tab", _, false) => {
                self.workflows.field = (self.workflows.field + 1) % Field::ALL.len()
            }
            ("tab", _, true) => {
                self.workflows.field =
                    (self.workflows.field + Field::ALL.len() - 1) % Field::ALL.len();
            }
            ("h" | "left", false, _) => self.wf_edit(cx, |g, at| {
                if let Some(s) = g.stages.get_mut(*at) {
                    step(s, field, true);
                }
            }),
            ("l" | "right", false, _) => self.wf_edit(cx, |g, at| {
                if let Some(s) = g.stages.get_mut(*at) {
                    step(s, field, false);
                }
            }),
            ("enter", _, _) if field.text() => {
                if self.workflows.open.as_ref().is_some_and(|o| o.is_builtin) {
                    self.wf_edit(cx, |_, _| {});
                } else {
                    let now = self
                        .workflows
                        .graph
                        .as_ref()
                        .and_then(|g| g.stages.get(self.workflows.stage))
                        .map(|s| match field {
                            Field::Criteria => s.success_criteria.join("; "),
                            _ => shown(s, field),
                        })
                        .unwrap_or_default();
                    self.workflows.typing = Some(now);
                }
            }
            ("o", _, _) => self.wf_edit(cx, |g, at| {
                if let Some(s) = g.stages.get_mut(*at) {
                    step(s, Field::Optional, false);
                }
            }),
            ("a", _, _) => self.wf_edit(cx, |g, at| {
                let key = fresh_key(g, "stage");
                let to = (*at + 1).min(g.stages.len());
                g.stages
                    .insert(to, Stage::new(&key, "New stage", StageType::Custom));
                *at = to;
            }),
            ("c", _, _) => self.wf_edit(cx, |g, at| {
                if let Some(s) = g.stages.get(*at).cloned() {
                    let mut copy = s;
                    copy.key = fresh_key(g, &copy.key);
                    copy.name = format!("{} copy", copy.name);
                    g.stages.insert(*at + 1, copy);
                    *at += 1;
                }
            }),
            ("x", _, _) => self.wf_ask_delete(cx),
            ("t", _, _) => {
                if let Some(id) = self.workflows.open.as_ref().map(|o| o.id.clone()) {
                    self.wf_send(
                        Request::WorkflowDryRun(tako_proto::setup::WorkflowDryRunParams {
                            id,
                            profile: None,
                        }),
                        cx,
                    );
                }
            }
            ("D", _, _) => self.wf_use_template(false, cx),
            ("u", _, _) => self.wf_use_template(false, cx),
            ("U", _, _) => self.wf_use_template(true, cx),
            ("X", _, _) => self.wf_ask_discard(cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    pub(crate) fn wf_ask_delete(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.workflows.open.as_ref() else {
            return;
        };
        if open.is_builtin {
            self.wf_edit(cx, |_, _| {});
            return;
        }
        let Some(s) = self
            .workflows
            .graph
            .as_ref()
            .and_then(|g| g.stages.get(self.workflows.stage))
        else {
            return;
        };
        if self
            .workflows
            .graph
            .as_ref()
            .is_some_and(|g| g.stages.len() <= 1)
        {
            self.toast("A workflow needs at least one stage".into(), cx);
            return;
        }
        let at = self.workflows.stage;
        self.ask(
            Confirm {
                title: format!("Delete {}?", s.name).into(),
                body: "Its branches, loops, handoffs and the inputs that name it go too. The draft keeps the change until you publish or drop it.".into(),
                label: "Delete".into(),
                danger: true,
                action: ConfirmAction::DeleteStage { at },
            },
            cx,
        );
    }

    /// Runs a confirmed stage delete.
    pub(crate) fn wf_delete(&mut self, at: usize, cx: &mut Context<Self>) {
        self.wf_edit(cx, |g, sel| {
            remove(g, at);
            *sel = at.saturating_sub(1);
        });
    }

    fn wf_ask_discard(&mut self, cx: &mut Context<Self>) {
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
        let row = |i: usize, e: &Entry| {
            let on = i == self.workflows.row;
            div()
                .id(("wf", i))
                .children(self.settings_ui.reveal.mark(on && focused_list))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .h(px(30.0))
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
                            "Template".to_owned()
                        } else if e.published {
                            e.scope.clone()
                        } else {
                            format!("{} · draft", e.scope)
                        }),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.workflows.row = i;
                    app.wf_open(cx);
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
                .px(px(8.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg3))
                .child(text)
        };
        let left = div()
            .w(px(210.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .child(caption("Templates"))
            .children(templates.map(|(i, e)| row(i, e)))
            .child(caption("Your workflows"))
            .when(yours.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(8.0))
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .whitespace_normal()
                        .child("None yet. Pick a template and press u to make your own copy."),
                )
            })
            .children(yours.into_iter().map(|(i, e)| row(i, e)));
        let right = match (&self.workflows.open, &self.workflows.graph) {
            (Some(open), Some(g)) if self.workflows.editing || open.id == list.get(self.workflows.row).map(|e| e.id.clone()).unwrap_or_default() => {
                self.builder_view(t, open, g, cx)
            }
            _ => Card::new(t)
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg2))
                        .whitespace_normal()
                        .child("Press Enter on a workflow to open it. Templates are read only: u makes a global copy, U one for the current project."),
                )
                .into_any_element(),
        };
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(left)
            .child(div().flex_1().min_w_0().child(right))
            .into_any_element()
    }

    fn builder_view(
        &self,
        t: &Arc<Theme>,
        open: &WorkflowView,
        g: &WorkflowGraph,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let badge = match (open.is_draft, open.current_version) {
            (true, Some(v)) => format!("Draft · v{v} published"),
            (true, None) => "Draft · not published".to_owned(),
            (false, Some(v)) => format!("v{v} published"),
            (false, None) => "Not published".to_owned(),
        };
        let badge_col = if open.is_draft { c.orange } else { c.green };
        let id = open.id.clone();
        let id2 = open.id.clone();
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(open.name.clone()),
            )
            .child(
                div()
                    .h(px(20.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(10.0))
                    .bg(wash(badge_col, 0.15))
                    .text_color(hsla(badge_col))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(if open.is_builtin {
                        "Template".to_owned()
                    } else {
                        badge
                    }),
            )
            .when(open.running > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(format!("{} running on their version", open.running)),
                )
            });
        let weak = cx.entity().downgrade();
        let mode = crate::components::segmented::Segmented::new(
            t,
            "wf-mode",
            ["List", "Graph", "Handoffs"],
            self.workflows.mode as usize,
        )
        .on_select(move |i, _, cx| {
            let _gone = weak.update(cx, |app, cx| {
                app.workflows.editing = true;
                app.wf_mode([Mode::List, Mode::Graph, Mode::Handoffs][i.min(2)], cx);
            });
        });
        let actions = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(mode)
            .child(div().text_size(px(11.0)).text_color(hsla(c.fg3)).child(
                if cfg!(target_os = "macos") {
                    "⌘⇧G ⌘⇧H"
                } else {
                    "Ctrl+Shift+G, H"
                },
            ))
            .child(div().w(px(6.0)))
            .child(
                Button::new(t, "wf-dry", "Dry run")
                    .kind(ButtonKind::Secondary)
                    .icon(path::PLAY)
                    .shortcut("t")
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.wf_send(
                            Request::WorkflowDryRun(tako_proto::setup::WorkflowDryRunParams {
                                id: id.clone(),
                                profile: None,
                            }),
                            cx,
                        );
                    })),
            )
            .child(if open.is_builtin {
                Button::new(t, "wf-use", "Use template")
                    .kind(ButtonKind::Primary)
                    .icon(path::PLUS)
                    .shortcut("u")
                    .on_click(cx.listener(|app, _, _, cx| app.wf_use_template(false, cx)))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        Button::new(t, "wf-dup", "Duplicate")
                            .kind(ButtonKind::Secondary)
                            .shortcut("D")
                            .on_click(cx.listener(|app, _, _, cx| app.wf_use_template(false, cx))),
                    )
                    .children(self.wf_chosen().filter(|e| e.id == open.id).map(|e| {
                        Button::new(
                            t,
                            "wf-archive",
                            crate::settings::flow::archive_label(e.archived),
                        )
                        .kind(ButtonKind::Secondary)
                        .on_click(cx.listener(|app, _, _, cx| app.archive_selected(cx)))
                    }))
                    .child(
                        Button::new(t, "wf-publish", "Publish")
                            .kind(ButtonKind::Primary)
                            .icon(path::CHECK)
                            .shortcut(if cfg!(target_os = "macos") {
                                "⌘⏎"
                            } else {
                                "Ctrl+⏎"
                            })
                            .disabled(!open.is_draft)
                            .on_click(cx.listener(move |app, _, _, cx| {
                                app.wf_send(Request::Workflow(Call::Publish(id2.clone())), cx);
                            })),
                    )
                    .into_any_element()
            });
        let header = div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(header)
            .child(actions);
        let stages =
            g.stages.iter().enumerate().map(|(i, s)| {
                let on = i == self.workflows.stage;
                let group = g.group_of(&s.key).map(|p| p.name.clone());
                let mut tags: Vec<String> = Vec::new();
                if s.optional {
                    tags.push("optional".into());
                }
                if s.mode == ExecutionMode::Manual {
                    tags.push("manual".into());
                }
                if let Some(gr) = group {
                    tags.push(format!("with {gr}"));
                }
                if g.transitions
                    .iter()
                    .any(|tr| tr.from == s.key && tr.max_attempts.is_some())
                {
                    tags.push("loops back".into());
                }
                div()
                    .id(("wf-stage", i))
                    .children(self.settings_ui.reveal.mark(on && self.workflows.editing))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(hsla(if on { c.accent } else { c.line }))
                    .when(s.optional, |d| d.border_dashed())
                    .bg(hsla(if on { c.sel } else { c.raised }))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(20.0))
                            .h(px(20.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(hsla(c.line))
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg2))
                            .child(format!("{}", i + 1)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(c.fg))
                                    .child(s.name.clone()),
                            )
                            .child(div().text_size(px(11.0)).text_color(hsla(c.fg3)).child(
                                format!(
                                    "{}{}{}",
                                    status_label(s.stage_type.as_str()),
                                    s.role
                                        .as_ref()
                                        .map_or_else(String::new, |r| format!(" · {r}")),
                                    if tags.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" · {}", tags.join(" · "))
                                    }
                                ),
                            )),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.wf_pick_stage(i, cx)))
            });
        let list = div()
            .w(px(230.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(stages)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child("a add · c copy · x delete · Alt+↑↓ move"),
            );
        let main = if self.workflows.mode == Mode::Graph {
            self.graph_view(t, g, cx)
        } else if self.workflows.mode == Mode::Handoffs {
            self.handoffs_view(t, g, cx)
        } else {
            let panel = self.stage_panel_view(t, g);
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(12.0))
                .child(list)
                .child(div().flex_1().min_w_0().child(panel))
                .into_any_element()
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(header)
            .child(main);
        if let Some(d) = &self.workflows.dry {
            body = body.child(dry_view(t, d));
        }
        Card::new(t).child(body).into_any_element()
    }

    fn stage_panel_view(&self, t: &Arc<Theme>, g: &WorkflowGraph) -> AnyElement {
        let c = &t.c;
        let Some(s) = g.stages.get(self.workflows.stage) else {
            return div().into_any_element();
        };
        let rows = Field::ALL.iter().enumerate().map(|(i, f)| {
            let on = self.workflows.editing && i == self.workflows.field;
            let value: AnyElement = match (&self.workflows.typing, on) {
                (Some(text), true) => text_box(t, text, "Type, then Enter", true, false),
                _ => {
                    let v = shown(s, *f);
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .when(on && !f.text(), |d| {
                            d.child(Icon::new(path::BACK, c.fg3).size(11.0))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_color(hsla(if v.is_empty() { c.fg3 } else { c.fg }))
                                .child(if v.is_empty() { "—".to_owned() } else { v }),
                        )
                        .when(on && !f.text(), |d| {
                            d.child(Icon::new(path::FORWARD, c.fg3).size(11.0))
                        })
                        .when(on && f.text(), |d| d.child(Kbd::new(t, "⏎")))
                        .into_any_element()
                }
            };
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(10.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .when(on, |d| d.bg(hsla(c.hover)))
                .text_size(px(12.5))
                .child(
                    div()
                        .w(px(104.0))
                        .flex_none()
                        .text_color(hsla(c.fg3))
                        .child(f.label()),
                )
                .child(div().flex_1().min_w_0().child(value))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .px(px(8.0))
                    .py(px(4.0))
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child(format!(
                        "Stage {} · key {}",
                        self.workflows.stage + 1,
                        s.key
                    )),
            )
            .children(rows)
            .into_any_element()
    }
}

fn dry_view(t: &Arc<Theme>, d: &DryRun) -> AnyElement {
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
    use tako_core::workflow::{Condition, ParallelGroup, Transition};

    use super::*;

    fn graph() -> WorkflowGraph {
        let mut g = WorkflowGraph::sequential(vec![
            Stage::new("build", "Build", StageType::Build),
            Stage::new("lint", "Lint", StageType::Test),
            Stage::new("docs", "Docs", StageType::Custom),
            Stage::new("test", "Test", StageType::Test),
        ]);
        g.parallel = vec![ParallelGroup {
            key: "checks".into(),
            name: "Checks".into(),
            stages: vec!["lint".into(), "docs".into()],
        }];
        g.transitions = vec![Transition {
            from: "test".into(),
            to: "build".into(),
            on: Condition::Fail,
            max_attempts: Some(2),
        }];
        g.stages[3].inputs = vec!["build".into()];
        g
    }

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

    #[test]
    fn fields_step_and_take_text() {
        let mut s = Stage::new("build", "Build", StageType::Build);
        step(&mut s, Field::Retries, false);
        step(&mut s, Field::Retries, false);
        assert_eq!(shown(&s, Field::Retries), "2 retries");
        step(&mut s, Field::Timeout, false);
        assert_eq!(s.timeout_minutes, Some(15));
        step(&mut s, Field::Timeout, true);
        assert_eq!(s.timeout_minutes, None);
        step(&mut s, Field::OnFailure, false);
        assert_eq!(
            s.on_failure,
            FailureAction::Block,
            "only optional stages can skip"
        );
        step(&mut s, Field::Optional, false);
        step(&mut s, Field::OnFailure, false);
        assert_eq!(s.on_failure, FailureAction::Skip);
        step(&mut s, Field::Type, false);
        assert_ne!(s.stage_type, StageType::Build);
        write(&mut s, Field::Criteria, "builds; no warnings ;");
        assert_eq!(s.success_criteria, ["builds", "no warnings"]);
        write(&mut s, Field::Passes, "how to run!: Steps");
        assert_eq!(shown(&s, Field::Passes), "how_to_run!: Steps");
        write(&mut s, Field::Passes, "");
        assert_eq!(shown(&s, Field::Passes), "", "only its summary");
        write(&mut s, Field::Name, "  ");
        assert_eq!(s.name, "Build", "a name can't be blank");
        write(&mut s, Field::Role, "Developer");
        assert_eq!(s.role.as_deref(), Some("developer"));
    }

    #[test]
    fn reorder_and_delete_keep_the_graph_valid() {
        let mut g = graph();
        assert_eq!(reorder(&mut g, 0, true), 0);
        assert_eq!(reorder(&mut g, 0, false), 1);
        assert_eq!(g.stages[1].key, "build");
        let mut g = graph();
        remove(&mut g, 0);
        assert!(g.transitions.is_empty(), "the loop to build went with it");
        assert!(g.stages.iter().all(|s| s.inputs.is_empty()));
        remove(&mut g, 0);
        assert!(g.parallel.is_empty(), "a group of one is no group");
        g.validate().unwrap();
        let mut one = WorkflowGraph::sequential(vec![Stage::new("a", "A", StageType::Build)]);
        remove(&mut one, 0);
        assert_eq!(one.stages.len(), 1, "the last stage stays");
        assert_eq!(fresh_key(&graph(), "build"), "build-2");
    }

    /// Enter opens a workflow; Enter on Name types a new name that saves the draft; x asks
    /// before deleting a stage; Ctrl/Cmd+Enter publishes; a template refuses edits.
    #[gpui::test]
    fn the_builder_edits_saves_and_publishes(cx: &mut gpui::TestAppContext) {
        use futures::channel::mpsc::unbounded;

        use crate::connection::Control;
        use crate::shell::nav::Destination;
        use crate::store::{Setup, Update};

        let (tx, rx) = unbounded();
        let (control, mut asked) = Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Setup(Box::new(Setup {
            workflows: vec![
                json!({"id": "w1", "name": "TDD", "scope": "global", "is_builtin": 1, "current_version_id": "v1"}),
                json!({"id": "w2", "name": "Ours", "scope": "global", "is_builtin": 0, "current_version_id": "v2"}),
            ],
            ..Setup::default()
        })))
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |app, cx| {
            app.go(Destination::Settings, cx);
            app.settings_ui.section = crate::settings::model::WORKFLOWS;
        });
        cx.run_until_parked();
        let next = |asked: &mut futures::channel::mpsc::UnboundedReceiver<Request>| loop {
            match asked.try_recv() {
                Ok(Request::Preview(_)) => {}
                Ok(r) => return r,
                Err(_) => panic!("no request"),
            }
        };
        let view_of = |id: &str, builtin: bool| WorkflowView {
            id: id.into(),
            name: if builtin { "TDD" } else { "Ours" }.into(),
            scope: "global".into(),
            is_builtin: builtin,
            current_version: Some(1),
            graph: serde_json::to_value(graph()).unwrap(),
            ..WorkflowView::default()
        };

        // The template opens read only.
        cx.simulate_keystrokes("enter");
        assert_eq!(next(&mut asked), Request::WorkflowGet("w1".into()));
        view.update(cx, |app, cx| {
            app.workflow_result(Ok(Box::new(view_of("w1", true))), cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("a");
        view.read_with(cx, |app, _| {
            assert!(app.toast.as_deref().unwrap().contains("built-in template"));
        });
        cx.simulate_keystrokes("u");
        let Request::Workflow(Call::Duplicate(p)) = next(&mut asked) else {
            panic!("not a copy")
        };
        assert_eq!((p.id.as_str(), p.scope.as_str()), ("w1", "global"));

        // Your own workflow: rename the first stage.
        cx.simulate_keystrokes("escape j enter");
        assert_eq!(next(&mut asked), Request::WorkflowGet("w2".into()));
        view.update(cx, |app, cx| {
            app.workflow_result(Ok(Box::new(view_of("w2", false))), cx)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("enter");
        cx.simulate_keystrokes("backspace backspace backspace backspace backspace");
        cx.simulate_input("Compile");
        cx.simulate_keystrokes("enter");
        let Request::Workflow(Call::Save(p)) = next(&mut asked) else {
            panic!("not a save")
        };
        assert_eq!(p.graph["stages"][0]["name"], "Compile");
        view.read_with(cx, |app, _| {
            assert!(app.workflows.open.as_ref().unwrap().is_draft)
        });

        // x asks first; Enter deletes and saves.
        cx.simulate_keystrokes("x");
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.confirm.as_ref().unwrap().title.as_ref(),
                "Delete Compile?"
            );
        });
        cx.simulate_keystrokes("enter");
        let Request::Workflow(Call::Save(p)) = next(&mut asked) else {
            panic!("not a save")
        };
        assert_eq!(p.graph["stages"].as_array().unwrap().len(), 3);

        // Publish, and a dry run.
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-enter"
        } else {
            "ctrl-enter"
        });
        assert_eq!(
            next(&mut asked),
            Request::Workflow(Call::Publish("w2".into()))
        );
        cx.simulate_keystrokes("t");
        assert_eq!(
            next(&mut asked),
            Request::WorkflowDryRun(tako_proto::setup::WorkflowDryRunParams {
                id: "w2".into(),
                profile: None,
            })
        );
    }

    /// State left over from earlier never holds the keyboard on the Workflows pane: a form
    /// left open in another Settings section, a field left half typed when a click picks
    /// another stage, or the app's own shortcuts pressed while typing.
    #[gpui::test]
    fn stray_state_never_holds_the_keys(cx: &mut gpui::TestAppContext) {
        use futures::channel::mpsc::unbounded;

        use crate::connection::Control;
        use crate::shell::nav::Destination;
        use crate::store::{Setup, Update};

        let (tx, rx) = unbounded();
        let (control, _asked) = Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Setup(Box::new(Setup {
            workflows: vec![
                json!({"id": "w1", "name": "TDD", "scope": "global", "is_builtin": 1, "current_version_id": "v1"}),
                json!({"id": "w2", "name": "Ours", "scope": "global", "is_builtin": 0, "current_version_id": "v2"}),
            ],
            ..Setup::default()
        })))
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |app, cx| {
            app.go(Destination::Settings, cx);
            // A form opened in the CLIs section, then a click on Workflows.
            app.settings_ui.form = Some(crate::settings::model::Form::new_adapter(None));
            app.settings_ui.section = crate::settings::model::WORKFLOWS;
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("j");
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.workflows.row, 1,
                "j moves the list, not the hidden form"
            );
        });

        // Open Ours and start typing its first stage's name.
        cx.simulate_keystrokes("enter");
        view.update(cx, |app, cx| {
            app.workflow_result(
                Ok(Box::new(WorkflowView {
                    id: "w2".into(),
                    name: "Ours".into(),
                    scope: "global".into(),
                    current_version: Some(1),
                    graph: serde_json::to_value(graph()).unwrap(),
                    ..WorkflowView::default()
                })),
                cx,
            );
        });
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| assert!(app.workflows.typing.is_some()));
        // A click on another stage drops the half-typed text.
        view.update(cx, |app, cx| app.wf_pick_stage(1, cx));
        view.read_with(cx, |app, _| {
            assert!(app.workflows.typing.is_none());
            assert_eq!(app.workflows.stage, 1);
        });
        // A shortcut while typing ends the typing and goes on to the app.
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| assert!(app.workflows.typing.is_some()));
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-shift-g"
        } else {
            "ctrl-shift-g"
        });
        view.read_with(cx, |app, _| assert!(app.workflows.typing.is_none()));
        // Leaving the screen drops it too (Enter leaves graph mode, then edits the name).
        cx.simulate_keystrokes("enter enter");
        view.update(cx, |app, cx| {
            assert!(app.workflows.typing.is_some());
            app.go(Destination::Tasks, cx);
            assert!(app.workflows.typing.is_none());
        });
    }
}
