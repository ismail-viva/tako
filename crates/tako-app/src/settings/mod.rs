//! The Settings screen (⌘,): General, Automation, Task types, Workflows, Prompt templates, Agent CLIs, Sessions, Keybindings,
//! Themes, and Data and daemon.
//!
//! Every change is one takod call (`setting.set`, `template.*`,
//! `cli_adapter.*`, `keybinding.*`, `data.*`); takod reads
//! settings when it uses them, so a change applies at once. The list refreshes from takod's
//! `setting` events like the Projects and Agents screens.
//!
//! A project's Sources and Delivery are drawn and edited here too ([`TakoApp::pane`]), but show
//! as tabs on Projects.

mod clis;
pub(crate) mod data;
pub(crate) mod flow;
mod general;
pub(crate) mod keymap;
pub(crate) mod model;
mod panes;
mod templates;
#[cfg(test)]
mod tests;
pub(crate) mod themes;

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Value, json};
use tako_core::placeholder;
use tako_proto::setup::Preview;

use self::model::{Form, FormKind, Key, Kind, SECTIONS, Scope, Template};
use crate::agents::{OnClick, setcard, srow, stepper};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::reveal::Reveal;
use crate::components::segmented::Segmented;
use crate::components::toggle::Toggle;
use crate::connection::Request;
use crate::keys::{list_step, plain_key};
use crate::new_task::{Editing, chips, text_box_at};
use crate::parts::Part;
use crate::projects::{Tab, section_title};
use crate::selection::SelectText as _;
use crate::shell::actions::key;
use crate::shell::nav::Destination;
use crate::store::ProjectInfo;
use crate::theme::Theme;

/// The width of the screen's list of sections.
const NAV_WIDTH: f32 = 210.0;
/// The padding left and right of a section.
const PAD: f32 = 28.0;

/// What the Settings screen remembers between frames.
#[derive(Debug, Default)]
pub(crate) struct SettingsState {
    /// The section on show (index into [`SECTIONS`]).
    pub(crate) section: usize,
    /// The focused row of a settings section.
    pub(crate) row: usize,
    /// Keeps the focused row in view.
    pub(crate) reveal: Reveal,
    /// Automation writes to the current project instead of globally.
    pub(crate) for_project: bool,
    /// The chosen template's id.
    pub(crate) template: Option<String>,
    /// The chosen agent CLI's id.
    pub(crate) adapter: Option<String>,
    /// What the CLI list is filtered by.
    pub(crate) cli_filter: String,
    /// The caret in the CLI filter.
    pub(crate) cli_caret: crate::textedit::Caret,
    /// Keys go to the CLI filter.
    pub(crate) cli_filtering: bool,
    /// The chosen CLI's screen patterns are folded away.
    pub(crate) cli_patterns_shut: bool,
    /// The chosen CLI's transcript section is unfolded.
    pub(crate) cli_transcript_open: bool,
    /// The keybinding context the table shows; all when `None`.
    pub(crate) key_context: Option<String>,
    /// The keybinding row waiting for its new keys.
    pub(crate) recording: Option<keymap::Recording>,
    /// The find box over the tables on Data and daemon.
    pub(crate) table_find: templates::Find,
    /// The timer that asks takod again while Data and daemon shows.
    pub(crate) data_tick: Option<gpui::Task<()>>,
    /// The find box over the themes.
    pub(crate) theme_find: templates::Find,
    /// Which themes show: all, dark or light.
    pub(crate) theme_kind: themes::Kind,
    /// The theme the keys moved to on Themes; the one in use when `None`.
    pub(crate) theme_focus: Option<String>,
    /// The theme the pointer is over on Themes.
    pub(crate) theme_hover: Option<String>,
    /// The name of the theme the app wears.
    pub(crate) theme_used: String,
    /// The find box over the actions on Keybindings.
    pub(crate) key_find: templates::Find,
    /// Which actions Keybindings shows.
    pub(crate) key_show: keymap::Show,
    /// The key Keybindings is looking up: empty until one is pressed.
    pub(crate) key_lookup: Option<String>,
    /// takod's status was asked for on this visit.
    daemon_asked: bool,
    /// The open form.
    pub(crate) form: Option<Form>,
    /// The body last sent for a preview.
    asked: Option<String>,
    /// takod's preview of [`Self::asked`].
    preview: Option<(String, Result<Preview, String>)>,
    /// Every variable a template can use, from the last preview that rendered: a body with a
    /// placeholder still open has none.
    known: Vec<String>,
    /// What each of them stands for, from the same preview.
    about: Vec<tako_proto::setup::Variable>,
    /// The find box over the moments on Prompt templates.
    pub(crate) moment_find: templates::Find,
    /// The find box over the variables there.
    pub(crate) var_find: templates::Find,
    /// The group of variables unfolded there.
    pub(crate) var_group: Option<String>,
    /// A narrow window's list of moments is open.
    pub(crate) moments_open: bool,
    /// The width the section on show has, in pixels.
    pub(crate) room: f32,
    /// The row picked in the list of placeholders that fit an open `{{` (here and in a
    /// workflow's handoffs); back to the first whenever the text changes.
    pub(crate) hint: usize,
    /// The window's app, for click handlers.
    pub(crate) weak: Option<gpui::WeakEntity<TakoApp>>,
    /// The font setting whose list is open.
    pub(crate) font_picker: Option<&'static str>,
    /// The find box over the open font list.
    pub(crate) font_find: templates::Find,
    /// The font the keys are on in the open list.
    pub(crate) font_at: usize,
    /// Scrolls the open font list.
    pub(crate) font_scroll: gpui::ScrollHandle,
    /// Fonts installed on this computer (and the bundled one), read once.
    fonts: Vec<String>,
    /// The chosen task type's id (step 11.7).
    pub(crate) task_type: Option<String>,
    /// The chosen source's id.
    pub(crate) source: Option<String>,
    /// The level row whose workflow list is open on Task types.
    pub(crate) level_pick: Option<String>,
    /// The source a preview was asked for, and its answer once it came (`None` while waiting).
    pub(crate) preview_import: Option<(
        String,
        Option<Result<tako_proto::setup::SourcePreviewResult, String>>,
    )>,
}

