//! Task setup edit: the sheet e opens on a written task in Needs you. One row per choice: type,
//! priority, and per workspace its workflow, the workspace it waits for and its agents by role.
//! ← and → (h and l) pick the next choice and save it at once through takod's
//! `task.configure`, recorded as your decision over intake's; Backspace resets an Override
//! (the type and priority back to intake's, the workflow back to the inherited one). T jumps to
//! the type, W to the workspaces, j/k move, Esc or E closes.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, MouseButton,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};
use tako_proto::setup::TaskConfigureParams;

use super::intake::{Review, Workspace};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::icon::{Icon, path};
use crate::components::origin::{Origin, OriginChip};
use crate::components::{hsla, pop_shadow};
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The roles a workspace's agents can take, in the order the sheet lists them.
pub(crate) const ROLES: &[&str] = &["lead", "developer", "tester", "reviewer"];

/// One row of the sheet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// `Type`, `Workflow`...
    pub(crate) label: String,
    /// The workspace it belongs to.
    pub(crate) workspace: Option<String>,
    /// takod's field name.
    pub(crate) field: &'static str,
    /// The role, for an agent row.
    pub(crate) role: Option<&'static str>,
    /// What it shows now.
    pub(crate) value: String,
    /// The choices ← and → step through (what is sent, what is shown).
    pub(crate) choices: Vec<(Value, String)>,
    /// Where the value came from (none: no chip).
    pub(crate) origin: Option<Origin>,
}

/// What the sheet can offer: type codes and names, workflow names, agent codes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Choices {
    /// (code, name), in order.
    pub(crate) types: Vec<(String, String)>,
    /// Workflow names.
    pub(crate) workflows: Vec<String>,
    /// Active agents' code names.
    pub(crate) agents: Vec<String>,
}

/// The sheet's rows for a review card.
#[must_use]
pub(crate) fn rows(r: &Review, c: &Choices) -> Vec<Row> {
    let mut out = Vec::new();
    let ty = r.task_type.as_ref();
    out.push(Row {
        label: "Type".into(),
        workspace: None,
        field: "type",
        role: None,
        value: ty.map_or_else(|| "Not set".to_owned(), |f| f.value.clone()),
        choices: c
            .types
            .iter()
            .map(|(code, name)| (json!(code), name.clone()))
            .collect(),
        origin: ty.map(|f| f.origin.clone()),
    });
    let p = r.priority.as_ref();
    out.push(Row {
        label: "Priority".into(),
        workspace: None,
        field: "priority",
        role: None,
        value: p.map_or_else(|| "P2".to_owned(), |f| f.value.clone()),
        choices: (0..=4).map(|n| (json!(n), format!("P{n}"))).collect(),
        origin: p.map(|f| f.origin.clone()),
    });
    for w in &r.workspaces {
        out.extend(workspace_rows(w, r, c));
    }
    out
}

fn workspace_rows(w: &Workspace, r: &Review, c: &Choices) -> Vec<Row> {
    let ws = Some(w.code.clone());
    let mut out = vec![Row {
        label: "Workflow".into(),
        workspace: ws.clone(),
        field: "workflow",
        role: None,
        value: w.workflow.value.clone(),
        choices: c.workflows.iter().map(|n| (json!(n), n.clone())).collect(),
        origin: Some(w.workflow.origin.clone()),
    }];
    let mut deps = vec![(Value::Null, "Nothing".to_owned())];
    deps.extend(
        r.workspaces
            .iter()
            .filter(|o| o.code != w.code)
            .map(|o| (json!(o.code), o.name.clone())),
    );
    out.push(Row {
        label: "Waits for".into(),
        workspace: ws.clone(),
        field: "depends_on",
        role: None,
        value: w.depends_on.as_ref().map_or_else(
            || "Nothing".to_owned(),
            |code| {
                r.workspaces
                    .iter()
                    .find(|o| &o.code == code)
                    .map_or_else(|| code.clone(), |o| o.name.clone())
            },
        ),
        choices: deps,
        origin: w.depends_origin.clone(),
    });
    for role in ROLES {
        let have = w
            .agents
            .iter()
            .find(|(r, _)| r == role)
            .map(|(_, a)| a.clone());
        if have.is_none() && !matches!(*role, "lead" | "tester") {
            continue;
        }
        out.push(Row {
            label: format!("Agent · {role}"),
            workspace: ws.clone(),
            field: "agent",
            role: Some(role),
            value: have.unwrap_or_else(|| "None".to_owned()),
            choices: c
                .agents
                .iter()
                .map(|a| (json!({ "role": role, "agent": a }), a.clone()))
                .collect(),
            origin: None,
        });
    }
    out
}

