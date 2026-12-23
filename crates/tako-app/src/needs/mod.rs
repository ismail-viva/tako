//! Needs you (step 7.5): every pending approval, of every project, in one list, oldest first, with
//! the selected one on the right and its decisions in the footer. It reads takod's
//! `approval.list` (re-read after every event) and decides through `approval.decide`, so the
//! agent that asked carries on as it does from the CLI.
//!
//! Keys (the `approval` context): j/k move, a approves (allows, answers, acknowledges), c asks
//! for changes (acknowledges a blocker), x rejects or denies, 1 and 2 pick a question's option,
//! n writes the note (Enter keeps it, ⌘Enter sends it, Escape stops), Enter opens the task.
//! The Dashboard's a, c and x decide the selected task's oldest approval.

pub(crate) mod model;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use tako_proto::approval::ApprovalRow;

use self::model::Act;
use crate::agents::parts::ctitle;
use crate::app::TakoApp;
use crate::components::badge::{Kbd, StatusBadge};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::reveal::Reveal;
use crate::components::{hsla, wash};
use crate::connection::Request;
use crate::dashboard::model::{age, approval_status};
use crate::parts::Part;
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// The Needs you screen's state.
#[derive(Debug, Clone, Default)]
pub(crate) struct NeedsState {
    /// The selected approval, by id; the first row when it is gone.
    pub(crate) selected: Option<String>,
    /// Keeps that row in view.
    reveal: Reveal,
    /// The note typed for the selected approval.
    pub(crate) note: String,
    /// The caret and selection in the note.
    caret: crate::textedit::Caret,
    /// Keys go to the note.
    pub(crate) typing: bool,
}

impl TakoApp {
    /// Whether Needs you is what shows.
    pub(crate) fn on_needs(&self) -> bool {
        self.shell.destination == Destination::NeedsYou && !self.on_detail()
    }

    /// The pending approvals of every project, oldest first: what the sidebar's badge counts.
    pub(crate) fn needs_rows(&self) -> Vec<&ApprovalRow> {
        self.store
            .approvals
            .as_deref()
            .map_or_else(Vec::new, model::rows)
    }

    /// The selected approval and its place in the list.
    pub(crate) fn needs_selected(&self) -> Option<(usize, &ApprovalRow)> {
        let rows = self.needs_rows();
        let at = self
            .needs
            .selected
            .as_ref()
            .and_then(|id| rows.iter().position(|r| &r.id == id))
            .unwrap_or(0);
        rows.get(at).map(|r| (at, *r))
    }

