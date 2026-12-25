//! Needs you: the one queue of what waits for you in every project, the longest wait first:
//! stuck tasks, questions, merges, plans and written tasks. Each card has the buttons that
//! decide it, and the selected one's details are beside the list. It reads takod's
//! `approval.list` (re-read after every event) and decides through `approval.decide`, so the
//! agent that asked carries on as it does from the CLI. What you decided is under Decided.
//!
//! Keys (the `approval` context): j/k move, a says yes (approves, tries again, starts), c asks
//! for changes with a note, x rejects or cancels (asks first) or denies, 1 to 9 answer a
//! question with one of its options, n writes a note or an answer (⌘Enter sends it, Enter keeps
//! it, Escape stops), g gives a stuck task to another agent, d opens a merge's changes, f picks
//! the next filter and Enter opens the task. On a written task e edits its setup, ⇧W has it
//! rewritten, b puts it in the backlog and ⇧D closes it as a duplicate ([`review`]).
//! In a window too narrow for both, Enter opens the details and Escape goes back to the list.
//! The Dashboard's a, c and x decide the selected task's oldest approval.

mod details;
pub(crate) mod edit;
pub(crate) mod intake;
pub(crate) mod model;
pub(crate) mod page;
mod review;
mod view;

#[cfg(test)]
mod tests;

use gpui::{Context, Keystroke};
use tako_proto::approval::{ApprovalRow, DecideParams};
use tako_proto::detail::Detail;
use tako_proto::setup::{IntakeView, TaskRetryParams};

use self::model::Act;
use self::page::{Item, Press, Section};
use crate::app::TakoApp;
use crate::components::icon::{Glyph, path};
use crate::components::reveal::Reveal;
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::shell::nav::Destination;

/// The Needs you screen's state.
#[derive(Debug, Clone, Default)]
pub(crate) struct NeedsState {
    /// The selected request, by id; the first one when it is gone.
    pub(crate) selected: Option<String>,
    /// What to select once the request just decided leaves the list: it, then the next one.
    next: Option<(String, Option<String>)>,
    /// Keeps the selected card in view.
    reveal: Reveal,
    /// The note typed for the selected request.
    pub(crate) note: String,
    /// The caret and selection in the note.
    caret: crate::textedit::Caret,
    /// Keys go to the note.
    pub(crate) typing: bool,
    /// What ⌘Enter in the note decides.
    sends: Option<Act>,
    /// Why the last decision wasn't sent, under the note.
    warn: Option<String>,
    /// The other agents to pick from are open, on this one.
    agents: Option<usize>,
    /// The request whose task was last read, by id.
    read: Option<String>,
    /// The selected written task's setup, by the task's key.
    pub(crate) intake: Option<(String, Result<Box<IntakeView>, String>)>,
    /// The task of the selected merge or problem, by its key: its files and criteria, or who
    /// is stuck on it.
    task: Option<(String, Result<Box<Detail>, String>)>,
    /// The sheet a written task's setup is edited in.
    pub(crate) edit: Option<edit::EditState>,
    /// Keeps that sheet's focused row in view.
    edit_reveal: Reveal,
    /// Only this section shows.
    section: Option<Section>,
    /// Only this project's, by id.
    project: Option<String>,
    /// The project menu is open.
    projects_open: bool,
    /// Decided rather than Waiting shows.
    decided: bool,
    /// Every approval, read while Decided shows.
    all: Option<Result<Vec<ApprovalRow>, String>>,
    /// What you decided since you came here: it stays in its section as one line.
    done: Vec<ApprovalRow>,
    /// The details show where there is room for one pane.
    detail: bool,
    /// The sidebar is open over the page, in a phone's width.
    pub(crate) menu: bool,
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

    /// The name of the agent behind a session's handle.
    fn needs_name(&self, handle: &str) -> String {
        self.agent_row(handle)
            .and_then(|a| a.get("name")?.as_str())
            .map_or_else(
                || handle.split('@').next().unwrap_or(handle).to_owned(),
                ToOwned::to_owned,
            )
    }

    /// The name of the CLI that the agent behind a session's handle runs on.
    fn needs_cli(&self, handle: &str) -> String {
        let cli = self.agent_row(handle).and_then(|a| a.get("cli_adapter_id"));
        let all = self.store.setup.as_deref().map(|s| &s.cli_adapters[..]);
        cli.and_then(|id| all?.iter().find(|c| c.get("id") == Some(id)))
            .and_then(|c| c.get("name")?.as_str())
            .unwrap_or_default()
            .to_owned()
    }

