//! Ctrl+G in a text field: opens its text in your editor (`$EDITOR`) and puts it back when the
//! file is saved and closed. A terminal editor runs in a panel over the window, in a terminal of
//! its own, and gets every key. An editor with its own window is waited for behind a sheet, so
//! the field can't change underneath; Esc goes on without waiting, and text saved after that
//! still goes to the field if it is as it was, else to the clipboard. The sessions' Insert mode
//! never gets here: there the key is the agent's.

pub(crate) mod run;

use futures::channel::oneshot;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, Hsla, InteractiveElement as _,
    IntoElement as _, Keystroke, Pixels, SharedString, Size, Styled as _, Window, div, px, size,
};

use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, pop_shadow, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::keys::TextForm;
use crate::selection::SelectText as _;
use crate::terminal::embed::{Embedded, Listener, News, size_in};
use crate::workflows::Typing;
use run::{Draft, Editor, Env, Outcome};

/// The panel's size where the window has the room, and the least space around it.
const PANEL: (f32, f32) = (1080.0, 760.0);
const PANEL_MARGIN: f32 = 36.0;
/// Its top line's height.
const PANEL_HEAD: f32 = 40.0;

/// The panel's size in `window`, border included.
fn panel_size(window: &Window) -> Size<Pixels> {
    let room = window.viewport_size();
    let margin = px(2.0 * PANEL_MARGIN);
    size(
        px(PANEL.0).min(room.width - margin),
        px(PANEL.1).min(room.height - margin),
    )
}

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
#[derive(Debug)]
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
    /// The editor itself, for one that runs in a terminal.
    panel: Option<Embedded>,
    /// You closed the panel under the editor: what was saved by then counts.
    closed: bool,
}

