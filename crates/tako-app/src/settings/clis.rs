//! Settings, Agent CLIs: the list with each CLI's logo and whether it is installed, and the
//! chosen CLI in three parts: the commands that start it, the screen patterns Tako watches for,
//! and its transcript. Editing adds the logo (an image of your own, or Tako's icon) and says
//! what differs from the built-in.

use std::path::Path;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, ExternalPaths, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement as _, Keystroke, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, div, px,
};

use super::model::{self, Adapter, Field, Form};
use super::panes::BUILTIN_CLIS;
use crate::agents::{OnClick, mono_pill, pill};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::cli_logo::{self, CliLogo};
use crate::components::feedback::StateView;
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// How Tako starts a session and picks one up again.
const COMMANDS: [Field; 3] = [Field::Launch, Field::Resume, Field::Strategy];
/// What Tako watches for on the CLI's screen.
const PATTERNS: [Field; 5] = [
    Field::Idle,
    Field::Permission,
    Field::Clear,
    Field::ResumePattern,
    Field::Interrupt,
];
/// Where the conversation file is and how it is read.
const TRANSCRIPT: [Field; 2] = [Field::Locator, Field::Format];
/// The words a command fills in for each run.
const TOKENS: [&str; 3] = ["{model}", "{args}", "{resume_token}"];

/// A field's name and what it is for, as this page says them.
fn words(field: Field) -> (&'static str, &'static str) {
    match field {
        Field::Launch => ("Launch", "Starts a new session"),
        Field::Resume => ("Resume", "Continues an earlier one"),
        Field::Strategy => ("Resume token", "How Tako knows which session to continue"),
        Field::Idle => ("Idle", "It's waiting for input"),
        Field::Permission => ("Permission", "It asks for approval"),
        Field::Clear => ("Clear", "The conversation was cleared"),
        Field::ResumePattern => ("Resume pattern", "Reads the token from the screen"),
        Field::Interrupt => ("Interrupt key", "Stops what it is doing"),
        Field::Locator => ("Location", "Where its transcript is"),
        Field::Format => ("Format", "How its transcript is read"),
        _ => ("Name", "Shown in lists"),
    }
}

/// A resume strategy in a word, and what it means.
fn strategy(code: &str) -> (&'static str, &'static str) {
    match code {
        "flag" => (
            "Flag",
            "Tako picks the token and passes it on the command line",
        ),
        "capture" => (
            "Capture",
            "The CLI prints its own token and Tako reads it from the screen",
        ),
        _ => ("None", "Sessions of this CLI can't be continued"),
    }
}

/// The `{word}` parts of a command, as byte ranges.
fn tokens(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut out = Vec::new();
    let mut open = None;
    for (i, c) in text.char_indices() {
        match (c, open) {
            ('{', _) => open = Some(i),
            ('}', Some(start)) => {
                let word = &text[start + 1..i];
                if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.push(start..i + 1);
                }
                open = None;
            }
            (c, Some(_)) if c.is_whitespace() => open = None,
            _ => {}
        }
    }
    out
}

/// A CLI's own image while a form is open: what the form chose, else what is saved.
fn logo_shown<'a>(form: Option<&'a Form>, saved: &'a str) -> Option<&'a str> {
    match form.and_then(|f| f.logo.as_ref()) {
        Some(chosen) => chosen.as_deref(),
        None => Some(saved).filter(|s| !s.is_empty()),
    }
}

