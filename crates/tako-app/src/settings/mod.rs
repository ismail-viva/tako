//! The Settings screen (⌘,): General, Automation, Work modes and Prompt templates.
//!
//! Every change is one takod call (`setting.set`, `work_mode.*`, `template.*`); takod reads
//! settings when it uses them, so a change applies at once. The list refreshes from takod's
//! `setting` events like the Projects and Agents screens.

pub(crate) mod model;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};
use tako_proto::setup::Preview;

use self::model::{Form, FormKind, Key, Kind, Mode, SECTIONS, Scope, Template};
use crate::agents::{OnClick, mono_pill, pill, setcard, srow, stepper};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::segmented::Segmented;
use crate::components::sheet::Sheet;
use crate::components::toggle::Toggle;
use crate::connection::Request;
use crate::keys::plain_key;
use crate::new_task::{chips, text_box};
use crate::projects::section_title;
use crate::shell::actions::key;
use crate::shell::nav::Destination;
use crate::theme::Theme;

/// What the Settings screen remembers between frames.
#[derive(Debug, Default)]
pub(crate) struct SettingsState {
    /// The section on show (index into [`SECTIONS`]).
    pub(crate) section: usize,
    /// The focused row of a settings section.
    pub(crate) row: usize,
    /// Automation writes to the current project instead of globally.
    pub(crate) for_project: bool,
    /// The chosen work mode's id.
    pub(crate) mode: Option<String>,
    /// The chosen template's id.
    pub(crate) template: Option<String>,
    /// The open form.
    pub(crate) form: Option<Form>,
    /// The body last sent for a preview.
    asked: Option<String>,
    /// takod's preview of [`Self::asked`].
    preview: Option<(String, Result<Preview, String>)>,
    /// The window's app, for click handlers.
    weak: Option<gpui::WeakEntity<TakoApp>>,
}

impl TakoApp {
    /// Whether Settings is what shows.
    pub(crate) fn on_settings(&self) -> bool {
        self.shell.destination == Destination::Settings && !self.on_detail() && !self.on_watch()
    }

    /// Where Automation writes.
    fn settings_scope(&self) -> Scope {
        match self.current_project() {
            Some(p) if self.settings_ui.for_project => Scope::Project(p.id.clone()),
            _ => Scope::Global,
        }
    }

    fn settings_modes(&self) -> Vec<Mode> {
        self.store
            .setup
            .as_deref()
            .map(model::modes)
            .unwrap_or_default()
    }

    fn settings_templates(&self) -> Vec<Template> {
        self.store
            .setup
            .as_deref()
            .map(model::templates)
            .unwrap_or_default()
    }

