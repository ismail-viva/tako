//! What you do about the whole task on its page: try a stuck one again (a), send its work back
//! with a note (c), cancel it (X, and x on a stuck one), answer what it asks (a, c and x) and say
//! when Tako asks you about it (A).

use gpui::{Context, Keystroke};
use tako_proto::setup::{TaskConfigureParams, TaskRetryParams, TaskSendBackParams};

use super::model::{self, Need};
use super::runs::Tab;
use crate::app::TakoApp;
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::needs::model::Act;
use crate::textedit::Caret;

/// Trying `id` again with the agent it had.
fn retry(id: String) -> TaskRetryParams {
    TaskRetryParams { id, agent: None }
}

/// A note being written on the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Note {
    /// The text so far.
    pub(crate) text: String,
    /// Its caret.
    pub(crate) caret: Caret,
    /// The approval it answers; none sends a stuck task back.
    pub(crate) approval: Option<String>,
    /// Sending was tried without any words.
    pub(crate) empty: bool,
}

/// The levels of `automation.autonomy`, from the fewest questions to the most: the name takod
/// has for it, the pill's words and what it means.
pub(crate) const LEVELS: [(&str, &str, &str); 3] = [
    (
        "when_stuck",
        "Asks when stuck",
        "Only questions and problems reach you",
    ),
    (
        "before_merge",
        "Asks before merge",
        "You also say yes to every merge",
    ),
    (
        "every_step",
        "Asks at every step",
        "The task, its plan and its merge wait for you",
    ),
];

/// `level` in a few words, for a toast.
pub(crate) fn says(level: &str) -> String {
    LEVELS
        .iter()
        .find(|(name, ..)| *name == level)
        .map_or_else(|| level.to_owned(), |(_, words, _)| words.to_lowercase())
}

/// The level after `own`: the project's, then each from the fewest questions to the most.
fn next_level(own: Option<&str>) -> Option<&'static str> {
    let at = LEVELS.iter().position(|(name, ..)| Some(*name) == own);
    LEVELS
        .get(at.map_or(0, |i| i + 1))
        .filter(|_| own.is_none() || at.is_some())
        .map(|(name, ..)| *name)
}

impl TakoApp {
    /// The task on the page: its key, its lifecycle state and its own autonomy level.
    fn page_task(&self) -> Option<(String, String, Option<String>)> {
        match self.store.detail.as_ref()? {
            Ok(d) => Some((
                d.task.key.clone(),
                d.task.status.clone(),
                d.task.autonomy.clone(),
            )),
            Err(_) => None,
        }
    }

    /// What waits for you on the task.
    fn page_need(&self) -> Option<Need> {
        match self.store.detail.as_ref()? {
            Ok(d) => model::need(d),
            Err(_) => None,
        }
    }

    /// Whether a and x have something to decide on the page: true for a stuck task.
    pub(crate) fn page_waits(&self) -> Option<bool> {
        if self.stage_waits() {
            return Some(false);
        }
        self.page_need()
            .filter(|n| n.acts.approve.is_some())
            .map(|n| n.stuck)
    }

    fn task_send(&mut self, request: Request, cx: &mut Context<Self>) {
        if !self.control.as_ref().is_some_and(|c| c.send(request)) {
            self.toast_error("Can't reach takod".into(), cx);
        }
        cx.notify();
    }

    /// a, c and x on the page: what the selected stage waits for, else what the task does.
    pub(crate) fn detail_decide(&mut self, act: Act, cx: &mut Context<Self>) {
        if act != Act::Changes && self.stage_waits() {
            self.stage_decide(act == Act::Approve, cx);
            return;
        }
        self.need_decide(act, cx);
    }

    /// Does `act` about what waits for you on the task.
    pub(crate) fn need_decide(&mut self, act: Act, cx: &mut Context<Self>) {
        let Some((key, ..)) = self.page_task() else {
            return;
        };
        let Some(need) = self.page_need() else {
            self.toast(format!("{key} has nothing waiting for you"), cx);
            return;
        };
        if need.stuck {
            match act {
                Act::Approve => self.task_send(Request::Retry(retry(key)), cx),
                Act::Changes => self.note_open(None, cx),
                Act::Reject => self.task_cancel(cx),
            }
            return;
        }
        match need.approval {
            Some(id) if act == Act::Changes && need.acts.changes.is_some() => {
                self.note_open(Some(id), cx);
            }
            // What it can't take, or needs words for, Needs you says.
            Some(id) => self.needs_decide_id(&id, act, "", cx),
            None => self.detail_needs(cx),
        }
    }