/// The choices a font setting offers: `System` for the interface font, the bundled Nerd
/// Font, then every family the system has.
#[must_use]
pub(crate) fn font_choices(key: &str, installed: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    if key == "ui.font" {
        out.push("System".to_owned());
    }
    out.push(crate::components::icon::NERD_FAMILY.to_owned());
    for f in installed {
        if !f.starts_with('.') && !out.contains(f) {
            out.push(f.clone());
        }
    }
    out
}

impl TakoApp {
    /// Whether Settings is what shows.
    pub(crate) fn on_settings(&self) -> bool {
        self.shell.destination == Destination::Settings && !self.on_detail()
    }

    /// Whether the workflow builder is on show.
    pub(crate) fn on_workflows(&self) -> bool {
        self.on_settings() && self.pane() == model::WORKFLOWS
    }

    /// The section on show: a project's tab on Projects, else the one picked in Settings.
    pub(super) fn pane(&self) -> usize {
        match self.projects_ui.tab {
            Tab::Sources if self.on_projects() => model::SOURCES,
            Tab::Delivery if self.on_projects() => model::DELIVERY,
            _ => self.settings_ui.section,
        }
    }

    /// The project the section on show is about: the one picked on Projects there, else the
    /// app's.
    pub(super) fn pane_project(&self) -> Option<&ProjectInfo> {
        if self.on_projects()
            && let Some(id) = &self.projects_ui.selected
        {
            return self.store.projects.iter().find(|p| p.id == *id);
        }
        self.current_project()
    }

    /// Where a scoped setting is written: always the project on Projects.
    fn settings_scope(&self) -> Scope {
        match self.pane_project() {
            Some(p) if self.on_projects() => Scope::Project(p.id.clone()),
            Some(p) if self.settings_ui.for_project => Scope::Project(p.id.clone()),
            _ => Scope::Global,
        }
    }

    fn settings_templates(&self) -> Vec<Template> {
        let mut all = self
            .store
            .setup
            .as_deref()
            .map(model::templates)
            .unwrap_or_default();
        all.retain(|t| self.show_archived || !t.archived);
        all
    }