    fn chosen_mode(&self) -> Option<Mode> {
        let all = self.settings_modes();
        let id = self.settings_ui.mode.as_deref();
        all.iter()
            .find(|m| Some(m.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    fn chosen_template(&self) -> Option<Template> {
        let all = self.settings_templates();
        let id = self.settings_ui.template.as_deref();
        all.iter()
            .find(|t| Some(t.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    /// The theme names Settings offers.
    fn theme_names(&self) -> Vec<String> {
        self.themes.all().iter().map(|t| t.name.clone()).collect()
    }

    /// Sends `setting.set` for `key` at its scope.
    fn settings_write(&mut self, key: &Key, value: Value, cx: &mut Context<Self>) {
        let scope = if key.key.starts_with("automation.") {
            self.settings_scope()
        } else {
            Scope::Global
        };
        self.projects_send(model::set(key.key, &scope, value), cx);
    }

    /// The value of `key` as shown, with its source note.
    fn settings_value(&self, key: &Key) -> (Value, &'static str) {
        let scope = if key.key.starts_with("automation.") {
            self.settings_scope()
        } else {
            Scope::Global
        };
        match self.store.setup.as_deref() {
            Some(s) => {
                let (v, src) = model::resolve(s, key, &scope);
                // Only Automation has scopes, so only it says where a value comes from.
                let note = if key.key.starts_with("automation.") {
                    src.note(&scope)
                } else {
                    ""
                };
                (v, note)
            }
            None => (serde_json::from_str(key.default).unwrap_or(Value::Null), ""),
        }
    }

    /// Space on a row: flips a switch, moves a theme on, adds one to a number.
    fn settings_poke(&mut self, key: &Key, back: bool, cx: &mut Context<Self>) {
        let (now, _) = self.settings_value(key);
        let to = match key.kind {
            Kind::Bool => Some(json!(!now.as_bool().unwrap_or(false))),
            Kind::Int { .. } => model::step(&now, key.kind, if back { -1 } else { 1 }),
            Kind::Theme => {
                let names = self.theme_names();
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                Some(json!(model::cycle(
                    &refs,
                    now.as_str().unwrap_or_default(),
                    back
                )))
            }
        };
        if let Some(v) = to {
            self.settings_write(key, v, cx);
        }
    }

    fn settings_open(&mut self, form: Form, cx: &mut Context<Self>) {
        self.settings_ui.form = Some(form);
        cx.notify();
    }

    fn settings_close(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.form = None;
        cx.notify();
    }

    fn settings_new(&mut self, cx: &mut Context<Self>) {
        match self.settings_ui.section {
            2 => self.settings_open(Form::new_mode(None), cx),
            3 => {
                let kind = self
                    .chosen_template()
                    .map_or_else(|| "launch".to_owned(), |t| t.kind);
                self.settings_open(Form::new_template(&kind, None), cx);
            }
            _ => {}
        }
    }

    fn settings_edit(&mut self, cx: &mut Context<Self>) {
        match self.settings_ui.section {
            2 => {
                if let Some(m) = self.chosen_mode() {
                    self.settings_open(Form::edit_mode(&m), cx);
                }
            }
            3 => {
                if let Some(t) = self.chosen_template() {
                    self.settings_open(Form::edit_template(&t), cx);
                }
            }
            _ => {}
        }
    }

    fn settings_duplicate(&mut self, cx: &mut Context<Self>) {
        match self.settings_ui.section {
            2 => {
                if let Some(m) = self.chosen_mode() {
                    self.settings_open(Form::new_mode(Some(&m)), cx);
                }
            }
            3 => {
                if let Some(t) = self.chosen_template() {
                    self.projects_send(model::duplicate_template(&t), cx);
                }
            }
            _ => {}
        }
    }

    fn settings_reset(&mut self, cx: &mut Context<Self>) {
        let call = match self.settings_ui.section {
            2 => self.chosen_mode().and_then(|m| model::reset_mode(&m)),
            3 => self
                .chosen_template()
                .and_then(|t| model::reset_template(&t)),
            _ => None,
        };
        match call {
            Some(call) => {
                self.projects_send(call, cx);
            }
            None => self.toast("Only built-ins can be reset".into(), cx),
        }
    }

    fn settings_activate(&mut self, cx: &mut Context<Self>) {
        if let Some(t) = self.chosen_template() {
            let call = model::set(
                &format!("template.{}", t.kind),
                &Scope::Global,
                json!(t.name),
            );
            self.projects_send(call, cx);
        }
    }

    /// Validates the open form and sends it.
    pub(crate) fn settings_submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.settings_ui.form.as_ref() else {
            return;
        };
        if form.submitting {
            return;
        }
        match form.validate() {
            Err(e) => {
                if let Some(form) = self.settings_ui.form.as_mut() {
                    form.focus_on(e.field);
                    form.error = Some(e);
                }
            }
            Ok(call) => {
                if self.projects_send(call, cx)
                    && let Some(form) = self.settings_ui.form.as_mut()
                {
                    form.submitting = true;
                    form.error = None;
                }
            }
        }
        cx.notify();
    }

    /// takod's answer while a Settings form waits; false when none waits.
    pub(crate) fn settings_done(
        &mut self,
        result: &Result<String, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(form) = self.settings_ui.form.as_mut().filter(|f| f.submitting) else {
            return false;
        };
        form.submitting = false;
        match result {
            Ok(text) => {
                self.settings_ui.form = None;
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

    /// takod's preview of a body; kept when it's still the body on show.
    pub(crate) fn settings_preview(
        &mut self,
        body: String,
        result: Result<Preview, String>,
        cx: &mut Context<Self>,
    ) {
        if self.settings_ui.asked.as_deref() == Some(body.as_str()) {
            self.settings_ui.preview = Some((body, result));
            cx.notify();
        }
    }

    /// The body the preview shows: the open template form's, else the chosen template's.
    fn preview_body(&self) -> Option<String> {
        if let Some(form) = &self.settings_ui.form {
            return form.body().map(str::to_owned);
        }
        (self.settings_ui.section == 3)
            .then(|| self.chosen_template().map(|t| t.body))
            .flatten()
    }

    /// Asks takod for a preview when the body on show changed.
    fn settings_ask_preview(&mut self) {
        let Some(body) = self.preview_body() else {
            return;
        };
        if self.settings_ui.asked.as_deref() == Some(body.as_str()) {
            return;
        }
        let sent = self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::Preview(body.clone())));
        if sent {
            self.settings_ui.asked = Some(body);
        }
    }

    /// A keystroke while a form is open; nearly all are used.
    pub(crate) fn settings_form_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let k = ks.key.as_str();
        let multi = self
            .settings_ui
            .form
            .as_ref()
            .is_some_and(|f| f.focused().multiline());
        if k == "enter" && !(m.shift && multi) {
            self.settings_submit(cx);
            return true;
        }
        if k == "escape" {
            self.settings_close(cx);
            return true;
        }
        if m.platform || m.control || m.alt {
            return matches!(k, "q" | "w");
        }
        let Some(form) = self.settings_ui.form.as_mut() else {
            return false;
        };
        if form.submitting {
            return true;
        }
        let typed = ks
            .key_char
            .as_deref()
            .filter(|c| !c.is_empty() && !c.chars().any(char::is_control));
        match k {
            "tab" => form.tab(m.shift),
            "backspace" => form.backspace(),
            "left" => form.step(true),
            "right" => form.step(false),
            "space" if form.focused().choice() => form.step(false),
            "space" => form.type_text(" "),
            "enter" => form.type_text("\n"),
            _ => {
                if let Some(c) = typed {
                    form.type_text(c);
                }
            }
        }
        self.settings_ask_preview();
        cx.notify();
        true
    }

    /// A key on Settings; true when it was used.
    pub(crate) fn settings_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(key) = plain_key(ks) else {
            return false;
        };
        let section = self.settings_ui.section;
        match key.as_str() {
            n @ ("1" | "2" | "3" | "4") => {
                self.settings_ui.section = n.parse::<usize>().unwrap_or(1) - 1;
                self.settings_ui.row = 0;
            }
            "j" | "down" | "k" | "up" => {
                let down = matches!(key.as_str(), "j" | "down");
                self.settings_move(down);
            }
            _ if section < 2 => {
                let keys = model::keys(section);
                let Some(k) = keys.get(self.settings_ui.row.min(keys.len().saturating_sub(1)))
                else {
                    return false;
                };
                match key.as_str() {
                    "space" | " " | "enter" => self.settings_poke(k, false, cx),
                    "-" | "left" | "h" => self.settings_poke(k, true, cx),
                    "+" | "=" | "right" | "l" => self.settings_poke(k, false, cx),
                    "g" if section == 1 => {
                        self.settings_ui.for_project = !self.settings_ui.for_project;
                    }
                    _ => return false,
                }
            }
            "n" => self.settings_new(cx),
            "e" | "enter" => self.settings_edit(cx),
            "d" => self.settings_duplicate(cx),
            "R" => self.settings_reset(cx),
            "a" if section == 3 => self.settings_activate(cx),
            _ => return false,
        }
        self.settings_ask_preview();
        cx.notify();
        true
    }

    fn settings_move(&mut self, down: bool) {
        let step = |at: usize, n: usize| {
            if down {
                (at + 1).min(n.saturating_sub(1))
            } else {
                at.saturating_sub(1)
            }
        };
        match self.settings_ui.section {
            2 => {
                let all = self.settings_modes();
                let at = self
                    .chosen_mode()
                    .and_then(|m| all.iter().position(|x| x.id == m.id))
                    .unwrap_or(0);
                self.settings_ui.mode = all.get(step(at, all.len())).map(|m| m.id.clone());
            }
            3 => {
                let all = self.settings_templates();
                let at = self
                    .chosen_template()
                    .and_then(|t| all.iter().position(|x| x.id == t.id))
                    .unwrap_or(0);
                self.settings_ui.template = all.get(step(at, all.len())).map(|t| t.id.clone());
            }
            s => self.settings_ui.row = step(self.settings_ui.row, model::keys(s).len()),
        }
    }

    fn settings_click(&self, f: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> OnClick {
        let this = self.settings_ui.weak.clone();
        Box::new(move |_, _, cx| {
            let Some(this) = &this else {
                return;
            };
            let _gone = this.update(cx, |app, cx| {
                f(app, cx);
                app.settings_ask_preview();
                cx.notify();
            });
        })
    }

    /// The Settings screen.
    pub(crate) fn settings_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.settings_ui.weak = Some(cx.entity().downgrade());
        self.settings_ask_preview();
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let at = self.settings_ui.section.min(SECTIONS.len() - 1);
        let section = SECTIONS[at];
        let body = match (self.store.setup.as_deref(), at) {
            (None, _) => StateView::loading(&t, "Reading settings…").into_any_element(),
            (Some(_), 0 | 1) => self.settings_keys_view(&t, at),
            (Some(_), 2) => self.settings_modes_view(&t),
            (Some(_), _) => self.settings_templates_view(&t),
        };
        let scope = (at == 1).then(|| self.settings_scope_view(&t));
        let header = div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(section.name),
                    )
                    .child(
                        div()
                            .text_color(hsla(c.fg2))
                            .max_w(px(620.0))
                            .child(section.desc),
                    ),
            )
            .children(scope);
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .bg(hsla(c.content))
            .child(self.settings_nav(&t, at))
            .child(
                div()
                    .id("settings-main")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(14.0))
                            .max_w(px(860.0))
                            .px(px(28.0))
                            .py(px(22.0))
                            .child(header)
                            .child(body),
                    ),
            )
            .children(self.settings_form_view(&t))
            .into_any_element()
    }