impl TakoApp {
    /// A keystroke while the CLI filter takes keys; true when used.
    pub(crate) fn cli_filter_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let ui = &mut self.settings_ui;
        if ui.cli_caret.key(&mut ui.cli_filter, ks, false).is_some() {
            cx.notify();
            return true;
        }
        if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let text = crate::keys::paste_text(&text, false);
                ui.cli_caret.insert(&mut ui.cli_filter, &text, Some(60));
            }
            cx.notify();
            return true;
        }
        let m = ks.modifiers;
        match ks.key.as_str() {
            "escape" => {
                ui.cli_filter.clear();
                ui.cli_caret.reset();
                ui.cli_filtering = false;
            }
            "enter" | "tab" | "down" => ui.cli_filtering = false,
            "space" => ui.cli_caret.insert(&mut ui.cli_filter, " ", Some(60)),
            k => match crate::keys::typed(ks) {
                Some(c) => ui.cli_caret.insert(&mut ui.cli_filter, c, Some(60)),
                // Quit and close-window go on to their bindings; other shortcuts wait.
                None if m.platform || m.control || m.alt => return matches!(k, "q" | "w"),
                None => {}
            },
        }
        cx.notify();
        true
    }

    /// The logo of the CLI with this id or code, for any screen that names one.
    pub(crate) fn cli_logo(&self, id_or_code: &str) -> CliLogo {
        let text = |a: &serde_json::Value, k: &str| {
            a.get(k)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let row = self.store.setup.as_deref().and_then(|s| {
            s.cli_adapters
                .iter()
                .find(|a| text(a, "id") == id_or_code || text(a, "code") == id_or_code)
        });
        match row {
            Some(a) => CliLogo::new(&text(a, "code"), &text(a, "name"), Some(&text(a, "logo"))),
            None => CliLogo::new(id_or_code, id_or_code, None),
        }
    }

    /// Browse…: picks an image for the open CLI form's logo.
    pub(super) fn settings_browse_logo(&mut self, cx: &mut Context<Self>) {
        self.browse(true, "Use as logo", cx, |app, picked, _| {
            app.settings_take_logo(Path::new(&picked));
        });
    }

    /// Keeps a copy of the image at `from` and puts it in the open CLI form. A file that can't
    /// be a logo is said in the form's error line.
    pub(super) fn settings_take_logo(&mut self, from: &Path) {
        let code = self.chosen_adapter().map(|a| a.code).unwrap_or_default();
        let Some(form) = self.settings_ui.form.as_mut() else {
            return;
        };
        let code = match form.get(Field::Code) {
            "" => code,
            typed => typed.to_owned(),
        };
        match cli_logo::import(&code, from) {
            Ok(name) => {
                form.logo = Some(Some(name));
                form.error = None;
            }
            Err(message) => {
                form.error = Some(model::Invalid {
                    field: Field::Name,
                    message,
                });
            }
        }
    }

    /// The names of the agents that run on the CLI `id`, shortened past three.
    fn cli_used_by(&self, id: &str) -> Option<String> {
        let text = |a: &serde_json::Value, k: &str| {
            a.get(k)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let setup = self.store.setup.as_deref()?;
        let names: Vec<String> = setup
            .agents
            .iter()
            .filter(|a| text(a, "cli_adapter_id") == id)
            .filter(|a| a.get("archived_at").is_none_or(serde_json::Value::is_null))
            .map(|a| text(a, "name"))
            .collect();
        Some(match names.as_slice() {
            [] => return None,
            [a] => format!("Used by {a}"),
            [a, b] => format!("Used by {a} and {b}"),
            [a, b, rest @ ..] => format!("Used by {a}, {b} and {} more", rest.len()),
        })
    }

    /// Agent CLIs: the list on the left, the chosen CLI on the right.
    pub(super) fn settings_clis_view(&self, t: &Arc<Theme>) -> AnyElement {
        let all = self.settings_adapters();
        let chosen = self.chosen_adapter();
        let form = self.pane_form();
        let detail = match (&chosen, form) {
            (Some(a), _) => self.cli_detail(t, a, form),
            // A new CLI can be written with none on the list.
            (None, Some(form)) => self.cli_detail(t, &Adapter::default(), Some(form)),
            (None, None) if self.settings_ui.cli_filter.is_empty() => {
                return StateView::empty(
                    t,
                    "No agent CLIs",
                    format!(
                        "Press {} to add one.",
                        self.keys_of("settings.new@settings")
                    ),
                )
                .into_any_element();
            }
            (None, None) => div()
                .flex_1()
                .text_color(hsla(t.c.fg2))
                .child("No CLI matches the filter. Press / and Escape to clear it.")
                .into_any_element(),
        };
        div()
            .flex()
            .flex_row()
            // A narrow window puts the chosen CLI under the list.
            .flex_wrap()
            .items_start()
            .gap(px(14.0))
            .child(self.cli_list(t, &all, chosen.as_ref()))
            .child(detail)
            .into_any_element()
    }

    /// The list: a filter, then Tako's own CLIs and yours, each with its logo and whether its
    /// program is installed.
    fn cli_list(&self, t: &Arc<Theme>, all: &[Adapter], chosen: Option<&Adapter>) -> AnyElement {
        let c = &t.c;
        let ui = &self.settings_ui;
        let typing = ui.cli_filtering;
        let start = self.settings_click(|app, _| {
            app.settings_ui.cli_filtering = true;
        });
        let filter = div()
            .id("settings-cli-filter")
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .h(px(32.0))
            .px(px(9.0))
            .rounded(px(t.radii.input))
            .bg(hsla(c.content))
            .border_1()
            .border_color(hsla(if typing { c.accent_ring } else { c.line2 }))
            .cursor_text()
            .on_click(start)
            .child(Icon::new(path::SEARCH, c.fg3).size(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(if typing && !ui.cli_filter.is_empty() {
                        let edit = crate::new_task::Editing::of(
                            ui.cli_caret,
                            ui.weak.clone(),
                            |app, at, extend| {
                                let ui = &mut app.settings_ui;
                                ui.cli_caret.place(&ui.cli_filter, at, extend);
                            },
                        );
                        crate::new_task::edited_text(t, &ui.cli_filter, edit)
                    } else if ui.cli_filter.is_empty() {
                        let caret = div().w(px(1.5)).h(px(14.0)).bg(hsla(c.accent_fg));
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .text_color(hsla(c.fg3))
                            .when(typing, |d| d.child(caret))
                            .child("Filter")
                            .into_any_element()
                    } else {
                        div()
                            .truncate()
                            .child(ui.cli_filter.clone())
                            .into_any_element()
                    }),
            )
            .when(!typing, |d| {
                d.child(Kbd::new(t, self.keys_of("settings.find@settings")))
            });
        let group = |label: &'static str| {
            div()
                .px(px(8.0))
                .pt(px(10.0))
                .pb(px(3.0))
                .text_size(px(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg2))
                .child(label)
        };
        let ready = all.iter().filter(|a| !a.installed_at.is_empty()).count();
        let count = div()
            .px(px(8.0))
            .pt(px(8.0))
            .text_size(px(t.sizes.small))
            .text_color(hsla(c.fg2))
            .child(format!(
                "{ready} of {} installed on this computer",
                all.len()
            ));
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(filter)
            .when(!all.is_empty(), |d| d.child(count));
        let mut own_started = false;
        for (i, a) in all.iter().enumerate() {
            let builtin = BUILTIN_CLIS.contains(&a.code.as_str());
            if i == 0 && builtin {
                list = list.child(group("Built-in"));
            }
            if !builtin && !own_started {
                own_started = true;
                list = list.child(group("Your own"));
            }
            let on = chosen.is_some_and(|x| x.id == a.id);
            let id = a.id.clone();
            let pick =
                self.settings_click(move |app, _| app.settings_ui.adapter = Some(id.clone()));
            let installed = !a.installed_at.is_empty();
            // Told apart by shape as well as colour: a filled dot, or a hollow ring.
            let dot = div()
                .flex_none()
                .size(px(8.0))
                .rounded_full()
                .when(installed, |d| d.bg(hsla(c.green)))
                .when(!installed, |d| d.border_2().border_color(hsla(c.orange)));
            let state = match (a.archived, installed) {
                (true, _) => "Archived",
                (_, true) => "Installed",
                _ => "Not installed",
            };
            let row = div()
                .id(("settings-cli", i))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .p(px(7.0))
                .rounded(px(t.radii.control))
                .when(on, |d| d.bg(hsla(c.accent_soft)))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .cursor_pointer()
                .on_click(pick)
                .child(CliLogo::new(&a.code, &a.name, Some(&a.logo)).size(34.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                                .truncate()
                                .child(a.name.clone()),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(t.sizes.small))
                                .text_color(hsla(if installed || a.archived {
                                    c.fg2
                                } else {
                                    c.orange
                                }))
                                .child(dot)
                                .child(div().flex_1().min_w_0().truncate().child(state))
                                .child(
                                    div()
                                        .flex_none()
                                        .font(t.fonts.mono.clone())
                                        .text_size(px(11.0))
                                        .text_color(hsla(c.fg2))
                                        .child(a.code.clone()),
                                ),
                        ),
                );
            list = list.child(div().child(row).children(self.settings_ui.reveal.mark(on)));
        }
        if all.is_empty() {
            list = list.child(
                div()
                    .p(px(8.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg2))
                    .child("No CLI matches."),
            );
        }
        let add = self.settings_click(|app, cx| app.settings_new(cx));
        list = list.child(
            div()
                .id("settings-cli-add")
                .mt(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(6.0))
                .h(px(32.0))
                .rounded(px(t.radii.control))
                .border_1()
                .border_dashed()
                .border_color(hsla(c.line2))
                .text_color(hsla(c.fg2))
                .hover(|s| s.bg(hsla(c.hover)))
                .cursor_pointer()
                .on_click(add)
                .child("+ Add a CLI")
                .child(Kbd::new(t, self.keys_of("settings.new@settings"))),
        );
        card(t)
            .w(px(250.0))
            .flex_none()
            .p(px(8.0))
            .child(list)
            .into_any_element()
    }

    /// The chosen CLI: its head (or, while it is edited, its logo and name), then the three
    /// parts.
    fn cli_detail(&self, t: &Arc<Theme>, a: &Adapter, form: Option<&Form>) -> AnyElement {
        let c = &t.c;
        let builtin = BUILTIN_CLIS.contains(&a.code.as_str()) && !self.settings_fresh();
        let editing = form.is_some();
        let value = |f: Field| form.map_or_else(|| a.get(f), |x| x.get(f)).to_owned();
        // What Tako ships for a field, when what is set (or typed) differs.
        let shipped = |f: Field| {
            a.shipped
                .iter()
                .find(|(x, v)| *x == f && *v != value(f))
                .map(|(_, v)| v.clone())
                .filter(|_| builtin)
        };
        let row = |f: Field, first: bool| {
            let (label, help) = words(f);
            let was = shipped(f);
            let control = if editing {
                self.cli_edit_control(t, f, &value(f), was.clone())
            } else {
                self.cli_value(t, f, &value(f))
            };
            let tag = was.is_some().then(|| pill(t, "Changed", c.orange));
            field_row(t, label, help, tag, control, first)
        };
        let rows = |fields: &[Field]| -> Vec<AnyElement> {
            fields
                .iter()
                .enumerate()
                .map(|(i, f)| row(*f, i == 0))
                .collect()
        };

        let commands = card(t)
            .child(section_head(
                t,
                "Commands",
                if editing {
                    "Empty fields are left out."
                } else {
                    "How Tako starts a session and picks one up again. The highlighted words \
                     are filled in for each run."
                }
                .into(),
                None,
            ))
            .children(rows(&COMMANDS));

        let set = PATTERNS.iter().filter(|f| !value(**f).is_empty()).count();
        let changed = PATTERNS.iter().filter(|f| shipped(**f).is_some()).count();
        let patterns_open = editing || !self.settings_ui.cli_patterns_shut;
        let patterns_note = match (patterns_open, changed) {
            (true, _) => "Regular expressions Tako reads from the terminal.".to_owned(),
            (false, 0) => format!("{set} of 5 set · tell Tako when the CLI waits, asks or clears"),
            (false, n) => format!("{set} of 5 set · {n} changed from the built-in"),
        };
        let toggle_patterns = (!editing).then(|| {
            let on = self.settings_click(|app, _| {
                app.settings_ui.cli_patterns_shut = !app.settings_ui.cli_patterns_shut;
            });
            fold_button(
                t,
                "settings-cli-patterns",
                patterns_open,
                self.keys_of("settings.patterns@settings"),
                on,
            )
        });
        let patterns = card(t)
            .child(section_head(
                t,
                "Screen patterns",
                patterns_note.into(),
                toggle_patterns,
            ))
            .when(patterns_open, |d| d.children(rows(&PATTERNS)));

        let transcript_open = editing || self.settings_ui.cli_transcript_open;
        let transcript_note = if transcript_open {
            "Where the conversation file is and how it is read.".to_owned()
        } else {
            format!(
                "Where the conversation file is and how it is read · {}",
                value(Field::Format)
            )
        };
        let toggle_transcript = (!editing).then(|| {
            let on = self.settings_click(|app, _| {
                app.settings_ui.cli_transcript_open = !app.settings_ui.cli_transcript_open;
            });
            fold_button(
                t,
                "settings-cli-transcript",
                transcript_open,
                self.keys_of("settings.transcript@settings"),
                on,
            )
        });
        let transcript = card(t)
            .child(section_head(
                t,
                "Transcript",
                transcript_note.into(),
                toggle_transcript,
            ))
            .when(transcript_open, |d| d.children(rows(&TRANSCRIPT)));

        let head = match form {
            Some(form) => self.cli_identity(t, a, form),
            None => self.cli_head(t, a, builtin),
        };
        let changes = form.filter(|_| !self.settings_fresh()).map(|form| {
            let mut names: Vec<&str> = form
                .fields
                .iter()
                .filter(|(f, v)| a.get(*f) != v.trim())
                .map(|(f, _)| words(*f).0)
                .collect();
            if form.logo.is_some() {
                names.insert(0, "Logo");
            }
            let text = match names.len() {
                0 => "No changes yet".to_owned(),
                1 => format!("1 change · {}", names[0]),
                n => format!("{n} changes · {}", names.join(", ")),
            };
            div()
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg2))
                .child(text)
        });
        let test = self.settings_click(|app, cx| app.settings_test_adapter(cx));
        let test_button = Button::new(t, "settings-test", "Test launch")
            .kind(ButtonKind::Secondary)
            .shortcut(self.keys_of("settings.test@settings"))
            .on_click(move |e, w, cx| test(e, w, cx))
            .into_any_element();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(300.0))
            .gap(px(12.0))
            .child(head)
            .child(commands)
            .child(patterns)
            .child(transcript)
            .children(changes)
            .child(self.settings_footer(t, || {
                self.settings_buttons(t, builtin, a.archived, Some(test_button))
            }))
            .into_any_element()
    }

    /// The chosen CLI's head: logo, name, whether it is installed and where, who uses it.
    fn cli_head(&self, t: &Arc<Theme>, a: &Adapter, builtin: bool) -> AnyElement {
        let c = &t.c;
        let installed = !a.installed_at.is_empty();
        let status = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .px(px(7.0))
            .py(px(1.0))
            .rounded(px(t.radii.chip))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .when(installed, |d| {
                d.bg(wash(c.green, 0.14))
                    .text_color(hsla(c.green))
                    .child(Icon::new(path::CHECK, c.green).size(12.0))
                    .child("Installed")
            })
            .when(!installed, |d| {
                d.bg(wash(c.orange, 0.14))
                    .text_color(hsla(c.orange))
                    .child(Icon::new(path::ALERT, c.orange).size(12.0))
                    .child("Not installed")
            });
        let tested = self
            .store
            .adapter_tests
            .iter()
            .find(|(code, _)| *code == a.code)
            .map(|(_, test)| test);
        let facts = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.0))
            .gap_y(px(4.0))
            .text_size(px(12.5))
            .text_color(hsla(c.fg2))
            .child(status)
            .when(installed, |d| {
                d.child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_size(px(12.0))
                        .child(a.installed_at.clone()),
                )
            })
            .when(!installed, |d| {
                d.child("Its program isn't on PATH, so sessions with it can't start.")
            })
            .children(tested.map(|test| {
                if test.ok {
                    format!("Answered: {}", test.output)
                } else {
                    format!("Last test failed: {}", test.output)
                }
            }))
            .children(self.cli_used_by(&a.id));
        card(t)
            .flex_row()
            .items_center()
            .gap(px(16.0))
            .py(px(16.0))
            .child(CliLogo::new(&a.code, &a.name, Some(&a.logo)).size(64.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(19.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(hsla(c.fg))
                                    .child(a.name.clone()),
                            )
                            .child(mono_pill(t, &a.code))
                            .when(builtin, |d| d.child(pill(t, "Built-in", c.blue)))
                            .when(a.archived, |d| d.child(pill(t, "Archived", c.gray))),
                    )
                    .child(facts),
            )
            .into_any_element()
    }

    /// While a CLI is edited: its logo with Browse… and a place to drop an image, its name
    /// (and for a new one its code), and how the logo looks small.
    fn cli_identity(&self, t: &Arc<Theme>, a: &Adapter, form: &Form) -> AnyElement {
        let c = &t.c;
        let code = match form.get(Field::Code) {
            "" => a.code.as_str(),
            typed => typed,
        };
        let name = form.get(Field::Name);
        let shown = logo_shown(Some(form), &a.logo);
        let own = shown.is_some();
        let logo = |size: f32| CliLogo::new(code, name, shown).size(size);
        let browse = self.settings_click(|app, cx| app.settings_browse_logo(cx));
        let default = self.settings_click(|app, _| {
            if let Some(form) = app.settings_ui.form.as_mut() {
                form.logo = Some(None);
            }
        });
        let weak = self.settings_ui.weak.clone();
        let drop_zone = div()
            .id("settings-cli-logo")
            .flex()
            .flex_row()
            .flex_1()
            .min_w(px(280.0))
            .items_center()
            .gap(px(14.0))
            .p(px(14.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.content))
            .border_1()
            .border_dashed()
            .border_color(hsla(c.line2))
            .drag_over::<ExternalPaths>(|style, _, _, _| style.border_color(gpui::blue()))
            .on_drop(move |dropped: &ExternalPaths, _, cx| {
                let Some((this, from)) = weak.as_ref().zip(dropped.paths().first()) else {
                    return;
                };
                let _gone = this.update(cx, |app, cx| {
                    app.settings_take_logo(from);
                    cx.notify();
                });
            })
            .child(logo(72.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.0))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(c.fg))
                            .child(if own {
                                "Your image"
                            } else {
                                "Tako's icon for this CLI"
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(t.sizes.small))
                            .text_color(hsla(c.fg2))
                            .child(
                                "Drop an image here or browse for one: PNG, JPG, SVG or WebP, \
                                 up to 1 MB. Square works best. Tako keeps its own copy.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(8.0))
                            .pt(px(6.0))
                            .child(
                                Button::new(t, "settings-logo-browse", "Browse…")
                                    .kind(ButtonKind::Secondary)
                                    .on_click(move |e, w, cx| browse(e, w, cx)),
                            )
                            .child(
                                Button::new(t, "settings-logo-default", "Use Tako's icon")
                                    .kind(ButtonKind::Secondary)
                                    .disabled(!own)
                                    .on_click(move |e, w, cx| default(e, w, cx)),
                            ),
                    ),
            );
        let label = |text: &'static str| {
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(hsla(c.fg))
                .child(text)
        };
        let blank = || div().into_any_element();
        let has_code = form.fields.iter().any(|(f, _)| *f == Field::Code);
        let names = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(240.0))
            .gap(px(6.0))
            .child(label("Name"))
            .child(self.settings_cell(t, Field::Name, blank()))
            .when(has_code, |d| {
                d.child(label("Code").mt(px(6.0))).child(self.settings_cell(
                    t,
                    Field::Code,
                    blank(),
                ))
            })
            .child(label("How it will look").mt(px(6.0)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .text_size(px(t.sizes.small))
                    .text_color(hsla(c.fg2))
                    .child(logo(34.0))
                    .child("Lists")
                    .child(div().w(px(8.0)))
                    .child(logo(18.0))
                    .child("Agents and sessions"),
            );
        card(t)
            .py(px(14.0))
            .child(
                div()
                    .pb(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(if self.settings_fresh() {
                        "New CLI: logo and name"
                    } else {
                        "Logo and name"
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_start()
                    .gap(px(16.0))
                    .child(drop_zone)
                    .child(names),
            )
            .into_any_element()
    }

    /// A field as it reads: the value in full, a command's filled-in words highlighted, and a
    /// button that copies it.
    fn cli_value(&self, t: &Arc<Theme>, f: Field, value: &str) -> AnyElement {
        let c = &t.c;
        if f == Field::Strategy {
            let (name, what) = strategy(value);
            return div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .py(px(2.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg))
                        .child(name),
                )
                .child(div().text_color(hsla(c.fg2)).child(what))
                .into_any_element();
        }
        if value.is_empty() {
            return div()
                .flex_1()
                .py(px(6.0))
                .text_color(hsla(c.fg3))
                .child("Not set")
                .into_any_element();
        }
        let marked = tokens(value).into_iter().map(|range| {
            let style = HighlightStyle {
                background_color: Some(wash(c.accent, 0.18)),
                color: Some(hsla(c.accent_fg)),
                ..HighlightStyle::default()
            };
            (range, style)
        });
        let text = StyledText::new(value.to_owned()).with_highlights(marked);
        let copied = value.to_owned();
        let copy = self.settings_click(move |app, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            app.toast("Copied".into(), cx);
        });
        div()
            .flex()
            .flex_row()
            .items_start()
            .flex_1()
            .min_w_0()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(t.radii.input))
                    .bg(hsla(c.content))
                    .border_1()
                    .border_color(hsla(c.line))
                    .font(t.fonts.mono.clone())
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg))
                    .child(text),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "settings-cli-copy-{}",
                        f.label()
                    )))
                    .flex_none()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(t.radii.input))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg2))
                    .hover(|s| s.bg(hsla(c.hover)))
                    .cursor_pointer()
                    .on_click(copy)
                    .child("Copy"),
            )
            .into_any_element()
    }

    /// A field while it is edited: its input, the words a command can take, and for a built-in
    /// a way back to what Tako ships.
    fn cli_edit_control(
        &self,
        t: &Arc<Theme>,
        f: Field,
        value: &str,
        shipped: Option<String>,
    ) -> AnyElement {
        let c = &t.c;
        let focused = self.pane_form().is_some_and(|form| form.focused() == f);
        let input = if f == Field::Strategy {
            let mut choices = div().flex().flex_col().gap(px(6.0));
            for code in model::STRATEGIES {
                let (name, what) = strategy(code);
                let on = value == code;
                let pick = self.settings_click(move |app, _| {
                    if let Some(form) = app.settings_ui.form.as_mut() {
                        form.focus_on(Field::Strategy);
                        form.pick(Field::Strategy, code);
                    }
                });
                let mark = div()
                    .flex_none()
                    .mt(px(3.0))
                    .size(px(12.0))
                    .rounded_full()
                    .border_1()
                    .border_color(hsla(if on { c.accent } else { c.fg3 }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(on, |d| {
                        d.child(div().size(px(6.0)).rounded_full().bg(hsla(c.accent)))
                    });
                choices = choices.child(
                    div()
                        .id(SharedString::from(format!("settings-cli-strategy-{code}")))
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(10.0))
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(t.radii.input))
                        .border_1()
                        .border_color(hsla(match (on, focused) {
                            (true, true) => c.accent_ring,
                            (true, false) => c.accent,
                            _ => c.line2,
                        }))
                        .bg(if on {
                            hsla(c.accent_soft)
                        } else {
                            hsla(c.content)
                        })
                        .cursor_pointer()
                        .on_click(pick)
                        .child(mark)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .min_w_0()
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(c.fg))
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_size(px(t.sizes.small))
                                        .text_color(hsla(c.fg2))
                                        .child(what),
                                ),
                        ),
                );
            }
            choices.into_any_element()
        } else {
            self.settings_cell(t, f, div().into_any_element())
        };
        let insert = matches!(f, Field::Launch | Field::Resume).then(|| {
            let mut chips = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.fg2))
                .child("Insert");
            for token in TOKENS {
                let add = self.settings_click(move |app, _| {
                    if let Some(form) = app.settings_ui.form.as_mut() {
                        // At the caret when the field has it; else at its end.
                        form.focus_on(f);
                        form.type_text(token);
                    }
                });
                chips = chips.child(small(
                    t,
                    SharedString::from(format!("settings-cli-token-{}-{token}", f.label())),
                    token,
                    true,
                    add,
                ));
            }
            chips
        });
        let back = shipped.map(|was| {
            let put = self.settings_click(move |app, _| {
                if let Some(form) = app.settings_ui.form.as_mut() {
                    form.focus_on(f);
                    form.set(f, was.clone());
                    form.caret.reset();
                }
            });
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .text_size(px(t.sizes.small))
                .text_color(hsla(c.orange))
                .child("Changed from the built-in")
                .child(small(
                    t,
                    SharedString::from(format!("settings-cli-back-{}", f.label())),
                    "Put back",
                    false,
                    put,
                ))
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.0))
            .child(input)
            .children(insert)
            .children(back)
            .into_any_element()
    }
}