    pub(crate) fn chosen_template(&self) -> Option<Template> {
        let all = self.settings_templates();
        let id = self.settings_ui.template.as_deref();
        all.iter()
            .find(|t| Some(t.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    /// Where `key` is written and read: the scope card's choice for project-level keys.
    fn key_scope(&self, key: &Key) -> Scope {
        if model::scoped(key.key) {
            self.settings_scope()
        } else {
            Scope::Global
        }
    }

    /// Sends `setting.set` for `key` at its scope.
    fn settings_write(&mut self, key: &Key, value: Value, cx: &mut Context<Self>) {
        let scope = self.key_scope(key);
        self.projects_send(model::set(key.key, &scope, value), cx);
    }

    /// The value of `key` as shown, with its source note.
    fn settings_value(&self, key: &Key) -> (Value, &'static str) {
        let scope = self.key_scope(key);
        match self.store.setup.as_deref() {
            Some(s) => {
                let (v, src) = model::resolve(s, key, &scope);
                // Only scoped keys say where a value comes from.
                let note = if model::scoped(key.key) {
                    src.note(&scope)
                } else {
                    ""
                };
                (v, note)
            }
            None => (serde_json::from_str(key.default).unwrap_or(Value::Null), ""),
        }
    }

    /// Space on a row: flips a switch, moves a choice on, adds one to a number.
    fn settings_poke(&mut self, key: &Key, back: bool, cx: &mut Context<Self>) {
        let (now, _) = self.settings_value(key);
        let to = match key.kind {
            Kind::Bool => Some(json!(!now.as_bool().unwrap_or(false))),
            Kind::Has(item) => Some(model::with_item(&now, item, !model::has_item(&now, item))),
            Kind::Int { .. } | Kind::Steps(..) => {
                model::step(&now, key.kind, if back { -1 } else { 1 })
            }
            Kind::Choice(list) => Some(json!(model::cycle(
                list,
                now.as_str().unwrap_or_default(),
                back
            ))),
            Kind::Font => {
                let names = font_choices(key.key, &self.settings_ui.fonts);
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                Some(json!(model::cycle(
                    &refs,
                    now.as_str().unwrap_or_default(),
                    back
                )))
            }
            Kind::Text => {
                let scope = self.key_scope(key);
                self.settings_open(Form::setting_text(key, scope, &now), cx);
                None
            }
        };
        if let Some(v) = to {
            self.settings_write(key, v, cx);
        }
    }

    fn settings_open(&mut self, form: Form, cx: &mut Context<Self>) {
        self.settings_ui.form = Some(form.opened());
        cx.notify();
    }

    pub(crate) fn settings_close(&mut self, cx: &mut Context<Self>) {
        self.settings_ui.form = None;
        cx.notify();
    }

    fn settings_new(&mut self, cx: &mut Context<Self>) {
        match self.pane() {
            model::CLIS => self.settings_open(Form::new_adapter(None), cx),
            model::TYPES => self.types_new(false, cx),
            model::SOURCES => self.sources_new(cx),
            model::TEMPLATES => {
                let kind = self
                    .chosen_template()
                    .map_or_else(|| "launch".to_owned(), |t| t.kind);
                self.settings_open(Form::new_template(&kind, None), cx);
            }
            _ => {}
        }
    }

    fn settings_edit(&mut self, cx: &mut Context<Self>) {
        match self.pane() {
            model::CLIS => {
                if let Some(f) = self.adapter_form(false) {
                    self.settings_open(f, cx);
                }
            }
            model::TYPES => self.types_edit(cx),
            model::SOURCES => self.sources_edit(cx),
            model::TEMPLATES => {
                if let Some(t) = self.chosen_template() {
                    self.settings_open(Form::edit_template(&t), cx);
                }
            }
            _ => {}
        }
    }

    fn settings_duplicate(&mut self, cx: &mut Context<Self>) {
        match self.pane() {
            model::CLIS => {
                if let Some(f) = self.adapter_form(true) {
                    self.settings_open(f, cx);
                }
            }
            model::TYPES => self.types_new(true, cx),
            model::TEMPLATES => {
                if let Some(t) = self.chosen_template() {
                    self.projects_send(model::duplicate_template(&t), cx);
                }
            }
            _ => {}
        }
    }

    fn settings_reset(&mut self, cx: &mut Context<Self>) {
        if self.pane() == model::KEYS {
            self.keymap_reset(cx);
            return;
        }
        let call = match self.pane() {
            model::CLIS => self.reset_adapter(),
            model::TEMPLATES => self
                .chosen_template()
                .and_then(|t| model::reset_template(&t)),
            _ => None,
        };
        let Some(call) = call else {
            self.toast("Only built-ins can be reset".into(), cx);
            return;
        };
        let name = match self.pane() {
            model::CLIS => self.chosen_adapter().map(|a| a.name),
            _ => self.chosen_template().map(|t| t.name),
        };
        self.ask(
            crate::confirm::Confirm {
                title: format!("Reset {}?", name.unwrap_or_default()).into(),
                body: "It goes back to what Tako ships. Your changes to it are lost.".into(),
                label: "Reset".into(),
                danger: true,
                action: crate::confirm::ConfirmAction::Setup(call),
            },
            cx,
        );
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
            if let Ok(p) = &result {
                self.settings_ui.known.clone_from(&p.known);
                self.settings_ui.about.clone_from(&p.about);
            }
            self.settings_ui.preview = Some((body, result));
            cx.notify();
        }
    }

    /// The body the preview shows: the open template form's, else the chosen template's.
    fn preview_body(&self) -> Option<String> {
        if let Some(form) = &self.settings_ui.form {
            return form.body().map(str::to_owned);
        }
        (self.pane() == model::TEMPLATES)
            .then(|| self.chosen_template().map(|t| t.body))
            .flatten()
    }

    /// Asks takod for a preview when the body on show changed.
    pub(crate) fn settings_ask_preview(&mut self) {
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
        // While placeholders are listed for an open `{{`, the arrows pick one for Tab.
        let fits = self.settings_ui.form.as_ref().map_or(0, |f| {
            let names = self.settings_ui.known.iter().map(String::as_str);
            f.typing()
                .map_or(0, |b| placeholder::fitting(b, names).len())
        });
        if fits > 0 && matches!(k, "up" | "down") && !m.modified() {
            let by = if k == "up" { -1 } else { 1 };
            let at = self.settings_ui.hint.min(fits - 1);
            self.settings_ui.hint = crate::keys::wrap(at, by, fits);
            cx.notify();
            return true;
        }
        let hint = std::mem::take(&mut self.settings_ui.hint);
        // ⌥⏎ writes the variable a mistyped one stands for.
        if k == "enter" && m.alt && self.templates_apply_fix(cx) {
            return true;
        }
        if k == "enter" && !(m.shift && multi) {
            self.settings_submit(cx);
            return true;
        }
        if k == "escape" {
            self.drop_form(crate::confirm::OpenForm::Settings, cx);
            return true;
        }
        if let Some(form) = self.settings_ui.form.as_mut()
            && !form.submitting
            && crate::keys::form_clipboard(form, ks, cx)
        {
            self.settings_ask_preview();
            cx.notify();
            return true;
        }
        if let Some(form) = self.settings_ui.form.as_mut()
            && !form.submitting
            && form.edit_key(ks)
        {
            self.settings_ask_preview();
            cx.notify();
            return true;
        }
        if crate::keys::typed(ks).is_none() && (m.platform || m.control || m.alt) {
            return matches!(k, "q" | "w");
        }
        let Some(form) = self.settings_ui.form.as_mut() else {
            return false;
        };
        if form.submitting {
            return true;
        }
        let typed = crate::keys::typed(ks);
        let names = self.settings_ui.known.iter().map(String::as_str);
        match k {
            "tab" => match form
                .typing()
                .and_then(|b| placeholder::complete(b, names, hint))
            {
                Some(rest) => form.type_text(&rest),
                None => form.tab(m.shift),
            },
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

    /// One of Settings' fixed keys; true when it was used. The rest are its commands
    /// ([`Self::settings_run`]).
    pub(crate) fn settings_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.pane() == model::WORKFLOWS && self.workflows_key(ks, cx) {
            return true;
        }
        let Some(key) = plain_key(ks) else {
            return false;
        };
        let section = self.pane();
        if let Some(by) = list_step(ks) {
            self.settings_move(by);
            self.settings_ask_preview();
            cx.notify();
            return true;
        }
        match key.as_str() {
            "]" => self.settings_section(1),
            "[" => self.settings_section(-1),
            "l" | "right" if section == model::TEMPLATES => self.templates_move_variant(1),
            "h" | "left" if section == model::TEMPLATES => self.templates_move_variant(-1),
            k if section == model::KEYS && self.keymap_key(k, cx) => {}
            k if section == model::THEMES && self.themes_key(k, cx) => {}
            "enter" if section == model::DATA => self.settings_restore(cx),
            "-" if section == model::DATA => self.settings_poke(&model::KEEP, true, cx),
            "+" | "=" if section == model::DATA => self.settings_poke(&model::KEEP, false, cx),
            k if section == model::GENERAL && self.general_key(k) => {}
            _ if !model::keys(section).is_empty() => {
                let keys = model::keys(section);
                let Some(k) = keys.get(self.settings_ui.row.min(keys.len().saturating_sub(1)))
                else {
                    return false;
                };
                match key.as_str() {
                    "space" | " " | "enter" => self.settings_poke(k, false, cx),
                    "-" | "left" | "h" => self.settings_poke(k, true, cx),
                    "+" | "=" | "right" | "l" => self.settings_poke(k, false, cx),
                    _ => return false,
                }
            }
            "enter" => self.settings_edit(cx),
            _ => return false,
        }
        self.settings_ask_preview();
        cx.notify();
        true
    }

    /// Runs a `settings.` command; false for one the section on show doesn't have (its hints say
    /// which it has).
    pub(crate) fn settings_run(&mut self, verb: &str, cx: &mut Context<Self>) -> bool {
        let at = self.pane();
        let id = format!("settings.{verb}@settings");
        let has = crate::keys::registry::by_id(&id).is_some_and(|c| self.page_applies(c));
        if !has {
            return false;
        }
        if at == model::WORKFLOWS {
            // The row just made is where the keys go on from.
            self.workflows.row = self.wf_row();
            self.workflows.pick = None;
        }
        let item = at == model::WORKFLOWS && self.wf_item().is_some();
        match (verb, at) {
            ("new", model::WORKFLOWS) => self.wf_new_item(false, cx),
            ("new", model::KEYS) => self.keymap_record(true, cx),
            ("new", _) => self.settings_new(cx),
            ("edit", model::DATA) => self.settings_export(cx),
            ("edit", _) => self.settings_edit(cx),
            ("duplicate", model::WORKFLOWS) if item => self.wf_new_item(true, cx),
            ("duplicate", model::WORKFLOWS) => self.wf_use_template(false, cx),
            ("duplicate", _) => self.settings_duplicate(cx),
            ("duplicate_project", _) => self.wf_use_template(true, cx),
            ("remove", model::WORKFLOWS) if item => self.wf_archive_item(cx),
            ("remove", model::DATA) => self.settings_delete_backup(cx),
            ("remove", _) => self.archive_selected(cx),
            ("use", _) => self.settings_activate(cx),
            ("reset", model::GENERAL) => self.general_reset_focused(cx),
            ("reset", _) => self.settings_reset(cx),
            ("reset_all", model::KEYS) => self.keymap_reset_all(cx),
            ("reset_all", _) => self.general_reset_all(cx),
            ("find", model::TEMPLATES) => self.templates_find_variable(),
            ("find", model::KEYS) => self.keymap_find(),
            ("find", model::THEMES) => self.themes_find(),
            ("find", model::DATA) => self.data_find(),
            ("find", _) => {
                self.settings_ui.cli_filtering = true;
                self.settings_ui.cli_caret.reset();
            }
            ("filter", model::TEMPLATES) => self.templates_find_moment(),
            ("filter", model::KEYS) => self.keymap_step_show(),
            ("filter", _) => self.themes_step_kind(),
            ("scope", _) => self.settings_ui.for_project = !self.settings_ui.for_project,
            ("preset", _) => self.keymap_next_preset(cx),
            ("lookup", _) => self.keymap_lookup(),
            ("accent", _) => self.themes_next_accent(cx),
            ("follow_system", _) => {
                let on = !self.look_choice().follow_system;
                self.themes_follow(on, cx);
            }
            ("test", _) => self.settings_test_adapter(cx),
            ("patterns", _) => {
                self.settings_ui.cli_patterns_shut = !self.settings_ui.cli_patterns_shut;
            }
            ("transcript", _) => {
                self.settings_ui.cli_transcript_open = !self.settings_ui.cli_transcript_open;
            }
            ("backup", _) => self.settings_backup(cx),
            ("refresh", _) => {
                self.settings_refresh_daemon();
                self.toast("Asked takod again".into(), cx);
            }
            ("restart", _) => self.settings_ask_restart(cx),
            _ => return false,
        }
        self.settings_ask_preview();
        true
    }

    fn settings_move(&mut self, by: isize) {
        self.settings_ui.reveal.follow(by);
        let step = |at: usize, n: usize| crate::keys::wrap(at, by, n);
        match self.pane() {
            model::TYPES => self.types_move(by),
            model::SOURCES => self.sources_move(by),
            model::TEMPLATES => self.templates_move_moment(by),
            model::CLIS => {
                let all = self.settings_adapters();
                let at = self
                    .chosen_adapter()
                    .and_then(|a| all.iter().position(|x| x.id == a.id))
                    .unwrap_or(0);
                self.settings_ui.adapter = all.get(step(at, all.len())).map(|a| a.id.clone());
            }
            model::KEYS => {
                let n = self.keymap_len();
                self.settings_ui.row = step(self.settings_ui.row, n);
            }
            model::THEMES => self.themes_move(by),
            model::DATA => {
                let n = match &self.store.daemon {
                    Some(Ok(d)) => d.backups.len(),
                    _ => 0,
                };
                self.settings_ui.row = step(self.settings_ui.row, n);
            }
            s => self.settings_ui.row = step(self.settings_ui.row, model::keys(s).len()),
        }
    }

    /// The title bar's theme button: Settings, on Themes.
    pub(crate) fn open_themes(&mut self, cx: &mut Context<Self>) {
        self.settings_go(model::THEMES);
        self.go(crate::shell::nav::Destination::Settings, cx);
    }

    /// Settings, on the section `settings.open` names `code`; false for one there isn't.
    pub(crate) fn open_section(&mut self, code: &str, cx: &mut Context<Self>) -> bool {
        let Some(at) = SECTIONS.iter().position(|s| s.code == code) else {
            return false;
        };
        self.settings_go(at);
        self.settings_ask_preview();
        self.go_main(Destination::Settings, cx);
        true
    }

    /// Shows the section `by` rows down the list.
    pub(crate) fn settings_section(&mut self, by: isize) {
        self.settings_go(crate::keys::wrap(
            self.settings_ui.section,
            by,
            SECTIONS.len(),
        ));
        self.settings_ask_preview();
    }

    /// Shows section `at` from its top.
    fn settings_go(&mut self, at: usize) {
        self.settings_ui.section = at.min(SECTIONS.len() - 1);
        self.settings_ui.row = 0;
        self.settings_ui.reveal.top();
        self.settings_ui.recording = None;
        self.settings_ui.key_lookup = None;
        self.settings_ui.key_find.on = false;
        self.settings_ui.theme_find.on = false;
        self.settings_ui.table_find.on = false;
        self.general_close_fonts();
        self.settings_ui.theme_focus = None;
        self.settings_ui.theme_hover = None;
        self.settings_ui.moment_find.on = false;
        self.settings_ui.var_find.on = false;
        self.workflows.typing = None;
        if at == model::DATA {
            self.settings_ui.daemon_asked = false;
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
    pub(crate) fn settings_view(
        &mut self,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.settings_ui.weak = Some(cx.entity().downgrade());
        if self.settings_ui.fonts.is_empty() {
            let mut names = cx.text_system().all_font_names();
            names.sort_by_key(|n| n.to_lowercase());
            names.dedup();
            self.settings_ui.fonts = names;
        }
        self.settings_ask_preview();
        let t = Arc::clone(&self.theme);
        let c = &t.c;
        let at = self.settings_ui.section.min(SECTIONS.len() - 1);
        let section = SECTIONS[at];
        // What the window leaves the section: all but the sidebar, this screen's list and the
        // padding.
        self.settings_ui.room =
            f32::from(window.viewport_size().width) - self.sidebar_width() - NAV_WIDTH - 2.0 * PAD;
        if at == model::DATA {
            self.settings_ask_daemon(cx);
        }
        let body = match (self.store.setup.as_deref(), at) {
            (None, _) => StateView::loading(&t, "Reading settings…").into_any_element(),
            (Some(_), model::TYPES) => self.types_view(&t),
            (Some(_), model::TEMPLATES) => self.settings_templates_view(&t),
            (Some(_), model::CLIS) => self.settings_clis_view(&t),
            (Some(_), model::KEYS) => self.settings_keymap_view(&t),
            (Some(_), model::THEMES) => self.settings_themes_view(&t),
            (Some(_), model::DATA) => self.settings_data_view(&t),
            (Some(_), model::GENERAL) => self.settings_general_view(&t),
            (Some(_), model::WORKFLOWS) => self.workflows_view(&t, cx),
            (Some(_), _) => self.settings_keys_view(&t, at),
        };
        let scope = (at == model::AUTOMATION).then(|| self.settings_scope_view(&t));
        let header = div().flex().flex_row().items_end().gap(px(16.0)).child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(20.0))
                        .font_weight(FontWeight(650.0))
                        .text_color(hsla(c.fg))
                        .child(section.name),
                )
                .child(
                    div()
                        .text_color(hsla(c.fg2))
                        .max_w(px(620.0))
                        .child(section.desc),
                ),
        );
        // The Workflows list keeps its heading and the selected row's card in place: the list
        // and the card scroll by themselves (the list tracks the reveal handle).
        let main = if at == model::WORKFLOWS && !self.workflows.editing {
            div()
                .size_full()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .max_w(px(1120.0))
                .px(px(PAD))
                .pt(px(22.0))
                .child(header)
                .children(scope)
                .child(div().flex_1().min_h_0().child(body))
                .into_any_element()
        } else {
            div()
                .id("settings-main")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(self.settings_ui.reveal.handle())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(14.0))
                        .max_w(px(match at {
                            // The editor's graph takes the room there is.
                            model::WORKFLOWS if self.workflows.editing => 1640.0,
                            model::WORKFLOWS => 1120.0,
                            model::TEMPLATES => 1280.0,
                            model::KEYS | model::THEMES | model::DATA | model::GENERAL => 1120.0,
                            _ => 860.0,
                        }))
                        .px(px(PAD))
                        .py(px(22.0))
                        .child(header)
                        .children(scope)
                        .child(body),
                )
                .into_any_element()
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .child(self.part(
                Part::List,
                div().flex_none().h_full().child(self.settings_nav(&t, at)),
            ))
            .child(self.part(Part::Detail, div().flex_1().min_w_0().h_full().child(main)))
            .into_any_element()
    }

    fn settings_nav(&self, t: &Arc<Theme>, at: usize) -> AnyElement {
        let c = &t.c;
        let mut list = div().flex().flex_col().gap(px(2.0));
        for (i, s) in SECTIONS.iter().enumerate() {
            if let Some((_, head)) = model::GROUPS.iter().find(|(first, _)| *first == i) {
                // As the sidebar heads its groups.
                list = list.child(
                    div()
                        .px(px(10.0))
                        .when(i > 0, |d| d.pt(px(12.0)))
                        .pb(px(4.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg3))
                        .child(*head),
                );
            }
            let on = i == at;
            let pick = self.settings_click(move |app, _| app.settings_go(i));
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
                        Icon::new(section_icon(i), if on { c.accent_fg } else { c.fg2 }).size(16.0),
                    )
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
                            .child(self.keys_of(&format!("settings.open:{}", s.code))),
                    ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(NAV_WIDTH))
            .h_full()
            .bg(t.glass.pane(c.win))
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

    /// The design's scope card: `Editing  [Global | This project]`, and where a value comes from.
    fn settings_scope_view(&self, t: &Arc<Theme>) -> AnyElement {
        let project = self.current_project().map_or_else(
            || "This project".to_owned(),
            |p| format!("This project · {}", p.name),
        );
        let weak = self.settings_ui.weak.clone();
        let lookup = if self.settings_ui.for_project {
            "A project value overrides the global one."
        } else {
            "Projects inherit these unless they override them."
        };
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(t.radii.window))
            .bg(hsla(t.c.raised))
            .border_1()
            .border_color(hsla(t.c.line))
            .child(
                div()
                    .pl(px(4.0))
                    .text_size(px(12.0))
                    .text_color(hsla(t.c.fg2))
                    .child("Editing"),
            )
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
            .child(Kbd::new(t, self.keys_of("settings.scope@settings")))
            .child(
                div()
                    .ml_auto()
                    .text_size(px(11.5))
                    .text_color(hsla(t.c.fg3))
                    .child(lookup),
            )
            .into_any_element()
    }