    /// Everything that waits in the project on show, whatever filter is picked.
    fn needs_waiting(&self) -> Vec<Item> {
        let project = self.needs.project.as_deref();
        let here = |p: &str| project.is_none_or(|on| on == p);
        let rows: Vec<&ApprovalRow> = self
            .needs_rows()
            .into_iter()
            .filter(|r| here(&r.project_id))
            .collect();
        let tasks = self.store.board.as_ref().map_or(&[][..], |b| &b.tasks);
        let asked = self
            .store
            .summary
            .as_ref()
            .map_or(&[][..], |s| &s.approvals);
        let (name, cli) = (|h: &str| self.needs_name(h), |h: &str| self.needs_cli(h));
        page::items(&rows, tasks, asked, &name, &cli)
    }

    /// The items on show, in the order j and k go through them; none under Decided.
    fn needs_items(&self) -> Vec<Item> {
        if self.needs.decided {
            return Vec::new();
        }
        let mut items = self.needs_waiting();
        items.retain(|i| self.needs.section.is_none_or(|s| s == i.section));
        items
    }

    /// Which of `items` is selected.
    fn needs_at(&self, items: &[Item]) -> usize {
        let find = |id: Option<&String>| id.and_then(|id| items.iter().position(|i| &i.id == id));
        let selected = self.needs.selected.as_ref();
        find(selected)
            .or_else(|| {
                let (gone, next) = self.needs.next.as_ref()?;
                find(next.as_ref().filter(|_| Some(gone) == selected))
            })
            .unwrap_or(0)
    }

    /// The selected item and its place in the list.
    pub(crate) fn needs_selected(&self) -> Option<(usize, Item)> {
        let mut items = self.needs_items();
        let at = self.needs_at(&items);
        (at < items.len()).then(|| (at, items.swap_remove(at)))
    }

    /// The note written for the item `id`: one typed for another is never sent with it.
    fn needs_note(&self, id: &str) -> &str {
        if self.needs.selected.as_deref() == Some(id) {
            &self.needs.note
        } else {
            ""
        }
    }

    /// Why the decision on the item `id` wasn't sent.
    fn needs_warn(&self, id: &str) -> Option<&str> {
        let on = self.needs.selected.as_deref() == Some(id);
        self.needs.warn.as_deref().filter(|_| on)
    }

    fn needs_select(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.needs.selected != id {
            self.needs.note.clear();
            self.needs.typing = false;
            self.needs.sends = None;
            self.needs.warn = None;
            self.needs.agents = None;
            self.parts.scroll.set_offset(gpui::Point::default());
        }
        self.needs.selected = id;
        self.needs_read(false);
        cx.notify();
    }

    /// Makes the item on show the selected one by name, so that a note belongs to it.
    fn needs_own(&mut self, cx: &mut Context<Self>) -> Option<Item> {
        let (_, item) = self.needs_selected()?;
        self.needs_select(Some(item.id.clone()), cx);
        Some(item)
    }

    /// Moves the selection by `by` items (j/k); under Decided it scrolls.
    pub(crate) fn needs_move(&mut self, by: isize, cx: &mut Context<Self>) {
        if self.needs.decided {
            crate::parts::scroll_by(self.needs.reveal.handle(), by);
            cx.notify();
            return;
        }
        let items = self.needs_items();
        if items.is_empty() {
            return;
        }
        let to = crate::keys::wrap(self.needs_at(&items), by, items.len());
        let id = items.get(to).map(|i| i.id.clone());
        self.needs_select(id, cx);
        self.needs.reveal.follow(by);
    }

    /// Goes to Needs you with nothing filtered out and `id` selected, its details open.
    pub(crate) fn needs_show(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        self.go(Destination::NeedsYou, cx);
        self.needs.decided = false;
        self.needs.section = None;
        self.needs.project = None;
        self.needs.detail = id.is_some();
        self.needs_select(id, cx);
        self.needs.reveal.follow(1);
    }

