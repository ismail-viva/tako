//! A written task in Needs you: what the Writer made of your words, with every value's origin
//! (type, priority, criteria, questions, and per workspace its workflow and agents), and what
//! you can do before it starts besides starting, sending back and rejecting it: edit its setup,
//! have it rewritten, put it in the backlog or close it as a duplicate. It reads takod's
//! `task.intake` for the selected one, again after every change.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{Context, Div, FontWeight, InteractiveElement as _, IntoElement, Styled as _, div, px};
use tako_proto::setup::{IntakeView, TaskMoveParams};

use super::intake::{self, Review};
use super::page::Item;
use crate::agents::parts::ctitle;
use crate::app::TakoApp;
use crate::components::icon::{Icon, path};
use crate::components::origin::OriginChip;
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The gap between the parts of the review.
const GAP: f32 = 10.0;

impl TakoApp {
    /// The key of the selected written task.
    pub(crate) fn review_key(&self) -> Option<String> {
        if !self.on_needs() {
            return None;
        }
        let (_, item) = self.needs_selected()?;
        item.task.filter(|_| item.row.approval_type == "task")
    }

    /// takod's answer to a read of a written task.
    pub(crate) fn intake_read(
        &mut self,
        key: &str,
        result: Result<Box<IntakeView>, String>,
        cx: &mut Context<Self>,
    ) {
        self.needs.intake = Some((key.to_owned(), result));
        cx.notify();
    }

