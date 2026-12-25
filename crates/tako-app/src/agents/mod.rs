//! Agents (step 7.11): the global roster on the left, and the chosen agent on one page: its
//! profile, model and CLI, rules, permissions and work, side by side in rows of one height.
//! Changes go to takod's `agent.create` and `agent.update`, the calls `tako config` makes; the
//! assignment reactor picks agents from the same rows.
//!
//! Keys (the `agents` rows of Settings, Keybindings, but for moving and digits): j/k or ↓/↑ pick an agent, n adds one, 1 to 5 go to a section, e
//! edits from there, r steps the role, p opens the avatars, h and l step them, c the colour, C
//! picks any colour, i the CLI, [ and ] change live sessions at once, - and + the rank, d
//! disables (asks first) or enables, x archives (asks first) or un-archives, b puts a built-in agent back as
//! Tako ships it (asks first), and in Permissions space flips the switch. While typing, Alt with
//! 1 to 5 or p does the same.

mod avatars;
pub(crate) mod model;
pub(crate) mod parts;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use serde_json::{Value, json};
use tako_proto::setup::IdParams;

use self::model::{Detail, Field, Form, FormKind, Row, WorkRow};
use self::parts::section_card;
use crate::app::TakoApp;
use crate::components::avatar::{self, Avatar};
use crate::components::badge::{Kbd, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::reveal::Reveal;
use crate::components::toggle::Toggle;
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::SetupCall;
use crate::keys::{list_step, plain_key};
use crate::new_task::{Editing, chips, text_box_at};
use crate::parts::Part;
use crate::refs::{Ref, with_app};
use crate::selection::SelectText as _;
use crate::shell::nav::Destination;
use crate::theme::{Theme, parse_color};

/// How many finished sessions Work lists.
const HISTORY: usize = 12;

/// What the Agents screen remembers between frames.
#[derive(Debug, Default)]
pub(crate) struct AgentsState {
    /// The chosen agent's id.
    pub(crate) selected: Option<String>,
    /// Keeps that agent's row in view.
    reveal: Reveal,
    /// A new agent's code name: chosen once takod's list has it.
    pub(crate) select_code: Option<String>,
    /// The section the keys are in (index into [`model::SECTIONS`]).
    pub(crate) section: usize,
    /// The page's scroll; keeps that section in view.
    pub(crate) page: Reveal,
    /// Whether the avatar popup is open.
    pub(crate) avatars: bool,
    /// Keeps the picked avatar in view there.
    avatar_reveal: Reveal,
    /// The open form.
    pub(crate) form: Option<Form>,
    /// The window's app, for click handlers.
    weak: Option<gpui::WeakEntity<TakoApp>>,
}

pub(crate) type OnClick = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

/// The list's width.
const NAV: f32 = 260.0;
/// The page's width from which its cards stand in two columns; with less, the right-hand ones
/// had room for a letter a line.
const TWO_COLUMNS: f32 = 720.0;

impl TakoApp {
    /// Whether Agents is what shows.
    pub(crate) fn on_agents(&self) -> bool {
        self.shell.destination == Destination::Agents && !self.on_detail()
    }

    fn roster_rows(&self) -> Vec<Row> {
        self.store
            .setup
            .as_deref()
            .map(|s| model::roster(s, self.store.work.as_deref(), self.show_archived))
            .unwrap_or_default()
    }

    /// The chosen agent: the one picked here, a new one once it shows, else the first.
    pub(crate) fn agents_detail(&mut self) -> Option<Detail> {
        let setup = self.store.setup.as_deref()?;
        let rows = model::roster(setup, None, self.show_archived);
        if let Some(code) = self.agents_ui.select_code.clone()
            && let Some(a) = setup
                .agents
                .iter()
                .find(|a| a.get("code_name").and_then(Value::as_str) == Some(code.as_str()))
        {
            self.agents_ui.selected = a.get("id").and_then(Value::as_str).map(str::to_owned);
            self.agents_ui.select_code = None;
        }
        let picked = self
            .agents_ui
            .selected
            .clone()
            .filter(|id| rows.iter().any(|r| &r.id == id))
            .or_else(|| rows.first().map(|r| r.id.clone()))?;
        self.agents_ui.selected = Some(picked.clone());
        model::detail(setup, &picked)
    }

    /// Picks agent `id`, dropping an open form unless takod is still answering it.
    pub(crate) fn agents_pick(&mut self, id: &str) {
        if self.agents_ui.form.as_ref().is_some_and(|f| f.submitting) {
            return;
        }
        self.agents_ui.form = None;
        self.agents_ui.selected = Some(id.to_owned());
        self.agents_ui.page.top();
    }

    /// Opens `form` at its focused field, never over another form's unsaved text.
    fn agents_open(&mut self, form: Form, cx: &mut Context<Self>) {
        if self.agents_ui.form.is_some() {
            self.toast("Save or cancel your edits first".into(), cx);
            return;
        }
        self.agents_ui.form = Some(form.opened());
        self.agents_follow_focus();
        cx.notify();
    }

    /// Goes to section `i`; an open form focuses its first field there, unless it is in one.
    fn agents_section(&mut self, i: usize) {
        self.agents_ui.section = i;
        if let Some(form) = self.agents_ui.form.as_mut()
            && field_section(form.focused()) != i
            && let Some(f) = form
                .fields
                .iter()
                .map(|f| f.0)
                .find(|f| field_section(*f) == i)
        {
            form.focus_on(f);
        }
    }

    /// Goes to section `i` by key, and scrolls to it.
    fn agents_jump(&mut self, i: usize) {
        self.agents_section(i);
        self.agents_ui.page.follow(1);
    }

    /// Goes to the section of the open form's focused field.
    fn agents_follow_focus(&mut self) {
        if let Some(form) = &self.agents_ui.form {
            self.agents_ui.section = field_section(form.focused());
            self.agents_ui.page.follow(1);
        }
    }

    /// Whether the keys left the open form's focused field for a section without one: typing
    /// must not reach it.
    pub(crate) fn agents_field_hidden(&self) -> bool {
        self.agents_ui
            .form
            .as_ref()
            .is_some_and(|f| field_section(f.focused()) != self.agents_ui.section)
    }

    pub(crate) fn agents_close(&mut self, cx: &mut Context<Self>) {
        if self.agents_ui.form.as_ref().is_some_and(|f| !f.submitting) {
            self.agents_ui.form = None;
            cx.notify();
        }
    }

    fn agents_new(&mut self, cx: &mut Context<Self>) {
        let clis = self
            .store
            .setup
            .as_deref()
            .map(model::cli_codes)
            .unwrap_or_default();
        let mut form = Form::new_agent(clis);
        form.roles = model::roles(self.store.setup.as_deref())
            .into_iter()
            .map(|r| r.0)
            .collect();
        self.agents_open(form, cx);
    }

    /// `e`: edits from the first field of the section the keys are in.
    fn agents_edit(&mut self, cx: &mut Context<Self>) {
        let f = match self.agents_ui.section {
            1 => Field::Model,
            2 => Field::Rules,
            _ => Field::Name,
        };
        self.agents_edit_at(f, cx);
    }

    /// Edits field `f`, in the open form when it has it.
    fn agents_edit_at(&mut self, f: Field, cx: &mut Context<Self>) {
        if self.form_has(f) {
            if let Some(form) = self.agents_ui.form.as_mut() {
                form.focus_on(f);
            }
            self.agents_follow_focus();
        } else if let Some(d) = self.agents_detail() {
            let mut form = Form::edit(&d);
            form.focus_on(f);
            self.agents_open(form, cx);
        }
    }

    /// `C`: any colour.
    fn agents_color(&mut self, cx: &mut Context<Self>) {
        self.agents_edit_at(Field::Color, cx);
    }

    /// Whether the open form has `f`: its input shows there.
    fn form_has(&self, f: Field) -> bool {
        self.agents_ui
            .form
            .as_ref()
            .is_some_and(|x| x.fields.iter().any(|y| y.0 == f))
    }

    /// The open form's input for `f`, bound to the form; None when the form has no such field.
    fn agents_input(&self, t: &Arc<Theme>, f: Field) -> Option<AnyElement> {
        let form = self.agents_ui.form.as_ref().filter(|_| self.form_has(f))?;
        let focused = form.focused() == f && !self.agents_field_hidden();
        let focus = self.agents_click(move |app, cx| app.agents_edit_at(f, cx));
        Some(
            div()
                .id(SharedString::from(format!("agent-form-{}", f.label())))
                .debug_selector(|| format!("agent-form-{}", f.label()))
                .w_full()
                // A row stretches the box to the height it is given (Rules fills its card).
                .flex()
                .flex_row()
                .when(f.mono(), |d| d.font(t.fonts.mono.clone()))
                .on_click(focus)
                .child(text_box_at(
                    t,
                    form.get(f),
                    f.placeholder(),
                    focused,
                    f == Field::Rules,
                    Some(Editing::of(
                        form.caret,
                        self.agents_ui.weak.clone(),
                        |app, at, extend| {
                            if let Some(form) = app.agents_ui.form.as_mut() {
                                form.place(at, extend);
                            }
                        },
                    )),
                ))
                .into_any_element(),
        )
    }

    /// A click that picks `value` for the open form's choice field `f`.
    fn agents_form_pick(&self, f: Field, value: String) -> OnClick {
        self.agents_click(move |app, _| {
            if let Some(form) = app.agents_ui.form.as_mut() {
                form.focus_on(f);
                form.pick(f, &value);
            }
            app.agents_follow_focus();
        })
    }

    /// The agent on the page, as the open form leaves it: a new one, else the chosen one.
    fn agents_shown(&mut self) -> Option<Detail> {
        if let Some(f) = self.agents_ui.form.as_ref()
            && f.kind == FormKind::New
        {
            return Some(Detail::blank(f));
        }
        let d = self.agents_detail()?;
        Some(match (&self.agents_ui.form, &self.store.setup) {
            (Some(form), Some(setup)) => d.drafted(form, setup),
            _ => d,
        })
    }

    /// Changes one column of the agent on the page: in the open form, which sends it on Save,
    /// else at once.
    fn agents_set(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        if let Some(form) = self.agents_ui.form.as_mut() {
            if !form.submitting {
                form.picks.insert(key.to_owned(), value);
            }
        } else if let Some(d) = self.agents_detail() {
            self.projects_send(model::update(&d.id, key, value), cx);
        }
    }

    /// Flips whether the agent on the page may message the person.
    fn agents_flip_message(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.agents_shown() {
            let perms = model::toggle_flag(&d.permissions, model::MESSAGE_USER);
            self.agents_set("permissions_json", json!(perms), cx);
        }
    }

    /// Validates the open form and sends it.
    pub(crate) fn agents_submit(&mut self, cx: &mut Context<Self>) {
        let cli_ids: Vec<(String, String)> = self
            .store
            .setup
            .as_deref()
            .map(|s| {
                s.cli_adapters
                    .iter()
                    .map(|c| {
                        let t = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                        (t("code"), t("id"))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let Some(form) = self.agents_ui.form.as_ref() else {
            return;
        };
        if form.submitting {
            return;
        }
        match form.validate(&cli_ids) {
            Err(e) => {
                if let Some(form) = self.agents_ui.form.as_mut() {
                    form.focus_on(e.field);
                    form.error = Some(e);
                }
                self.agents_follow_focus();
            }
            Ok(call) => {
                let code = match &call {
                    SetupCall::CreateAgent(p) => p
                        .fields
                        .get("code_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    _ => None,
                };
                if self.projects_send(call, cx) {
                    if code.is_some() {
                        self.agents_ui.select_code = code;
                        self.agents_ui.section = 0;
                    }
                    if let Some(form) = self.agents_ui.form.as_mut() {
                        form.submitting = true;
                        form.error = None;
                    }
                }
            }
        }
        cx.notify();
    }

    /// takod's answer while an Agents form waits; false when none waits.
    pub(crate) fn agents_done(
        &mut self,
        result: &Result<String, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = self.agents_ui.form.as_mut().filter(|f| f.submitting) else {
            return false;
        };
        form.submitting = false;
        match result {
            Ok(text) => {
                self.agents_ui.form = None;
                self.toast(text.clone(), cx);
            }
            Err(message) => {
                form.error = Some(model::Invalid {
                    field: form.focused(),
                    message: message.clone(),
                });
            }
        }
        cx.notify();
        true
    }

    /// A keystroke while a form is open; nearly all are used.
    pub(crate) fn agents_form_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let k = ks.key.as_str();
        let rules = self
            .agents_ui
            .form
            .as_ref()
            .is_some_and(|f| f.focused() == Field::Rules);
        if k == "enter" && !m.shift {
            self.agents_submit(cx);
            return true;
        }
        if k == "escape" {
            self.drop_form(crate::confirm::OpenForm::Agent, cx);
            return true;
        }
        let hidden = self.agents_field_hidden();
        // Alt reaches the sections and avatars from a field; plain keys do where nothing types.
        if (m.alt && !m.control && !m.platform) || (hidden && plain_key(ks).is_some()) {
            if let Some(i) = model::SECTIONS.iter().position(|s| s.1 == k) {
                self.agents_jump(i);
                cx.notify();
                return true;
            }
            if k == "p" {
                self.avatar_show(true);
                cx.notify();
                return true;
            }
        }
        if hidden && k != "tab" {
            if k == "space" && self.agents_ui.section == 3 {
                self.agents_flip_message(cx);
                cx.notify();
            }
            return !(m.platform || m.control || m.alt) || matches!(k, "q" | "w");
        }
        if let Some(form) = self.agents_ui.form.as_mut()
            && !form.submitting
            && crate::keys::form_clipboard(form, ks, cx)
        {
            cx.notify();
            return true;
        }
        if let Some(form) = self.agents_ui.form.as_mut()
            && !form.submitting
            && form.edit_key(ks)
        {
            cx.notify();
            return true;
        }
        if crate::keys::typed(ks).is_none() && (m.platform || m.control || m.alt) {
            return matches!(k, "q" | "w");
        }
        let Some(form) = self.agents_ui.form.as_mut() else {
            return false;
        };
        if form.submitting {
            return true;
        }
        let typed = crate::keys::typed(ks);
        match k {
            "tab" => form.tab(m.shift),
            "left" => form.step(true),
            "right" => form.step(false),
            "space" if form.focused().choice() => form.step(false),
            "space" => form.type_text(" "),
            "enter" if rules => form.type_text("\n"),
            _ => {
                if let Some(c) = typed {
                    form.type_text(c);
                }
            }
        }
        if k == "tab" {
            self.agents_follow_focus();
        }
        cx.notify();
        true
    }

    /// Picks the agent `by` rows down the list.
    pub(crate) fn agents_move(&mut self, by: isize) {
        let rows = self.roster_rows();
        let at = self
            .agents_detail()
            .and_then(|d| rows.iter().position(|r| r.id == d.id))
            .unwrap_or(0);
        if let Some(r) = rows.get(crate::keys::wrap(at, by, rows.len())) {
            self.agents_pick(&r.id);
            self.agents_ui.reveal.follow(by);
        }
    }

    /// One of Agents' fixed keys; true when it was used.
    pub(crate) fn agents_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        let detail = self.agents_detail();
        if let Some(by) = list_step(ks) {
            self.agents_move(by);
            cx.notify();
            return true;
        }
        match key.as_str() {
            n @ ("1" | "2" | "3" | "4" | "5") => {
                self.agents_jump(n.parse::<usize>().unwrap_or(1) - 1);
            }
            _ if detail.is_none() => return false,
            "h" | "l" => {
                if let Some(d) = &detail {
                    self.agents_step(d, &key, cx);
                }
            }
            "space" | " " if self.agents_ui.section == 3 => self.agents_flip_message(cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Runs an `agents.` command; false for one it doesn't have.
    pub(crate) fn agents_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        if verb == "new" {
            self.agents_new(cx);
            return true;
        }
        let Some(d) = self.agents_detail() else {
            return false;
        };
        match verb {
            "edit" => self.agents_edit(cx),
            "color_edit" => self.agents_color(cx),
            "avatar" => self.avatar_show(true),
            "archive" => self.archive_selected(cx),
            "reset" => self.agents_put_back(&d, cx),
            "disable" => self.agents_flip_status(&d, cx),
            "role" | "role_back" | "color" | "cli" | "sessions_fewer" | "sessions_more"
            | "rank_down" | "rank_up" => self.agents_step(&d, verb, cx),
            _ => return false,
        }
        true
    }

    /// Turns the agent on, or off once you confirm: its waiting stages go to someone else.
    fn agents_flip_status(&mut self, d: &Detail, cx: &mut Context<Self>) {
        let to = if d.status == "active" {
            "inactive"
        } else {
            "active"
        };
        let call = model::update(&d.id, "status", json!(to));
        if to == "active" {
            self.projects_send(call, cx);
            return;
        }
        self.ask(
            Confirm {
                title: format!("Disable {}?", d.name).into(),
                body: "It gets no new work until you enable it again. Its settings stay.".into(),
                label: "Disable agent".into(),
                danger: true,
                action: ConfirmAction::Setup(call),
            },
            cx,
        );
    }

    /// Shows the agent `id` (the palette's rows).
    pub(crate) fn agents_show(&mut self, id: &str, cx: &mut Context<Self>) {
        self.agents_pick(id);
        self.agents_ui.reveal.follow(1);
        cx.notify();
    }

    /// Asks before a built-in agent gets its shipped name, role and rules back.
    fn agents_put_back(&mut self, d: &Detail, cx: &mut Context<Self>) {
        if !d.builtin {
            self.toast(
                format!("{} is yours; only built-in agents reset", d.name),
                cx,
            );
            return;
        }
        self.ask(
            Confirm {
                title: format!("Reset {}?", d.name).into(),
                body: "Its name, role, title, avatar, colour and rules go back to how Tako ships them. Its CLI, \
                       model and permissions stay."
                    .into(),
                label: "Reset agent".into(),
                danger: true,
                action: ConfirmAction::Setup(SetupCall::ResetAgent(IdParams { id: d.id.clone() })),
            },
            cx,
        );
    }

    /// The one-key changes to the chosen agent.
    fn agents_step(&mut self, d: &Detail, key: &str, cx: &mut Context<Self>) {
        let roles = model::roles(self.store.setup.as_deref());
        let roles: Vec<&str> = roles.iter().map(|r| r.0.as_str()).collect();
        let (col, value) = match key {
            "role" | "role_back" => (
                "role",
                json!(model::cycle(&roles, &d.role, key == "role_back")),
            ),
            "h" | "l" => (
                "icon",
                json!(model::cycle(&model::characters(), &d.character, key == "h")),
            ),
            "color" => {
                let names: Vec<&str> = avatar::COLORS.iter().map(|c| c.0).collect();
                ("color", json!(model::cycle(&names, &d.color, false)))
            }
            "cli" => {
                let Some(setup) = self.store.setup.as_deref() else {
                    return;
                };
                let ids: Vec<&str> = model::clis(setup, &d.cli_id)
                    .filter_map(|c| c.get("id").and_then(Value::as_str))
                    .collect();
                if ids.len() < 2 {
                    self.toast("Only one agent CLI is set up".into(), cx);
                    return;
                }
                (
                    "cli_adapter_id",
                    json!(model::cycle(&ids, &d.cli_id, false)),
                )
            }
            "sessions_fewer" | "sessions_more" => {
                let n = if key == "sessions_fewer" {
                    (d.max_sessions - 1).max(1)
                } else {
                    (d.max_sessions + 1).min(20)
                };
                if n == d.max_sessions {
                    return;
                }
                ("max_concurrent_sessions", json!(n))
            }
            _ => {
                let n = if key == "rank_down" {
                    (d.rank - 1).max(0)
                } else {
                    (d.rank + 1).min(99)
                };
                if n == d.rank {
                    return;
                }
                ("rank", json!(n))
            }
        };
        self.projects_send(model::update(&d.id, col, value), cx);
    }

    /// The Agents screen.
    pub(crate) fn agents_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.agents_ui.weak = Some(cx.entity().downgrade());
        let t = Arc::clone(&self.theme);
        let rows = self.roster_rows();
        // The page shows what the open form would save; the list keeps what is saved.
        let detail = self.agents_shown();
        let new = self
            .agents_ui
            .form
            .as_ref()
            .is_some_and(|f| f.kind == FormKind::New);
        let nav = self.agents_nav(&t, &rows, detail.as_ref().filter(|_| !new));
        let main = match (&self.store.setup, &detail) {
            (None, _) => StateView::loading(&t, "Reading agents…").into_any_element(),
            (Some(_), None) => StateView::empty(
                &t,
                "No agents yet",
                "Agents are the coding CLIs Tako runs, each with a role.",
            )
            .action(
                Button::new(&t, "agents-empty-add", "New agent")
                    .kind(ButtonKind::Primary)
                    .shortcut(self.keys_of("agents.new@agents"))
                    .on_click(self.agents_click(|app, cx| app.agents_new(cx))),
            )
            .into_any_element(),
            (Some(_), Some(d)) => self.agents_main(&t, d),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .child(self.part(Part::List, div().flex_none().h_full().child(nav)))
            .child(self.part(Part::Detail, div().flex_1().min_w_0().h_full().child(main)))
            .into_any_element()
    }

    fn agents_click(&self, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> OnClick {
        let this = self.agents_ui.weak.clone();
        Box::new(move |_, _, cx| {
            let Some(this) = &this else {
                return;
            };
            let _gone = this.update(cx, |app, cx| {
                f(app, cx);
                cx.notify();
            });
        })
    }

    /// A click that sets one column of the chosen agent.
    fn agents_set_click(&self, col: &'static str, value: Value) -> OnClick {
        self.agents_click(move |app, cx| app.agents_set(col, value.clone(), cx))
    }

    /// The design's small accent "+ New agent  n" button right under the list.
    fn agents_new_row(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        div()
            .id("agents-add")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .mt(px(4.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(t.radii.control))
            .text_color(hsla(c.accent_fg))
            .font_weight(FontWeight::MEDIUM)
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(self.agents_click(|app, cx| app.agents_new(cx)))
            .child(Icon::new(path::PLUS, c.accent_fg).size(12.0))
            .child(div().flex_1().child("New agent"))
            .child(Kbd::new(t, self.keys_of("agents.new@agents")))
            .into_any_element()
    }

    fn agents_nav(&self, t: &Arc<Theme>, rows: &[Row], detail: Option<&Detail>) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, r) in rows.iter().enumerate() {
            let on = detail.is_some_and(|d| d.id == r.id);
            let off = r.status != "active";
            let id = r.id.clone();
            let pick = with_app(move |app, e: &ClickEvent, cx| {
                app.agents_pick(&id);
                cx.notify();
                if e.click_count() > 1 {
                    app.open_agent(&id, None, cx);
                }
            });
            let right = if off {
                Some(if r.status == "retired" {
                    pill(t, "Archived", c.gray)
                } else {
                    pill(t, "Off", c.orange)
                })
            } else if r.live > 0 {
                Some(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child(format!("{} live", r.live))
                        .into_any_element(),
                )
            } else {
                None
            };
            list = list.child(
                div()
                    .id(("agent-row", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .min_h(px(46.0))
                    .px(px(8.0))
                    .rounded(px(t.radii.control))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div().flex_none().when(off, |d| d.opacity(0.5)).child(
                            Avatar::new(&r.character, model::outfit(&r.role), &r.color)
                                .size(32.0)
                                .ring(true),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(if on {
                                        c.accent_fg
                                    } else if off {
                                        c.fg2
                                    } else {
                                        c.fg
                                    }))
                                    .truncate()
                                    .child(r.name.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(5.0))
                                    .text_size(px(t.sizes.small))
                                    .text_color(hsla(c.fg2))
                                    .when(!r.cli.is_empty(), |d| {
                                        d.child(self.cli_logo(&r.cli).size(14.0))
                                    })
                                    .child(div().min_w_0().truncate().child(r.sub.clone())),
                            ),
                    )
                    .children(right)
                    .children(self.agents_ui.reveal.mark(on)),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(NAV))
            .h_full()
            .bg(t.glass.pane(c.win))
            .border_r_1()
            .border_color(hsla(c.line))
            .px(px(10.0))
            .py(px(14.0))
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .mx(px(4.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(px(8.0))
                    .bg(hsla(c.accent_soft))
                    .text_size(px(t.sizes.small))
                    .child(div().text_color(hsla(c.accent_fg)).child("◎"))
                    .child(
                        div().flex_1().text_color(hsla(c.fg2)).child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(c.fg))
                                        .child("Global roster."),
                                )
                                .child("Every project uses these agents."),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .pt(px(4.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Agents"),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(rows.len().to_string()),
                    ),
            )
            .child(
                div()
                    .id("agent-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(self.agents_ui.reveal.handle())
                    .child(list)
                    .child(self.agents_new_row(t)),
            )
            .into_any_element()
    }

    fn agents_main(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let form = self.agents_ui.form.as_ref();
        let new = form.is_some_and(|f| f.kind == FormKind::New);
        let off = d.status != "active";
        let header = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(18.0))
            .child(
                div()
                    .id("agent-avatar")
                    .debug_selector(|| "agent-avatar".into())
                    .relative()
                    .flex_none()
                    .rounded_full()
                    .when(off, |e| e.opacity(0.55))
                    .hover(|s| s.opacity(0.85))
                    .cursor_pointer()
                    .on_click(self.agents_click(|app, _| app.avatar_show(true)))
                    .child(
                        Avatar::new(&d.character, model::outfit(&d.role), &d.color)
                            .size(84.0)
                            .ring(true),
                    )
                    .child(
                        // The pencil that says the picture can be changed.
                        div()
                            .absolute()
                            .right_0()
                            .bottom_0()
                            .size(px(26.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(hsla(c.raised2))
                            .border_1()
                            .border_color(hsla(c.line2))
                            .child(Icon::new(path::PENCIL, c.fg).size(13.0)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(180.0))
                    .gap(px(3.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(21.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .when(new && d.name.is_empty(), |e| {
                                        e.text_color(hsla(c.fg3)).child("New agent")
                                    })
                                    .child(d.name.clone()),
                            )
                            .child(pill(t, model::role_label(&d.role), c.fg2))
                            .when(!d.cli.is_empty(), |e| {
                                e.child(self.cli_logo(&d.cli).size(20.0))
                            })
                            .child(mono_pill(t, &d.cli))
                            .child(if d.builtin {
                                pill(t, "Built-in", c.blue)
                            } else {
                                pill(t, "Global", c.fg2)
                            })
                            .when(off, |e| e.child(pill(t, "Disabled", c.orange))),
                    )
                    .child(div().text_size(px(12.5)).text_color(hsla(c.fg2)).child({
                        let title = if d.title.is_empty() {
                            model::role_label(&d.role)
                        } else {
                            d.title.as_str()
                        };
                        title.to_owned()
                    }))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font(t.fonts.mono.clone())
                            .text_color(hsla(c.fg3))
                            .child(format!("@{} · rank {}", d.code_name, d.rank)),
                    ),
            )
            .children(form.is_none().then(|| {
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        Button::new(t, "agent-edit", "Edit")
                            .kind(ButtonKind::Secondary)
                            .shortcut(self.keys_of("agents.edit@agents"))
                            .on_click(self.agents_click(|app, cx| app.agents_edit(cx))),
                    )
                    .when(d.builtin, |e| {
                        let d = d.clone();
                        e.child(
                            Button::new(t, "agent-reset", "Reset")
                                .kind(ButtonKind::Secondary)
                                .shortcut(self.keys_of("agents.reset@agents"))
                                .on_click(
                                    self.agents_click(move |app, cx| app.agents_put_back(&d, cx)),
                                ),
                        )
                    })
                    .child(
                        Button::new(t, "agent-disable", if off { "Enable" } else { "Disable" })
                            .kind(ButtonKind::Secondary)
                            .shortcut(self.keys_of("agents.disable@agents"))
                            .on_click({
                                let d = d.clone();
                                self.agents_click(move |app, cx| app.agents_flip_status(&d, cx))
                            }),
                    )
            }));
        let banner = off.then(|| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(14.0))
                .py(px(10.0))
                .rounded(px(t.radii.panel))
                .bg(wash(c.orange, 0.10))
                .border_1()
                .border_color(wash(c.orange, 0.35))
                .child(div().size(px(7.0)).rounded_full().bg(hsla(c.orange)))
                .child(div().flex_1().text_color(hsla(c.fg)).child(format!(
                    "{} is disabled: Tako won't assign it new work. Its open sessions finish.",
                    d.name
                )))
                .child(Kbd::new(t, self.keys_of("agents.disable@agents")))
        });
        let stacked = self.width - self.sidebar_width() - NAV < TWO_COLUMNS;
        // Both cards of a row are as high as the higher one, and every row has the same columns.
        // In a narrow window they go one under the other.
        let row = |left: gpui::Stateful<gpui::Div>, right: AnyElement| {
            if stacked {
                return div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .child(left)
                    .child(div().flex().flex_col().child(right));
            }
            div()
                .flex()
                .flex_row()
                .gap(px(14.0))
                .child(left.flex_basis(relative(0.0)).flex_grow(1.4).min_w_0())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_basis(relative(0.0))
                        .flex_grow(1.0)
                        .min_w_0()
                        .child(right),
                )
        };
        let page = div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .max_w(px(1100.0))
            .px(px(28.0))
            .pt(px(22.0))
            .pb(px(30.0))
            .child(header)
            .children(banner)
            .child(row(
                self.agents_profile(t, d),
                self.agents_model(t, d).flex_1().into_any_element(),
            ))
            .child(
                row(
                    self.agents_rules(t, d),
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .gap(px(14.0))
                        .child(self.agents_perms(t, d))
                        .child(self.agents_work(t, d, new).flex_1())
                        .into_any_element(),
                )
                .when(!stacked, |d| d.min_h(px(340.0))),
            )
            .child(
                section_card(t)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child("Launch command"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font(t.fonts.mono.clone())
                            .text_size(px(t.sizes.mono))
                            .text_color(hsla(c.fg2))
                            .child(format!("$ {}", d.launch_line())),
                    ),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("agent-detail")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(self.agents_ui.page.handle())
                    .child(page),
            )
            .children(form.map(|f| self.agents_form_bar(t, f)))
            .into_any_element()
    }

    /// The bar under the page while a form is open: why it was refused, Cancel and Save.
    fn agents_form_bar(&self, t: &Arc<Theme>, f: &Form) -> AnyElement {
        let c = &t.c;
        let hint = |keys: &'static str, what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(Kbd::new(t, keys))
                .child(what)
        };
        div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(28.0))
            .py(px(10.0))
            .bg(t.glass.pane(c.win))
            .border_t_1()
            .border_color(hsla(c.line))
            .child(match &f.error {
                Some(e) => div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(hsla(c.red))
                    .child(format!("{}: {}", e.field.label(), e.message)),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .gap(px(14.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(hint("⇥", "next field"))
                    .child(hint("alt 1–5", "section"))
                    .when(f.focused() == Field::Rules, |e| {
                        e.child(hint("⇧⏎", "new line"))
                    }),
            })
            .child(
                Button::new(t, "agents-form-cancel", "Cancel")
                    .kind(ButtonKind::Secondary)
                    .shortcut("esc")
                    .on_click(self.agents_click(|app, cx| {
                        app.drop_form(crate::confirm::OpenForm::Agent, cx)
                    })),
            )
            .child(
                Button::new(
                    t,
                    "agents-form-save",
                    if f.submitting {
                        "Saving…"
                    } else if f.kind == FormKind::New {
                        "Create agent"
                    } else {
                        "Save"
                    },
                )
                .kind(ButtonKind::Primary)
                .disabled(f.submitting)
                .shortcut("⏎")
                .on_click(self.agents_click(|app, cx| app.agents_submit(cx))),
            )
            .into_any_element()
    }

    /// Section `i`'s card, ringed while the keys are in it.
    fn agents_card(
        &self,
        t: &Arc<Theme>,
        i: usize,
        glyph: Glyph,
        note: &str,
    ) -> gpui::Stateful<gpui::Div> {
        let c = &t.c;
        let on = self.agents_ui.section == i;
        let (title, key) = model::SECTIONS[i];
        section_card(t)
            .id(("agent-section", i))
            .debug_selector(|| format!("agent-section-{key}"))
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .when(on, |e| e.border_color(hsla(c.accent_ring)))
            .on_click(self.agents_click(move |app, _| app.agents_section(i)))
            .children(self.agents_ui.page.mark(on))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(Icon::new(glyph, c.fg3).size(14.0))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(note.to_owned()),
                    )
                    .child(Kbd::new(t, key)),
            )
    }

    /// Field `f` under its label: an input while a form has it, else its value, which a click
    /// edits.
    fn agents_field(&self, t: &Arc<Theme>, f: Field, value: &str) -> gpui::Div {
        let c = &t.c;
        labelled(t, f.label(), String::new()).child(match self.agents_input(t, f) {
            Some(input) => input,
            None => div()
                .id(SharedString::from(format!("agent-field-{}", f.label())))
                .px(px(12.0))
                .py(px(5.0))
                .rounded(px(t.radii.input))
                .bg(hsla(c.raised2))
                .border_1()
                .border_color(hsla(c.line))
                .when(f.mono(), |e| e.font(t.fonts.mono.clone()))
                .text_color(hsla(if value.is_empty() { c.fg3 } else { c.fg }))
                .truncate()
                .cursor_pointer()
                .on_click(self.agents_click(move |app, cx| app.agents_edit_at(f, cx)))
                .child(if !value.is_empty() {
                    value.to_owned()
                } else if matches!(
                    f,
                    Field::Model | Field::ModelEconomy | Field::ModelPerformance
                ) {
                    f.placeholder().to_owned()
                } else {
                    "None".to_owned()
                })
                .into_any_element(),
        })
    }

    /// − n + for a number column, from `least` to `most`.
    fn agents_number(
        &self,
        t: &Arc<Theme>,
        col: &'static str,
        now: i64,
        (least, most): (i64, i64),
    ) -> AnyElement {
        div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(stepper(
                t,
                "−",
                SharedString::from(format!("{col}-less")),
                self.agents_set_click(col, json!((now - 1).max(least))),
            ))
            .child(
                div()
                    .min_w(px(22.0))
                    .flex()
                    .justify_center()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(t.c.fg))
                    .child(now.to_string()),
            )
            .child(stepper(
                t,
                "+",
                SharedString::from(format!("{col}-more")),
                self.agents_set_click(col, json!((now + 1).min(most))),
            ))
            .into_any_element()
    }

    fn agents_profile(&self, t: &Arc<Theme>, d: &Detail) -> gpui::Stateful<gpui::Div> {
        let new = self.form_has(Field::CodeName);
        let second = if new {
            self.agents_field(t, Field::CodeName, "")
        } else {
            self.agents_field(t, Field::Title, &d.title)
        };
        let roles = chips(
            t,
            model::roles(self.store.setup.as_deref())
                .into_iter()
                .map(|(code, label)| {
                    (
                        SharedString::from(label),
                        d.role == code,
                        self.form_has(Field::Role) && self.agents_on(Field::Role) && d.role == code,
                        if self.form_has(Field::Role) {
                            self.agents_form_pick(Field::Role, code)
                        } else {
                            self.agents_set_click("role", json!(code))
                        },
                    )
                }),
        );
        self.agents_card(t, 0, path::PERSON, "")
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(14.0))
                    .child(
                        self.agents_field(t, Field::Name, &d.name)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(second.flex_1().min_w_0()),
            )
            .child(labelled(t, "Role", self.agents_hint(&["agents.role"])).child(roles))
            .child(
                labelled(t, "Colour", self.agents_hint(&["agents.color"]))
                    .child(self.agents_swatches(t, d)),
            )
            .child(div().flex_1())
            .child(setting(
                t,
                "Rank",
                "Lower is picked first",
                self.agents_hint(&["agents.rank_down", "agents.rank_up"]),
                self.agents_number(t, "rank", d.rank, (0, 99)),
            ))
    }

    /// A one-key change's hint; none while a form is open, where the key types.
    fn agents_hint(&self, commands: &[&str]) -> String {
        if self.agents_ui.form.is_some() {
            return String::new();
        }
        let keys: Vec<String> = commands
            .iter()
            .filter_map(|c| self.key_hint(&format!("{c}@agents")))
            .collect();
        keys.join(" ")
    }

    /// Whether the open form's focus is on `f`, and typing reaches it.
    fn agents_on(&self, f: Field) -> bool {
        !self.agents_field_hidden()
            && self
                .agents_ui
                .form
                .as_ref()
                .is_some_and(|x| x.focused() == f)
    }

    /// The named colours and Custom; Custom opens a chart of colours and a field for any other.
    fn agents_swatches(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let picking = self.agents_on(Field::Color);
        // While a form has the colour, a swatch tries it on; else it sets it.
        let pick = |value: &str, hex: &str| {
            if self.form_has(Field::Color) {
                let hex = hex.to_ascii_uppercase();
                self.agents_click(move |app, _| {
                    if let Some(form) = app.agents_ui.form.as_mut() {
                        form.pick(Field::Color, &hex);
                    }
                })
            } else {
                self.agents_set_click("color", json!(value))
            }
        };
        let mut named = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        for (i, (name, hex)) in avatar::COLORS.iter().enumerate() {
            let on = d.color == *name || d.color.eq_ignore_ascii_case(hex);
            named = named.child(
                swatch(t, ("swatch", i), hex, on)
                    .debug_selector(|| format!("swatch-{name}"))
                    .rounded_full()
                    .on_click(pick(name, hex)),
            );
        }
        let own = !avatar::COLORS
            .iter()
            .any(|(n, hex)| d.color == *n || d.color.eq_ignore_ascii_case(hex));
        let hex = avatar::color_hex(&d.color).to_uppercase();
        named = named.child(
            div()
                .id("swatch-custom")
                .debug_selector(|| "agent-color-custom".into())
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(13.0))
                .border_1()
                .border_color(hsla(if own || picking {
                    c.accent_ring
                } else {
                    c.line2
                }))
                .bg(hsla(if own || picking {
                    c.accent_soft
                } else {
                    c.raised2
                }))
                .text_size(px(12.0))
                .text_color(hsla(c.fg))
                .cursor_pointer()
                .on_click(self.agents_click(|app, cx| app.agents_color(cx)))
                .when(own, |e| {
                    e.child(
                        div()
                            .size(px(12.0))
                            .rounded_full()
                            .bg(parse_color(&hex).map_or(hsla(c.accent), hsla)),
                    )
                })
                .child(if own {
                    format!("Custom {hex}")
                } else {
                    "Custom…".to_owned()
                })
                .when(self.agents_ui.form.is_none(), |e| {
                    e.child(Kbd::new(t, self.keys_of("agents.color_edit@agents")))
                }),
        );
        let chart = picking.then(|| {
            let mut rows = div().flex().flex_col().gap(px(2.0));
            for (y, row) in model::color_chart().into_iter().enumerate() {
                let mut line = div().flex().flex_row().gap(px(2.0));
                for (x, hex) in row.into_iter().enumerate() {
                    let on = d.color.eq_ignore_ascii_case(&hex);
                    line = line.child(
                        swatch(t, ("chart", y * 100 + x), &hex, on)
                            .rounded(px(6.0))
                            .on_click(pick(&hex, &hex)),
                    );
                }
                rows = rows.child(line);
            }
            section_card(t)
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(rows)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(120.0))
                                .children(self.agents_input(t, Field::Color)),
                        )
                        .child(
                            div()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(c.fg3))
                                .child("Pick one, or type any colour's hex. Enter saves it."),
                        ),
                )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(named)
            .children(chart)
            .into_any_element()
    }

    fn agents_model(&self, t: &Arc<Theme>, d: &Detail) -> gpui::Stateful<gpui::Div> {
        let clis = self
            .store
            .setup
            .as_deref()
            .map(|s| model::clis(s, &d.cli_id).cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        let from_form = self.form_has(Field::Cli);
        let cli_chips = chips(
            t,
            clis.iter().map(|a| {
                let text = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
                let (id, code) = (text("id"), text("code"));
                let on = if from_form {
                    d.cli == code
                } else {
                    d.cli_id == id
                };
                (
                    SharedString::from(code.clone()),
                    on,
                    on && self.agents_on(Field::Cli),
                    if from_form {
                        self.agents_form_pick(Field::Cli, code)
                    } else {
                        self.agents_set_click("cli_adapter_id", json!(id))
                    },
                )
            }),
        );
        self.agents_card(t, 1, path::SESSIONS, "")
            .child(labelled(t, "CLI", self.agents_hint(&["agents.cli"])).child(cli_chips))
            .child(self.agents_field(t, Field::Model, &d.model))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(
                        self.agents_field(t, Field::ModelEconomy, &d.model_economy)
                            .flex_1()
                            .min_w_0(),
                    )
                    .child(
                        self.agents_field(t, Field::ModelPerformance, &d.model_performance)
                            .flex_1()
                            .min_w_0(),
                    ),
            )
            .child(self.agents_field(t, Field::Args, &d.extra_args))
            .child(div().flex_1())
            .child(setting(
                t,
                "Live sessions",
                "At once, in all projects",
                self.agents_hint(&["agents.sessions_fewer", "agents.sessions_more"]),
                self.agents_number(t, "max_concurrent_sessions", d.max_sessions, (1, 20)),
            ))
    }

    fn agents_rules(&self, t: &Arc<Theme>, d: &Detail) -> gpui::Stateful<gpui::Div> {
        let c = &t.c;
        let body = match self.agents_input(t, Field::Rules) {
            Some(input) => input,
            None => div()
                .id("agent-rules")
                .size_full()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(t.radii.input))
                .bg(hsla(c.raised2))
                .border_1()
                .border_color(hsla(c.line))
                .font(t.fonts.mono.clone())
                .text_size(px(12.5))
                .line_height(px(20.0))
                .cursor_pointer()
                .on_click(self.agents_click(|app, cx| app.agents_edit_at(Field::Rules, cx)))
                .when(d.instructions.is_empty(), |e| {
                    e.text_color(hsla(c.fg3))
                        .child("No rules yet. Click to write what this agent should always do.")
                })
                .when(!d.instructions.is_empty(), |e| {
                    e.text_color(hsla(c.fg)).children(
                        d.instructions
                            .lines()
                            .map(|l| div().min_h(px(20.0)).child(l.to_owned())),
                    )
                })
                .into_any_element(),
        };
        self.agents_card(t, 2, path::DOC, "Markdown, sent at launch")
            // A row stretches the box to the card's height.
            .child(div().flex().flex_row().flex_1().child(body))
    }

    fn agents_perms(&self, t: &Arc<Theme>, d: &Detail) -> gpui::Stateful<gpui::Div> {
        let weak = self.agents_ui.weak.clone();
        let control = Toggle::new(t, "perm-message-user", d.flag(model::MESSAGE_USER)).on_toggle(
            move |_, _, cx| {
                if let Some(this) = &weak {
                    let _gone = this.update(cx, |app, cx| {
                        app.agents_flip_message(cx);
                        cx.notify();
                    });
                }
            },
        );
        self.agents_card(t, 3, path::SHIELD, "").child(setting(
            t,
            "May message you",
            "Questions and blockers always reach you. Other limits are the CLI's own.",
            "␣".into(),
            control.into_any_element(),
        ))
    }

    fn agents_work(&self, t: &Arc<Theme>, d: &Detail, new: bool) -> gpui::Stateful<gpui::Div> {
        let c = &t.c;
        let (live, done) = self
            .store
            .work
            .as_deref()
            .map(|w| model::work(w, &d.id, HISTORY))
            .unwrap_or_default();
        let note = if new {
            String::new()
        } else {
            format!("{} of {} live", live.len(), d.max_sessions)
        };
        let mut list = div().flex().flex_col();
        if live.is_empty() && done.is_empty() {
            list = list.child(div().text_color(hsla(c.fg3)).child(if new {
                "Its sessions show here once it is created."
            } else {
                "No sessions yet. Tako assigns work as tasks are planned."
            }));
        }
        for w in live.iter().chain(&done) {
            list = list.child(self.agents_work_row(t, w));
        }
        self.agents_card(t, 4, path::HISTORY, &note).child(
            // The list scrolls in the room the row leaves, so it never makes the row higher.
            div().relative().flex_1().min_h(px(110.0)).child(
                div()
                    .id("agent-work")
                    .absolute()
                    .inset_0()
                    .overflow_y_scroll()
                    .child(list),
            ),
        )
    }

    /// One session: its handle and status, and under them its task.
    fn agents_work_row(&self, t: &Arc<Theme>, w: &WorkRow) -> AnyElement {
        let c = &t.c;
        let dot = match w.status.as_str() {
            "running" | "starting" => c.green,
            "idle" | "waiting" => c.blue,
            "failed" => c.red,
            "stopped" => c.orange,
            _ => c.fg3,
        };
        let to = Ref::Session {
            id: w.session.clone(),
            handle: w.handle.clone(),
        };
        let task = (!w.task.is_empty()).then(|| {
            div()
                .flex()
                .flex_row()
                .gap(px(6.0))
                .pl(px(15.0))
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg2))
                .child(
                    self.link(
                        format!("work-task-{}", w.session),
                        Ref::Task(w.task.clone()),
                    )
                    .flex_none()
                    .font(t.fonts.mono.clone())
                    .child(w.task.clone()),
                )
                .child(div().flex_1().min_w_0().truncate().child(w.title.clone()))
        });
        self.link(format!("work-{}", w.session), to)
            .flex()
            .flex_col()
            .gap(px(2.0))
            .py(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_none().size(px(7.0)).rounded_full().bg(hsla(dot)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font(t.fonts.mono.clone())
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg))
                            .child(w.handle.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg3))
                            .child(status_label(&w.status)),
                    ),
            )
            .children(task)
            .into_any_element()
    }
}