    /// Opens Needs you on `task`'s oldest approval (p on a task).
    pub(crate) fn needs_open_for(&mut self, task: &str, cx: &mut Context<Self>) {
        let id = self
            .needs_rows()
            .into_iter()
            .find(|r| r.task.as_deref() == Some(task))
            .map(|r| r.id.clone());
        if self.on_detail() {
            self.close_detail(cx);
        }
        if id.is_none() {
            self.toast(format!("{task} has nothing waiting for you"), cx);
        }
        self.needs_show(id, cx);
    }

    /// p on the task detail: its approval in Needs you.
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

    /// a, c or x on the selected item.
    pub(crate) fn needs_decide(&mut self, act: Act, cx: &mut Context<Self>) {
        if let Some((_, item)) = self.needs_selected() {
            self.needs_act(&item, act, cx);
        }
    }

    /// Decides `item`, or says under its note what the decision needs first.
    fn needs_act(&mut self, item: &Item, act: Act, cx: &mut Context<Self>) {
        let row = &item.row;
        match model::decision(row, act, self.needs_note(&item.id)) {
            Ok(params) => self.needs_submit(row, params, cx),
            // Only words are missing: the note is where they go.
            Err(_) if model::takes_note(item.kind(), act) => {
                self.needs_select(Some(item.id.clone()), cx);
                self.needs_start_note(cx);
                self.needs.sends = Some(act);
            }
            Err(why) => {
                self.needs_select(Some(item.id.clone()), cx);
                self.needs.detail = true;
                self.needs.warn = Some(why);
                self.needs_to_note();
            }
        }
    }

    /// Sends the decision `params` on `row`; a reject that throws work away asks
    /// first.
    fn needs_submit(&mut self, row: &ApprovalRow, params: DecideParams, cx: &mut Context<Self>) {
        let task = row.task.as_deref().unwrap_or("this task");
        let asks = match row.approval_type.as_str() {
            _ if params.decision != "reject" => None,
            "merge" => Some((
                format!("Reject the merge of {task}?"),
                "Nothing is merged and the task is archived.",
                "Reject and archive",
            )),
            // Denying a permission only says no to one call.
            "permission" => None,
            "problem" => Some((
                format!("Cancel {task}?"),
                "Its agents stop and it goes to the archive. Its branches and worktrees stay, so \
                 no work is lost.",
                "Cancel task",
            )),
            "task" => Some((
                format!("Reject {task}?"),
                "It goes to the archive and no agent works on it. You can bring it back on Tasks.",
                "Reject task",
            )),
            _ => Some((
                format!("Reject this work on {task}?"),
                "The stage fails: the workflow runs it again, goes its fail path or blocks the \
                 task. Ask for changes instead to keep the agent going.",
                "Reject",
            )),
        };
        if let Some((title, body, label)) = asks {
            let confirm = Confirm {
                title: title.into(),
                body: body.into(),
                label: label.into(),
                danger: true,
                action: ConfirmAction::Decide(params),
            };
            self.ask(confirm, cx);
        } else {
            self.needs_send(params, cx);
        }
    }

    /// Sends a decision to takod.
    pub(crate) fn needs_send(&mut self, params: DecideParams, cx: &mut Context<Self>) {
        let id = params.approval.clone();
        self.needs_ask(id, Request::Decide(params), cx);
    }

