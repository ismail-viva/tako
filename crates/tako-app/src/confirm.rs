//! The app's confirmation popup (step 11.1): one question at a time for an action that is hard
//! to undo. While it is open it takes every key: Enter confirms, Esc cancels.

use gpui::{AnyElement, Context, IntoElement as _, Keystroke, SharedString};
use tako_proto::setup::RestoreParams;

use crate::app::TakoApp;
use crate::components::confirm::ConfirmDialog;
use crate::connection::SetupCall;

/// What a confirmed popup does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfirmAction {
    /// Restart takod.
    RestartDaemon,
    /// Drop the profile's own graph for the Balanced one, in the open workflow draft.
    SameAsBalanced,
    /// Close a form and lose what was typed in it.
    DropForm(OpenForm),
    /// Archive a written task as a duplicate.
    Duplicate {
        /// The approval that asks about it.
        approval: String,
        /// Its key.
        task: String,
    },
    /// End a task for good.
    CancelTask {
        /// Its key.
        key: String,
    },
    /// Retry, skip or reassign a stage whose attempt is still going.
    Stage(tako_proto::detail::StageActionParams),
    /// Delete what is selected in the open workflow draft.
    DeleteSelected,
    /// Drop a workflow's draft.
    DiscardDraft {
        /// The definition.
        id: String,
    },
    /// Replace everything with a backup.
    RestoreBackup {
        /// The backup file.
        path: String,
    },
    /// Stop, resume or restart a session.
    Session {
        /// Which of the three.
        act: SessionAct,
        /// The session asked about, whatever pane has the focus by then.
        id: String,
    },
    /// Send a decision on an approval.
    Decide(tako_proto::approval::DecideParams),
    /// Save every workflow with changes, then close Tako.
    SaveAndClose,
    /// Close the panel under the editor a text field is open in.
    CloseEditor,
    /// A setup call that archives or removes something (a task type, a source, a mapping).
    Setup(SetupCall),
    /// Several setup calls that undo your changes together (a place's keys).
    Setups(Vec<SetupCall>),
}

/// The form [`ConfirmAction::DropForm`] closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenForm {
    /// New task.
    NewTask,
    /// Projects' form.
    Project,
    /// Agents' form.
    Agent,
    /// Settings' form (a source on Projects too).
    Settings,
    /// A role's or a stage type's, on Workflows.
    Workflow,
}

/// What to do to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SessionAct {
    /// End its program.
    Stop,
    /// Start its program again.
    Resume,
    /// Both.
    Restart,
}

/// An open question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Confirm {
    /// `Archive Shop?`
    pub(crate) title: SharedString,
    /// What happens, and whether it can be undone.
    pub(crate) body: SharedString,
    /// The confirm button's words.
    pub(crate) label: SharedString,
    /// Red (destructive) rather than accent.
    pub(crate) danger: bool,
    /// What confirming does.
    pub(crate) action: ConfirmAction,
}

impl TakoApp {
    /// Opens the popup.
    pub(crate) fn ask(&mut self, confirm: Confirm, cx: &mut Context<Self>) {
        self.confirm = Some(confirm);
        cx.notify();
    }

    /// Escape on a form: closes it, once you confirm when what you typed would be lost.
    pub(crate) fn drop_form(&mut self, form: OpenForm, cx: &mut Context<Self>) {
        // Whether it waits for takod's answer, and whether it holds something to lose.
        let at = match form {
            OpenForm::NewTask => self.task_form().map(|f| (f.submitting, f.typed())),
            OpenForm::Project => {
                let form = self.projects_ui.form.as_ref();
                form.map(|f| (f.submitting, f.changed()))
            }
            OpenForm::Agent => {
                let form = self.agents_ui.form.as_ref();
                form.map(|f| (f.submitting, f.changed()))
            }
            OpenForm::Settings => {
                let form = self.settings_ui.form.as_ref();
                form.map(|f| (f.submitting, f.changed()))
            }
            OpenForm::Workflow => {
                let form = self.workflows.form.as_ref();
                form.map(|f| (f.sending, f.fields != f.was))
            }
        };
        let Some((false, typed)) = at else {
            return;
        };
        let action = ConfirmAction::DropForm(form);
        self.confirm = Some(Confirm {
            title: "Drop what you typed?".into(),
            body: "The form closes and nothing in it is saved.".into(),
            label: "Drop it".into(),
            danger: true,
            action,
        });
        if !typed {
            self.confirm_run(cx);
        }
        cx.notify();
    }