/// A small label with its key, over the control the caller adds.
fn labelled(t: &Arc<Theme>, label: &'static str, keys: String) -> gpui::Div {
    div().flex().flex_col().gap(px(5.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            // As high with a key as without, so fields side by side line up.
            .h(px(18.0))
            .text_size(px(t.sizes.small))
            .font_weight(FontWeight::MEDIUM)
            .text_color(hsla(t.c.fg2))
            .child(label)
            .when(!keys.is_empty(), |e| e.child(Kbd::new(t, keys))),
    )
}

/// A setting in a card: what it is on the left, its control on the right.
fn setting(
    t: &Arc<Theme>,
    title: &'static str,
    help: &'static str,
    keys: String,
    control: AnyElement,
) -> AnyElement {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.fg))
                        .child(title)
                        .when(!keys.is_empty(), |e| e.child(Kbd::new(t, keys))),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg2))
                        .child(help),
                ),
        )
        .child(control)
        .into_any_element()
}

/// The section a form field sits in.
fn field_section(f: Field) -> usize {
    match f {
        Field::Name | Field::CodeName | Field::Title | Field::Role | Field::Color => 0,
        Field::Cli | Field::Model | Field::ModelEconomy | Field::ModelPerformance | Field::Args => {
            1
        }
        Field::Rules => 2,
    }
}