    /// Sends what takes the request `id` off the list; the one after it is selected then.
    fn needs_ask(&mut self, id: String, request: Request, cx: &mut Context<Self>) {
        let items = self.needs_items();
        let after = items.iter().position(|i| i.id == id).map(|at| {
            let next = items.get(at + 1).or_else(|| items.get(at.checked_sub(1)?));
            next.map(|i| i.id.clone())
        });
        if self.control.as_ref().is_some_and(|c| c.send(request)) {
            self.needs.typing = false;
            self.needs.warn = None;
            self.needs.agents = None;
            // Without a selection the first item is the selected one.
            if self.needs.selected.is_none() && items.first().is_some_and(|i| i.id == id) {
                self.needs.selected = Some(id.clone());
            }
            if let Some(next) = after
                && self.needs.selected.as_ref() == Some(&id)
            {
                self.needs.next = Some((id, next));
            }
        } else {
            self.toast_error("Can't reach takod".into(), cx);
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
        let row = self.needs_rows().into_iter().find(|r| r.id == id).cloned();
        match row.map(|r| (model::decision(&r, act, note), r)) {
            Some((Ok(params), row)) => self.needs_submit(&row, params, cx),
            _ => self.needs_open_id(id, note, cx),
        }
    }

    /// Opens Needs you on the approval `id`, with `note` in its note.
    pub(crate) fn needs_open_id(&mut self, id: &str, note: &str, cx: &mut Context<Self>) {
        let known = self.needs_rows().iter().any(|r| r.id == id);
        self.needs_show(known.then(|| id.to_owned()), cx);
        if known && !note.is_empty() {
            note.clone_into(&mut self.needs.note);
        }
    }

    /// A button on the card of `id`.
    fn needs_press(&mut self, id: &str, press: &Press, cx: &mut Context<Self>) {
        let Some(item) = self.needs_items().into_iter().find(|i| i.id == id) else {
            return;
        };
        match press {
            Press::Decide(act) => self.needs_act(&item, *act, cx),
            Press::Option(text) => {
                if let Ok(params) = model::decision(&item.row, Act::Approve, text) {
                    self.needs_send(params, cx);
                }
            }
            Press::Write => {
                self.needs_select(Some(item.id), cx);
                self.needs_start_note(cx);
            }
            Press::Agent => {
                self.needs_select(Some(item.id), cx);
                self.needs_agents(cx);
            }
            Press::Edit => {
                self.needs_select(Some(item.id), cx);
                self.needs.detail = true;
                self.edit_open(cx);
            }
        }
    }

    /// Where the page scrolls as a whole, the note at its foot comes into view.
    fn needs_to_note(&self) {
        if self.needs_layout().short {
            self.parts.scroll.scroll_to_bottom();
        }
    }

    /// Answers with option `n` (from 1), as its button does.
    pub(crate) fn needs_pick(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(item) = self.needs_own(cx) else {
            return;
        };
        match model::option(&item.row, n) {
            Some(text) => self.needs_press(&item.id, &Press::Option(text), cx),
            None => self.toast(format!("No option {n} here"), cx),
        }
    }

    /// Runs an `approval.` command that has no action of its own; false for one it doesn't have.
    pub(crate) fn needs_run(&mut self, verb: &str, arg: &str, cx: &mut Context<Self>) -> bool {
        match verb {
            "pick_option" => {
                if let Ok(n) = arg.parse() {
                    self.needs_pick(n, cx);
                }
            }
            "other_agent" => self.needs_agents(cx),
            "diff" => self.needs_diff(cx),
            "session" => self.needs_open_session(cx),
            "filter" => {
                let all = Section::ALL;
                let at = self.needs.section;
                let at = at.and_then(|s| all.iter().position(|x| *x == s));
                self.needs.section = all.get(at.map_or(0, |at| at + 1)).copied();
                self.needs_view_decided(false, cx);
                self.needs_read(false);
            }
            "decided" => self.needs_view_decided(!self.needs.decided, cx),
            _ => return self.review_run(verb, cx),
        }
        true
    }

    /// The agents that could take over the selected stuck task, as (code name, name, role):
    /// every active one but who was on it.
    fn needs_others(&self) -> Vec<(String, String, String)> {
        let item = self.needs_selected().map(|(_, i)| i);
        let stuck = item
            .and_then(|i| self.needs_task(&i))
            .map(page::stuck_agents)
            .unwrap_or_default();
        let text = |a: &serde_json::Value, k: &str| {
            let v = a.get(k).and_then(serde_json::Value::as_str);
            v.unwrap_or_default().to_owned()
        };
        let agents = self.store.setup.as_deref().map_or(&[][..], |s| &s.agents);
        agents
            .iter()
            .filter(|a| text(a, "status") == "active")
            .map(|a| (text(a, "code_name"), text(a, "name"), text(a, "role")))
            .filter(|(_, name, _)| !stuck.contains(&name.as_str()))
            .collect()
    }

    /// g: the agents to pick from, for a stuck task.
    fn needs_agents(&mut self, cx: &mut Context<Self>) {
        if self.needs_own(cx).is_none_or(|i| i.kind() != "problem") {
            return;
        }
        if self.needs_others().is_empty() {
            self.toast("There is no other agent: add one on Agents".into(), cx);
            return;
        }
        self.needs.typing = false;
        self.needs.detail = true;
        self.needs.agents = Some(0);
        self.needs_to_note();
        cx.notify();
    }

    /// Whether those agents show.
    pub(crate) fn needs_picking(&self) -> bool {
        self.on_needs() && self.needs.agents.is_some()
    }

    /// A key while they show: it takes them all but the ones with ⌘ or Ctrl.
    pub(crate) fn needs_agents_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if ks.modifiers.platform || ks.modifiers.control {
            return false;
        }
        let Some(at) = self.needs.agents else {
            return false;
        };
        if let Some(by) = crate::keys::list_step(ks) {
            let n = self.needs_others().len();
            self.needs.agents = Some(crate::keys::wrap(at, by, n));
        } else {
            match ks.key.as_str() {
                "enter" => self.needs_hand_over(at, cx),
                "escape" => self.needs.agents = None,
                _ => {}
            }
        }
        cx.notify();
        true
    }