/// The choice after (or before) the current one, wrapping.
#[must_use]
pub(crate) fn step(row: &Row, forward: bool) -> Option<Value> {
    let n = row.choices.len();
    if n == 0 {
        return None;
    }
    // A workflow shows as `Name vN`; its choices are names.
    let base = row
        .value
        .rsplit_once(" v")
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(row.value.as_str(), |(name, _)| name);
    let at = row
        .choices
        .iter()
        .position(|(_, shown)| *shown == row.value || shown == base);
    let to = match (at, forward) {
        (None, true) => 0,
        (None, false) => n - 1,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    row.choices.get(to).map(|(v, _)| v.clone())
}

/// The open sheet.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct EditState {
    /// The task, by key.
    pub(crate) task: String,
    /// The focused row.
    pub(crate) focus: usize,
}

impl TakoApp {
    /// The pickers' choices for the task's project.
    pub(crate) fn edit_choices(&self) -> Choices {
        let Some(setup) = self.store.setup.as_deref() else {
            return Choices::default();
        };
        // Needs you has every project's tasks.
        let key = self.needs.edit.as_ref().map(|e| &e.task);
        let tasks = self.store.board.as_ref().map_or(&[][..], |b| &b.tasks);
        let task = tasks.iter().find(|t| Some(&t.key) == key);
        let project = task.map(|t| t.project_id.clone());
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let live = |v: &Value| v.get("archived_at").is_none_or(Value::is_null);
        let scoped = |v: &Value| {
            let p = text(v, "project_id");
            p.is_none() || p == project
        };
        let types = setup
            .task_types
            .iter()
            .filter(|v| live(v) && scoped(v))
            .filter_map(|v| Some((text(v, "code")?, text(v, "name")?)))
            .collect();
        let workflows = setup
            .workflows
            .iter()
            .filter(|v| {
                live(v)
                    && v.get("current_version_id").is_some_and(|x| !x.is_null())
                    && match text(v, "scope").as_deref() {
                        Some("global") => true,
                        Some("project") => text(v, "scope_id") == project,
                        _ => false,
                    }
            })
            .filter_map(|v| text(v, "name"))
            .collect();
        let agents = setup
            .agents
            .iter()
            .filter(|v| text(v, "status").as_deref() == Some("active"))
            .filter_map(|v| text(v, "code_name"))
            .collect();
        Choices {
            types,
            workflows,
            agents,
        }
    }

    /// The sheet's rows, once the task's intake is read.
    pub(crate) fn edit_rows(&self) -> Option<Vec<Row>> {
        let e = self.needs.edit.as_ref()?;
        let (id, Ok(v)) = self.needs.intake.as_ref()? else {
            return None;
        };
        if *id != e.task {
            return None;
        }
        let mut r = super::intake::review(v);
        let choices = self.edit_choices();
        if let Some(ty) = r.task_type.as_mut()
            && let Some((_, name)) = choices.types.iter().find(|(code, _)| *code == ty.value)
        {
            ty.value.clone_from(name);
        }
        Some(rows(&r, &choices))
    }

    /// e on a written task: edits its setup.
    pub(crate) fn edit_open(&mut self, cx: &mut Context<Self>) {
        if let Some(task) = self.review_key() {
            self.needs.edit = Some(EditState { task, focus: 0 });
            self.needs_read(true);
            cx.notify();
        }
    }

    /// Whether that sheet is over the page.
    pub(crate) fn edit_open_here(&self) -> bool {
        self.needs.edit.is_some() && self.on_needs()
    }