    /// Runs an `approval.` command only a written task has; false for one it doesn't have.
    pub(super) fn review_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        let own = matches!(verb, "edit" | "rewrite" | "backlog" | "duplicate");
        if !own {
            return false;
        }
        let Some((task, item)) = self.review_key().zip(self.needs_own(cx)) else {
            return true;
        };
        match verb {
            "edit" => self.edit_open(cx),
            "rewrite" => self.rewrite_open(cx),
            "backlog" => self.review_move(item.id, task, "backlog", None, cx),
            _ => self.ask(
                Confirm {
                    title: format!("Close {task} as a duplicate?").into(),
                    body: format!(
                        "“{}” goes to the archive and no agent works on it. You can bring it \
                         back on Tasks.",
                        item.task_title
                    )
                    .into(),
                    label: "Close as duplicate".into(),
                    danger: true,
                    action: ConfirmAction::Duplicate {
                        approval: item.id,
                        task,
                    },
                },
                cx,
            ),
        }
        true
    }

    /// Archives a written task as a duplicate, once confirmed.
    pub(crate) fn review_archive(
        &mut self,
        approval: String,
        task: String,
        cx: &mut Context<Self>,
    ) {
        self.review_move(approval, task, "reject", Some("duplicate"), cx);
    }

    /// Moves a written task, which takes its approval off the list.
    fn review_move(
        &mut self,
        approval: String,
        task: String,
        action: &str,
        reason: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let request = Request::MoveTask(TaskMoveParams {
            id: task,
            action: action.to_owned(),
            reason: reason.map(ToOwned::to_owned),
        });
        self.needs_ask(approval, request, cx);
    }

    /// The written task `item` asks about, in the details.
    pub(super) fn review_body(&self, t: &Arc<Theme>, item: &Item) -> Div {
        let quiet = |text: String| div().text_color(hsla(t.c.fg2)).child(text);
        match &self.needs.intake {
            Some((key, Ok(v))) if Some(key) == item.task.as_ref() => {
                let mut r = intake::review(v);
                // Intake names the type by code; the board has its name.
                let tasks = self.store.board.as_ref().map_or(&[][..], |b| &b.tasks);
                let named = tasks.iter().find(|t| t.key == *key);
                if let (Some(ty), Some(name)) = (
                    r.task_type.as_mut(),
                    named.and_then(|t| t.task_type.as_ref()),
                ) {
                    ty.value.clone_from(&name.name);
                }
                self.review_parts(t, &r)
            }
            Some((key, Err(e))) if Some(key) == item.task.as_ref() => {
                quiet(format!("Can’t read this task: {e}"))
            }
            _ => quiet("Reading the task…".to_owned()),
        }
    }

    fn review_parts(&self, t: &Arc<Theme>, r: &Review) -> Div {
        let c = &t.c;
        let fact = |label: &'static str, value: String, chip: Option<OriginChip>| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_h(px(26.0))
                .child(
                    div()
                        .w(px(84.0))
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child(label),
                )
                .child(div().font_weight(FontWeight::MEDIUM).child(value))
                .children(chip)
        };
        let bullets = |items: &[String], color| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(items.iter().map(move |s| {
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            div()
                                .mt(px(7.0))
                                .size(px(5.0))
                                .rounded_full()
                                .bg(hsla(color)),
                        )
                        .child(div().flex_1().text_color(hsla(c.fg)).child(s.clone()))
                }))
        };
        let ty = r.task_type.as_ref().map(|f| {
            let chip = OriginChip::new(t, "rv-type", f.origin.clone());
            fact("Type", f.value.clone(), Some(chip))
        });
        let priority = r.priority.as_ref().map(|f| {
            let chip = OriginChip::new(t, "rv-prio", f.origin.clone());
            fact("Priority", f.value.clone(), Some(chip))
        });
        let sure = r
            .confidence
            .map(|n| fact("Confidence", format!("{n}%"), None));
        div()
            .flex()
            .flex_col()
            .gap(px(GAP))
            .when(!r.questions.is_empty(), |d| {
                d.child(ctitle(t, path::QUESTION, "Questions for you", "", ""))
                    .child(
                        div()
                            .p(px(12.0))
                            .rounded(px(9.0))
                            .bg(wash(c.yellow, 0.10))
                            .border_1()
                            .border_color(wash(c.yellow, 0.30))
                            .child(bullets(&r.questions, c.yellow)),
                    )
            })
            .children(r.description.as_ref().map(|text| {
                div()
                    .px(px(14.0))
                    .py(px(12.0))
                    .rounded(px(9.0))
                    .bg(hsla(c.raised))
                    .border_1()
                    .border_color(hsla(c.line))
                    .child(crate::prose::prose(t, text, t.sizes.ui))
            }))
            .when(!r.criteria.is_empty(), |d| {
                d.child(ctitle(t, path::CRITERIA, "Acceptance criteria", "", ""))
                    .child(bullets(&r.criteria, c.accent))
            })
            .child(ctitle(t, path::SPARKLES, "Setup", "", ""))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .children(ty)
                    .children(priority)
                    .children(sure),
            )
            .children(
                r.workspaces
                    .iter()
                    .enumerate()
                    .map(|(i, w)| self.review_workspace(t, i, w)),
            )
            .when(!r.depends_on.is_empty(), |d| {
                d.child(ctitle(t, path::LINK, "Waits for", "", ""))
                    .child(bullets(&r.depends_on, c.fg3))
            })
    }

    fn review_workspace(
        &self,
        t: &Arc<Theme>,
        i: usize,
        w: &intake::Workspace,
    ) -> impl IntoElement + use<> {
        let c = &t.c;
        let color = self.ws_color_of(&w.code).unwrap_or(c.fg2);
        let line = || {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
        };
        div()
            .id(("rv-ws", i))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(9.0))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.line))
            .child(
                line()
                    .child(crate::tasks::card::ws_chip(t, &w.code, color))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(w.name.clone()),
                    )
                    .child(OriginChip::new(t, ("rv-ws-origin", i), w.origin.clone()))
                    .children(w.depends_on.as_ref().map(|d| {
                        line()
                            .gap(px(4.0))
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child(Icon::new(path::LOCK, c.fg3).size(11.0))
                            .child(format!("waits for {d}"))
                    })),
            )
            .children(w.reason.as_ref().map(|why| {
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg2))
                    .child(why.clone())
            }))
            .child(
                line()
                    .text_size(px(12.5))
                    .child(Icon::new(path::BRANCH, c.fg3).size(12.0))
                    .child(w.workflow.value.clone())
                    .child(OriginChip::new(t, ("rv-wf", i), w.workflow.origin.clone())),
            )
            .when(!w.agents.is_empty(), |d| {
                d.child(
                    line()
                        .gap(px(6.0))
                        .children(w.agents.iter().map(|(role, agent)| {
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .h(px(22.0))
                                .px(px(7.0))
                                .rounded(px(11.0))
                                .bg(hsla(c.raised2))
                                .text_size(px(11.5))
                                .child(self.agent_avatar(agent, 14.0))
                                .child(agent.clone())
                                .child(div().text_color(hsla(c.fg3)).child(role.clone()))
                        })),
                )
            })
    }
}