    /// Asks whether to cancel the task (X).
    pub(crate) fn task_cancel(&mut self, cx: &mut Context<Self>) {
        let Some((key, state, _)) = self.page_task() else {
            return;
        };
        if matches!(state.as_str(), "done" | "archived") {
            self.toast(format!("{key} is over already"), cx);
            return;
        }
        // One that hasn't started has nothing to stop.
        let body = if matches!(state.as_str(), "inbox" | "backlog" | "ready") {
            "It goes to Archived and no agent works on it. You can bring it back from there."
        } else {
            "Its agents stop now and it goes to Archived. Its branch and worktree stay, so no \
             work is lost."
        };
        self.ask(
            Confirm {
                title: format!("Cancel {key}?").into(),
                body: body.into(),
                label: "Cancel task".into(),
                danger: true,
                action: ConfirmAction::CancelTask { key },
            },
            cx,
        );
    }

    /// Runs a confirmed cancel.
    pub(crate) fn task_cancel_now(&mut self, key: String, cx: &mut Context<Self>) {
        self.task_send(Request::CancelTask(key), cx);
    }

    /// The next level of when Tako asks you about the task (A).
    pub(crate) fn task_autonomy_next(&mut self, cx: &mut Context<Self>) {
        if let Some((_, _, own)) = self.page_task() {
            self.task_autonomy(next_level(own.as_deref()), cx);
        }
    }

    /// Sets when Tako asks you about the task; none is as its project does.
    pub(crate) fn task_autonomy(&mut self, level: Option<&'static str>, cx: &mut Context<Self>) {
        let Some((key, ..)) = self.page_task() else {
            return;
        };
        self.task_send(
            Request::Configure(TaskConfigureParams {
                id: key,
                field: "autonomy".into(),
                workspace: None,
                value: serde_json::json!(level),
            }),
            cx,
        );
    }