/// A card of this page.
fn card(t: &Arc<Theme>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

/// A part's title, the line under it, and its Show or Hide button.
fn section_head(
    t: &Arc<Theme>,
    title: &'static str,
    note: SharedString,
    button: Option<AnyElement>,
) -> AnyElement {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg2))
                        .child(note),
                ),
        )
        .children(button)
        .into_any_element()
}

/// One field: its name and what it is for on the left, its value or input on the right.
fn field_row(
    t: &Arc<Theme>,
    label: &'static str,
    help: &'static str,
    tag: Option<AnyElement>,
    control: AnyElement,
    first: bool,
) -> AnyElement {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_start()
        .gap_x(px(16.0))
        .gap_y(px(6.0))
        .py(px(11.0))
        .mt(px(if first { 10.0 } else { 0.0 }))
        .border_t_1()
        .border_color(hsla(c.line))
        .child(
            div()
                .flex()
                .flex_col()
                .w(px(180.0))
                .flex_none()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(c.fg))
                                .child(label),
                        )
                        .children(tag),
                )
                .child(
                    div()
                        .text_size(px(t.sizes.small))
                        .text_color(hsla(c.fg2))
                        .child(help),
                ),
        )
        .child(div().flex().flex_1().min_w(px(220.0)).child(control))
        .into_any_element()
}