    /// Titled cards of setting rows (General, Automation, Sessions).
    pub(crate) fn settings_keys_view(&self, t: &Arc<Theme>, at: usize) -> AnyElement {
        let groups = model::groups(at);
        let mut out = div().flex().flex_col().gap(px(10.0));
        let mut index = 0;
        for (title, note, keys) in groups {
            if keys == model::AUTONOMY {
                out = out
                    .child(section_title(t, title, self.settings_value(&keys[0]).1, ""))
                    .child(self.autonomy_cards(t, self.settings_ui.row == index));
                index += 1;
                continue;
            }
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

    /// The three levels of asking, each with what it asks for; the one in use is ringed.
    fn autonomy_cards(&self, t: &Arc<Theme>, focused: bool) -> AnyElement {
        let c = &t.c;
        let key = model::AUTONOMY[0];
        let (value, _) = self.settings_value(&key);
        let now = crate::autonomy::level(value.as_str().unwrap_or_default());
        let mut row = div().flex().flex_row().flex_wrap().gap(px(12.0));
        for (i, level) in crate::autonomy::LEVELS.iter().enumerate() {
            let on = level == now;
            let pick = self.settings_click(move |app, cx| {
                app.settings_ui.row = 0;
                app.settings_write(&key, json!(level.code), cx);
            });
            let mut does = div().flex().flex_col().mt(px(12.0)).text_size(px(12.5));
            for (what, then, asks) in level.does {
                let tone = t.readable(if asks { c.orange } else { c.green });
                does = does.child(
                    div()
                        .flex()
                        .flex_row()
                        .py(px(7.0))
                        .border_t_1()
                        .border_color(hsla(c.line))
                        .child(div().flex_1().text_color(hsla(c.fg2)).child(what))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(tone))
                                .child(then),
                        ),
                );
            }
            row = row.child(
                div()
                    .id(("settings-level", i))
                    .debug_selector(|| format!("settings-level-{}", level.code))
                    .role(gpui::Role::RadioButton)
                    .aria_label(format!("{}. {}", level.name, level.about))
                    .aria_selected(on)
                    .flex_1()
                    .flex_basis(px(150.0))
                    .min_w(px(150.0))
                    .p(px(if self.settings_ui.room < 640.0 {
                        12.0
                    } else {
                        16.0
                    }))
                    .rounded(px(t.radii.window))
                    .bg(hsla(c.raised))
                    .border_1()
                    .border_color(hsla(if on { c.accent } else { c.line2 }))
                    .when(on, |d| {
                        d.shadow(vec![gpui::BoxShadow {
                            color: hsla(c.accent_soft),
                            offset: gpui::point(px(0.0), px(0.0)),
                            blur_radius: px(0.0),
                            spread_radius: px(3.0),
                            inset: false,
                        }])
                    })
                    .when(!on, |d| d.hover(|s| s.border_color(hsla(c.fg3))))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .h(px(20.0))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .child(level.name),
                            )
                            .when(on, |d| {
                                d.child(Icon::new(path::CHECK, c.accent_fg).size(16.0))
                            }),
                    )
                    .child(
                        div()
                            .mt(px(3.0))
                            .min_h(px(36.0))
                            .text_size(px(12.5))
                            .text_color(hsla(c.fg2))
                            .child(level.about),
                    )
                    .child(does),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .when(focused, |d| {
                d.border_l_2()
                    .border_color(hsla(c.accent))
                    .pl(px(10.0))
                    .ml(px(-12.0))
            })
            .child(row)
            .child(div().text_size(px(12.5)).text_color(hsla(c.fg2)).child(
                "Questions, permissions and problems always reach you. A task with open \
                         questions waits for your answers before it starts.",
            ))
            .children(self.settings_ui.reveal.mark(focused))
            .into_any_element()
    }