    fn settings_nav(&self, t: &Arc<Theme>, at: usize) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, s) in SECTIONS.iter().enumerate() {
            let on = i == at;
            let pick = self.settings_click(move |app, _| {
                app.settings_ui.section = i;
                app.settings_ui.row = 0;
            });
            list = list.child(
                div()
                    .id(("settings-section", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(t.radii.control))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div()
                            .flex_1()
                            .font_weight(if on {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                            .child(s.name),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg3))
                            .child((i + 1).to_string()),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(220.0))
            .h_full()
            .bg(hsla(c.win))
            .border_r_1()
            .border_color(hsla(c.line))
            .px(px(10.0))
            .py(px(16.0))
            .gap(px(10.0))
            .child(
                div()
                    .px(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child("Settings"),
            )
            .child(list)
            .child(div().flex_1())
            .child(
                div()
                    .px(px(10.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg3))
                    .child("Changes apply at once."),
            )
            .into_any_element()
    }

    fn settings_scope_view(&self, t: &Arc<Theme>) -> AnyElement {
        let project = self
            .current_project()
            .map_or_else(|| "Project".to_owned(), |p| p.name.clone());
        let weak = self.settings_ui.weak.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(Kbd::new(t, "g"))
            .child(
                Segmented::new(
                    t,
                    "settings-scope",
                    ["Global".to_owned(), project],
                    usize::from(self.settings_ui.for_project),
                )
                .on_select(move |i, _, cx| {
                    if let Some(this) = &weak {
                        let _gone = this.update(cx, |app, cx| {
                            app.settings_ui.for_project = i == 1;
                            cx.notify();
                        });
                    }
                }),
            )
            .into_any_element()
    }

    /// General or Automation: titled cards of setting rows.
    fn settings_keys_view(&self, t: &Arc<Theme>, at: usize) -> AnyElement {
        let groups: Vec<(&'static str, &'static str, &[Key])> = if at == 0 {
            vec![
                ("Appearance", "", &model::APPEARANCE),
                ("App", "", &model::APP),
            ]
        } else {
            vec![
                ("Policy", "space flips", &model::POLICY),
                ("Limits", "− + change", &model::LIMITS),
            ]
        };
        let mut out = div().flex().flex_col().gap(px(10.0));
        let mut index = 0;
        for (title, note, keys) in groups {
            let mut card = setcard(t);
            for (i, k) in keys.iter().enumerate() {
                let focused = index == self.settings_ui.row;
                card = card.child(self.settings_row(t, k, index, focused, i + 1 == keys.len()));
                index += 1;
            }
            out = out.child(section_title(t, title, note, "")).child(card);
        }
        out.into_any_element()
    }

    fn settings_row(
        &self,
        t: &Arc<Theme>,
        k: &Key,
        index: usize,
        focused: bool,
        last: bool,
    ) -> AnyElement {
        let c = &t.c;
        let (value, note) = self.settings_value(k);
        let key_copy = *k;
        let control = match k.kind {
            Kind::Bool => {
                let weak = self.settings_ui.weak.clone();
                Toggle::new(
                    t,
                    ("settings-toggle", index),
                    value.as_bool().unwrap_or(false),
                )
                .on_toggle(move |on, _, cx| {
                    if let Some(this) = &weak {
                        let _gone = this.update(cx, |app, cx| {
                            app.settings_write(&key_copy, json!(on), cx);
                        });
                    }
                })
                .into_any_element()
            }
            Kind::Int { .. } => {
                let minus =
                    self.settings_click(move |app, cx| app.settings_poke(&key_copy, true, cx));
                let plus =
                    self.settings_click(move |app, cx| app.settings_poke(&key_copy, false, cx));
                let ids: [(&'static str, &'static str); 4] = [
                    ("settings-minus-0", "settings-plus-0"),
                    ("settings-minus-1", "settings-plus-1"),
                    ("settings-minus-2", "settings-plus-2"),
                    ("settings-minus-3", "settings-plus-3"),
                ];
                let (mi, pi) = ids[index % 4];
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(stepper(t, "−", mi, minus))
                    .child(
                        div()
                            .min_w(px(44.0))
                            .flex()
                            .justify_center()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(t.radii.input))
                            .bg(hsla(c.content))
                            .border_1()
                            .border_color(hsla(c.line))
                            .font(t.fonts.mono.clone())
                            .text_color(hsla(c.fg))
                            .child(value.as_i64().unwrap_or_default().to_string()),
                    )
                    .child(stepper(t, "+", pi, plus))
                    .into_any_element()
            }
            Kind::Theme => {
                let names = self.theme_names();
                let now = value.as_str().unwrap_or_default().to_owned();
                let label = self
                    .themes
                    .get(&now)
                    .map_or_else(|| now.clone(), |th| th.display_name.clone());
                let names_for_click = names.clone();
                let next = self.settings_click(move |app, cx| {
                    let refs: Vec<&str> = names_for_click.iter().map(String::as_str).collect();
                    let to = model::cycle(&refs, &now, false).to_owned();
                    app.settings_write(&key_copy, json!(to), cx);
                });
                div()
                    .id(("settings-theme", index))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(t.radii.input))
                    .bg(hsla(c.raised2))
                    .border_1()
                    .border_color(hsla(c.line))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(next)
                    .child(div().text_color(hsla(c.fg)).child(label))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(hsla(c.fg3))
                            .child("⌃⌄"),
                    )
                    .into_any_element()
            }
        };
        div()
            .rounded(px(t.radii.control))
            .when(focused, |d| {
                d.border_l_2()
                    .border_color(hsla(c.accent))
                    .pl(px(10.0))
                    .ml(px(-12.0))
            })
            .child(key_row(t, k, note, control, last))
            .into_any_element()
    }

    fn settings_buttons(
        &self,
        t: &Arc<Theme>,
        builtin: bool,
        extra: Option<AnyElement>,
    ) -> AnyElement {
        let edit = self.settings_click(|app, cx| app.settings_edit(cx));
        let dup = self.settings_click(|app, cx| app.settings_duplicate(cx));
        let reset = self.settings_click(|app, cx| app.settings_reset(cx));
        let new = self.settings_click(|app, cx| app.settings_new(cx));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                Button::new(t, "settings-edit", "Edit")
                    .kind(ButtonKind::Primary)
                    .shortcut("e")
                    .on_click(move |e, w, cx| edit(e, w, cx)),
            )
            .child(
                Button::new(t, "settings-dup", "Duplicate")
                    .kind(ButtonKind::Secondary)
                    .shortcut("d")
                    .on_click(move |e, w, cx| dup(e, w, cx)),
            )
            .when(builtin, |d| {
                d.child(
                    Button::new(t, "settings-reset", "Reset")
                        .kind(ButtonKind::Secondary)
                        .shortcut("⇧R")
                        .on_click(move |e, w, cx| reset(e, w, cx)),
                )
            })
            .children(extra)
            .child(div().flex_1())
            .child(
                Button::new(t, "settings-new", "New")
                    .kind(ButtonKind::Secondary)
                    .shortcut("n")
                    .on_click(move |e, w, cx| new(e, w, cx)),
            )
            .into_any_element()
    }

    fn settings_modes_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let all = self.settings_modes();
        let Some(m) = self.chosen_mode() else {
            return StateView::empty(t, "No work modes", "Press n to add one.").into_any_element();
        };
        let mut list = div().flex().flex_col().gap(px(2.0)).p(px(6.0));
        for (i, mode) in all.iter().enumerate() {
            let id = mode.id.clone();
            let pick = self.settings_click(move |app, _| app.settings_ui.mode = Some(id.clone()));
            let sub = mode
                .project
                .clone()
                .unwrap_or_else(|| if mode.builtin { "Built-in" } else { "Global" }.to_owned());
            list = list.child(list_row(
                t,
                ("settings-mode", i),
                mode.name.clone(),
                sub,
                Some(mono_pill(t, &mode.code)),
                mode.id == m.id,
                pick,
            ));
        }
        let word_chips = |items: &[String]| {
            let mut row = div().flex().flex_row().flex_wrap().gap(px(6.0));
            if items.is_empty() {
                row = row.child(div().text_color(hsla(c.fg3)).child("None"));
            }
            for (i, x) in items.iter().enumerate() {
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(4.0))
                        .when(i > 0, |d| d.child(div().text_color(hsla(c.fg3)).child("→")))
                        .child(mono_pill(t, x)),
                );
            }
            row.into_any_element()
        };
        let plain = |text: &str| {
            div()
                .text_color(hsla(if text.is_empty() { c.fg3 } else { c.fg }))
                .child(if text.is_empty() {
                    "—".to_owned()
                } else {
                    text.to_owned()
                })
                .into_any_element()
        };
        let block = |text: &str| {
            div()
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(t.radii.input))
                .bg(hsla(c.content))
                .border_1()
                .border_color(hsla(c.line))
                .font(t.fonts.mono.clone())
                .text_size(px(12.0))
                .text_color(hsla(if text.is_empty() { c.fg3 } else { c.fg }))
                .child(if text.is_empty() {
                    "—".to_owned()
                } else {
                    text.to_owned()
                })
                .into_any_element()
        };
        let approval = match m.approval {
            "always" => "Always",
            "never" => "Never",
            _ => "Follow the project",
        };
        let detail = setcard(t)
            .child(srow(
                t,
                "Description",
                "When to use it",
                "",
                plain(&m.description),
                false,
            ))
            .child(srow(
                t,
                "Work items",
                "The order agents work in",
                "",
                word_chips(&m.order),
                false,
            ))
            .child(srow(
                t,
                "Plan approval",
                "Before agents start",
                "",
                plain(approval),
                false,
            ))
            .child(srow(
                t,
                "Required checks",
                "Before you approve",
                "",
                word_chips(&m.checks),
                false,
            ))
            .child(srow(
                t,
                "Code changes",
                "Whether agents may edit files",
                "",
                plain(if m.code_changes {
                    "Allowed"
                } else {
                    "Not allowed"
                }),
                true,
            ));
        let texts = div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_title(
                t,
                "Instructions",
                "template variables work here",
                "",
            ))
            .child(block(&m.instructions))
            .child(section_title(t, "Definition of done", "", ""))
            .child(block(&m.done));
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(m.name.clone()),
            )
            .child(mono_pill(t, &m.code))
            .when(m.builtin, |d| d.child(pill(t, "Built-in", c.blue)))
            .when_some(m.project.clone(), |d, p| d.child(pill(t, &p, c.violet)));
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(setcard(t).w(px(230.0)).flex_none().px(px(0.0)).child(list))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(head)
                    .child(detail)
                    .child(texts)
                    .child(self.settings_buttons(t, m.builtin && m.project.is_none(), None)),
            )
            .into_any_element()
    }

    fn settings_templates_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let all = self.settings_templates();
        let Some(tpl) = self.chosen_template() else {
            return StateView::empty(t, "No templates", "Press n to add one.").into_any_element();
        };
        let mut list = div().flex().flex_col().gap(px(2.0)).p(px(6.0));
        let mut kind = String::new();
        for (i, x) in all.iter().enumerate() {
            if x.kind != kind {
                kind.clone_from(&x.kind);
                list = list.child(
                    div()
                        .px(px(10.0))
                        .pt(px(if i == 0 { 4.0 } else { 10.0 }))
                        .pb(px(2.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg3))
                        .child(model::kind_label(&x.kind).to_uppercase()),
                );
            }
            let id = x.id.clone();
            let pick =
                self.settings_click(move |app, _| app.settings_ui.template = Some(id.clone()));
            let badge = x.active.then(|| pill(t, "Active", c.green));
            list = list.child(list_row(
                t,
                ("settings-template", i),
                x.name.clone(),
                if x.builtin { "Built-in" } else { "Yours" }.to_owned(),
                badge,
                x.id == tpl.id,
                pick,
            ));
        }
        let activate = self.settings_click(|app, cx| app.settings_activate(cx));
        let weak = self.settings_ui.weak.clone();
        let active_row = srow(
            t,
            "Active for this kind",
            &format!("Sets template.{} for every agent", tpl.kind),
            "a",
            Toggle::new(t, "settings-active", tpl.active)
                .disabled(tpl.active)
                .on_toggle(move |_, w, cx| {
                    if weak.is_some() {
                        activate(&gpui::ClickEvent::default(), w, cx);
                    }
                })
                .into_any_element(),
            true,
        );
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(tpl.name.clone()),
            )
            .child(mono_pill(t, &model::kind_label(&tpl.kind)))
            .when(tpl.builtin, |d| d.child(pill(t, "Built-in", c.blue)));
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(setcard(t).w(px(230.0)).flex_none().px(px(0.0)).child(list))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(head)
                    .child(setcard(t).child(active_row))
                    .child(section_title(t, "Body", "", ""))
                    .child(code_block(t, &tpl.body))
                    .child(self.preview_view(t))
                    .child(self.settings_buttons(t, tpl.builtin, None)),
            )
            .into_any_element()
    }

    /// Variables and the sample rendering of the body on show.
    fn preview_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let mut out = div().flex().flex_col().gap(px(6.0));
        match &self.settings_ui.preview {
            None => {
                out = out.child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg3))
                        .child("Rendering a preview…"),
                );
            }
            Some((_, Err(message))) => {
                out = out.child(section_title(t, "Preview", "", "")).child(
                    div()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(t.radii.input))
                        .bg(crate::components::wash(c.red, 0.10))
                        .text_color(hsla(c.red))
                        .child(message.clone()),
                );
            }
            Some((_, Ok(p))) => {
                let mut used = div().flex().flex_row().flex_wrap().gap(px(6.0));
                if p.variables.is_empty() {
                    used = used.child(div().text_color(hsla(c.fg3)).child("None yet"));
                }
                for v in &p.variables {
                    used = used.child(mono_pill(t, &format!("{{{{{v}}}}}")));
                }
                let known = p
                    .known
                    .iter()
                    .filter(|k| !p.variables.contains(k))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("  ");
                out = out
                    .child(section_title(
                        t,
                        "Variables",
                        "sample values in the preview",
                        "",
                    ))
                    .child(used)
                    .when(!known.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .font(t.fonts.mono.clone())
                                .text_color(hsla(c.fg3))
                                .child(format!("Also available: {known}")),
                        )
                    })
                    .child(section_title(t, "Preview", "", ""))
                    .child(
                        div()
                            .w_full()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(t.radii.input))
                            .bg(hsla(c.raised))
                            .border_1()
                            .border_color(hsla(c.line))
                            .text_color(hsla(c.fg))
                            .child(p.text.clone()),
                    );
            }
        }
        out.into_any_element()
    }

    fn settings_form_view(&self, t: &Arc<Theme>) -> Option<AnyElement> {
        let form = self.settings_ui.form.as_ref()?;
        let c = &t.c;
        let focus = form.focused();
        let is_template = form.body().is_some();
        let mut grid = div().flex().flex_col().gap(px(10.0)).py(px(4.0));
        for (field, value) in &form.fields {
            let f = *field;
            let focus_it = self.settings_click(move |app, _| {
                if let Some(form) = app.settings_ui.form.as_mut() {
                    form.focus_on(f);
                }
            });
            let control = if f.choice() {
                chips(
                    t,
                    f.options().iter().map(|o| {
                        let on = value == o;
                        let pick = self.settings_click(move |app, _| {
                            if let Some(form) = app.settings_ui.form.as_mut() {
                                form.focus_on(f);
                                form.pick(f, o);
                            }
                        });
                        (SharedString::from(*o), on, focus == f && on, pick)
                    }),
                )
            } else {
                text_box(t, value, f.placeholder(), focus == f, f.multiline())
            };
            grid = grid.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .child(
                        div()
                            .w(px(if is_template { 56.0 } else { 104.0 }))
                            .pt(px(5.0))
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(if focus == f { c.accent_fg } else { c.fg2 }))
                            .child(f.label()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("settings-form-{}", f.label())))
                            .flex_1()
                            .min_w_0()
                            .when(f.mono(), |d| d.font(t.fonts.mono.clone()))
                            .on_click(focus_it)
                            .child(control),
                    ),
            );
        }
        let error = form.error.as_ref().map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .child(format!("{}: {}", e.field.label(), e.message))
        });
        let hint = match &form.kind {
            FormKind::NewMode => {
                "A new global work mode. The code is what tasks and projects use, and never changes."
            }
            FormKind::EditMode { .. } => {
                "Lists are comma separated: work items from implement, test, review, fix, verify; \
                 checks from test, review, build, lint."
            }
            FormKind::NewTemplate { .. } | FormKind::EditTemplate { .. } => {
                "Use {{variables}} like {{agent.name}} or {{task.key}}. The preview fills them \
                 with sample values."
            }
        };
        let cancel_sheet = self.settings_click(|app, cx| app.settings_close(cx));
        let cancel_button = self.settings_click(|app, cx| app.settings_close(cx));
        let submit = self.settings_click(|app, cx| app.settings_submit(cx));
        let save = match form.kind {
            FormKind::NewMode | FormKind::NewTemplate { .. } => "Create",
            _ => "Save",
        };
        // A template form puts the preview beside the body, each scrolling on its own.
        let fields = if is_template {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(18.0))
                .child(
                    div()
                        .id("settings-form-fields")
                        .flex_1()
                        .min_w_0()
                        .max_h(px(520.0))
                        .overflow_y_scroll()
                        .child(grid),
                )
                .child(
                    div()
                        .id("settings-form-preview")
                        .w(px(380.0))
                        .flex_none()
                        .max_h(px(520.0))
                        .overflow_y_scroll()
                        .child(self.preview_view(t)),
                )
                .into_any_element()
        } else {
            grid.into_any_element()
        };
        let sheet = Sheet::new(t, form.title())
            .width(if is_template { 1000.0 } else { 640.0 })
            .on_dismiss(move |e, w, cx| cancel_sheet(e, w, cx))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .child(hint),
            )
            .child(fields)
            .children(error)
            .footer(
                div()
                    .flex_1()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child("Tab moves between fields · ⇧⏎ new line"),
            )
            .footer(
                Button::new(t, "settings-form-cancel", "Cancel")
                    .kind(ButtonKind::Secondary)
                    .shortcut("esc")
                    .on_click(move |e, w, cx| cancel_button(e, w, cx)),
            )
            .footer(
                Button::new(
                    t,
                    "settings-form-save",
                    if form.submitting { "Saving…" } else { save },
                )
                .kind(ButtonKind::Primary)
                .disabled(form.submitting)
                .shortcut(key("⏎", "⏎"))
                .on_click(move |e, w, cx| submit(e, w, cx)),
            );
        Some(
            div()
                .id("settings-form")
                .absolute()
                .inset_0()
                .child(sheet)
                .into_any_element(),
        )
    }
}

