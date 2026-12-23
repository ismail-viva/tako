//! Ctrl+G in a text field: opens its text in your editor (`$EDITOR`) and puts it back when the
//! file is saved and closed. While the editor is open a sheet covers the window, so the field
//! can't change underneath; Esc goes on without waiting, and text saved after that goes to the
//! clipboard. The terminals' Insert mode never gets here: there the key is the agent's.

pub(crate) mod run;

use futures::channel::oneshot;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    Keystroke, SharedString, Styled as _, div, px,
};

use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, pop_shadow, wash};
use crate::keys::TextForm;
use crate::selection::SelectText as _;
use crate::workflow_handoffs::Typing;
use run::{Editor, Env, Outcome};

/// The command's name in the keybinding table.
pub(crate) const COMMAND: &str = "field.editor";

/// A text field of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// New task.
    NewTask,
    /// The command palette's query.
    Palette,
    /// The form on Projects.
    Project,
    /// The form on Agents.
    Agent,
    /// A form in Settings, or on a project's tabs.
    Setting,
    /// A workflow stage's field.
    Stage,
    /// A handoff's template.
    Handoff,
    /// The filter on Tasks.
    TaskFilter,
    /// The note on Needs you.
    Note,
    /// The search in Watch mode.
    WatchSearch,
    /// The search in a terminal.
    TerminalSearch,
}

impl Place {
    /// The file's name without its extension, which the editor shows.
    fn file(self) -> &'static str {
        match self {
            Self::NewTask => "task",
            Self::Palette => "command",
            Self::Project => "project",
            Self::Agent => "agent",
            Self::Setting => "setting",
            Self::Stage => "stage",
            Self::Handoff => "handoff",
            Self::TaskFilter => "filter",
            Self::Note => "note",
            Self::WatchSearch | Self::TerminalSearch => "search",
        }
    }
}

/// A one-line field that is only its text.
struct Line<'a>(&'a mut String);

impl TextForm for Line<'_> {
    fn type_text(&mut self, text: &str) {
        self.0.push_str(text);
    }
    fn field_text(&self) -> Option<String> {
        Some(self.0.clone())
    }
    fn clear_field(&mut self) {
        self.0.clear();
    }
}

/// A field's text, open in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FieldEdit {
    /// Which edit it is: an answer to an earlier one doesn't touch the field.
    id: u64,
    place: Place,
    /// The text as it went out.
    text: String,
    /// The editor's name.
    editor: String,
    /// Why it failed, once it has; the sheet stays to say so.
    failed: Option<SharedString>,
}

impl TakoApp {
    /// Runs `f` on the text field that has the keys, if one has them; the order is
    /// [`TakoApp::intercept`]'s.
    fn with_field<R>(&mut self, f: impl FnOnce(Place, &mut dyn TextForm) -> R) -> Option<R> {
        if self.confirm.is_some()
            || self.picker.is_some()
            || (self.inbox_edit.is_some() && self.on_inbox())
        {
            return None;
        }
        if let Some(form) = self.new_task.as_mut() {
            return (!form.submitting).then(|| f(Place::NewTask, form));
        }
        if let Some(p) = self.palette.as_mut() {
            return Some(f(Place::Palette, &mut Line(&mut p.query)));
        }
        if self.leader.is_some() {
            return None;
        }
        if self.on_projects()
            && let Some(form) = self.projects_ui.form.as_mut()
        {
            return (!form.submitting).then(|| f(Place::Project, form));
        }
        if self.on_agents()
            && let Some(form) = self.agents_ui.form.as_mut()
        {
            return (!form.submitting).then(|| f(Place::Agent, form));
        }
        if (self.on_settings() || self.on_projects()) && self.pane_form().is_some() {
            let form = self.settings_ui.form.as_mut()?;
            return (!form.submitting).then(|| f(Place::Setting, form));
        }
        if self.on_settings() && self.settings_ui.recording.is_some() {
            return None;
        }
        if self.on_workflows()
            && let Some(text) = self.workflows.typing.as_mut()
        {
            return Some(if self.workflows.mode == crate::workflows::Mode::Handoffs {
                f(Place::Handoff, &mut Typing(text))
            } else {
                f(Place::Stage, &mut Line(text))
            });
        }
        if self.tasks.typing && self.on_tasks() {
            let query = &mut self.tasks.filters.query;
            return Some(f(Place::TaskFilter, &mut Line(query)));
        }
        if self.needs.typing && self.on_needs() {
            return Some(f(Place::Note, &mut Typing(&mut self.needs.note)));
        }
        if self.on_watch() {
            let w = self.watch.as_mut().filter(|w| w.typing)?;
            return Some(f(Place::WatchSearch, &mut Line(&mut w.filters.search)));
        }
        if self.on_terminal() {
            let query = self.sessions.cur_mut()?.search.as_mut()?;
            return Some(f(Place::TerminalSearch, &mut Line(query)));
        }
        None
    }

    /// The field that has the keys: where it is, its text and whether it takes several lines.
    fn field_now(&mut self) -> Option<(Place, String, bool)> {
        self.with_field(|place, form| Some((place, form.field_text()?, form.multiline())))?
    }

    /// Whether `ks` opens a field in the editor and a field has the keys.
    pub(crate) fn is_field_editor_key(&mut self, ks: &Keystroke) -> bool {
        self.keymap.is_bound(ks, "global", COMMAND) && self.field_now().is_some()
    }