    fn needs_select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.needs.selected != id {
            self.needs.note.clear();
            self.needs.typing = false;
        }
        self.needs.selected = id;
        cx.notify();
    }

    /// Moves the selection by `by` rows (j/k).
    pub(crate) fn needs_move(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.needs_rows();
        if rows.is_empty() {
            return;
        }
        let at = self.needs_selected().map_or(0, |(i, _)| i);
        let to = crate::keys::wrap(at, by, rows.len());
        let id = rows.get(to).map(|r| r.id.clone());
        self.needs_select(id, cx);
        self.needs.reveal.follow(by);
    }

    /// Opens Needs you on `task`'s oldest approval (r on a task).
    pub(crate) fn needs_open_for(&mut self, task: &str, cx: &mut Context<Self>) {
        let id = self
            .needs_rows()
            .into_iter()
            .find(|r| r.task.as_deref() == Some(task))
            .map(|r| r.id.clone());
        if self.on_detail() {
            self.close_detail(cx);
        }
        self.go(Destination::NeedsYou, cx);
        if id.is_none() {
            self.toast(format!("{task} has nothing waiting for you"), cx);
        }
        self.needs_select(id, cx);
    }

    /// r on the task detail: its approval in Needs you.
    pub(crate) fn needs_open_from_detail(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self
            .detail
            .as_ref()
            .filter(|_| self.on_detail())
            .map(|d| d.task.clone())
        else {
            return;
        };
        self.needs_open_for(&task, cx);
    }

    /// a, c or x on the selected approval.
    pub(crate) fn needs_decide(&mut self, act: Act, cx: &mut Context<Self>) {
        let Some((_, row)) = self.needs_selected() else {
            return;
        };
        let sent = model::decision(row, act, &self.needs.note);
        self.send_decision(sent, cx);
    }

    fn send_decision(
        &mut self,
        sent: Result<tako_proto::approval::DecideParams, String>,
        cx: &mut Context<Self>,
    ) {
        match sent {
            Err(why) => self.toast_error(why, cx),
            Ok(params) => {
                if self
                    .control
                    .as_ref()
                    .is_some_and(|c| c.send(Request::Decide(params)))
                {
                    self.needs.typing = false;
                } else {
                    self.toast_error("Can't reach takod".into(), cx);
                }
            }
        }
        cx.notify();
    }

    /// Decides the approval `id` from the Dashboard, with `note` as its answer or note. One
    /// that needs more words opens Needs you with what there is.
    pub(crate) fn needs_decide_id(
        &mut self,
        id: &str,
        act: Act,
        note: &str,
        cx: &mut Context<Self>,
    ) {
        let sent = self
            .needs_rows()
            .into_iter()
            .find(|r| r.id == id)
            .map(|r| model::decision(r, act, note));
        match sent {
            Some(Ok(params)) => self.send_decision(Ok(params), cx),
            _ => self.needs_open_id(id, note, cx),
        }
    }

    /// Opens Needs you on the approval `id`, with `note` in its note.
    pub(crate) fn needs_open_id(&mut self, id: &str, note: &str, cx: &mut Context<Self>) {
        self.go(Destination::NeedsYou, cx);
        let known = self.needs_rows().iter().any(|r| r.id == id);
        self.needs_select(known.then(|| id.to_owned()), cx);
        if known && !note.is_empty() {
            note.clone_into(&mut self.needs.note);
        }
    }

    /// 1 or 2: a question's option becomes the answer.
    pub(crate) fn needs_pick(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some((_, row)) = self.needs_selected() else {
            return;
        };
        match model::option(row, n) {
            Some(text) => self.needs.note = text,
            None => self.toast(format!("No option {n} here"), cx),
        }
        cx.notify();
    }

    /// n: keys go to the note.
    pub(crate) fn needs_start_note(&mut self, cx: &mut Context<Self>) {
        if self.needs_selected().is_some() {
            self.needs.typing = true;
            self.needs.caret.reset();
            cx.notify();
        }
    }

    /// Enter: the selected approval's task detail.
    pub(crate) fn needs_open_task(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.needs_selected().and_then(|(_, r)| r.task.clone()) else {
            self.toast("This approval isn't about a task".into(), cx);
            return;
        };
        self.open_detail(task, cx);
    }

    /// Opens the asking session's pane on the Sessions screen.
    pub(crate) fn needs_open_session(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.needs_selected().and_then(|(_, r)| r.session.clone()) else {
            self.toast("No session asked this one".into(), cx);
            return;
        };
        let found = self
            .store
            .finder
            .rows
            .iter()
            .find(|r| r.handle == s || r.id == s)
            .map(|r| (r.id.clone(), r.handle.clone()));
        match found {
            Some((id, handle)) => self.open_terminal(id, handle, cx),
            None => self.open_agent(&s, None, cx),
        }
    }

    /// takod's answer to a decision.
    pub(crate) fn decided(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        match result {
            Ok(text) => {
                self.needs.note.clear();
                self.toast(text, cx);
            }
            Err(e) => self.toast_error(format!("Can't decide: {e}"), cx),
        }
    }

    /// A keystroke while the note takes keys; true when used.
    pub(crate) fn needs_note_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let command = m.platform || m.control;
        let k = ks.key.as_str();
        let needs = &mut self.needs;
        // The caret's keys first: the arrows, Home and End, word keys, Shift to select.
        if needs.caret.key(&mut needs.note, ks, true).is_some() {
            cx.notify();
            return true;
        }
        match k {
            "enter" if command => {
                self.needs_decide(Act::Approve, cx);
                return true;
            }
            "enter" | "escape" => needs.typing = false,
            "space" => needs.caret.insert(&mut needs.note, " ", None),
            _ if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let text = crate::keys::paste_text(&text, true);
                    needs.caret.insert(&mut needs.note, &text, None);
                }
            }
            _ => match crate::keys::typed(ks) {
                Some(c) => needs.caret.insert(&mut needs.note, c, None),
                None if command || m.alt => return matches!(k, "q" | "w"),
                None => {}
            },
        }
        cx.notify();
        true
    }

    /// The screen.
    pub(crate) fn needs_view(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Arc::clone(&self.theme);
        if self.store.approvals.is_none() {
            return StateView::loading(&t, "Reading what needs you…").into_any_element();
        }
        let rows = self.needs_rows();
        if rows.is_empty() {
            return StateView::empty(
                &t,
                "Nothing needs you",
                "Plans, questions, permissions, reviews, blockers and failures show here.",
            )
            .into_any_element();
        }
        let now = self.store.summary.as_ref().map_or(0, |s| s.now);
        let selected = self.needs_selected();
        let at = selected.map_or(0, |(i, _)| i);
        let list = rows.iter().enumerate().fold(
            div()
                .id("needs-list")
                .w(px(350.0))
                .flex_none()
                .h_full()
                .overflow_y_scroll()
                .track_scroll(self.needs.reveal.handle())
                .p(px(10.0))
                .bg(t.glass.pane(t.c.win))
                .border_r_1()
                .border_color(hsla(t.c.line))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .pb(px(10.0))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("Needs you"))
                        .child(
                            div()
                                .text_color(hsla(t.c.fg3))
                                .child(format!("{} waiting", rows.len())),
                        ),
                ),
            |list, (i, r)| {
                let id = r.id.clone();
                let meta = if now > 0 {
                    age(now, r.created_at)
                } else {
                    String::new()
                };
                list.child(
                    need_row(&t, i, r, i == at, &meta)
                        .children(self.needs.reveal.mark(i == at))
                        .on_click(cx.listener(move |app, e: &gpui::ClickEvent, _, cx| {
                            app.needs_select(Some(id.clone()), cx);
                            if e.click_count() > 1 {
                                app.needs_open_task(cx);
                            }
                        })),
                )
            },
        );
        let detail = selected.map(|(_, r)| self.needs_detail(&t, r, cx));
        div()
            .flex()
            .flex_row()
            .size_full()
            .child(self.part(Part::List, div().flex_none().h_full().child(list)))
            .children(detail.map(|d| {
                let d = div().flex().flex_1().min_w_0().h_full().child(d);
                self.part(Part::Detail, d)
            }))
            .into_any_element()
    }

    fn needs_detail(&self, t: &Arc<Theme>, r: &ApprovalRow, cx: &mut Context<Self>) -> AnyElement {
        let b = model::buttons(&r.approval_type);
        let task_title = r.task.as_deref().and_then(|key| {
            self.store
                .board
                .as_ref()
                .and_then(|bd| bd.tasks.iter().find(|x| x.key == key))
                .map(|x| x.title.clone())
        });
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .text_size(px(12.0))
            .text_color(hsla(t.c.fg2))
            .child(
                StatusBadge::new(t, approval_status(&r.approval_type))
                    .label(model::label(&r.approval_type)),
            )
            .children(r.task.clone().map(|k| {
                self.link("need-detail-task", Ref::Task(k.clone()))
                    .font(t.fonts.mono.clone())
                    .child(k)
            }))
            .children(task_title.map(|x| div().child(format!("· {x}"))));
        let from = match &r.session {
            Some(s) => self.link(
                "need-detail-session",
                Ref::Agent {
                    who: s.clone(),
                    task: None,
                },
            ),
            None => div().id("need-detail-session"),
        };
        let from = from
            .self_start()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .text_color(hsla(t.c.fg2))
            .children(r.session.as_deref().map(|s| self.agent_avatar(s, 18.0)))
            .child(
                r.session
                    .clone()
                    .map_or_else(|| "Asked by Tako".to_owned(), |s| format!("Asked by {s}")),
            );
        let options = r.options.iter().enumerate().map(|(i, o)| {
            let n = i + 1;
            let picked = self.needs.note == *o;
            div()
                .id(SharedString::from(format!("need-option-{n}")))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(t.radii.control))
                .bg(hsla(if picked { t.c.sel } else { t.c.raised }))
                .border_1()
                .border_color(hsla(if picked { t.c.accent_ring } else { t.c.line2 }))
                .when(!picked, |e| e.hover(|s| s.bg(hsla(t.c.hover))))
                .cursor_pointer()
                .child(Kbd::new(t, n.to_string()))
                .child(div().flex_1().child(o.clone()))
                .on_click(cx.listener(move |app, _, _, cx| app.needs_pick(n, cx)))
        });
        let body = div()
            .id("needs-detail")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.parts.scroll)
            .px(px(28.0))
            .py(px(22.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(head)
            .child(
                div()
                    .mt(px(2.0))
                    .text_size(px(20.0))
                    .font_weight(FontWeight(650.0))
                    .text_color(hsla(t.c.fg))
                    .child(r.title.clone()),
            )
            .child(from)
            .children(r.body.clone().map(|text| {
                div()
                    .mt(px(6.0))
                    .px(px(16.0))
                    .py(px(14.0))
                    .rounded(px(t.radii.window))
                    .bg(hsla(t.c.raised))
                    .border_1()
                    .border_color(hsla(t.c.line))
                    .whitespace_normal()
                    .child(text)
            }))
            .when(!r.options.is_empty(), |e| {
                e.child(ctitle(t, path::MESSAGE, "Answer", "", ""))
            })
            .children(options);
        let note = div()
            .id("needs-note")
            .w_full()
            .px(px(10.0))
            .py(px(6.0))
            .rounded(px(6.0))
            .bg(hsla(t.c.content))
            .border_1()
            .border_color(hsla(if self.needs.typing {
                t.c.accent
            } else {
                t.c.line2
            }))
            .text_color(hsla(if self.needs.note.is_empty() {
                t.c.fg3
            } else {
                t.c.fg
            }))
            .child(if self.needs.typing && !self.needs.note.is_empty() {
                let edit = crate::new_task::Editing::of(
                    self.needs.caret,
                    Some(cx.entity().downgrade()),
                    |app, at, extend| {
                        let needs = &mut app.needs;
                        needs.caret.place(&needs.note, at, extend);
                    },
                );
                crate::new_task::edited_text(t, &self.needs.note, edit)
            } else if self.needs.note.is_empty() {
                let caret = div().w(px(1.5)).h(px(15.0)).bg(hsla(t.c.accent_fg));
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .when(self.needs.typing, |d| d.child(caret))
                    .child(SharedString::from(b.note_hint))
                    .into_any_element()
            } else {
                SharedString::from(self.needs.note.clone()).into_any_element()
            })
            .on_click(cx.listener(|app, _, _, cx| {
                // A click in the note being typed places the caret; it doesn't move it back.
                if !app.needs.typing {
                    app.needs_start_note(cx);
                }
            }));
        let row = || div().flex().flex_row().items_center().gap(px(10.0));
        let footer = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(28.0))
            .py(px(12.0))
            .border_t_1()
            .border_color(hsla(t.c.line))
            .bg(t.glass.pane(t.c.win))
            .child(note)
            .child(
                row()
                    .justify_between()
                    .child(
                        row()
                            .child(
                                Button::new(t, "needs-task", "Open task")
                                    .kind(ButtonKind::Secondary)
                                    .disabled(r.task.is_none())
                                    .when_some(
                                        self.key_hint("task.open@approval"),
                                        Button::shortcut,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| app.needs_open_task(cx))),
                            )
                            .child(
                                Button::new(t, "needs-session", "Session")
                                    .kind(ButtonKind::Secondary)
                                    .disabled(r.session.is_none())
                                    .on_click(
                                        cx.listener(|app, _, _, cx| app.needs_open_session(cx)),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .children(b.secondary.map(|label| {
                                Button::new(t, "needs-changes", label)
                                    .kind(ButtonKind::Secondary)
                                    .when_some(
                                        self.key_hint("approval.request_changes@approval"),
                                        Button::shortcut,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.needs_decide(Act::Changes, cx)
                                    }))
                            }))
                            .children(b.reject.map(|label| {
                                Button::new(t, "needs-reject", label)
                                    .kind(ButtonKind::Danger)
                                    .when_some(
                                        self.key_hint("approval.deny@approval"),
                                        Button::shortcut,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.needs_decide(Act::Reject, cx)
                                    }))
                            }))
                            .child(
                                Button::new(t, "needs-approve", b.primary)
                                    .kind(ButtonKind::Primary)
                                    .when_some(
                                        self.key_hint("approval.approve@approval"),
                                        Button::shortcut,
                                    )
                                    .on_click(cx.listener(|app, _, _, cx| {
                                        app.needs_decide(Act::Approve, cx)
                                    })),
                            ),
                    ),
            );
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(body)
            .child(footer)
            .into_any_element()
    }
}