/// A row of the work mode or template list.
fn list_row(
    t: &Arc<Theme>,
    id: (&'static str, usize),
    title: String,
    sub: String,
    badge: Option<AnyElement>,
    on: bool,
    pick: OnClick,
) -> AnyElement {
    let c = &t.c;
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(42.0))
        .px(px(10.0))
        .rounded(px(t.radii.control))
        .when(on, |d| d.bg(hsla(c.accent_soft)))
        .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
        .cursor_pointer()
        .on_click(pick)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                        .truncate()
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg2))
                        .truncate()
                        .child(sub),
                ),
        )
        .children(badge)
        .into_any_element()
}

/// A setting row: the title with where its value comes from, the help line, the control.
fn key_row(t: &Arc<Theme>, k: &Key, note: &str, control: AnyElement, last: bool) -> AnyElement {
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
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_baseline()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(c.fg))
                                .child(k.title),
                        )
                        .when(!note.is_empty(), |e| {
                            e.child(
                                div()
                                    .text_size(px(t.sizes.small))
                                    .text_color(hsla(c.fg3))
                                    .child(format!("· {note}")),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg2))
                        .child(k.help),
                ),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}

/// A template body as code.
fn code_block(t: &Arc<Theme>, text: &str) -> AnyElement {
    let c = &t.c;
    let mut body = div().flex().flex_col();
    for line in text.lines() {
        body = body.child(div().min_h(px(16.0)).child(line.to_owned()));
    }
    div()
        .w_full()
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(t.radii.input))
        .bg(hsla(c.content))
        .border_1()
        .border_color(hsla(c.line))
        .font(t.fonts.mono.clone())
        .text_size(px(12.0))
        .text_color(hsla(c.fg))
        .child(body)
        .into_any_element()
}