    pub(super) fn settings_row(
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
            Kind::Has(item) => {
                let weak = self.settings_ui.weak.clone();
                let on = model::has_item(&value, item);
                Toggle::new(t, ("settings-toggle", index), on)
                    .on_toggle(move |on, _, cx| {
                        if let Some(this) = &weak {
                            let _gone = this.update(cx, |app, cx| {
                                let to = model::with_item(&value, item, on);
                                app.settings_write(&key_copy, to, cx);
                            });
                        }
                    })
                    .into_any_element()
            }
            Kind::Int { .. } | Kind::Steps(..) => {
                let shown = value.as_i64().unwrap_or_default();
                let (shown, words) = match k.kind {
                    Kind::Steps(_, unit) => (model::said(shown, unit), true),
                    _ => (shown.to_string(), false),
                };
                let minus =
                    self.settings_click(move |app, cx| app.settings_poke(&key_copy, true, cx));
                let plus =
                    self.settings_click(move |app, cx| app.settings_poke(&key_copy, false, cx));
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(stepper(t, "−", ("settings-minus", index), minus))
                    .child(
                        div()
                            .min_w(px(if words { 88.0 } else { 44.0 }))
                            .flex()
                            .justify_center()
                            .px(px(8.0))
                            .py(px(3.0))
                            .rounded(px(t.radii.input))
                            .bg(hsla(c.content))
                            .border_1()
                            .border_color(hsla(c.line))
                            .when(!words, |d| d.font(t.fonts.mono.clone()))
                            .text_color(hsla(c.fg))
                            .child(shown),
                    )
                    .child(stepper(t, "+", ("settings-plus", index), plus))
                    .into_any_element()
            }
            Kind::Choice(list) => {
                let now = value.as_str().unwrap_or_default().to_owned();
                let next = self.settings_click(move |app, cx| {
                    let to = model::cycle(list, &now, false);
                    app.settings_write(&key_copy, json!(to), cx);
                });
                choice_pill(
                    t,
                    ("settings-choice", index),
                    &capitalized(value.as_str().unwrap_or_default()),
                    next,
                )
            }
            Kind::Text => self.text_setting_cell(t, k, &value, index),
            // Fonts are picked on General, which draws its own rows.
            Kind::Font => choice_pill(
                t,
                ("settings-font", index),
                value.as_str().unwrap_or_default(),
                self.settings_click(move |app, cx| app.settings_poke(&key_copy, false, cx)),
            ),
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
            .children(self.settings_ui.reveal.mark(focused))
            .into_any_element()
    }

