//! Agents (step 7.11): the global roster on the left, and the chosen agent's profile, model and
//! CLI, rules, permissions and work. Changes go to takod's `agent.create` and `agent.update`, the
//! calls `tako config` makes; the assignment reactor picks agents from the same rows.
//!
//! Keys (fixed on this screen): j/k or ↓/↑ pick an agent, n adds one, 1 to 5 pick a tab, e edits
//! (the rules on the Rules tab), r steps the role, c the colour, i the CLI, [ and ] change
//! live sessions at once, - and + the rank, d disables or enables, b puts a built-in agent back as
//! Tako ships it (asks first), and
//! on Permissions f/F move between the switches and space flips one.

pub(crate) mod model;
pub(crate) mod parts;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};
use tako_proto::setup::IdParams;

use self::model::{Detail, Field, Form, FormKind, Row, WorkRow};
use self::parts::{ctitle, section_card, seg_disabled, tab_seg};
use crate::app::TakoApp;
use crate::components::avatar::{self, Avatar};
use crate::components::badge::{Kbd, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Icon, path};
use crate::components::toggle::Toggle;
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::SetupCall;
use crate::keys::plain_key;
use crate::new_task::{chips, text_box};
use crate::shell::nav::Destination;
use crate::theme::{Theme, parse_color};

/// How many finished sessions Work lists.
const HISTORY: usize = 12;

/// What the Agents screen remembers between frames.
#[derive(Debug, Default)]
pub(crate) struct AgentsState {
    /// The chosen agent's id.
    pub(crate) selected: Option<String>,
    /// A new agent's code name: chosen once takod's list has it.
    pub(crate) select_code: Option<String>,
    /// The tab on show (index into [`model::TABS`]).
    pub(crate) tab: usize,
    /// The focused switch on Permissions: the flags, then the tools.
    pub(crate) perm: usize,
    /// The open form.
    pub(crate) form: Option<Form>,
    /// The window's app, for click handlers.
    weak: Option<gpui::WeakEntity<TakoApp>>,
}