/// An edit that is no longer waited for.
#[derive(Debug)]
pub(crate) struct Left {
    id: u64,
    place: Place,
    text: String,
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
        let hidden = self.agents_field_hidden();
        if self.on_agents()
            && let Some(form) = self.agents_ui.form.as_mut()
        {
            return (!form.submitting && !hidden).then(|| f(Place::Agent, form));
        }
        if (self.on_settings() || self.on_projects()) && self.pane_form().is_some() {
            let form = self.settings_ui.form.as_mut()?;
            return (!form.submitting).then(|| f(Place::Setting, form));
        }
        if self.on_settings() && self.settings_ui.recording.is_some() {
            return None;
        }
        if self.on_workflows()
            && !self.workflows.editing
            && let Some(form) = self.workflows.form.as_mut().filter(|f| !f.sending)
        {
            let several = form.focused().multiline();
            let text = form.text_mut()?;
            return Some(if several {
                f(Place::Handoff, &mut Typing(text))
            } else {
                f(Place::Stage, &mut Line(text))
            });
        }
        let several = self.wf_field().is_some_and(|f| f.multiline());
        if self.on_workflows()
            && let Some(text) = self.workflows.typing.as_mut()
        {
            return Some(if several {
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
        if self.wref().is_some_and(|w| w.typing) {
            let search = &mut self.wmut()?.filters.search;
            return Some(f(Place::WatchSearch, &mut Line(search)));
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
    pub(crate) fn field_edit_open(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some((place, text, multiline)) = self.field_now() else {
            self.toast(
                "Go to a text field first, then open it in your editor".into(),
                cx,
            );
            return;
        };
        if self.native.is_none() {
            // Tests answer for the editor.
            self.field_edit_wait(place, text, "nvim".into(), None, cx);
            return;
        }
        match run::choose(&Env::read()) {
            Ok(editor) => {
                let field = (place, text, multiline);
                self.field_edit_start(&editor, field, window, cx);
            }
            Err(why) => self.toast(why, cx),
        }
    }

    /// Waits for the editor the field at `place` is open in; answers the edit's number.
    fn field_edit_wait(
        &mut self,
        place: Place,
        text: String,
        editor: String,
        panel: Option<Embedded>,
        cx: &mut Context<Self>,
    ) -> u64 {
        self.field_edits += 1;
        self.field_edit = Some(FieldEdit {
            id: self.field_edits,
            place,
            text,
            editor,
            failed: None,
            panel,
            closed: false,
        });
        cx.notify();
        self.field_edits
    }

    /// Opens the text of the field at `place` in `editor`.
    fn field_edit_start(
        &mut self,
        editor: &Editor,
        (place, text, multiline): (Place, String, bool),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let file = format!("{}.{}", place.file(), if multiline { "md" } else { "txt" });
        let draft = match Draft::new(editor, &file, &text, multiline) {
            Ok(draft) => draft,
            Err(why) => {
                self.toast(why, cx);
                return;
            }
        };
        let name = editor.name.clone();
        if editor.windowed {
            let id = self.field_edit_wait(place, text, name, None, cx);
            wait_for_window(id, editor.clone(), draft, cx);
            return;
        }
        // Its real size from the start: laid out once, the editor opens sooner.
        let panel = panel_size(window);
        let room = size(panel.width - px(2.0), panel.height - px(PANEL_HEAD + 2.0));
        let grid = size_in(room, &self.theme, window);
        match Embedded::start(&draft.command(editor), grid) {
            Ok((panel, listener)) => {
                let id = self.field_edit_wait(place, text, name.clone(), Some(panel), cx);
                wait_for_panel(id, name, draft, listener, cx);
            }
            Err(e) => {
                let failed = draft.finish(Err(format!("Can't start {name}: {e}")));
                if let Outcome::Failed(why) = failed {
                    self.toast(why, cx);
                }
            }
        }
    }

    /// The terminal editor's panel, while one is open.
    pub(crate) fn embedded(&self) -> Option<&Embedded> {
        self.field_edit.as_ref()?.panel.as_ref()
    }

    pub(crate) fn embedded_mut(&mut self) -> Option<&mut Embedded> {
        self.field_edit.as_mut()?.panel.as_mut()
    }

    /// Edit `id` ended.
    pub(crate) fn field_edit_done(&mut self, id: u64, outcome: Outcome, cx: &mut Context<Self>) {
        let waiting = self.field_edit.take_if(|e| e.id == id);
        if waiting.is_some() {
            // The question whether to close the panel answered itself.
            self.confirm
                .take_if(|c| c.action == ConfirmAction::CloseEditor);
        }
        let left = self
            .field_edits_left
            .iter()
            .position(|e| e.id == id)
            .map(|i| self.field_edits_left.swap_remove(i));
        match (waiting, outcome) {
            (_, Outcome::Same) => {}
            (waiting, Outcome::Text(text)) => {
                let from = waiting
                    .map(|e| (e.place, e.text))
                    .or(left.map(|e| (e.place, e.text)));
                let now = self.field_now().map(|(place, now, _)| (place, now));
                // A field covered by another edit is that one's to change.
                if self.field_edit.is_none() && from.is_some() && now == from {
                    self.field_set(&text, cx);
                } else {
                    self.field_edit_keep(text, cx);
                }
            }
            (Some(mut edit), Outcome::Failed(why)) => {
                edit.failed = Some(why.into());
                edit.panel = None;
                self.field_edit = Some(edit);
            }
            (None, Outcome::Failed(why)) => self.toast(why, cx),
        }
        cx.notify();
    }

    /// The field is no longer there, or no longer the same: the text goes to the clipboard.
    fn field_edit_keep(&mut self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        // Wayland takes a clipboard only from the window in front, and that is the editor's now.
        self.late_text = Some(text);
        self.toast("The text from your editor is on the clipboard".into(), cx);
    }

    /// Tako's window came to the front: text that came back before is copied again.
    pub(crate) fn copy_late_text(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.late_text.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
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
            Some(Place::WatchSearch) => self.watch_find(cx, |_| {}),
            Some(Place::TerminalSearch) => self.term_search_again(),
            _ => {}
        }
    }

    /// A key while an editor is open. The panel's editor gets them all. On the sheet, Esc goes on
    /// without the editor (or closes the message, as Enter does), quitting goes on to its
    /// binding and the rest is swallowed.
    pub(crate) fn field_edit_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.embedded().is_some() {
            return self.embedded_key(ks, cx);
        }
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

    /// Closes the sheet; an editor still open is no longer waited for.
    fn field_edit_close(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.field_edit.take().filter(|e| e.failed.is_none()) {
            self.field_edits_left.push(Left {
                id: e.id,
                place: e.place,
                text: e.text,
            });
        }
        cx.notify();
    }

    /// Asks before closing the panel under the editor.
    fn field_edit_ask(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.field_edit.as_ref().map(|e| e.editor.clone()) else {
            return;
        };
        self.ask(
            Confirm {
                title: format!("Close {name}?").into(),
                body:
                    "The text goes back as you last saved it. Changes you haven't saved are lost."
                        .into(),
                label: "Close".into(),
                danger: true,
                action: ConfirmAction::CloseEditor,
            },
            cx,
        );
    }

    /// Closes the panel: the editor ends, and what it saved comes back.
    pub(crate) fn field_edit_end(&mut self) {
        if let Some(e) = self.field_edit.as_mut()
            && let Some(panel) = &e.panel
        {
            e.closed = true;
            panel.kill();
        }
    }

    /// The sheet over the window while the editor is open.
    pub(crate) fn field_edit_view(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let edit = self.field_edit.as_ref()?;
        let sheet = match self.embedded_grid(window, cx) {
            Some(grid) => self.field_edit_panel(&edit.editor, grid, window, cx),
            None => self.field_edit_sheet(edit, cx),
        };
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
                .bg(hsla(self.theme.c.scrim))
                .occlude()
                .child(sheet)
                .into_any_element(),
        )
    }

    /// The panel a terminal editor runs in, nearly as large as the window.
    fn field_edit_panel(
        &self,
        name: &str,
        grid: AnyElement,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let c = &t.c;
        let panel = panel_size(window);
        div()
            .id("field-edit-panel")
            .w(panel.width)
            .h(panel.height)
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(Hsla::from(t.terminal.background))
            .border_1()
            .border_color(hsla(c.line2))
            .shadow(pop_shadow(t.is_dark()))
            .child(
                div()
                    .flex_none()
                    .h(px(PANEL_HEAD))
                    .pl(px(14.0))
                    .pr(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    // The panel clips to its box, not to its round corners.
                    .rounded_t(px(11.0))
                    .bg(hsla(c.win))
                    .border_b_1()
                    .border_color(hsla(c.line))
                    .child(Icon::new(path::EDIT, c.accent).size(15.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(SharedString::from(name.to_owned())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg3))
                            .child("Save and quit to put the text back in Tako"),
                    )
                    .child(
                        Button::new(t, "field-edit-end", "Close")
                            .kind(ButtonKind::Secondary)
                            .on_click(cx.listener(|app, _, _, cx| app.field_edit_ask(cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().child(grid))
            .into_any_element()
    }

    /// The sheet while an editor's own window is open, or saying why one failed.
    fn field_edit_sheet(&self, edit: &FieldEdit, cx: &mut Context<Self>) -> AnyElement {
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
                 you save later still comes back while the field is as it was, else it goes to the \
                 clipboard."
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
        div()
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
            )
            .into_any_element()
    }
}

/// Runs an editor with its own window on a thread, then hands its text to the app.
fn wait_for_window(id: u64, editor: Editor, draft: Draft, cx: &mut Context<TakoApp>) {
    let (done, ended) = oneshot::channel();
    std::thread::spawn(move || {
        // The app may have quit by then.
        let _gone = done.send(run::edit(&editor, draft));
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

/// Draws what the panel's editor prints until it ends, then hands its text to the app.
fn wait_for_panel(
    id: u64,
    name: String,
    draft: Draft,
    mut listener: Listener,
    cx: &mut Context<TakoApp>,
) {
    cx.spawn(async move |this, cx| {
        let exit = loop {
            let news = listener.next().await;
            let drawn = this.update(cx, |app, cx| {
                let panel = app
                    .field_edit
                    .as_mut()
                    .filter(|e| e.id == id)
                    .and_then(|e| e.panel.as_mut());
                match (panel, news) {
                    (_, News::Ended(exit)) => return Some(exit),
                    (Some(panel), News::Drew(updates)) => panel.draw(&updates),
                    (Some(panel), News::Behind) => panel.resume(&mut listener),
                    (None, _) => {}
                }
                cx.notify();
                None
            });
            match drawn {
                Ok(None) => {}
                Ok(Some(exit)) => break exit,
                // The app is closing.
                Err(_) => return,
            }
        };
        let _gone = this.update(cx, |app, cx| {
            let closed = app
                .field_edit
                .as_ref()
                .is_some_and(|e| e.id == id && e.closed);
            let code = exit
                .signal
                .is_none()
                .then(|| i32::try_from(exit.code).unwrap_or(1));
            let ran = if closed {
                Ok(())
            } else {
                run::ended(&name, code)
            };
            app.field_edit_done(id, draft.finish(ran), cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests;