    /// The agent at `at` takes the selected stuck task over, and it is tried again.
    fn needs_hand_over(&mut self, at: usize, cx: &mut Context<Self>) {
        let agent = self.needs_others().into_iter().nth(at);
        let item = self.needs_own(cx);
        let (
            Some((code, ..)),
            Some(Item {
                id,
                task: Some(task),
                ..
            }),
        ) = (agent, item)
        else {
            return;
        };
        let request = Request::Retry(TaskRetryParams {
            id: task,
            agent: Some(code),
        });
        self.needs_ask(id, request, cx);
    }

    /// d: the changes a merge brings, on the task's own page.
    fn needs_diff(&mut self, cx: &mut Context<Self>) {
        let task = self
            .needs_own(cx)
            .filter(|i| matches!(i.kind(), "merge" | "work"))
            .and_then(|i| i.task);
        if let Some(task) = task {
            self.open_changes(task, cx);
        }
    }

    /// Reads what the selected request's task has to show: a written task's setup, or what a
    /// merge brings. `again` reads it though it was read: something changed.
    pub(crate) fn needs_read(&mut self, again: bool) {
        if !self.on_needs() {
            return;
        }
        let item = self.needs_selected().map(|(_, i)| i);
        let id = item.as_ref().map(|i| i.id.clone());
        if !again && self.needs.read == id {
            return;
        }
        self.needs.read = id;
        let Some((task, item)) = item.and_then(|i| Some((i.task.clone()?, i))) else {
            return;
        };
        let request = match item.kind() {
            "task" => Request::Intake(task),
            // What it brings, or who is stuck on it.
            "merge" | "problem" => Request::ReadTask(task),
            _ => return,
        };
        if let Some(c) = &self.control {
            c.send(request);
        }
    }

    /// The task of `item`, once read.
    fn needs_task(&self, item: &Item) -> Option<&Detail> {
        match self.needs.task.as_ref()? {
            (key, Ok(d)) if Some(key) == item.task.as_ref() => Some(d),
            _ => None,
        }
    }

    /// takod's answer to the read of a merge's or a stuck task.
    pub(crate) fn needs_task_read(
        &mut self,
        key: String,
        result: Result<Box<Detail>, String>,
        cx: &mut Context<Self>,
    ) {
        self.needs.task = Some((key, result));
        cx.notify();
    }

    /// n: keys go to the note.
    pub(crate) fn needs_start_note(&mut self, cx: &mut Context<Self>) {
        if self.needs_own(cx).is_some() {
            self.needs.agents = None;
            self.needs.warn = None;
            self.needs.sends = None;
            self.needs.typing = true;
            self.needs.detail = true;
            self.needs.caret.reset();
            self.needs_to_note();
            cx.notify();
        }
    }

    /// Enter: the selected item's details where only the list shows, else its task.
    pub(crate) fn needs_open_task(&mut self, cx: &mut Context<Self>) {
        if self.needs_layout().one && !self.needs.detail {
            self.needs.detail = self.needs_own(cx).is_some();
            return;
        }
        let Some((_, item)) = self.needs_selected() else {
            return;
        };
        match item.task {
            Some(task) => self.open_detail(task, cx),
            None => self.toast("This approval isn't about a task".into(), cx),
        }
    }