pub(crate) type OnClick = Box<dyn Fn(&ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static>;

/// How many switches Permissions has.
const SWITCHES: usize = model::PERMS.len() + model::TOOLS.len();

impl TakoApp {
    /// Whether Agents is what shows.
    pub(crate) fn on_agents(&self) -> bool {
        self.shell.destination == Destination::Agents && !self.on_detail() && !self.on_watch()
    }

    fn roster_rows(&self) -> Vec<Row> {
        self.store
            .setup
            .as_deref()
            .map(|s| model::roster(s, self.store.work.as_deref()))
            .unwrap_or_default()
    }

    /// The chosen agent: the one picked here, a new one once it shows, else the first.
    pub(crate) fn agents_detail(&mut self) -> Option<Detail> {
        let setup = self.store.setup.as_deref()?;
        let rows = model::roster(setup, None);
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

    fn agents_open(&mut self, form: Form, cx: &mut Context<Self>) {
        self.agents_ui.form = Some(form);
        cx.notify();
    }

    fn agents_close(&mut self, cx: &mut Context<Self>) {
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
        self.agents_open(Form::new_agent(clis), cx);
    }

    /// `e`: the rules form on the Rules tab, else the profile form.
    fn agents_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.agents_detail() {
            let form = if self.agents_ui.tab == 2 {
                Form::rules(&d)
            } else {
                Form::edit(&d)
            };
            self.agents_open(form, cx);
        }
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
        let focus = self.agents_click(move |app, _| {
            if let Some(form) = app.agents_ui.form.as_mut() {
                form.focus_on(f);
            }
        });
        Some(
            div()
                .id(SharedString::from(format!("agent-form-{}", f.label())))
                .w_full()
                .when(f.mono(), |d| d.font(t.fonts.mono.clone()))
                .on_click(focus)
                .child(text_box(
                    t,
                    form.get(f),
                    f.placeholder(),
                    form.focused() == f,
                    f == Field::Rules,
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
        })
    }

    /// Sends one column's change for the chosen agent; a new agent has none yet.
    fn agents_set(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        if self
            .agents_ui
            .form
            .as_ref()
            .is_some_and(|f| f.kind == FormKind::New)
        {
            return;
        }
        if let Some(d) = self.agents_detail() {
            self.projects_send(model::update(&d.id, key, value), cx);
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
                        self.agents_ui.tab = 0;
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
            .is_some_and(|f| matches!(f.kind, FormKind::Rules { .. }));
        if k == "enter" && !m.shift {
            self.agents_submit(cx);
            return true;
        }
        if k == "escape" {
            self.agents_close(cx);
            return true;
        }
        if let Some(form) = self.agents_ui.form.as_mut()
            && !form.submitting
            && crate::keys::form_clipboard(form, ks, cx)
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
            "backspace" => form.backspace(),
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
        cx.notify();
        true
    }

    /// A key on Agents; true when it was used.
    pub(crate) fn agents_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        let rows = self.roster_rows();
        let detail = self.agents_detail();
        match key.as_str() {
            "j" | "down" | "k" | "up" => {
                let at = detail
                    .as_ref()
                    .and_then(|d| rows.iter().position(|r| r.id == d.id))
                    .unwrap_or(0);
                let to = if matches!(key.as_str(), "j" | "down") {
                    (at + 1).min(rows.len().saturating_sub(1))
                } else {
                    at.saturating_sub(1)
                };
                if let Some(r) = rows.get(to) {
                    self.agents_ui.selected = Some(r.id.clone());
                }
            }
            "n" => self.agents_new(cx),
            n @ ("1" | "2" | "3" | "4" | "5") => {
                self.agents_ui.tab = n.parse::<usize>().unwrap_or(1) - 1;
            }
            _ if detail.is_none() => return false,
            "e" => self.agents_edit(cx),
            "r" | "R" | "c" | "i" | "[" | "]" | "-" | "+" | "=" | "d" => {
                if let Some(d) = &detail {
                    self.agents_step(d, &key, cx);
                }
            }
            "b" => {
                if let Some(d) = &detail {
                    self.agents_put_back(d, cx);
                }
            }
            "f" | "F" if self.agents_ui.tab == 3 => {
                self.agents_ui.perm = if key == "f" {
                    (self.agents_ui.perm + 1) % SWITCHES
                } else {
                    (self.agents_ui.perm + SWITCHES - 1) % SWITCHES
                };
            }
            "space" | " " if self.agents_ui.tab == 3 => {
                if let Some(d) = &detail {
                    let perms = switch(d, self.agents_ui.perm);
                    self.projects_send(model::update(&d.id, "permissions_json", json!(perms)), cx);
                }
            }
            _ => return false,
        }
        cx.notify();
        true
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
                body: "Its name, role, title and rules go back to how Tako ships them. Its CLI, \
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
        let roles: Vec<&str> = model::ROLES.iter().map(|r| r.0).collect();
        let (col, value) = match key {
            "r" | "R" => ("role", json!(model::cycle(&roles, &d.role, key == "R"))),
            "c" => {
                let names: Vec<&str> = avatar::COLORS.iter().map(|c| c.0).collect();
                ("color", json!(model::cycle(&names, &d.color, false)))
            }
            "i" => {
                let Some(setup) = self.store.setup.as_deref() else {
                    return;
                };
                let ids: Vec<&str> = setup
                    .cli_adapters
                    .iter()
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
            "[" | "]" => {
                let n = if key == "[" {
                    (d.max_sessions - 1).max(1)
                } else {
                    (d.max_sessions + 1).min(20)
                };
                if n == d.max_sessions {
                    return;
                }
                ("max_concurrent_sessions", json!(n))
            }
            "-" | "+" | "=" => {
                let n = if key == "-" {
                    (d.rank - 1).max(0)
                } else {
                    (d.rank + 1).min(99)
                };
                if n == d.rank {
                    return;
                }
                ("rank", json!(n))
            }
            _ => (
                "status",
                json!(if d.status == "active" {
                    "inactive"
                } else {
                    "active"
                }),
            ),
        };
        self.projects_send(model::update(&d.id, col, value), cx);
    }

    /// The Agents screen.
    pub(crate) fn agents_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.agents_ui.weak = Some(cx.entity().downgrade());
        let t = Arc::clone(&self.theme);
        let rows = self.roster_rows();
        let detail = self.agents_detail();
        // A new agent shows the details view of a blank agent, its fields open.
        let blank = self
            .agents_ui
            .form
            .as_ref()
            .filter(|f| f.kind == FormKind::New)
            .map(Detail::blank);
        let nav = self.agents_nav(
            &t,
            &rows,
            blank.is_none().then_some(detail.as_ref()).flatten(),
        );
        let main = match (&self.store.setup, &blank, &detail) {
            (None, _, _) => StateView::loading(&t, "Reading agents…").into_any_element(),
            (Some(_), Some(b), _) => self.agents_main(&t, b),
            (Some(_), None, None) => StateView::empty(
                &t,
                "No agents yet",
                "Agents are the coding CLIs Tako runs, each with a role. Press n to add one.",
            )
            .action(
                Button::new(&t, "agents-empty-add", "New agent")
                    .kind(ButtonKind::Primary)
                    .shortcut("n")
                    .on_click(self.agents_click(|app, cx| app.agents_new(cx))),
            )
            .into_any_element(),
            (Some(_), None, Some(d)) => self.agents_main(&t, d),
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(hsla(t.c.content))
            .child(nav)
            .child(div().flex_1().min_w_0().h_full().child(main))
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
            .child(Kbd::new(t, "n"))
            .into_any_element()
    }

    fn agents_nav(&self, t: &Arc<Theme>, rows: &[Row], detail: Option<&Detail>) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, r) in rows.iter().enumerate() {
            let on = detail.is_some_and(|d| d.id == r.id);
            let off = r.status != "active";
            let id = r.id.clone();
            let pick = self.agents_click(move |app, cx| {
                if app.agents_ui.form.as_ref().is_some_and(|f| f.submitting) {
                    return;
                }
                app.agents_ui.form = None;
                app.agents_ui.selected = Some(id.clone());
                cx.notify();
            });
            let right = if off {
                Some(pill(t, "Off", c.orange))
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
                                    .text_size(px(t.sizes.small))
                                    .text_color(hsla(c.fg2))
                                    .truncate()
                                    .child(r.sub.clone()),
                            ),
                    )
                    .children(right),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(260.0))
            .h_full()
            .bg(hsla(c.win))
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
                    .child(list)
                    .child(self.agents_new_row(t)),
            )
            .into_any_element()
    }

    fn agents_main(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let form = self.agents_ui.form.as_ref();
        let new = form.is_some_and(|f| f.kind == FormKind::New);
        // An open form shows the tab of the focused field.
        let tab_now = form.map_or(self.agents_ui.tab, |f| field_tab(f.focused()));
        let off = d.status != "active";
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(18.0))
            .child(
                div().flex_none().when(off, |e| e.opacity(0.55)).child(
                    Avatar::new(&d.character, model::outfit(&d.role), &d.color)
                        .size(84.0)
                        .ring(true),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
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
                            .child(mono_pill(t, &d.cli))
                            .child(if d.builtin {
                                pill(t, "Built-in", c.blue)
                            } else {
                                pill(t, "Global", c.fg2)
                            })
                            .when(off, |e| e.child(pill(t, "Disabled", c.orange))),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(c.fg2))
                            .child(format!(
                                "{} · dressed for the role: {}",
                                if d.title.is_empty() {
                                    model::role_label(&d.role)
                                } else {
                                    d.title.as_str()
                                },
                                model::role_look(&d.role)
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font(t.fonts.mono.clone())
                            .text_color(hsla(c.fg3))
                            .child(format!("@{} · rank {}", d.code_name, d.rank)),
                    ),
            )
            .child(match form {
                Some(f) => div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        Button::new(t, "agents-form-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(self.agents_click(|app, cx| app.agents_close(cx))),
                    )
                    .child(
                        Button::new(
                            t,
                            "agents-form-save",
                            if f.submitting {
                                "Saving…"
                            } else if new {
                                "Create agent"
                            } else {
                                "Save"
                            },
                        )
                        .kind(ButtonKind::Primary)
                        .disabled(f.submitting)
                        .shortcut("⏎")
                        .on_click(self.agents_click(|app, cx| app.agents_submit(cx))),
                    ),
                None => div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        Button::new(t, "agent-edit", "Edit")
                            .kind(ButtonKind::Secondary)
                            .shortcut("e")
                            .on_click(self.agents_click(|app, cx| app.agents_edit(cx))),
                    )
                    .when(d.builtin, |e| {
                        let d = d.clone();
                        e.child(
                            Button::new(t, "agent-reset", "Reset")
                                .kind(ButtonKind::Secondary)
                                .shortcut("b")
                                .on_click(
                                    self.agents_click(move |app, cx| app.agents_put_back(&d, cx)),
                                ),
                        )
                    })
                    .child(
                        Button::new(t, "agent-disable", if off { "Enable" } else { "Disable" })
                            .kind(ButtonKind::Secondary)
                            .shortcut("d")
                            .on_click(self.agents_set_click(
                                "status",
                                json!(if off { "active" } else { "inactive" }),
                            )),
                    ),
            });
        let error = form.and_then(|f| f.error.as_ref()).map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .child(format!("{}: {}", e.field.label(), e.message))
        });
        let weak = self.agents_ui.weak.clone();
        let tabs = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(tab_seg(
                t,
                "agent-tabs",
                &model::TABS,
                tab_now,
                move |i, _, cx| {
                    if let Some(this) = &weak {
                        let _gone = this.update(cx, |app, cx| {
                            app.agents_ui.tab = i;
                            // With a form open, the tab shows the focused field: focus one here.
                            if let Some(form) = app.agents_ui.form.as_mut()
                                && let Some(f) =
                                    form.fields.iter().map(|f| f.0).find(|f| field_tab(*f) == i)
                            {
                                form.focus_on(f);
                            }
                            cx.notify();
                        });
                    }
                },
            ));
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
                .child(Kbd::new(t, "d"))
        });
        let body = match tab_now {
            3 | 4 if new => after_saved(t),
            1 => self.agents_model_tab(t, d),
            2 => self.agents_rules_tab(t, d),
            3 => self.agents_perms_tab(t, d),
            4 => self.agents_work_tab(t, d),
            _ => self.agents_profile_tab(t, d),
        };
        div()
            .id("agent-detail")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.0))
                    .max_w(px(940.0))
                    .px(px(28.0))
                    .pt(px(22.0))
                    .pb(px(30.0))
                    .child(header)
                    .children(error)
                    .children(banner)
                    .child(tabs)
                    .child(body)
                    .child(
                        div()
                            .pt(px(12.0))
                            .border_t_1()
                            .border_color(hsla(c.line))
                            .text_size(px(11.5))
                            .font(t.fonts.mono.clone())
                            .text_color(hsla(c.fg3))
                            .child(format!(
                                "agents.{} · role = {} · color = {} · cli = {}",
                                d.code_name, d.role, d.color, d.cli
                            )),
                    ),
            )
            .into_any_element()
    }

    fn agents_profile_tab(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let new = self
            .agents_ui
            .form
            .as_ref()
            .is_some_and(|f| f.kind == FormKind::New);
        let field = |label: &'static str, value: &str, ix: &'static str, f: Field| {
            div()
                .flex()
                .flex_col()
                .flex_1()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.fg2))
                        .child(label),
                )
                .child(match self.agents_input(t, f) {
                    Some(input) => input,
                    None => div()
                        .id(ix)
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(t.radii.input))
                        .bg(hsla(c.raised2))
                        .border_1()
                        .border_color(hsla(c.line))
                        .text_color(hsla(if value.is_empty() { c.fg3 } else { c.fg }))
                        .cursor_pointer()
                        .on_click(self.agents_click(|app, cx| app.agents_edit(cx)))
                        .child(if value.is_empty() {
                            "None · press e".to_owned()
                        } else {
                            value.to_owned()
                        })
                        .into_any_element(),
                })
        };
        let mut roles = div().flex().flex_row().flex_wrap().gap(px(6.0));
        for (i, (code, label)) in model::ROLES.iter().enumerate() {
            let on = d.role == *code;
            roles = roles.child(
                div()
                    .id(("role-tile", i))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.0))
                    .w(px(104.0))
                    .px(px(6.0))
                    .pt(px(10.0))
                    .pb(px(8.0))
                    .rounded(px(10.0))
                    .when(on, |e| {
                        e.bg(hsla(c.accent_soft))
                            .border_1()
                            .border_color(hsla(c.accent_ring))
                    })
                    .when(!on, |e| e.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(if self.form_has(Field::Role) {
                        self.agents_form_pick(Field::Role, (*code).to_owned())
                    } else {
                        self.agents_set_click("role", json!(code))
                    })
                    .child(
                        Avatar::new(&d.character, model::outfit(code), &d.color)
                            .size(56.0)
                            .ring(true),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(c.fg))
                            .child(*label),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg2))
                            .text_center()
                            .child(model::role_look(code)),
                    ),
            );
        }
        let mut swatches = div().flex().flex_row().gap(px(10.0));
        for (i, (name, hex)) in avatar::COLORS.iter().enumerate() {
            let on = d.color == *name || d.color.eq_ignore_ascii_case(hex);
            let fill = parse_color(hex).map_or(hsla(c.accent), hsla);
            swatches = swatches.child(
                div()
                    .id(("swatch", i))
                    .size(px(26.0))
                    .rounded_full()
                    .p(px(3.0))
                    .border_2()
                    .border_color(if on { fill } else { gpui::transparent_black() })
                    .cursor_pointer()
                    .on_click(self.agents_set_click("color", json!(name)))
                    .child(div().size_full().rounded_full().bg(fill)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(14.0))
                    .child(field("Name", &d.name, "agent-name", Field::Name))
                    .when(new, |e| {
                        e.child(field("Code name", "", "agent-code", Field::CodeName))
                    })
                    .when(!new, |e| {
                        e.child(field("Title", &d.title, "agent-title", Field::Title))
                    }),
            )
            .child(ctitle(
                t,
                path::FLAG,
                "Role",
                "the same character dresses for each role",
                "r",
            ))
            .child(roles)
            .when(!new, |e| {
                e.child(ctitle(
                    t,
                    path::GOAL,
                    "Colour",
                    "the ring and outfit accents",
                    "c",
                ))
                .child(swatches)
            })
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(
                        "Character artwork is a placeholder until the final set lands. A photo \
                         upload comes with it.",
                    ),
            )
            .into_any_element()
    }

    fn agents_model_tab(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let clis = self
            .store
            .setup
            .as_deref()
            .map(|s| s.cli_adapters.clone())
            .unwrap_or_default();
        let from_form = self.form_has(Field::Cli);
        let cli_chips = chips(
            t,
            clis.iter().map(|a| {
                let id = a.get("id").and_then(Value::as_str).unwrap_or("").to_owned();
                let code = a
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if from_form {
                    return (
                        SharedString::from(code.clone()),
                        d.cli == code,
                        false,
                        self.agents_form_pick(Field::Cli, code),
                    );
                }
                let on = id == d.cli_id;
                (
                    SharedString::from(code),
                    on,
                    false,
                    self.agents_set_click("cli_adapter_id", json!(id)),
                )
            }),
        );
        let sessions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(stepper(
                t,
                "−",
                "sess-less",
                self.agents_set_click(
                    "max_concurrent_sessions",
                    json!((d.max_sessions - 1).max(1)),
                ),
            ))
            .child(
                div()
                    .min_w(px(22.0))
                    .flex()
                    .justify_center()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(c.fg))
                    .child(d.max_sessions.to_string()),
            )
            .child(stepper(
                t,
                "+",
                "sess-more",
                self.agents_set_click(
                    "max_concurrent_sessions",
                    json!((d.max_sessions + 1).min(20)),
                ),
            ));
        let mono_value = |v: &str, empty: &'static str| {
            div()
                .font(t.fonts.mono.clone())
                .text_color(hsla(if v.is_empty() { c.fg3 } else { c.fg }))
                .child(if v.is_empty() {
                    empty.to_owned()
                } else {
                    v.to_owned()
                })
                .into_any_element()
        };
        let card = setcard(t)
            .child(srow(
                t,
                "CLI",
                "Which coding agent Tako launches for this agent",
                "i",
                cli_chips,
                false,
            ))
            .child(srow(
                t,
                "Model",
                "Any name the CLI accepts; e to change it",
                "e",
                self.agents_input(t, Field::Model)
                    .map(|i| div().w(px(320.0)).child(i).into_any_element())
                    .unwrap_or_else(|| mono_value(&d.model, "CLI default")),
                false,
            ))
            .child(srow(
                t,
                "Reasoning effort",
                "Higher thinks longer and costs more · not saved yet",
                "",
                seg_disabled(t, &model::EFFORTS, 1),
                false,
            ))
            .child(srow(
                t,
                "Permission mode",
                "What the CLI may do before Tako asks you · not saved yet",
                "",
                seg_disabled(t, &model::PERM_MODES, 0),
                false,
            ))
            .child(srow(
                t,
                "Live sessions at once",
                "Across all projects",
                "[ ]",
                sessions.into_any_element(),
                false,
            ))
            .child(srow(
                t,
                "Extra arguments",
                "Added to the launch command",
                "e",
                self.agents_input(t, Field::Args)
                    .map(|i| div().w(px(320.0)).child(i).into_any_element())
                    .unwrap_or_else(|| mono_value(&d.extra_args, "none")),
                true,
            ));
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(card)
            .child(ctitle(
                t,
                path::SESSIONS,
                "Launch command",
                "what Tako runs in the worktree",
                "",
            ))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(9.0))
                    .bg(hsla(c.term))
                    .font(t.fonts.mono.clone())
                    .text_size(px(t.sizes.mono))
                    .child(div().text_color(hsla(c.accent_fg)).child("$ "))
                    .child(div().text_color(hsla(c.fg)).child(d.launch_line())),
            )
            .into_any_element()
    }

    fn agents_rules_tab(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let rules = self.agents_input(t, Field::Rules);
        let rules_view = div()
            .id("agent-rules")
            .min_h(px(150.0))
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
            .on_click(self.agents_click(|app, cx| app.agents_edit(cx)))
            .when(d.instructions.is_empty(), |e| {
                e.text_color(hsla(c.fg3))
                    .child("No rules yet. Press e to write what this agent should always do.")
            })
            .when(!d.instructions.is_empty(), |e| {
                e.text_color(hsla(c.fg)).children(
                    d.instructions
                        .lines()
                        .map(|l| div().min_h(px(20.0)).child(l.to_owned())),
                )
            });
        let caps = if let Some(input) = self.agents_input(t, Field::Capabilities) {
            input
        } else if d.capabilities.is_empty() {
            div()
                .text_color(hsla(c.fg3))
                .child("None yet · press e to add some")
                .into_any_element()
        } else {
            let mut row = div().flex().flex_row().flex_wrap().gap(px(6.0));
            for cap in &d.capabilities {
                row = row.child(mono_pill(t, cap));
            }
            row.into_any_element()
        };
        let reports = d
            .reports_to
            .clone()
            .unwrap_or_else(|| "nobody (top of the roster)".into());
        let rank = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().flex_1().min_w_0().text_color(hsla(c.fg2)).child(format!(
                "At launch Tako sends these rules with the task. Reports to {reports}. Rank {} \
                 (lower is more senior).",
                d.rank
            )))
            .child(stepper(t, "−", "rank-less", self.agents_set_click("rank", json!((d.rank - 1).max(0)))))
            .child(stepper(t, "+", "rank-more", self.agents_set_click("rank", json!((d.rank + 1).min(99)))))
            .child(Kbd::new(t, "- +"));
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(ctitle(
                t,
                path::DOC,
                format!("Rules for {}", d.name),
                "Markdown · sent at launch",
                "e",
            ))
            .child(match rules {
                Some(input) => input,
                None => rules_view.into_any_element(),
            })
            .child(ctitle(
                t,
                path::LIST,
                "Capabilities",
                "the planner matches work against these",
                "e",
            ))
            .child(caps)
            .child(section_card(t).child(rank))
            .into_any_element()
    }

    fn agents_perms_tab(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let mut card = setcard(t);
        for (i, (k, label, help)) in model::PERMS.iter().enumerate() {
            let on = d.flag(k);
            let cursor = self.agents_ui.perm == i;
            let id = d.id.clone();
            let perms = model::toggle_flag(&d.permissions, k);
            let this = self.agents_ui.weak.clone();
            let control = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font(t.fonts.mono.clone())
                        .text_color(hsla(c.fg3))
                        .child(*k),
                )
                .child(Toggle::new(t, ("perm", i), on).on_toggle(move |_, _, cx| {
                    if let Some(this) = &this {
                        let _gone = this.update(cx, |app, cx| {
                            app.projects_send(
                                model::update(&id, "permissions_json", json!(perms)),
                                cx,
                            );
                        });
                    }
                }));
            card = card.child(
                div()
                    .mx(px(-8.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .when(cursor, |e| e.bg(hsla(c.sel)))
                    .child(srow(t, label, help, "", control.into_any_element(), false)),
            );
        }
        let base = model::PERMS.len();
        let tools = chips_tools(self, t, d, self.agents_ui.perm.checked_sub(base));
        card = card.child(srow(
            t,
            "Allowed tools",
            "Struck-out tools are blocked for this agent",
            "",
            tools,
            true,
        ));
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(card)
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child("f and F move between the switches; space flips the one marked."),
            )
            .into_any_element()
    }

    fn agents_work_tab(&self, t: &Arc<Theme>, d: &Detail) -> AnyElement {
        let c = &t.c;
        let (live, done) = self
            .store
            .work
            .as_deref()
            .map(|w| model::work(w, &d.id, HISTORY))
            .unwrap_or_default();
        let list = |rows: &[WorkRow], empty: &'static str| {
            if rows.is_empty() {
                return div()
                    .px(px(4.0))
                    .text_color(hsla(c.fg3))
                    .child(empty)
                    .into_any_element();
            }
            let mut out = div()
                .flex()
                .flex_col()
                .rounded(px(t.radii.window))
                .bg(hsla(c.raised))
                .border_1()
                .border_color(hsla(c.line))
                .px(px(14.0));
            let n = rows.len();
            for (i, w) in rows.iter().enumerate() {
                let dot = match w.status.as_str() {
                    "running" | "starting" => c.green,
                    "idle" | "waiting" => c.blue,
                    "failed" => c.red,
                    "stopped" => c.orange,
                    _ => c.fg3,
                };
                out = out.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .py(px(9.0))
                        .when(i + 1 < n, |e| e.border_b_1().border_color(hsla(c.line)))
                        .child(div().size(px(7.0)).rounded_full().bg(hsla(dot)))
                        .child(
                            div()
                                .w(px(190.0))
                                .flex_none()
                                .font(t.fonts.mono.clone())
                                .text_size(px(12.0))
                                .text_color(hsla(c.fg))
                                .truncate()
                                .child(w.handle.clone()),
                        )
                        .child(
                            div()
                                .w(px(70.0))
                                .flex_none()
                                .font(t.fonts.mono.clone())
                                .text_size(px(12.0))
                                .text_color(hsla(c.fg2))
                                .child(if w.task.is_empty() {
                                    "—".to_owned()
                                } else {
                                    w.task.clone()
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(hsla(c.fg2))
                                .truncate()
                                .child(w.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(c.fg3))
                                .child(status_label(&w.status)),
                        ),
                );
            }
            out.into_any_element()
        };
        let plural = if d.max_sessions == 1 { "" } else { "s" };
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(ctitle(
                t,
                path::SESSIONS,
                "Working now",
                "live sessions",
                "",
            ))
            .child(
                div()
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child(format!(
                        "{} of {} session{plural} at once",
                        live.len(),
                        d.max_sessions
                    )),
            )
            .child(list(
                &live,
                "Nothing right now. Tako assigns work as tasks are planned.",
            ))
            .child(ctitle(
                t,
                path::HISTORY,
                "History",
                "finished sessions, newest first",
                "",
            ))
            .child(list(&done, "No finished sessions yet."))
            .into_any_element()
    }
}