/// The Show or Hide button of a part that folds.
fn fold_button(
    t: &Arc<Theme>,
    id: &'static str,
    open: bool,
    key: String,
    on: OnClick,
) -> AnyElement {
    Button::new(t, id, if open { "Hide" } else { "Show" })
        .kind(ButtonKind::Secondary)
        .shortcut(key)
        .on_click(move |e, w, cx| on(e, w, cx))
        .into_any_element()
}

/// A small button under a field; `mono` for a word that goes into a command.
fn small(
    t: &Arc<Theme>,
    id: SharedString,
    label: &'static str,
    mono: bool,
    on: OnClick,
) -> AnyElement {
    let c = &t.c;
    div()
        .id(id)
        .px(px(8.0))
        .py(px(2.0))
        .rounded(px(t.radii.input))
        .bg(hsla(c.raised2))
        .border_1()
        .border_color(hsla(c.line2))
        .text_size(px(11.5))
        .text_color(hsla(c.fg))
        .when(mono, |d| d.font(t.fonts.mono.clone()))
        .hover(|s| s.bg(hsla(c.hover)))
        .cursor_pointer()
        .on_click(on)
        .child(label)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commands_filled_in_words_are_found() {
        let text = "claude --session-id {resume_token} {args} {not a token} {} x{model}";
        let found: Vec<&str> = tokens(text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(found, ["{resume_token}", "{args}", "{model}"]);
        assert!(tokens("(?m)^\\s*[>❯]{2,}").is_empty());
    }

    #[test]
    fn a_form_decides_the_logo_until_it_is_saved() {
        let mut form = Form::new_adapter(None);
        assert_eq!(logo_shown(Some(&form), "saved.png"), Some("saved.png"));
        assert_eq!(logo_shown(Some(&form), ""), None);
        form.logo = Some(Some("new.png".into()));
        assert_eq!(logo_shown(Some(&form), "saved.png"), Some("new.png"));
        form.logo = Some(None);
        assert_eq!(logo_shown(Some(&form), "saved.png"), None);
        assert_eq!(logo_shown(None, "saved.png"), Some("saved.png"));
    }

    #[test]
    fn every_field_of_the_page_has_its_words() {
        let all = COMMANDS.iter().chain(&PATTERNS).chain(&TRANSCRIPT);
        let mut seen = Vec::new();
        for f in all {
            let (label, help) = words(*f);
            assert!(!help.is_empty() && !seen.contains(&label), "{label}");
            seen.push(label);
        }
        assert_eq!(seen.len(), model::ADAPTER_FIELDS.len());
        assert_eq!(strategy("flag").0, "Flag");
        assert_eq!(strategy("capture").0, "Capture");
        assert_eq!(strategy("none").0, "None");
    }
}