    /// Opens the note under what waits for you.
    fn note_open(&mut self, approval: Option<String>, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.note = Some(Note {
                approval,
                ..Note::default()
            });
        }
        cx.notify();
    }

    /// Closes the note without sending it.
    pub(crate) fn note_close(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.note = None;
        }
        cx.notify();
    }

    /// Whether the note takes the keys.
    pub(crate) fn note_typing(&self) -> bool {
        self.on_detail() && self.detail.as_ref().is_some_and(|d| d.note.is_some())
    }

    /// Sends the note: the work goes back with it.
    pub(crate) fn note_send(&mut self, cx: &mut Context<Self>) {
        let Some(note) = self.detail.as_mut().and_then(|d| d.note.as_mut()) else {
            return;
        };
        let text = note.text.trim().to_owned();
        if text.is_empty() {
            note.empty = true;
            cx.notify();
            return;
        }
        let approval = note.approval.take();
        self.note_close(cx);
        match approval {
            Some(id) => self.needs_decide_id(&id, Act::Changes, &text, cx),
            None => {
                if let Some((id, ..)) = self.page_task() {
                    let params = TaskSendBackParams { id, note: text };
                    self.task_send(Request::SendBack(params), cx);
                }
            }
        }
    }

    /// A keystroke while the note takes keys; true when used.
    pub(crate) fn note_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let command = m.platform || m.control;
        if ks.key == "enter" && command {
            self.note_send(cx);
            return true;
        }
        let Some(note) = self.detail.as_mut().and_then(|d| d.note.as_mut()) else {
            return false;
        };
        note.empty = false;
        if note.caret.key(&mut note.text, ks, true).is_some() {
            cx.notify();
            return true;
        }
        match ks.key.as_str() {
            "escape" => {
                self.note_close(cx);
                return true;
            }
            "enter" => note.caret.insert(&mut note.text, "\n", None),
            "space" => note.caret.insert(&mut note.text, " ", None),
            _ if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let text = crate::keys::paste_text(&text, true);
                    note.caret.insert(&mut note.text, &text, None);
                }
            }
            _ => match crate::keys::typed(ks) {
                Some(c) => note.caret.insert(&mut note.text, c, None),
                None if command || m.alt => return matches!(ks.key.as_str(), "q" | "w"),
                None => {}
            },
        }
        cx.notify();
        true
    }

    /// Whether the Progress tab shows its graph.
    pub(crate) fn on_graph(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| d.tab == Tab::Progress && d.graph)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::{Entity, TestAppContext, VisualTestContext};
    use tako_proto::detail::DetailApproval;

    use super::*;
    use crate::store::Update;

    /// SHOP-42's page with `state`, and a problem or a merge that waits for you.
    fn open<'a>(
        state: &str,
        kind: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<TakoApp>,
        &'a mut VisualTestContext,
        UnboundedReceiver<Request>,
    ) {
        let (view, cx, mut asked) = crate::tasks::tests::open(5, cx);
        let mut d = crate::detail::runs::tests::looping();
        d.task.status = state.into();
        d.approvals = vec![DetailApproval {
            id: "a1".into(),
            kind: kind.into(),
            title: "SHOP-42 is stuck: test failed".into(),
            status: "pending".into(),
            ..DetailApproval::default()
        }];
        let mut row = crate::needs::model::tests::row("a1", kind, 1);
        row.task = Some("SHOP-42".into());
        view.update(cx, |app, cx| {
            app.open_detail("SHOP-42".into(), cx);
            app.store.apply(Update::Detail(Ok(Box::new(d))));
            app.store.approvals = Some(vec![row]);
            cx.notify();
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        while asked.try_recv().is_ok() {}
        (view, cx, asked)
    }

    /// On a stuck task a tries again, c sends it back with what you write, and x and X cancel it
    /// once you confirm.
    #[gpui::test]
    fn a_stuck_task_has_three_ways_out(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = open("blocked", "problem", cx);
        cx.simulate_keystrokes("a");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Retry(retry("SHOP-42".into()))
        );
        cx.simulate_keystrokes("c cmd-enter");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert!(app.detail.as_ref().unwrap().note.as_ref().unwrap().empty);
        });
        assert!(asked.try_recv().is_err(), "it needs words");
        cx.simulate_keystrokes("a space x cmd-enter");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::SendBack(TaskSendBackParams {
                id: "SHOP-42".into(),
                note: "a x".into()
            })
        );
        view.read_with(cx, |app, _| assert!(!app.note_typing()));
        cx.simulate_keystrokes("c b escape");
        view.read_with(cx, |app, _| assert!(!app.note_typing() && app.on_detail()));
        for key in ["x", "shift-x"] {
            cx.simulate_keystrokes(key);
            assert!(asked.try_recv().is_err(), "it asks first");
            cx.simulate_keystrokes("enter");
            assert_eq!(
                asked.try_recv().unwrap(),
                Request::CancelTask("SHOP-42".into())
            );
        }
    }

    /// A merge that waits is decided on the page, changes with a note.
    #[gpui::test]
    fn a_merge_is_decided_on_the_page(cx: &mut TestAppContext) {
        let (_view, cx, mut asked) = open("awaiting_approval", "merge", cx);
        cx.simulate_keystrokes("a");
        let sent = |asked: &mut UnboundedReceiver<Request>| match asked.try_recv().unwrap() {
            Request::Decide(p) => (p.decision, p.note.unwrap_or_default()),
            other => panic!("{other:?}"),
        };
        assert_eq!(sent(&mut asked), ("approve".into(), String::new()));
        cx.simulate_keystrokes("c n o cmd-enter");
        assert_eq!(sent(&mut asked), ("request_changes".into(), "no".into()));
    }

    /// A goes from the project's level through the three and back.
    #[gpui::test]
    fn the_level_goes_round(cx: &mut TestAppContext) {
        let mut at = None;
        let seen: Vec<_> = (0..4)
            .map(|_| {
                at = next_level(at);
                at
            })
            .collect();
        assert_eq!(
            seen,
            [
                Some("when_stuck"),
                Some("before_merge"),
                Some("every_step"),
                None
            ]
        );
        let (_view, cx, mut asked) = open("in_progress", "clarification", cx);
        cx.simulate_keystrokes("shift-a");
        let Request::Configure(p) = asked.try_recv().unwrap() else {
            panic!("not a change")
        };
        assert_eq!(
            (p.field.as_str(), p.value.as_str()),
            ("autonomy", Some("when_stuck"))
        );
    }
}