/// The tab a form field sits on.
fn field_tab(f: Field) -> usize {
    match f {
        Field::Name | Field::CodeName | Field::Title | Field::Role => 0,
        Field::Cli | Field::Model | Field::Args => 1,
        Field::Capabilities | Field::Rules => 2,
    }
}

/// What sessions, tasks and permissions show before the agent is saved.
fn after_saved(t: &Arc<Theme>) -> AnyElement {
    div()
        .text_size(px(t.sizes.small))
        .text_color(hsla(t.c.fg3))
        .child("Available after the agent is saved.")
        .into_any_element()
}

/// The permissions after flipping switch `at` (flags, then tools).
fn switch(d: &Detail, at: usize) -> serde_json::Map<String, Value> {
    match model::PERMS.get(at) {
        Some((k, _, _)) => model::toggle_flag(&d.permissions, k),
        None => {
            let tool = model::TOOLS[(at - model::PERMS.len()).min(model::TOOLS.len() - 1)];
            model::toggle_tool(&d.permissions, tool)
        }
    }
}

/// The tool chips; `cursor` is the marked one.
fn chips_tools(app: &TakoApp, t: &Arc<Theme>, d: &Detail, cursor: Option<usize>) -> AnyElement {
    let c = &t.c;
    let mut row = div().flex().flex_row().gap(px(6.0));
    for (i, tool) in model::TOOLS.iter().enumerate() {
        let on = d.tool(tool);
        let perms = model::toggle_tool(&d.permissions, tool);
        let marked = cursor == Some(i);
        row = row.child(
            div()
                .id(("tool", i))
                .px(px(9.0))
                .py(px(3.0))
                .rounded(px(t.radii.chip))
                .border_1()
                .border_color(hsla(if marked {
                    c.accent_ring
                } else if on {
                    c.line2
                } else {
                    c.line
                }))
                .bg(hsla(if on { c.raised2 } else { c.content }))
                .font(t.fonts.mono.clone())
                .text_size(px(12.0))
                .text_color(hsla(if on { c.fg } else { c.fg3 }))
                .when(!on, |e| e.line_through())
                .cursor_pointer()
                .on_click(app.agents_set_click("permissions_json", json!(perms)))
                .child(*tool),
        );
    }
    row.into_any_element()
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
    div()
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
