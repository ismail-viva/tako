//! Archived projects, agents, tasks, task types, workflows, agent CLIs and prompt templates:
//! hidden until one key shows them all, archived and brought back through takod's `archive.set`.

use gpui::Context;
use tako_proto::setup::ArchiveSetParams;

use crate::app::TakoApp;
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::SetupCall;
use crate::settings::model as settings;
use crate::shell::nav::Destination;

/// What the archive key acts on.
struct Target {
    /// takod's table.
    table: &'static str,
    id: String,
    name: String,
    archived: bool,
    /// What archiving it does.
    body: &'static str,
    /// Why it can't be archived.
    refuse: Option<&'static str>,
}

impl TakoApp {
    /// Shows or hides everything archived.
    pub(crate) fn toggle_archived(&mut self, cx: &mut Context<Self>) {
        self.show_archived = !self.show_archived;
        self.tasks.col = 0;
        self.tasks.row = 0;
        self.tasks.line = 0;
        // The list's row numbers change with it.
        self.workflows.row = 0;
        self.workflows.editing = false;
        let text = if self.show_archived {
            "Archived items are shown"
        } else {
            "Archived items are hidden"
        };
        self.toast(text.into(), cx);
    }

    /// Archives what is selected on the screen on show (asks first), or brings it back.
    pub(crate) fn archive_selected(&mut self, cx: &mut Context<Self>) {
        let Some(t) = self.archive_target() else {
            self.toast("Nothing here to archive".into(), cx);
            return;
        };
        let call = SetupCall::SetArchived(ArchiveSetParams {
            table: t.table.to_owned(),
            id: t.id,
            archived: !t.archived,
        });
        if t.archived {
            self.projects_send(call, cx);
            return;
        }
        if let Some(why) = t.refuse {
            self.toast(format!("{} {why}", t.name), cx);
            return;
        }
        self.ask(
            Confirm {
                title: format!("Archive {}?", t.name).into(),
                body: format!("{} You can un-archive it later.", t.body).into(),
                label: "Archive".into(),
                danger: true,
                action: ConfirmAction::Setup(call),
            },
            cx,
        );
    }

    fn archive_target(&mut self) -> Option<Target> {
        const TASK: &str = "It leaves the board and no agent works on it.";
        if self.on_watch() {
            return None;
        }
        if self.on_detail() {
            let task = &self.store.detail.as_ref()?.as_ref().ok()?.task;
            return Some(Target {
                table: "task",
                id: task.id.clone(),
                name: task.key.clone(),
                archived: task.status == "archived",
                body: TASK,
                refuse: None,
            });
        }
        match self.shell.destination {
            Destination::Tasks => {
                let m = self.tasks_model()?;
                let c = self.tasks_selected(&m)?;
                Some(Target {
                    table: "task",
                    id: c.id.clone(),
                    name: c.key.clone(),
                    archived: c.lifecycle == "archived",
                    body: TASK,
                    refuse: None,
                })
            }
            Destination::Projects => self.projects_detail().map(|d| Target {
                table: "project",
                id: d.id,
                name: d.name,
                archived: d.archived,
                body: "Its tasks leave the board and agents stop picking up its work.",
                refuse: None,
            }),
            Destination::Agents => self.agents_detail().map(|d| Target {
                table: "agent",
                id: d.id,
                name: d.name,
                archived: d.status == "retired",
                body: "It gets no new work.",
                refuse: None,
            }),
            Destination::Settings => self.archive_setting(),
            _ => None,
        }
    }

    fn archive_setting(&self) -> Option<Target> {
        match self.settings_ui.section {
            settings::TYPES => self.chosen_type().map(|t| Target {
                table: "task_type",
                id: t.id,
                name: t.name,
                archived: t.archived,
                body: "The Writer stops picking it and it leaves the type pickers. Tasks of this \
                       type keep it.",
                refuse: t
                    .builtin
                    .then_some("is built in: edit it, or copy it into a project"),
            }),
            settings::WORKFLOWS => self.wf_chosen().map(|e| Target {
                table: "workflow_definition",
                id: e.id,
                name: e.name,
                archived: e.archived,
                body: "New runs that would use it fall back to the next workflow that applies. \
                       Running tasks keep theirs.",
                refuse: e.builtin.then_some("is a built-in template: it stays"),
            }),
            settings::TEMPLATES => self.chosen_template().map(|t| Target {
                table: "prompt_template",
                id: t.id,
                name: t.name,
                archived: t.archived,
                body: "It leaves the template list.",
                refuse: t
                    .active
                    .then_some("is the active template: make another one active first"),
            }),
            settings::CLIS => self.chosen_adapter().map(|a| Target {
                table: "cli_adapter",
                id: a.id,
                name: a.name,
                archived: a.archived,
                body: "New agents can't pick it. Agents already on it keep using it.",
                refuse: None,
            }),
            _ => None,
        }
    }
}