    /// A key while the popup is open: Enter confirms, Esc cancels, the rest is swallowed.
    pub(crate) fn confirm_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let command = ks.modifiers.platform || ks.modifiers.control;
        // Closing with changes has a third way out, and saving is the key it is in the editor.
        if self.closing_asked() {
            match ks.key.as_str() {
                "enter" => self.confirm_run(cx),
                "x" if !command => self.close_unsaved(cx),
                "escape" => self.confirm_cancel(cx),
                _ => {}
            }
            return true;
        }
        if command {
            return true;
        }
        match ks.key.as_str() {
            "enter" => self.confirm_run(cx),
            "escape" => self.confirm_cancel(cx),
            _ => {}
        }
        true
    }

    /// Whether the open question is the one before Tako closes.
    fn closing_asked(&self) -> bool {
        self.confirm
            .as_ref()
            .is_some_and(|c| c.action == ConfirmAction::SaveAndClose)
    }

    /// Closes Tako and leaves out what isn't saved.
    fn close_unsaved(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        self.workflows.kept.clear();
        self.workflows.ed = None;
        cx.quit();
    }

    /// Closes the popup without acting.
    pub(crate) fn confirm_cancel(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    /// Does what the popup asked about, then closes it.
    pub(crate) fn confirm_run(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.confirm.take() else {
            return;
        };
        match c.action {
            ConfirmAction::RestartDaemon => self.settings_restart(cx),
            ConfirmAction::SameAsBalanced => self.wf_same(true, cx),
            ConfirmAction::DropForm(OpenForm::NewTask) => self.close_new_task(cx),
            ConfirmAction::DropForm(OpenForm::Project) => self.projects_close(cx),
            ConfirmAction::DropForm(OpenForm::Agent) => self.agents_close(cx),
            ConfirmAction::DropForm(OpenForm::Settings) => self.settings_close(cx),
            ConfirmAction::DropForm(OpenForm::Workflow) => self.workflows.form = None,
            ConfirmAction::Duplicate { approval, task } => self.review_archive(approval, task, cx),
            ConfirmAction::CancelTask { key } => self.task_cancel_now(key, cx),
            ConfirmAction::Stage(params) => self.stage_send(params, cx),
            ConfirmAction::DeleteSelected => self.wf_delete(cx),
            ConfirmAction::DiscardDraft { id } => self.wf_discard(id, cx),
            ConfirmAction::SaveAndClose => self.wf_save_and_close(cx),
            ConfirmAction::RestoreBackup { path } => {
                self.projects_send(SetupCall::Restore(RestoreParams { path }), cx);
            }
            ConfirmAction::Session { act, id } => self.session_run(act, &id, cx),
            ConfirmAction::Decide(params) => self.needs_send(params, cx),
            ConfirmAction::CloseEditor => self.field_edit_end(),
            ConfirmAction::Setup(call) => {
                self.projects_send(call, cx);
            }
            ConfirmAction::Setups(calls) => {
                for call in calls {
                    self.projects_send(call, cx);
                }
            }
        }
        cx.notify();
    }

    /// The popup, while open.
    pub(crate) fn confirm_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.confirm.as_ref()?;
        let this = cx.entity().downgrade();
        let that = this.clone();
        let mut dialog = ConfirmDialog::new(
            &self.theme,
            c.title.clone(),
            c.body.clone(),
            c.label.clone(),
        )
        .on_confirm(move |_, cx| {
            let _gone = this.update(cx, |app, cx| app.confirm_run(cx));
        })
        .on_cancel(move |_, cx| {
            let _gone = that.update(cx, |app, cx| app.confirm_cancel(cx));
        });
        if matches!(c.action, ConfirmAction::CancelTask { .. }) {
            dialog = dialog.keep("Keep it");
        }
        if c.action == ConfirmAction::SaveAndClose {
            let other = cx.entity().downgrade();
            dialog =
                dialog
                    .keep("Keep editing")
                    .other("Close without saving", "x", move |_, cx| {
                        let _gone = other.update(cx, |app, cx| app.close_unsaved(cx));
                    });
        }
        if !c.danger {
            dialog = dialog.safe();
        }
        Some(dialog.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use futures::channel::mpsc::unbounded;
    use gpui::TestAppContext;

    use super::*;

    /// Escape on a form with nothing typed closes it; with something typed it asks first, and
    /// Escape again goes back to the form as it was.
    #[gpui::test]
    fn a_form_with_text_in_it_asks_before_it_closes(cx: &mut TestAppContext) {
        let (_tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| TakoApp::new(rx, None, window, cx));
        let goal = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |app, _| app.new_task.as_ref().map(|f| f.goal.clone()))
        };
        let asking =
            |cx: &mut gpui::VisualTestContext| view.read_with(cx, |app, _| app.confirm.is_some());
        view.update(cx, |app, cx| app.open_new_task(cx));
        cx.simulate_keystrokes("escape");
        assert_eq!((goal(cx), asking(cx)), (None, false));
        view.update(cx, |app, cx| app.open_new_task(cx));
        cx.simulate_keystrokes("h i escape");
        assert_eq!((goal(cx), asking(cx)), (Some("hi".into()), true));
        cx.simulate_keystrokes("escape");
        assert_eq!((goal(cx), asking(cx)), (Some("hi".into()), false));
        cx.simulate_keystrokes("escape enter");
        assert_eq!((goal(cx), asking(cx)), (None, false));
    }

    #[gpui::test]
    fn enter_confirms_and_escape_cancels(cx: &mut TestAppContext) {
        let (_tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(|window, cx| TakoApp::new(rx, None, window, cx));
        let ask = |view: &gpui::Entity<TakoApp>, cx: &mut gpui::VisualTestContext| {
            view.update(cx, |app, cx| {
                app.ask(
                    Confirm {
                        title: "Archive Shop?".into(),
                        body: "Its tasks leave the board.".into(),
                        label: "Archive".into(),
                        danger: true,
                        action: ConfirmAction::SameAsBalanced,
                    },
                    cx,
                );
            });
        };
        ask(&view, cx);
        cx.simulate_keystrokes("x j escape");
        view.read_with(cx, |app, _| {
            assert!(
                app.confirm.is_none(),
                "Esc cancels; other keys are swallowed"
            );
            assert!(app.toast.is_none());
        });
        ask(&view, cx);
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| {
            assert!(app.confirm.is_none());
        });
    }
}