/// A clickable colour, ringed when it's the agent's; the caller rounds it.
fn swatch(t: &Theme, id: (&'static str, usize), hex: &str, on: bool) -> gpui::Stateful<gpui::Div> {
    let fill = parse_color(hex).map_or(hsla(t.c.accent), hsla);
    div()
        .id(id)
        .size(px(26.0))
        .p(px(3.0))
        .border_2()
        .border_color(if on { fill } else { gpui::transparent_black() })
        .cursor_pointer()
        .child(
            div()
                .size_full()
                .rounded(px(if id.0 == "swatch" { 13.0 } else { 3.0 }))
                .bg(fill),
        )
}

/// A small rounded label.
pub(crate) fn pill(t: &Arc<Theme>, text: &str, color: gpui::Rgba) -> AnyElement {
    div()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(t.radii.chip))
        .bg(wash(color, 0.12))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(color))
        .child(text.to_owned())
        .into_any_element()
}

pub(crate) fn mono_pill(t: &Arc<Theme>, text: &str) -> AnyElement {
    div()
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(t.radii.chip))
        .bg(hsla(t.c.raised2))
        .border_1()
        .border_color(hsla(t.c.line))
        .font(t.fonts.mono.clone())
        .text_size(px(11.5))
        .text_color(hsla(t.c.fg2))
        .child(text.to_owned())
        .into_any_element()
}