    /// Ctrl+G: opens the field's text in the editor.
    pub(crate) fn field_edit_open(&mut self, cx: &mut Context<Self>) {
        let Some((place, text, multiline)) = self.field_now() else {
            self.toast(
                "Go to a text field first, then open it in your editor".into(),
                cx,
            );
            return;
        };
        // Tests never start a real one.
        let editor = self.native.is_some().then(|| run::choose(&Env::read()));
        let (name, editor) = match editor {
            Some(Ok(e)) => (e.name.clone(), Some(e)),
            Some(Err(why)) => {
                self.toast(why, cx);
                return;
            }
            None => ("nvim".to_owned(), None),
        };
        self.field_edits += 1;
        let id = self.field_edits;
        if let Some(editor) = editor {
            field_edit_run(id, place, &text, multiline, editor, cx);
        }
        self.field_edit = Some(FieldEdit {
            id,
            place,
            text,
            editor: name,
            failed: None,
        });
        cx.notify();
    }

    /// Edit `id` ended.
    pub(crate) fn field_edit_done(&mut self, id: u64, outcome: Outcome, cx: &mut Context<Self>) {
        let waiting = self.field_edit.take_if(|e| e.id == id);
        match (waiting, outcome) {
            (_, Outcome::Same) => {}
            (Some(edit), Outcome::Text(text)) => {
                let same = self
                    .field_now()
                    .is_some_and(|(place, now, _)| place == edit.place && now == edit.text);
                if same {
                    self.field_set(&text, cx);
                } else {
                    self.field_edit_keep(text, cx);
                }
            }
            (None, Outcome::Text(text)) => self.field_edit_keep(text, cx),
            (Some(mut edit), Outcome::Failed(why)) => {
                edit.failed = Some(why.into());
                self.field_edit = Some(edit);
            }
            (None, Outcome::Failed(why)) => self.toast(why, cx),
        }
        cx.notify();
    }

    /// The field is no longer there, or no longer the same: the text goes to the clipboard.
    fn field_edit_keep(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.toast("The text from your editor is on the clipboard".into(), cx);
    }

    /// Replaces the text of the field that has the keys, as if it was typed.
    fn field_set(&mut self, text: &str, cx: &mut Context<Self>) {
        let place = self.with_field(|place, form| {
            form.clear_field();
            form.type_text(text);
            place
        });
        match place {
            Some(Place::Palette) => {
                if let Some(p) = self.palette.as_mut() {
                    p.selected = 0;
                }
            }
            Some(Place::Setting) => self.settings_ask_preview(),
            Some(Place::TaskFilter) => self.reset_selection(),
            Some(Place::WatchSearch) => self.watch_change(cx, |_| {}),
            Some(Place::TerminalSearch) => self.term_search_again(),
            _ => {}
        }
    }

    /// A key while the sheet is up: Esc goes on without the editor (or closes the message, as
    /// Enter does), quitting goes on to its binding, the rest is swallowed.
    pub(crate) fn field_edit_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        if m.platform || m.control {
            return ks.key != "q";
        }
        let failed = self.field_edit.as_ref().is_some_and(|e| e.failed.is_some());
        if ks.key == "escape" || (failed && ks.key == "enter") {
            self.field_edit_close(cx);
        }
        true
    }

    fn field_edit_close(&mut self, cx: &mut Context<Self>) {
        self.field_edit = None;
        cx.notify();
    }

    /// The sheet over the window while the editor is open.
    pub(crate) fn field_edit_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.field_edit.as_ref()?;
        let t = &self.theme;
        let c = &t.c;
        let name = &edit.editor;
        let (tone, icon, title, body, button): (_, _, SharedString, SharedString, _) =
            match &edit.failed {
                None => (
                    c.accent,
                    path::EDIT,
                    format!("Editing in {name}").into(),
                    "Save and close the file to put the text back here. If you stop waiting, text \
                 you save later goes to the clipboard."
                        .into(),
                    "Stop waiting",
                ),
                Some(why) => (
                    c.red,
                    path::ALERT,
                    format!("The text didn't come back from {name}").into(),
                    why.clone(),
                    "Close",
                ),
            };
        let sheet = div()
            .id("field-edit-sheet")
            .w(px(420.0))
            .flex()
            .flex_col()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(14.0))
            .bg(hsla(c.win))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .size(px(34.0))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(wash(tone, 0.16))
                            .child(Icon::new(icon, tone).size(18.0)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(hsla(c.fg))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .line_height(px(18.0))
                                    .text_color(hsla(c.fg2))
                                    .child(body),
                            ),
                    ),
            )
            .child(
                div().flex().flex_row().justify_end().child(
                    Button::new(t, "field-edit-close", button)
                        .kind(ButtonKind::Secondary)
                        .shortcut("esc")
                        .on_click(cx.listener(|app, _, _, cx| app.field_edit_close(cx))),
                ),
            );
        Some(
            div()
                .id("field-edit-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(c.scrim))
                .occlude()
                .child(sheet)
                .into_any_element(),
        )
    }
}

/// Runs the editor on a thread of its own, then hands its text to the app.
fn field_edit_run(
    id: u64,
    place: Place,
    text: &str,
    multiline: bool,
    editor: Editor,
    cx: &mut Context<TakoApp>,
) {
    let (done, ended) = oneshot::channel();
    let file = format!("{}.{}", place.file(), if multiline { "md" } else { "txt" });
    let text = text.to_owned();
    std::thread::spawn(move || {
        // The app may have quit by then.
        let _gone = done.send(run::edit(&editor, &file, &text, multiline));
    });
    cx.spawn(async move |this, cx| {
        let outcome = ended
            .await
            .unwrap_or_else(|_| Outcome::Failed("The editor's thread stopped".into()));
        let _gone = this.update(cx, |app, cx| {
            app.field_edit_done(id, outcome, cx);
            // Back from another program's window.
            cx.activate(true);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests;
