//! Rewrite (⇧W on a written task in Needs you, or on a task's detail): opens the agent that writes the task in its
//! terminal, in the session it wrote it in when there is one. It sends `task.rewrite`.

use gpui::Context;
use tako_proto::setup::TaskRewriteParams;

use crate::app::TakoApp;
use crate::connection::Request;
use crate::terminal::TermRequest;

/// The writer's session, open on a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Writer {
    /// The task's key.
    pub(crate) key: String,
    /// The session's id.
    pub(crate) session: String,
    /// Its handle.
    pub(crate) handle: String,
}

/// Whether a task in this lifecycle state can still be rewritten.
pub(crate) fn can_rewrite(lifecycle: &str) -> bool {
    matches!(lifecycle, "inbox" | "backlog" | "ready")
}

impl TakoApp {
    /// Asks takod to open the writer of the task on show (the detail's, else the
    /// written one selected in Needs you).
    pub(crate) fn rewrite_open(&mut self, cx: &mut Context<Self>) {
        let key = if self.on_detail() {
            let Some(Ok(d)) = self.store.detail.as_ref() else {
                return;
            };
            if !can_rewrite(&d.task.status) {
                let text = format!("{} has started; it can't be rewritten now", d.task.key);
                self.toast(text, cx);
                return;
            }
            d.task.key.clone()
        } else {
            let Some(key) = self.review_key() else {
                return;
            };
            key
        };
        let text = format!("Opening the writer of {key}");
        let request = Request::Rewrite(TaskRewriteParams {
            id: key,
            ..TaskRewriteParams::default()
        });
        if self.control.as_ref().is_some_and(|c| c.send(request)) {
            self.toast(text, cx);
        } else {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }

    /// takod opened the writer: shows its terminal.
    pub(crate) fn writer_opened(&mut self, r: Result<Writer, String>, cx: &mut Context<Self>) {
        let w = match r {
            Ok(w) => w,
            Err(e) => {
                self.toast(format!("Can't rewrite: {e}"), cx);
                return;
            }
        };
        let known = self.sessions.find(&w.session).is_some();
        self.open_terminal(w.session.clone(), w.handle, cx);
        // takod may have only just started it: a pane that showed the ended one attaches again.
        if let Some(p) = self.sessions.cur_mut()
            && (known || !p.live)
        {
            p.watch = false;
            p.live = true;
            p.error = None;
            if let Some(subscription) = p.subscription.take() {
                self.term_send(TermRequest::Detach {
                    session: w.session.clone(),
                    subscription,
                });
            }
            self.term_send(TermRequest::Attach(w.session));
            self.sessions.save();
        }
        self.toast(
            format!("The writer of {}: press i to tell it what to change", w.key),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use gpui::TestAppContext;

    use super::*;
    use crate::detail::model;
    use crate::store::Update;

    /// ⇧W on a task's detail asks for its writer, with no popup, and the answer shows that
    /// session live, also when its pane was open on the ended one. A task that has started says
    /// why it can't.
    #[gpui::test]
    fn a_task_opens_its_writer(cx: &mut TestAppContext) {
        let (view, cx, mut asked) = crate::tasks::tests::open(20, cx);
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let mut d = model::tests::full();
        d.task.status = "in_progress".into();
        view.update(cx, |app, cx| {
            cx.notify();
            app.store.apply(Update::Detail(Ok(Box::new(d.clone()))));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("shift-w");
        view.read_with(cx, |app, _| {
            assert!(app.toast.as_deref().unwrap().contains("has started"));
        });
        d.task.status = "backlog".into();
        let key = d.task.key.clone();
        view.update(cx, |app, cx| {
            cx.notify();
            app.store.apply(Update::Detail(Ok(Box::new(d))));
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        while asked.try_recv().is_ok() {}
        cx.simulate_keystrokes("shift-w");
        assert_eq!(
            asked.try_recv().unwrap(),
            Request::Rewrite(TaskRewriteParams {
                id: key.clone(),
                ..TaskRewriteParams::default()
            })
        );
        let writer = Writer {
            key,
            session: "s-writer".into(),
            handle: "writer@SHOP-1".into(),
        };
        view.update(cx, |app, cx| {
            app.writer_opened(Ok(writer.clone()), cx);
            let p = app.sessions.cur_mut().unwrap();
            assert!(p.session == "s-writer" && p.live && !p.watch);
            // It ended; the pane only shows its last screen.
            (p.live, p.watch) = (false, true);
            app.writer_opened(Ok(writer), cx);
            let p = app.sessions.cur().unwrap();
            assert!(p.live && !p.watch);
            assert_eq!(app.sessions.panes.len(), 1);
        });
    }
}