/// The icon for an approval type (the design's inbox row tiles).
pub(crate) fn type_icon(kind: &str) -> Glyph {
    match kind {
        "clarification" => path::MESSAGE,
        "plan" => path::PLAN,
        "work" => path::CHECKS,
        "merge" => path::MERGE,
        "permission" => path::SHIELD,
        "blocker" => path::ALERT,
        "failure" => path::RISK,
        "delivered" => path::ROCKET,
        _ => path::INBOX,
    }
}

/// One row of the list: a status-tinted icon tile, then the type, task and age over the title.
fn need_row(
    t: &Arc<Theme>,
    i: usize,
    r: &ApprovalRow,
    on: bool,
    age: &str,
) -> gpui::Stateful<gpui::Div> {
    let c = &t.c;
    let col = t.status_color(approval_status(&r.approval_type));
    div()
        .id(SharedString::from(format!("need-{i}")))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(11.0))
        .px(px(12.0))
        .py(px(10.0))
        .mb(px(2.0))
        .rounded(px(t.radii.control))
        .when(on, |e| e.bg(hsla(c.accent_soft)))
        .when(!on, |e| e.hover(|s| s.bg(hsla(c.hover))))
        .cursor_pointer()
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(26.0))
                .rounded(px(7.0))
                .bg(wash(col, 0.15))
                .child(Icon::new(type_icon(&r.approval_type), col).size(14.0)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg2))
                        .child(model::label(&r.approval_type))
                        .children(
                            r.task
                                .clone()
                                .map(|k| div().font(t.fonts.mono.clone()).child(k)),
                        )
                        .child(div().flex_1())
                        .child(age.to_owned()),
                )
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                        .line_height(gpui::relative(1.3))
                        .child(r.title.clone()),
                ),
        )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::{Entity, TestAppContext, VisualTestContext};
    use tako_proto::approval::{ApprovalRow, DecideParams};

    use super::*;
    use crate::shell::nav::Destination;
    use crate::store::Update;

    fn row(id: &str, kind: &str, at: i64) -> ApprovalRow {
        let mut r = model::tests::row(id, kind, at);
        r.project_id = "P1".into();
        r
    }

    fn set(view: &Entity<TakoApp>, cx: &mut VisualTestContext, rows: Vec<ApprovalRow>) {
        view.update(cx, |app, cx| {
            if let Some(c) = app.store.counts.as_mut() {
                c.pending_approvals = rows.len() as u64;
            }
            app.store.apply(Update::Approvals(rows));
            app.update_menu_count(cx);
            cx.notify();
        });
        cx.run_until_parked();
    }

    fn sent(
        asked: &mut futures::channel::mpsc::UnboundedReceiver<Request>,
        id: &str,
        decision: &str,
        answer: Option<&str>,
        note: Option<&str>,
    ) {
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Decide(DecideParams {
                approval: id.into(),
                decision: decision.into(),
                answer: answer.map(Into::into),
                note: note.map(Into::into),
            })
        );
    }

    /// The status bar names what a, c and x do for the approval selected, as its buttons do.
    #[gpui::test]
    fn the_status_bar_hints_follow_the_approval(cx: &mut TestAppContext) {
        let (view, cx, _asked) = crate::tasks::tests::open(3, cx);
        view.update(cx, |app, cx| app.go(Destination::NeedsYou, cx));
        for kind in [
            "plan",
            "work",
            "merge",
            "permission",
            "clarification",
            "blocker",
            "failure",
        ] {
            set(&view, cx, vec![row("a1", kind, 1)]);
            let hints = view.read_with(cx, |app, _| crate::shell::status_bar::hints(app));
            let hint = |key: &str| hints.iter().find(|(k, _)| *k == key).map(|(_, what)| *what);
            let b = model::buttons(kind);
            let a = hint("a").unwrap_or_else(|| panic!("{kind}: no hint for a"));
            assert!(b.primary.to_lowercase().starts_with(a), "{kind}: a is {a}");
            assert_eq!(hint("c").is_some(), b.secondary.is_some(), "{kind}: c");
            assert_eq!(hint("x").is_some(), b.reject.is_some(), "{kind}: x");
        }
    }

    /// Every approval type is decided from Needs you with keys, oldest first, and each
    /// decision goes to takod's approval.decide (whose daemon tests show the agent going on).
    #[gpui::test]
    fn each_type_is_decided_here(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
        let mut clar = row("a2", "clarification", 2);
        clar.options = vec!["Use Stripe".into(), "Use PayPal".into()];
        let mut all = vec![
            row("a6", "failure", 6),
            row("a1", "plan", 1),
            clar,
            row("a3", "permission", 3),
            row("a4", "work", 4),
            row("a5", "blocker", 5),
        ];
        set(&view, cx, all.clone());
        view.read_with(cx, |app, _| assert_eq!(app.menu_count, Some(6)));
        view.update(cx, |app, cx| app.go(Destination::NeedsYou, cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let first = view.read_with(cx, |app, _| app.needs_selected().unwrap().1.id.clone());
        assert_eq!(first, "a1", "oldest first");

        // Plan: c needs a note first, then n, typing, and c sends the change request.
        cx.simulate_keystrokes("c");
        cx.run_until_parked();
        assert!(asked.try_recv().is_err(), "no note, nothing sent");
        cx.simulate_keystrokes("n a d d space t e s t s enter c");
        cx.run_until_parked();
        sent(&mut asked, "a1", "request_changes", None, Some("add tests"));
        view.update(cx, |app, cx| {
            app.decided(Ok("SHOP-1 · Changes asked".into()), cx)
        });
        all.retain(|r| r.id != "a1");
        set(&view, cx, all.clone());

        // Clarification: 2 picks the second option and a sends it as the answer.
        cx.simulate_keystrokes("2 a");
        cx.run_until_parked();
        sent(&mut asked, "a2", "answer", Some("Use PayPal"), None);
        view.update(cx, |app, cx| app.decided(Ok("Answer sent".into()), cx));
        all.retain(|r| r.id != "a2");
        set(&view, cx, all.clone());

        // Permission: x denies.
        cx.simulate_keystrokes("x");
        cx.run_until_parked();
        sent(&mut asked, "a3", "reject", None, None);
        all.retain(|r| r.id != "a3");
        set(&view, cx, all.clone());

        // Review: a approves.
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        sent(&mut asked, "a4", "approve", None, None);
        all.retain(|r| r.id != "a4");
        set(&view, cx, all.clone());

        // Blocker: guidance typed, then cmd/ctrl-enter sends it as the answer.
        cx.simulate_keystrokes("n g o space o n");
        cx.run_until_parked();
        view.update(cx, |app, cx| app.needs_decide(model::Act::Approve, cx));
        cx.run_until_parked();
        sent(&mut asked, "a5", "answer", Some("go on"), None);
        view.update(cx, |app, cx| app.decided(Ok("Answer sent".into()), cx));
        all.retain(|r| r.id != "a5");
        set(&view, cx, all.clone());

        // Failure: a acknowledges.
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        sent(&mut asked, "a6", "acknowledge", None, None);
        set(&view, cx, Vec::new());
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert!(app.needs_selected().is_none());
            assert_eq!(app.menu_count, Some(0));
        });
    }

    /// a on the Dashboard approves the selected task's oldest approval.
    #[gpui::test]
    fn dashboard_a_approves(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(3, cx);
        view.update(cx, |app, cx| {
            let mut summary = crate::dashboard::model::tests::summary();
            for t in &mut summary.tasks {
                if t.project_id == "p1" {
                    t.project_id = "P1".into();
                }
            }
            app.store.summary = Some(summary);
            app.go(Destination::Dashboard, cx);
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let key = view.read_with(cx, |app, _| app.dashboard_selected_key().unwrap());
        let mut plan = row("b1", "plan", 1);
        plan.task = Some(key);
        set(&view, cx, vec![plan]);
        // The Dashboard asked for its charts.
        while asked.try_recv().is_ok() {}
        cx.simulate_keystrokes("a");
        cx.run_until_parked();
        sent(&mut asked, "b1", "approve", None, None);
    }
}