pub(crate) fn stepper(
    t: &Arc<Theme>,
    label: &'static str,
    ix: impl Into<gpui::ElementId>,
    on: OnClick,
) -> AnyElement {
    let c = &t.c;
    let ix = ix.into();
    div()
        .debug_selector(|| ix.to_string())
        .id(ix)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded(px(t.radii.input))
        .bg(hsla(c.raised2))
        .border_1()
        .border_color(hsla(c.line))
        .text_color(hsla(c.fg))
        .hover(|s| s.bg(hsla(c.hover)))
        .cursor_pointer()
        .on_click(on)
        .child(label)
        .into_any_element()
}

/// The design's settings card (`.setcard`).
pub(crate) fn setcard(t: &Arc<Theme>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .px(px(16.0))
        .py(px(2.0))
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

/// A settings row (`.srow`): title and help on the left, the control on the right.
pub(crate) fn srow(
    t: &Arc<Theme>,
    title: &str,
    help: &str,
    keys: &'static str,
    control: AnyElement,
    last: bool,
) -> AnyElement {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(16.0))
        .py(px(12.0))
        .when(!last, |e| e.border_b_1().border_color(hsla(c.line)))
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(250.0))
                .flex_none()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(c.fg))
                                .child(title.to_owned()),
                        )
                        .when(!keys.is_empty(), |e| e.child(Kbd::new(t, keys))),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg2))
                        .child(help.to_owned()),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .justify_end()
                .flex_1()
                .min_w_0()
                .child(control),
        )
        .into_any_element()
}