    fn settings_buttons(
        &self,
        t: &Arc<Theme>,
        builtin: bool,
        archived: bool,
        extra: Option<AnyElement>,
    ) -> AnyElement {
        let archive = self.settings_click(|app, cx| app.archive_selected(cx));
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
                    .shortcut(self.keys_of("settings.edit@settings"))
                    .on_click(move |e, w, cx| edit(e, w, cx)),
            )
            .child(
                Button::new(t, "settings-dup", "Duplicate")
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.keys_of("settings.duplicate@settings"))
                    .on_click(move |e, w, cx| dup(e, w, cx)),
            )
            .when(builtin, |d| {
                d.child(
                    Button::new(t, "settings-reset", "Reset")
                        .kind(ButtonKind::Secondary)
                        .shortcut(self.keys_of("settings.reset@settings"))
                        .on_click(move |e, w, cx| reset(e, w, cx)),
                )
            })
            .child(
                Button::new(t, "settings-archive", flow::archive_label(archived))
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.keys_of("settings.remove@settings"))
                    .on_click(move |e, w, cx| archive(e, w, cx)),
            )
            .children(extra)
            .child(div().flex_1())
            .child(
                Button::new(t, "settings-new", "New")
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.keys_of("settings.new@settings"))
                    .on_click(move |e, w, cx| new(e, w, cx)),
            )
            .into_any_element()
    }

    /// Picks a file for `field`: the CLI's program (the launch command's first word) or the
    /// transcript file.
    fn settings_browse(&mut self, field: model::Field, cx: &mut Context<Self>) {
        self.browse(true, "Choose", cx, move |app, path, _| {
            let Some(form) = app.settings_ui.form.as_mut() else {
                return;
            };
            let value = if field == model::Field::Launch {
                model::with_program(form.get(field), &path)
            } else {
                path
            };
            form.set(field, value);
            form.focus_on(field);
        });
    }

    /// The open form, when it belongs to the section on show.
    pub(crate) fn pane_form(&self) -> Option<&Form> {
        let form = self.settings_ui.form.as_ref()?;
        let at = match form.kind {
            FormKind::NewTemplate { .. } | FormKind::EditTemplate { .. } => model::TEMPLATES,
            FormKind::NewAdapter | FormKind::EditAdapter { .. } => model::CLIS,
            FormKind::NewType { .. } | FormKind::EditType { .. } => model::TYPES,
            FormKind::NewSource { .. } | FormKind::EditSource { .. } => model::SOURCES,
            FormKind::SettingText { .. } => model::DELIVERY,
        };
        (at == self.pane()).then_some(form)
    }

    /// Whether the open form makes a new item.
    pub(super) fn settings_fresh(&self) -> bool {
        self.pane_form().is_some_and(|f| {
            matches!(
                f.kind,
                FormKind::NewTemplate { .. }
                    | FormKind::NewAdapter
                    | FormKind::NewType { .. }
                    | FormKind::NewSource { .. }
            )
        })
    }

    /// The head's name and code: the typed ones while a form is open.
    pub(super) fn settings_head(&self, name: &str, code: &str) -> (String, String) {
        let Some(f) = self.pane_form() else {
            return (name.to_owned(), code.to_owned());
        };
        let typed = f.get(model::Field::Name);
        let fresh = self.settings_fresh();
        let shown = match (typed.is_empty(), fresh) {
            (false, _) => typed.to_owned(),
            (true, true) => f.title().to_owned(),
            (true, false) => name.to_owned(),
        };
        let code = if fresh {
            f.get(model::Field::Code)
        } else {
            code
        };
        (shown, code.to_owned())
    }

    /// Name and code rows for the details card while a form is open.
    pub(super) fn settings_id_rows(&self, t: &Arc<Theme>) -> Vec<AnyElement> {
        let mut rows = vec![];
        let Some(form) = self.pane_form() else {
            return rows;
        };
        let blank = || div().into_any_element();
        rows.push(srow(
            t,
            "Name",
            "Shown in lists",
            "",
            self.settings_cell(t, model::Field::Name, blank()),
            false,
        ));
        if form.fields.iter().any(|(x, _)| *x == model::Field::Code) {
            rows.push(srow(
                t,
                "Code",
                "Never changes",
                "",
                self.settings_cell(t, model::Field::Code, blank()),
                false,
            ));
        }
        rows
    }

    /// The hint line under the head while a form is open.
    pub(super) fn settings_hint(&self, t: &Arc<Theme>) -> Option<AnyElement> {
        let hint = match &self.pane_form()?.kind {
            FormKind::NewTemplate { .. } | FormKind::EditTemplate { .. } => {
                "Use {{variables}} like {{agent.name}} or {{task.key}}. The preview fills them \
                 with sample values."
            }
            FormKind::NewAdapter | FormKind::EditAdapter { .. } => {
                "Commands take {model}, {args} and {resume_token}; patterns are regular \
                 expressions read from the terminal. Empty fields are left out."
            }
            FormKind::NewType { .. } | FormKind::EditType { .. } => {
                "The code is what tasks and intake use and never changes. The colour is a hex \
                 value like #3fcad8; the workflow is the global default for this type."
            }
            FormKind::NewSource { .. } | FormKind::EditSource { .. } => {
                match self.pane_form().map_or("", |f| f.source_kind()) {
                    "gitlab" => {
                        "GitLab is read through the glab CLI, so sign in with glab auth login \
                         once. Labels are comma separated: an issue needs all of them."
                    }
                    "slack" => {
                        "Put a bot token with channels:history, chat:write and reactions:write \
                         in the token variable before takod starts. A message is imported once \
                         it has every reaction named."
                    }
                    "planio" => {
                        "Put your Planio API key in the token variable before takod starts. \
                         Trackers and categories are comma separated: an issue needs all of them."
                    }
                    "manual" => "The manual source holds the tasks you write.",
                    _ => {
                        "GitHub is read through the gh CLI, so sign in with gh auth login once. \
                         Labels are comma separated: an issue needs all of them."
                    }
                }
            }
            FormKind::SettingText { .. } => return None,
        };
        Some(
            div()
                .text_size(px(12.0))
                .text_color(hsla(t.c.fg2))
                .child(hint)
                .into_any_element(),
        )
    }

    /// The open form's caret, and a click that moves it.
    pub(super) fn settings_editing(&self, form: &model::Form) -> Editing {
        Editing::of(
            form.caret,
            self.settings_ui.weak.clone(),
            |app, at, extend| {
                if let Some(form) = app.settings_ui.form.as_mut() {
                    form.place(at, extend);
                }
            },
        )
    }

    /// The value cell of `f`: the form's input when a form with that field is open, else `plain`.
    pub(super) fn settings_cell(
        &self,
        t: &Arc<Theme>,
        f: model::Field,
        plain: AnyElement,
    ) -> AnyElement {
        let Some(form) = self.pane_form() else {
            return plain;
        };
        let Some((_, value)) = form.fields.iter().find(|(x, _)| *x == f) else {
            return plain;
        };
        let focus = form.focused();
        let focus_it = self.settings_click(move |app, _| {
            if let Some(form) = app.settings_ui.form.as_mut() {
                form.focus_on(f);
            }
        });
        let control = if f.choice() {
            chips(
                t,
                form.choices(f).into_iter().map(|(o, label)| {
                    let on = *value == o;
                    let pick = self.settings_click(move |app, _| {
                        if let Some(form) = app.settings_ui.form.as_mut() {
                            form.focus_on(f);
                            form.pick(f, &o);
                        }
                    });
                    (SharedString::from(label), on, focus == f && on, pick)
                }),
            )
        } else {
            text_box_at(
                t,
                value,
                form.placeholder(f),
                focus == f,
                f.multiline(),
                Some(self.settings_editing(form)),
            )
        };
        let input = div()
            .id(SharedString::from(format!("settings-form-{}", f.label())))
            .flex_1()
            .min_w_0()
            .when(f.mono(), |d| d.font(t.fonts.mono.clone()))
            .on_click(focus_it)
            .child(control);
        let browse = matches!(f, model::Field::Launch | model::Field::Locator).then(|| {
            let browse = self.settings_click(move |app, cx| app.settings_browse(f, cx));
            div().ml(px(8.0)).flex_none().child(
                Button::new(
                    t,
                    SharedString::from(format!("settings-browse-{}", f.label())),
                    "Browse…",
                )
                .kind(ButtonKind::Secondary)
                .on_click(move |e, w, cx| browse(e, w, cx)),
            )
        });
        div()
            .flex()
            .flex_row()
            .items_start()
            .w_full()
            .child(input)
            .children(browse)
            .into_any_element()
    }

    /// Where the item's buttons go: Save / Cancel and the error while a form is open.
    pub(super) fn settings_footer(
        &self,
        t: &Arc<Theme>,
        buttons: impl FnOnce() -> AnyElement,
    ) -> AnyElement {
        let Some(form) = self.pane_form() else {
            return buttons();
        };
        let c = &t.c;
        let error = form.error.as_ref().map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .child(format!("{}: {}", form.label(e.field), e.message))
        });
        let cancel =
            self.settings_click(|app, cx| app.drop_form(crate::confirm::OpenForm::Settings, cx));
        let submit = self.settings_click(|app, cx| app.settings_submit(cx));
        let save = if self.settings_fresh() {
            "Create"
        } else {
            "Save"
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(error)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg3))
                            .child("Tab moves between fields · ⇧⏎ new line · ⌃G your editor"),
                    )
                    .child(
                        Button::new(t, "settings-form-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(move |e, w, cx| cancel(e, w, cx)),
                    )
                    .child(
                        Button::new(
                            t,
                            "settings-form-save",
                            if form.submitting { "Saving…" } else { save },
                        )
                        .kind(ButtonKind::Primary)
                        .disabled(form.submitting)
                        .shortcut(key("⏎", "⏎"))
                        .on_click(move |e, w, cx| submit(e, w, cx)),
                    ),
            )
            .into_any_element()
    }
}