    /// Opens the asking session's pane on the Sessions screen.
    pub(crate) fn needs_open_session(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.needs_selected().and_then(|(_, i)| i.row.session) else {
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
    pub(crate) fn decided(&mut self, result: Result<ApprovalRow, String>, cx: &mut Context<Self>) {
        match result {
            Ok(row) => {
                if self.needs.selected.as_ref() == Some(&row.id) {
                    self.needs.note.clear();
                    self.needs.warn = None;
                    if let Some((_, next)) = self.needs.next.take_if(|(id, _)| *id == row.id) {
                        self.needs.selected = next;
                        self.needs.reveal.follow(1);
                    }
                }
                self.toast(model::decided_text(&row), cx);
                if self.on_needs() {
                    self.needs.done.retain(|r| r.id != row.id);
                    self.needs.done.push(row);
                }
            }
            Err(e) => self.toast_error(format!("Can't decide: {e}"), cx),
        }
    }

    /// Waiting or Decided.
    fn needs_view_decided(&mut self, decided: bool, cx: &mut Context<Self>) {
        self.needs.typing = false;
        self.needs.agents = None;
        self.needs.detail = false;
        self.needs.decided = decided;
        self.needs.reveal.top();
        self.decided_ask();
        cx.notify();
    }

    /// The pending requests changed: a note written for one that is gone takes no more keys,
    /// and Decided is read again.
    pub(crate) fn needs_changed(&mut self) {
        let selected = self.needs.selected.as_ref();
        if self.needs.typing && !self.needs_rows().iter().any(|r| Some(&r.id) == selected) {
            self.needs.typing = false;
        }
        self.needs_read(true);
        self.decided_ask();
    }

    /// Reads the decided requests while they show.
    fn decided_ask(&mut self) {
        if !(self.on_needs() && self.needs.decided) {
            return;
        }
        let asked = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::DecidedList));
        if !asked && self.needs.all.is_none() {
            self.needs.all = Some(Err("Can't reach takod".into()));
        }
    }

    /// takod's answer to it. A failed read keeps what there is.
    pub(crate) fn decided_listed(
        &mut self,
        result: Result<Vec<ApprovalRow>, String>,
        cx: &mut Context<Self>,
    ) {
        if result.is_ok() || !matches!(self.needs.all, Some(Ok(_))) {
            self.needs.all = Some(result);
            cx.notify();
        }
    }

    /// Whether the sidebar is open over the page.
    pub(crate) fn sidebar_over(&self) -> bool {
        self.on_needs() && self.needs.menu && self.width < page::PHONE
    }

    /// Opens or closes the sidebar over the page.
    pub(crate) fn needs_menu(&mut self, open: bool, cx: &mut Context<Self>) {
        self.needs.menu = open;
        self.switcher_open = false;
        cx.notify();
    }

    /// Escape: closes the sidebar over the page or the project menu, or goes from the details
    /// back to the list; false when there is nothing to close.
    pub(crate) fn needs_back(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.on_needs() {
            return false;
        }
        let needs = &mut self.needs;
        let closed = if needs.menu || needs.projects_open {
            needs.menu = false;
            needs.projects_open = false;
            true
        } else {
            std::mem::take(&mut needs.detail)
        };
        if closed {
            cx.notify();
        }
        closed
    }

    /// The window went to a screen: menus close, and away from Needs you what it was showing
    /// for the moment goes.
    pub(crate) fn needs_left(&mut self) {
        let needs = &mut self.needs;
        needs.menu = false;
        needs.projects_open = false;
        needs.agents = None;
        if self.shell.destination == Destination::NeedsYou {
            self.needs_read(true);
        } else {
            needs.edit = None;
            needs.typing = false;
            needs.decided = false;
            needs.detail = false;
            needs.all = None;
            needs.done.clear();
        }
    }

    /// A keystroke while the note takes keys; true when used.
    pub(crate) fn needs_note_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let command = m.platform || m.control;
        let k = ks.key.as_str();
        let needs = &mut self.needs;
        needs.warn = None;
        // The caret's keys first: the arrows, Home and End, word keys, Shift to select.
        if needs.caret.key(&mut needs.note, ks, true).is_some() {
            cx.notify();
            return true;
        }
        match k {
            "enter" if command => {
                let act = needs.sends.unwrap_or(Act::Approve);
                self.needs_decide(act, cx);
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
}

/// The icon for an approval type.
pub(crate) fn type_icon(kind: &str) -> Glyph {
    match kind {
        "clarification" => path::QUESTION,
        "work" => path::CHECKS,
        "plan" => path::RULES,
        "task" => path::PENCIL,
        "merge" => path::MERGE,
        "permission" => path::SHIELD,
        "blocker" | "problem" => path::ALERT,
        _ => path::INBOX,
    }
}