    fn edit_send(&mut self, row: &Row, value: Value, cx: &mut Context<Self>) {
        let Some(e) = self.needs.edit.as_ref() else {
            return;
        };
        let request = Request::Configure(TaskConfigureParams {
            id: e.task.clone(),
            field: row.field.to_owned(),
            workspace: row.workspace.clone(),
            value,
        });
        if !self.control.as_ref().is_some_and(|c| c.send(request)) {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// A key while the sheet is open; it takes them all.
    pub(crate) fn edit_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if ks.modifiers.platform || ks.modifiers.control {
            return true;
        }
        let rows = self.edit_rows().unwrap_or_default();
        let Some(e) = self.needs.edit.as_mut() else {
            return false;
        };
        if let Some(by) = crate::keys::list_step(ks) {
            e.focus = crate::keys::wrap(e.focus, by, rows.len());
            self.needs.edit_reveal.follow(by);
            cx.notify();
            return true;
        }
        let key = if ks.modifiers.shift {
            ks.key.to_uppercase()
        } else {
            ks.key.clone()
        };
        match key.as_str() {
            "escape" | "e" | "E" => self.needs.edit = None,
            "tab" => e.focus = crate::keys::wrap(e.focus, 1, rows.len()),
            "t" | "T" => e.focus = 0,
            "w" | "W" => e.focus = rows.iter().position(|r| r.workspace.is_some()).unwrap_or(0),
            "h" | "left" | "l" | "right" => {
                if let Some(row) = rows.get(e.focus)
                    && let Some(v) = step(row, matches!(key.as_str(), "l" | "right"))
                {
                    let row = row.clone();
                    self.edit_send(&row, v, cx);
                }
            }
            "backspace" => {
                if let Some(row) = rows.get(e.focus) {
                    if row.origin == Some(Origin::Override) {
                        let row = row.clone();
                        self.edit_send(&row, Value::Null, cx);
                    } else {
                        self.toast("Only an Override resets".into(), cx);
                    }
                }
            }
            _ => {}
        }
        cx.notify();
        true
    }

    /// The sheet, while open.
    pub(crate) fn edit_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.needs.edit.as_ref()?;
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let title = match self.needs.intake.as_ref() {
            Some((key, Ok(v))) if *key == e.task => format!("{key} · {}", v.title),
            _ => e.task.clone(),
        };
        let body: AnyElement = match self.edit_rows() {
            None => div()
                .p(px(24.0))
                .text_color(hsla(c.fg3))
                .child("Reading the task…")
                .into_any_element(),
            Some(rows) => {
                let mut list = div().flex().flex_col().gap(px(2.0)).p(px(10.0));
                let mut group: Option<String> = None;
                for (i, row) in rows.iter().enumerate() {
                    if row.workspace != group {
                        group.clone_from(&row.workspace);
                        if let Some(ws) = &row.workspace {
                            list = list.child(
                                div()
                                    .mt(px(10.0))
                                    .px(px(10.0))
                                    .pb(px(4.0))
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(crate::tasks::card::ws_chip(
                                        &t,
                                        ws,
                                        self.ws_color_of(ws).unwrap_or(c.fg2),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(hsla(c.fg2))
                                            .child("Workspace"),
                                    ),
                            );
                        }
                    }
                    let on = i == e.focus;
                    list = list.child(
                        edit_row(&t, row, i, on, cx).children(self.needs.edit_reveal.mark(on)),
                    );
                }
                list.into_any_element()
            }
        };
        let close = cx.listener(|app, _, _, cx| {
            app.needs.edit = None;
            cx.notify();
        });
        let hint = |k: &'static str, what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(Kbd::new(&t, k))
                .child(what)
        };
        Some(
            div()
                .id("edit-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_start()
                .justify_center()
                .pt(px(70.0))
                .bg(hsla(c.scrim))
                .occlude()
                .on_mouse_down(MouseButton::Left, close)
                .child(
                    div()
                        .id("edit-sheet")
                        .w(px(640.0))
                        .max_w(gpui::relative(0.94))
                        .h_auto()
                        .flex()
                        .flex_col()
                        .rounded(px(14.0))
                        .bg(hsla(c.win))
                        .border_1()
                        .border_color(hsla(c.line2))
                        .shadow(pop_shadow(t.is_dark()))
                        .overflow_hidden()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .px(px(18.0))
                                .h(px(52.0))
                                .border_b_1()
                                .border_color(hsla(c.line))
                                .child(Icon::new(path::PENCIL, c.accent_fg).size(15.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(c.fg))
                                        .child(format!("Edit {title}")),
                                )
                                .child(Kbd::new(&t, "esc")),
                        )
                        .child(
                            div()
                                .id("edit-rows")
                                .max_h(px(560.0))
                                .overflow_y_scroll()
                                .track_scroll(self.needs.edit_reveal.handle())
                                .child(body),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(14.0))
                                .px(px(18.0))
                                .py(px(10.0))
                                .border_t_1()
                                .border_color(hsla(c.line))
                                .bg(hsla(c.raised))
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg3))
                                .child(hint("j k", "row"))
                                .child(hint("← →", "change"))
                                .child(hint("⌫", "reset override"))
                                .child(hint("t", "type"))
                                .child(hint("w", "workspaces")),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// One row: label, value with ‹ › arrows when focused, and its origin chip.
fn edit_row(
    t: &Arc<Theme>,
    row: &Row,
    i: usize,
    focused: bool,
    cx: &mut Context<TakoApp>,
) -> gpui::Stateful<gpui::Div> {
    let c = &t.c;
    let arrow = |glyph, forward: bool| {
        let r = row.clone();
        div()
            .id(SharedString::from(format!("edit-{i}-{forward}")))
            .flex()
            .items_center()
            .justify_center()
            .size(px(20.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(|s| s.bg(hsla(c.hover)))
            .on_click(cx.listener(move |app, _, _, cx| {
                if let Some(v) = step(&r, forward) {
                    app.edit_send(&r, v, cx);
                }
            }))
            .child(Icon::new(glyph, c.fg2).size(12.0))
    };
    let r = row.clone();
    div()
        .id(SharedString::from(format!("edit-row-{i}")))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .h(px(36.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .when(focused, |d| {
            d.bg(hsla(c.sel))
                .border_1()
                .border_color(hsla(c.accent_ring))
        })
        .child(
            div()
                .w(px(130.0))
                .flex_none()
                .text_size(px(12.5))
                .text_color(hsla(c.fg3))
                .child(row.label.clone()),
        )
        .child(arrow(path::BACK, false))
        .child(
            div()
                .min_w(px(150.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.fg))
                .child(row.value.clone()),
        )
        .child(arrow(path::FORWARD, true))
        .child(div().flex_1())
        .children(row.origin.clone().map(|o| {
            let chip = OriginChip::new(t, SharedString::from(format!("edit-origin-{i}")), o);
            if r.origin == Some(Origin::Override) {
                let r = r.clone();
                let this = cx.entity().downgrade();
                chip.on_reset(move |_, cx| {
                    let _gone = this.update(cx, |app, cx| app.edit_send(&r, Value::Null, cx));
                })
                .into_any_element()
            } else {
                chip.into_any_element()
            }
        }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::needs::intake::{review, tests::auth};

    fn choices() -> Choices {
        Choices {
            types: vec![
                ("feature".into(), "Feature".into()),
                ("bug_fix".into(), "Bug Fix".into()),
            ],
            workflows: vec!["Standard Development".into(), "TDD".into()],
            agents: vec!["nova".into(), "rex".into()],
        }
    }

    #[test]
    fn rows_cover_type_priority_and_each_workspace() {
        let r = review(&auth());
        let rows = rows(&r, &choices());
        let labels: Vec<_> = rows
            .iter()
            .map(|r| format!("{}:{}", r.workspace.as_deref().unwrap_or("-"), r.label))
            .collect();
        assert_eq!(
            labels,
            [
                "-:Type",
                "-:Priority",
                "BE:Workflow",
                "BE:Waits for",
                "BE:Agent · lead",
                "BE:Agent · tester",
                "FE:Workflow",
                "FE:Waits for",
                "FE:Agent · lead",
                "FE:Agent · tester",
            ]
        );
        // The dependency choices are the other workspaces and nothing.
        assert_eq!(rows[3].choices.len(), 2);
        assert_eq!(rows[7].value, "Backend");
        // A workflow's version doesn't hide it among the names.
        assert_eq!(rows[2].value, "Standard Development v1");
        assert_eq!(step(&rows[2], true), Some(json!("TDD")));
        // Priority steps from P0 (yours) to P1 and wraps back.
        assert_eq!(step(&rows[1], true), Some(json!(1)));
        assert_eq!(step(&rows[1], false), Some(json!(4)));
    }
}