/// `balanced` as `Balanced`.
fn capitalized(s: &str) -> String {
    let mut letters = s.chars();
    letters.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + letters.as_str()
    })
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

/// The placeholders that fit what is typed after an open `{{` (`part`), as (name, help), with
/// the `at`-th picked: the one Tab completes. `None` when nothing fits.
pub(crate) fn placeholder_hints<'a>(
    t: &Arc<Theme>,
    part: &str,
    names: impl Iterator<Item = (&'a str, &'a str)>,
    at: usize,
) -> Option<AnyElement> {
    const SHOWN: usize = 6;
    let c = &t.c;
    let fits: Vec<(&str, &str)> = names.filter(|(n, _)| n.starts_with(part)).collect();
    let at = at.min(fits.len().saturating_sub(1));
    let more = fits.len().saturating_sub(SHOWN);
    // The rows scroll so the picked one stays on show.
    let rows = fits
        .iter()
        .enumerate()
        .skip(at.saturating_sub(SHOWN - 1))
        .take(SHOWN)
        .map(|(row, (name, help))| {
            let i = usize::from(row != at);
            div()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .px(px(8.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .when(i == 0, |d| d.bg(hsla(c.sel)))
                .child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_color(hsla(if i == 0 { c.fg } else { c.fg2 }))
                        .child(format!("{{{{{name}}}}}")),
                )
                .child(div().text_color(hsla(c.fg3)).child((*help).to_owned()))
        });
    (!fits.is_empty()).then(|| {
        div()
            .flex()
            .flex_col()
            .p(px(4.0))
            .rounded(px(t.radii.input))
            .border_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .text_size(px(12.0))
            .children(rows)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(2.0))
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child(if more > 0 {
                        format!("↑ ↓ pick · ⇥ completes · {more} more")
                    } else {
                        "↑ ↓ pick · ⇥ completes".to_owned()
                    }),
            )
            .into_any_element()
    })
}

/// A template body as code.
pub(crate) fn code_block(t: &Arc<Theme>, text: &str) -> AnyElement {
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

/// A value that moves on to the next choice when clicked (a popup button, macOS style).
pub(crate) fn choice_pill(
    t: &Arc<Theme>,
    id: impl Into<gpui::ElementId>,
    label: &str,
    on: crate::agents::OnClick,
) -> AnyElement {
    let c = &t.c;
    div()
        .id(id)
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
        .on_click(on)
        .child(div().text_color(hsla(c.fg)).child(label.to_owned()))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(hsla(c.fg3))
                .child("⌃⌄"),
        )
        .into_any_element()
}

/// Each section's icon in the side list, after the design's `SET_SECTIONS`.
fn section_icon(i: usize) -> Glyph {
    const ICONS: [Glyph; 10] = [
        path::SETTINGS,
        path::ROCKET,
        path::SESSIONS,
        path::KEYBOARD,
        path::THEME,
        path::DATABASE,
        path::TAG,
        path::MERGE,
        path::DOC,
        path::AGENTS,
    ];
    ICONS.get(i).copied().unwrap_or(path::SETTINGS)
}
