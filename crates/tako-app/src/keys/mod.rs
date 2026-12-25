//! The keyboard system: the action registry, key bindings from the keybinding table, the
//! leader with its which-key panel, and the ⌘K command palette.
//!
//! Plain keys reach the leader and the palette through a keystroke interceptor, ahead of GPUI's
//! own bindings, so a sequence or a query never triggers a shortcut halfway.

pub(crate) mod bindings;
pub(crate) mod leader;
pub(crate) mod page;
pub(crate) mod palette;
pub(crate) mod registry;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement,
    KeyContext, Keystroke, OperatingSystem, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};

use self::bindings::Keymap;
use self::leader::Step;
use self::palette::{Item, PaletteState, Run};
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::hsla;
use crate::components::icon::{Glyph, Icon, path};
use crate::selection::SelectText as _;
use crate::shell::actions::base_bindings;
use crate::shell::nav::Destination;

/// The context the leader reads until screens add their own.
const LEADER_CONTEXT: &str = "global";
/// How many rows the palette shows at most.
const PALETTE_ROWS: usize = 60;

/// Binds the base keys and the keymap's keys, replacing what was bound.
pub(crate) fn apply(map: &Keymap, cx: &mut App) {
    let keys = map.gpui_bindings(cx);
    cx.clear_key_bindings();
    cx.bind_keys(base_bindings());
    cx.bind_keys(keys);
}

/// A key as the leader and the palette read it: the typed character for plain or shifted keys
/// (`T`, `?`), else GPUI's key name (`space`, `escape`).
pub(crate) fn plain_key(ks: &Keystroke) -> Option<String> {
    let m = ks.modifiers;
    if m.control || m.platform || m.alt || m.function {
        return None;
    }
    match ks.key_char.as_deref() {
        Some(c) if !c.is_empty() && c != " " && !c.chars().any(char::is_control) => {
            Some(c.to_owned())
        }
        _ => Some(ks.key.clone()),
    }
}

/// The character a key types, if it types one: Shift and Option (or AltGr) still type, since
/// many keyboard layouts need them for `~`, `@`, `[` or `|`; ⌘ and Ctrl keys don't.
pub(crate) fn typed(ks: &Keystroke) -> Option<&str> {
    let m = ks.modifiers;
    if m.platform || m.function || (m.control && !m.alt) {
        return None;
    }
    ks.key_char
        .as_deref()
        .filter(|c| !c.is_empty() && !c.chars().any(char::is_control))
}

/// A clipboard key in a text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clip {
    /// ⌘C or Ctrl+C: copy the field.
    Copy,
    /// ⌘X or Ctrl+X: copy the field and empty it.
    Cut,
    /// ⌘V or Ctrl+V: paste.
    Paste,
}

/// `ks` as a clipboard key: ⌘ on macOS, Ctrl elsewhere.
pub(crate) fn clip_key(ks: &Keystroke) -> Option<Clip> {
    let m = ks.modifiers;
    let command = if cfg!(target_os = "macos") {
        m.platform && !m.control
    } else {
        m.control && !m.platform
    };
    if !command || m.alt || m.shift {
        return None;
    }
    match ks.key.as_str() {
        "c" => Some(Clip::Copy),
        "x" => Some(Clip::Cut),
        "v" => Some(Clip::Paste),
        _ => None,
    }
}

/// `text` made ready to paste: Windows line ends become `\n`, a trailing line break goes, and
/// a one-line field gets spaces for line breaks and tabs.
pub(crate) fn paste_text(text: &str, multiline: bool) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.trim_end_matches('\n');
    if multiline {
        text.to_owned()
    } else {
        text.replace(['\n', '\t'], " ")
    }
}

/// A form with a focused text field, for the clipboard keys.
pub(crate) trait TextForm {
    /// Types into the focused field.
    fn type_text(&mut self, text: &str);
    /// The focused field's text, when it takes text.
    fn field_text(&self) -> Option<String>;
    /// Empties the focused field.
    fn clear_field(&mut self);
    /// The focused field takes several lines.
    fn multiline(&self) -> bool {
        false
    }
}

/// Copy, cut or paste in `form`'s focused field; true when `ks` was a clipboard key.
pub(crate) fn form_clipboard(form: &mut impl TextForm, ks: &Keystroke, cx: &mut App) -> bool {
    let Some(clip) = clip_key(ks) else {
        return false;
    };
    match clip {
        Clip::Paste => {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                form.type_text(&paste_text(&text, form.multiline()));
            }
        }
        Clip::Copy | Clip::Cut => {
            if let Some(text) = form.field_text().filter(|t| !t.is_empty()) {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                if clip == Clip::Cut {
                    form.clear_field();
                }
            }
        }
    }
    true
}

/// A step to a list's first item, wherever the selection is (`0`).
pub(crate) const FIRST: isize = isize::MIN;
/// A step to a list's last item, wherever the selection is (`$`).
pub(crate) const LAST: isize = isize::MAX;

/// How far a key moves in a list, for [`wrap`]: one item with j, k and the arrows, to an end
/// with `0`, `$`, Home and End.
#[must_use]
pub(crate) fn list_step(ks: &Keystroke) -> Option<isize> {
    match plain_key(ks)?.as_str() {
        "j" | "down" => Some(1),
        "k" | "up" => Some(-1),
        "0" | "home" => Some(FIRST),
        "$" | "end" => Some(LAST),
        _ => None,
    }
}

/// The place `by` steps from `at` in a list of `n`, going on from the other end: after the last
/// comes the first, and before the first the last. [`FIRST`] and [`LAST`] go to the ends.
#[must_use]
pub(crate) fn wrap(at: usize, by: isize, n: usize) -> usize {
    let (Some(last), Ok(len)) = (n.checked_sub(1), isize::try_from(n)) else {
        return 0;
    };
    match by {
        FIRST => return 0,
        LAST => return last,
        _ => {}
    }
    let by = usize::try_from(by.rem_euclid(len.max(1))).unwrap_or(0);
    (at.min(last) + by) % n
}

impl TakoApp {
    /// Uses `map` from now on, and says if any of its rows were refused.
    pub(crate) fn set_keymap(&mut self, map: Keymap, cx: &mut Context<Self>) {
        apply(&map, cx);
        if let Some(first) = map.refused.first() {
            let more = map.refused.len() - 1;
            let text = if more == 0 {
                format!("Key binding refused: {first}")
            } else {
                format!("Key binding refused: {first} (and {more} more)")
            };
            self.toast(text, cx);
        }
        self.keymap = map;
        cx.notify();
    }

    /// The key hint for a registry id, as the app shows it.
    #[must_use]
    pub(crate) fn key_hint(&self, id: &str) -> Option<String> {
        self.keymap.hint(id)
    }

    /// Handles a keystroke before GPUI's bindings; true when it was used.
    pub(crate) fn intercept(
        &mut self,
        ks: &Keystroke,
        contexts: &[KeyContext],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.confirm.is_some() {
            return self.confirm_key(ks, cx);
        }
        if self.field_edit.is_some() {
            return self.field_edit_key(ks, cx);
        }
        if self.picker.is_some() {
            return self.picker_key(ks, cx);
        }
        if self.usage.sheet.is_some() && self.on_usage() {
            return self.usage_sheet_key(ks, cx);
        }
        if self.avatar_open() {
            return self.avatar_key(ks, cx);
        }
        // Before the fields: some end the typing at a key with Ctrl.
        if self.is_field_editor_key(ks) {
            self.field_edit_open(window, cx);
            return true;
        }
        if self.edit_open_here() {
            return self.edit_key(ks, cx);
        }
        if self.new_task.is_some() {
            return self.new_task_key(ks, cx);
        }
        if self.palette.is_some() {
            return self.palette_key(ks, window, cx);
        }
        // Before the forms: a click can open the panel over one.
        if self.leader.is_some() {
            self.leader_key(ks, window, cx);
            return true;
        }
        // Before the forms too: from a field, and back to it with what you typed still there.
        let recording = self.keymap_capturing() && self.on_settings();
        if !recording && !self.term_typing() {
            if let Some(direction) = self.keymap.part_direction(ks) {
                self.part_move(direction, cx);
                return true;
            }
            if self.part_key(ks, cx) {
                return true;
            }
        }
        if self.on_ready() {
            return self.ready_key(ks, cx);
        }
        if self.on_start() {
            return self.start_key(ks, cx)
                || self.page_stroke(ks, cx)
                || self.leader_stroke(ks, cx);
        }
        if self.projects_ui.form.is_some() && self.on_projects() {
            return self.projects_form_key(ks, cx);
        }
        if self.agents_ui.form.is_some() && self.on_agents() {
            return self.agents_form_key(ks, cx);
        }
        // A find box on Prompt templates takes the keys, over an open form too.
        if self.templates_finding() {
            return self.templates_find_key(ks, cx);
        }
        // Only the form on show takes keys: one left open in another section stays hidden
        // and must not swallow this section's keys.
        if (self.on_settings() || self.on_projects()) && self.pane_form().is_some() {
            return self.settings_form_key(ks, cx);
        }
        if self.settings_ui.theme_find.on && self.on_settings() {
            return self.settings_find_key(|app| &mut app.settings_ui.theme_find, ks, cx);
        }
        if self.settings_ui.font_picker.is_some() && self.on_settings() {
            return self.general_font_key(ks, cx);
        }
        if self.settings_ui.table_find.on && self.on_settings() {
            return self.settings_find_key(|app| &mut app.settings_ui.table_find, ks, cx);
        }
        if self.keymap_capturing() && self.on_settings() {
            return self.settings_record(ks, cx);
        }
        if self.tasks.typing && self.on_tasks() {
            return self.tasks_filter_key(ks, cx);
        }
        if self.settings_ui.cli_filtering && self.on_settings() {
            return self.cli_filter_key(ks, cx);
        }
        if self.needs_picking() && self.needs_agents_key(ks, cx) {
            return true;
        }
        if self.needs.typing && self.on_needs() {
            return self.needs_note_key(ks, cx);
        }
        if self.note_typing() {
            return self.note_key(ks, cx);
        }
        if self.activity_typing() && self.activity_type_key(ks, cx) {
            return true;
        }
        if self.usage_typing() && self.usage_type_key(ks, cx) {
            return true;
        }
        if self.wref().is_some_and(|w| w.menu.is_some()) {
            return self.watch_menu_key(ks, cx);
        }
        if self.wref().is_some_and(|w| w.answer.is_some()) {
            return self.pane_answer_key(ks, cx);
        }
        if self.wref().is_some_and(|w| w.typing) {
            return self.watch_search_key(ks, cx);
        }
        if self.pane_reading() && self.pane_page_key(ks, window, cx) {
            return true;
        }
        if !self.term_typing() && self.ref_key(ks, cx) {
            return true;
        }
        if self.on_terminal() {
            if self.terminal_key(ks, cx) {
                return true;
            }
            // Plain text goes on to the input method, never to the leader.
            if self.term_typing() {
                return false;
            }
        }
        let typing = contexts.iter().any(|c| c.contains("TextInput"));
        if !typing && self.on_detail() && self.detail_key(ks, cx) {
            return true;
        }
        if !typing && self.on_activity() && self.activity_key(ks, cx) {
            return true;
        }
        if !typing && self.on_dashboard() && self.dashboard_key(ks, cx) {
            return true;
        }
        if !typing && self.on_usage() && self.usage_key(ks, cx) {
            return true;
        }
        if !typing && self.on_projects() && self.projects_key(ks, cx) {
            return true;
        }
        if !typing && self.on_agents() && self.agents_key(ks, cx) {
            return true;
        }
        if !typing && self.on_settings() && self.settings_key(ks, cx) {
            return true;
        }
        if !typing && self.page_stroke(ks, cx) {
            return true;
        }
        !typing && self.leader_stroke(ks, cx)
    }

    /// Opens the which-key panel when `ks` is the leader; true when it was.
    fn leader_stroke(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let leader = plain_key(ks).is_some_and(|k| k == self.keymap.leader)
            && self.keymap.leader_bindings(LEADER_CONTEXT).next().is_some();
        if leader {
            self.open_leader(cx);
        }
        leader
    }

    /// Opens the which-key panel at its first level.
    pub(crate) fn open_leader(&mut self, cx: &mut Context<Self>) {
        self.palette = None;
        self.switcher_open = false;
        self.leader = Some(Vec::new());
        self.leader_scroll = gpui::ScrollHandle::new();
        cx.notify();
    }

    /// Opens the palette, or closes it when open.
    pub(crate) fn toggle_palette(&mut self, cx: &mut Context<Self>) {
        self.leader = None;
        self.switcher_open = false;
        self.palette = match self.palette {
            Some(_) => None,
            None => Some(PaletteState::default()),
        };
        cx.notify();
    }

    fn leader_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) {
        let Some(prefix) = self.leader.clone() else {
            return;
        };
        let Some(key) = plain_key(ks) else {
            self.leader = None;
            cx.notify();
            return;
        };
        let page_key = prefix.is_empty() && self.is_page_key(&key);
        let key = if prefix.is_empty() {
            self.leader_root().bound(&key).to_owned()
        } else {
            key
        };
        match key.as_str() {
            "escape" => self.leader = None,
            "backspace" => {
                self.leader_scroll = gpui::ScrollHandle::new();
                let mut p = prefix;
                if p.pop().is_some() {
                    self.leader = Some(p);
                } else {
                    self.leader = None;
                }
            }
            _ if page_key => {
                // A key the panel lists for this screen: close the panel and let the
                // screen take it, as if the leader hadn't been pressed.
                self.leader = None;
                let ks = ks.clone();
                window.defer(cx, move |window, cx| {
                    window.dispatch_keystroke(ks, cx);
                });
            }
            _ => match leader::step(&self.keymap, LEADER_CONTEXT, &prefix, &key) {
                Step::Run(c) => {
                    self.leader = None;
                    window.dispatch_action((c.action)(), cx);
                }
                Step::More => {
                    let mut p = prefix;
                    p.push(key);
                    self.leader = Some(p);
                    self.leader_scroll = gpui::ScrollHandle::new();
                }
                Step::Nothing if self.scroll_leader(&key) => {}
                Step::Nothing => {
                    self.leader = None;
                    let mut keys = vec![bindings::LEADER.to_owned()];
                    keys.extend(prefix);
                    keys.push(key);
                    let shown = self.keymap.show(&keys.join(" "));
                    self.toast(format!("Nothing is bound to {shown}"), cx);
                }
            },
        }
        cx.notify();
    }

    /// Up, Down, Page Up, Page Down, Home and End scroll a which-key panel taller than its
    /// window; `false` for any other key, or when everything shows.
    fn scroll_leader(&self, key: &str) -> bool {
        let most = self.leader_scroll.max_offset().y;
        if most <= px(0.0) {
            return false;
        }
        let page = self.leader_scroll.bounds().size.height;
        let step = px(2.0 * leader::LINE);
        let by = match key {
            "down" => step,
            "up" => -step,
            "pagedown" => page,
            "pageup" => -page,
            "end" => most,
            "home" => -most,
            _ => return false,
        };
        let mut at = self.leader_scroll.offset();
        at.y = (at.y - by).clamp(-most, px(0.0));
        self.leader_scroll.set_offset(at);
        true
    }

    /// The palette's rows for the current query.
    #[must_use]
    pub(crate) fn palette_items(&self) -> Vec<Item> {
        let query = self
            .palette
            .as_ref()
            .map(|p| p.query.as_str())
            .unwrap_or("");
        let contexts = self.page_contexts();
        let all = palette::items(&self.keymap, &self.store.finder, &contexts, |c| {
            self.page_applies(c)
        });
        let mut rows = palette::filter(all, query);
        rows.truncate(PALETTE_ROWS);
        rows
    }

    fn palette_key(&mut self, ks: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = ks.modifiers;
        let count = self.palette_items().len();
        let Some(state) = self.palette.as_mut() else {
            return false;
        };
        let ctrl = m.control && !m.platform && !m.alt;
        match (ks.key.as_str(), ctrl) {
            ("escape", _) => self.palette = None,
            ("enter", _) => {
                let pick = state.selected;
                self.run_palette_row(pick, window, cx);
            }
            ("down", false) | ("n", true) => {
                state.selected = wrap(state.selected, 1, count);
            }
            ("up", false) | ("p", true) => state.selected = wrap(state.selected, -1, count),
            ("backspace", false) => {
                state.query.pop();
                state.selected = 0;
            }
            _ if clip_key(ks) == Some(Clip::Paste) => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    state.query.push_str(&paste_text(&text, false));
                    state.selected = 0;
                }
            }
            _ => match plain_key(ks) {
                Some(k) if k.chars().count() == 1 || k == "space" => {
                    state.query.push_str(if k == "space" { " " } else { &k });
                    state.selected = 0;
                }
                // ⌘K and other shortcuts go on to their bindings.
                _ => return false,
            },
        }
        if let Some(state) = &self.palette {
            let child = palette::list_child(&self.palette_items(), state.selected);
            state.scroll.scroll_to_item(child);
        }
        cx.notify();
        true
    }

    /// Runs palette row `index` and closes the palette.
    pub(crate) fn run_palette_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.palette_items().into_iter().nth(index);
        self.palette = None;
        match row.map(|r| r.run) {
            Some(Run::Command(c)) => window.dispatch_action((c.action)(), cx),
            Some(Run::Task(key)) => {
                self.go_main(Destination::Tasks, cx);
                self.open_detail(key, cx);
            }
            Some(Run::Agent(id)) => {
                self.go_main(Destination::Agents, cx);
                self.agents_show(&id, cx);
            }
            Some(Run::Session(id, handle)) => self.open_terminal(id, handle, cx),
            None => {}
        }
        cx.notify();
    }

    /// The keybinding contexts of the screen on show, for its own keys: a pane's page reads
    /// the Watch keys before the Sessions screen's.
    pub(crate) fn page_contexts(&self) -> Vec<&'static str> {
        if self.on_start() {
            return vec!["start"];
        }
        // Its box has the keys.
        if self.on_ready() {
            return Vec::new();
        }
        if self.on_detail() {
            return vec!["task"];
        }
        if self.on_workflows() && self.workflows.editing {
            return vec!["workflow"];
        }
        let page = self.pane_reading().then_some("watch");
        let screen = self.shell.destination.key_context();
        page.into_iter().chain([screen]).collect()
    }

    /// The name of the screen on show, as the panel heads its keys.
    fn page_name(&self) -> &'static str {
        if self.on_start() {
            "Open a project folder"
        } else if self.on_detail() {
            "Task"
        } else if self.pane_reading() {
            "Watch"
        } else {
            self.shell.destination.label()
        }
    }

    /// The icon of the screen on show.
    fn page_icon(&self) -> Glyph {
        if self.on_start() {
            path::FOLDER_OPEN
        } else if self.on_detail() {
            path::TASKS
        } else if self.pane_reading() {
            path::WATCH
        } else {
            self.shell.destination.icon()
        }
    }

    /// The screen's own keys for the panel: its keymap rows, then what the status bar lists
    /// that the keymap doesn't, without the moving keys.
    fn page_hints(&self) -> Vec<leader::Hint> {
        let mut hints: Vec<leader::Hint> = Vec::new();
        for context in self.page_contexts() {
            for h in leader::page_hints(&self.keymap, context, |c| self.page_applies(c)) {
                // The page's key wins over the screen's.
                if !hints.iter().any(|x| x.key == h.key) {
                    hints.push(h);
                }
            }
        }
        let fixed = page::shown(self.hint_table(), &self.keymap);
        let extra = leader::extra_hints(&fixed, &hints);
        hints.extend(extra);
        hints
    }

    /// The panel's first level for the screen on show.
    fn leader_root(&self) -> leader::Root {
        let mut sections = leader::leader_sections(&self.keymap, LEADER_CONTEXT);
        // Pane keys only do something on Sessions.
        if !self.on_terminal() {
            sections.retain(|s| s.title != "Panes");
        } else {
            // `i` is Insert mode here, and its capital is taken; Needs you keeps its ⌘2.
            for s in &mut sections {
                s.hints.retain(|h| h.key != "i" || h.group);
            }
        }
        for h in sections.iter_mut().flat_map(|s| &mut s.hints) {
            if h.label == "Show or hide archived" {
                let does = if self.show_archived { "Hide" } else { "Show" };
                h.label = format!("{does} archived");
            }
        }
        leader::settle(self.page_hints(), sections)
    }

    /// Whether `key`, pressed in the panel, is one of the screen's own keys it lists.
    fn is_page_key(&self, key: &str) -> bool {
        let shown = self.keymap.show(key);
        self.leader_root().page.iter().any(|h| h.key == shown)
    }

    /// The panel's blocks: at the first level the screen's keys, then the leader's grouped;
    /// inside a group, that group's keys.
    pub(crate) fn which_key_sections(&self, prefix: &[String]) -> Vec<leader::Section> {
        if !prefix.is_empty() {
            let hints = leader::hints(&self.keymap, LEADER_CONTEXT, prefix)
                .into_iter()
                .map(|h| leader::Hint {
                    key: self.keymap.show(&h.key),
                    ..h
                })
                .collect();
            let first = prefix.first().map_or("", String::as_str);
            return vec![leader::Section {
                title: leader::group_name(first).to_owned(),
                icon: leader::group_icon(first),
                hints,
            }];
        }
        let mut out = Vec::new();
        let leader::Root { page, sections, .. } = self.leader_root();
        if !page.is_empty() {
            out.push(leader::Section {
                title: format!("{} · press directly", self.page_name()),
                icon: self.page_icon(),
                hints: page,
            });
        }
        out.extend(sections);
        out
    }

    /// Closes the which-key panel.
    fn close_leader(&mut self, cx: &mut Context<Self>) {
        self.leader = None;
        cx.notify();
    }

    /// A click on the panel's line for `press`, as if its key was pressed: a `page` key goes to
    /// the screen, any other to the leader.
    fn leader_click(
        &mut self,
        press: &str,
        page: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !page {
            let ks = Keystroke {
                key: press.to_owned(),
                key_char: Some(press.to_owned()),
                ..Keystroke::default()
            };
            self.leader_key(&ks, window, cx);
            return;
        }
        self.close_leader(cx);
        let strokes: Vec<Keystroke> = press
            .split_whitespace()
            // The OS only matters for `secondary-` keys, which the table doesn't have.
            .filter_map(|s| Keystroke::parse_with_os(s, OperatingSystem::Unknown).ok())
            .collect();
        window.defer(cx, move |window, cx| {
            for ks in strokes {
                window.dispatch_keystroke(ks, cx);
            }
        });
    }

    /// The leader key as a button that opens the which-key panel; `None` when the keymap has
    /// no leader keys.
    pub(crate) fn leader_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.keymap.leader_bindings(LEADER_CONTEXT).next()?;
        let t = &self.theme;
        Some(
            div()
                .id(id)
                .debug_selector(|| id.to_owned())
                .flex()
                .flex_row()
                .flex_none()
                .items_center()
                .gap(px(5.0))
                .px(px(4.0))
                .rounded(px(t.radii.control))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(t.c.hover)))
                .on_click(cx.listener(|app, _, _, cx| app.open_leader(cx)))
                .child(Kbd::new(t, self.keymap.show(bindings::LEADER)))
                .child("Leader")
                .into_any_element(),
        )
    }

    /// One line of the panel: key, icon, what it does; a click presses the key.
    fn leader_row(
        &self,
        h: leader::Hint,
        page: bool,
        columns: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.theme;
        let id = format!("leader-{}-{}", if page { "page" } else { "key" }, h.key);
        let press = h.press;
        div()
            .id(gpui::SharedString::from(id.clone()))
            .debug_selector(move || id)
            // A hair under its share, so rounding never wraps the last column.
            .w(gpui::relative(1.0 / columns as f32 - 0.0005))
            .h(px(leader::LINE))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .rounded(px(t.radii.control))
            .when(!press.is_empty(), |d| {
                d.cursor_pointer()
                    .hover(|s| s.bg(hsla(t.c.hover)))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.leader_click(&press, page, window, cx);
                    }))
            })
            .child(
                div()
                    .min_w(px(34.0))
                    .flex()
                    .flex_none()
                    .child(Kbd::new(t, h.key)),
            )
            .child(Icon::new(h.icon, if page { t.c.accent_fg } else { t.c.fg2 }).size(14.0))
            .child(div().flex_1().min_w_0().truncate().child(h.label))
            .when(h.group, |d| {
                d.child(Icon::new(path::FORWARD, t.c.fg3).size(14.0))
            })
            .into_any_element()
    }

    /// The which-key panel, while the leader is active, inside a window of this size; a click
    /// outside closes it.
    pub(crate) fn leader_panel(
        &self,
        window: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // Room kept around the panel; below is the status bar's too.
        const ABOVE: f32 = 24.0;
        const BESIDE: f32 = 16.0;
        const BELOW: f32 = crate::shell::status_bar::HEIGHT + 12.0;
        let prefix = self.leader.as_ref()?;
        let t = &self.theme;
        let root = prefix.is_empty();
        let has_page = root && !self.leader_root().page.is_empty();
        let sections = self.which_key_sections(prefix);
        let lines: Vec<usize> = sections.iter().map(|s| s.hints.len()).collect();
        let fit = leader::fit(
            &lines,
            root,
            f32::from(window.width) - 2.0 * BESIDE,
            f32::from(window.height) - ABOVE - BELOW,
        );
        let mut body = div()
            .id("leader-body")
            .flex()
            .flex_col()
            .min_h_0()
            .gap(px(leader::BLOCK_GAP))
            .p(px(leader::BLOCK_GAP))
            .overflow_y_scroll()
            .track_scroll(&self.leader_scroll);
        for (i, section) in sections.into_iter().enumerate() {
            let page = has_page && i == 0;
            let mut grid = div().flex().flex_row().flex_wrap();
            for h in section.hints {
                grid = grid.child(self.leader_row(h, page, fit.columns, cx));
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .p(px(leader::BLOCK_PAD))
                    .rounded(px(t.radii.control))
                    .when(page, |d| d.bg(hsla(t.c.raised)))
                    .when(root, |d| {
                        let color = if page { t.c.accent_fg } else { t.c.fg3 };
                        d.child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .px(px(8.0))
                                .h(px(leader::HEADING))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(color))
                                .child(Icon::new(section.icon, color).size(13.0))
                                .child(section.title),
                        )
                    })
                    .child(grid),
            );
        }
        let head = div()
            .h(px(leader::TOP))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .px(px(16.0))
            .border_b_1()
            .border_color(hsla(t.c.line))
            .child(Kbd::new(t, self.keymap.show(bindings::LEADER)))
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(leader::title(prefix)),
            )
            .text_size(px(12.0))
            .when(!root, |d| {
                d.child(
                    div()
                        .id("leader-back")
                        .debug_selector(|| "leader-back".to_owned())
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(4.0))
                        .rounded(px(t.radii.control))
                        .cursor_pointer()
                        .hover(|s| s.bg(hsla(t.c.hover)))
                        .on_click(cx.listener(|app, _, window, cx| {
                            app.leader_click("backspace", false, window, cx);
                        }))
                        .child(Kbd::new(t, "⌫"))
                        .child("back"),
                )
            })
            .when(fit.scrolls, |d| {
                d.child(Kbd::new(t, "↑"))
                    .child(Kbd::new(t, "↓"))
                    .child("scroll")
            })
            .child(Kbd::new(t, "esc"))
            .child("close");
        Some(
            div()
                .id("leader-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .items_end()
                .justify_center()
                .pt(px(ABOVE))
                .px(px(BESIDE))
                .pb(px(BELOW))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _, _, cx| app.close_leader(cx)),
                )
                .child(
                    div()
                        .id("leader-panel")
                        .debug_selector(|| "leader-panel".to_owned())
                        .w(px(leader::COLUMN * fit.columns.max(2) as f32))
                        .max_w_full()
                        .max_h_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .bg(hsla(t.c.win))
                        .rounded(px(13.0))
                        .border_1()
                        .border_color(hsla(t.c.line2))
                        .shadow(crate::components::pop_shadow(t.is_dark()))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(head)
                        .child(body),
                )
                .into_any_element(),
        )
    }

    /// The palette, while open.
    pub(crate) fn palette_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let state = self.palette.as_ref()?;
        let t = &self.theme;
        let rows = self.palette_items();
        let mut list = div()
            .id("palette-list")
            .debug_selector(|| "palette-list".to_owned())
            .flex()
            .flex_col()
            .min_h_0()
            .max_h(px(400.0))
            .overflow_y_scroll()
            .track_scroll(&state.scroll)
            .p(px(6.0));
        let mut group = "";
        for (i, row) in rows.iter().enumerate() {
            if row.group != group {
                group = row.group;
                list = list.child(
                    div()
                        .px(px(10.0))
                        .pt(px(8.0))
                        .pb(px(4.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(t.c.fg3))
                        .child(group),
                );
            }
            let on = i == state.selected;
            list = list.child(
                div()
                    .id(("palette-row", i))
                    .min_h(px(34.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(10.0))
                    .rounded(px(t.radii.control))
                    .cursor_pointer()
                    .when(on, |d| d.bg(hsla(t.c.sel)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(t.c.hover))))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        app.run_palette_row(i, window, cx);
                    }))
                    .child(Icon::new(
                        row.icon,
                        if on { t.c.accent_fg } else { t.c.fg2 },
                    ))
                    .child(div().flex_1().truncate().child(row.label.clone()))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(hsla(t.c.fg2))
                            .child(row.hint.clone()),
                    )
                    .children(row.keys.clone().map(|k| Kbd::new(t, k))),
            );
        }
        if rows.is_empty() {
            list = list.child(
                div()
                    .p(px(22.0))
                    .flex()
                    .justify_center()
                    .text_color(hsla(t.c.fg2))
                    .child("Nothing matches. Press Esc to close."),
            );
        }
        let query = if state.query.is_empty() {
            div()
                .flex_1()
                .text_color(hsla(t.c.fg3))
                .child("Type a command, task, agent or setting")
        } else {
            div().flex_1().child(state.query.clone())
        };
        let footer = |keys: &[&str], what: &'static str| {
            let mut d = div().flex().flex_row().items_center().gap(px(4.0));
            for k in keys {
                d = d.child(Kbd::new(t, (*k).to_owned()));
            }
            d.child(what)
        };
        Some(
            div()
                .id("palette-scrim")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                // Not the default stretch: the panel is as tall as its rows.
                .items_start()
                .justify_center()
                .pt(px(96.0))
                .pb(px(24.0))
                .bg(hsla(t.c.scrim))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|app, _, _, cx| {
                        app.palette = None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("palette")
                        .debug_selector(|| "palette".to_owned())
                        .w(px(620.0))
                        .max_h_full()
                        .flex()
                        .flex_col()
                        .bg(hsla(t.c.win))
                        .rounded(px(13.0))
                        .overflow_hidden()
                        .shadow(crate::components::pop_shadow(t.is_dark()))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .h(px(50.0))
                                .flex_none()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(10.0))
                                .px(px(16.0))
                                .border_b_1()
                                .border_color(hsla(t.c.line))
                                .text_size(px(15.0))
                                .child(Icon::new(path::SEARCH, t.c.fg2))
                                .child(query)
                                .child(Kbd::new(t, "esc")),
                        )
                        .child(list)
                        .child(
                            div()
                                .debug_selector(|| "palette-footer".to_owned())
                                .flex_none()
                                .rounded_b(px(13.0))
                                .flex()
                                .flex_row()
                                .gap(px(14.0))
                                .px(px(14.0))
                                .py(px(8.0))
                                .border_t_1()
                                .border_color(hsla(t.c.line))
                                .bg(hsla(t.c.raised))
                                .text_size(px(11.5))
                                .text_color(hsla(t.c.fg2))
                                .child(footer(&["↑", "↓"], "move"))
                                .child(footer(&["⏎"], "run"))
                                .child(footer(&["⌃n", "⌃p"], "also move")),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use futures::channel::mpsc::unbounded;
    use gpui::{TestAppContext, VisualTestContext};

    use super::bindings::{Binding, platform_keys};
    use super::registry::COMMANDS;
    use super::*;
    use crate::shell::actions::menus;
    use crate::shell::nav::Destination;
    use crate::store::{Finder, Found, Update};

    #[test]
    fn clipboard_keys_typed_characters_and_pasted_text() {
        fn ks(s: &'static str) -> Keystroke {
            Keystroke::parse(s).unwrap()
        }
        let (paste, copy, cut, shifted) = if cfg!(target_os = "macos") {
            ("cmd-v", "cmd-c", "cmd-x", "cmd-shift-v")
        } else {
            ("ctrl-v", "ctrl-c", "ctrl-x", "ctrl-shift-v")
        };
        assert_eq!(clip_key(&ks(paste)), Some(Clip::Paste));
        assert_eq!(clip_key(&ks(copy)), Some(Clip::Copy));
        assert_eq!(clip_key(&ks(cut)), Some(Clip::Cut));
        assert_eq!(clip_key(&ks(shifted)), None);
        assert_eq!(clip_key(&ks("v")), None);
        let mut at = ks("alt-2");
        at.key_char = Some("@".into());
        assert_eq!(typed(&at), Some("@"));
        let mut ctrl = ks("ctrl-a");
        ctrl.key_char = Some("a".into());
        assert_eq!(typed(&ctrl), None);
        assert_eq!(paste_text("a\r\nb\tc\n", false), "a b c");
        assert_eq!(paste_text("a\r\nb\n\n", true), "a\nb");
    }

    fn open(
        cx: &mut TestAppContext,
    ) -> (
        gpui::Entity<TakoApp>,
        &mut VisualTestContext,
        futures::channel::mpsc::UnboundedSender<Update>,
    ) {
        let (tx, rx) = unbounded();
        let (view, cx) = cx.add_window_view(move |window, cx| TakoApp::new(rx, None, window, cx));
        (view, cx, tx)
    }

    #[test]
    fn a_step_past_either_end_goes_on_from_the_other() {
        assert_eq!(wrap(0, 1, 3), 1);
        assert_eq!(wrap(2, 1, 3), 0);
        assert_eq!(wrap(0, -1, 3), 2);
        // A list that got shorter starts from its last row.
        assert_eq!(wrap(9, -1, 3), 1);
        assert_eq!((wrap(0, 1, 1), wrap(0, -1, 1)), (0, 0));
        assert_eq!(wrap(4, 1, 0), 0);
        // To an end, wherever it is.
        assert_eq!((wrap(1, FIRST, 3), wrap(1, LAST, 3)), (0, 2));
        assert_eq!((wrap(9, FIRST, 0), wrap(9, LAST, 0)), (0, 0));
    }

    #[test]
    fn zero_and_dollar_go_to_the_ends_of_a_list() {
        let step = |k: &'static str| list_step(&Keystroke::parse(k).unwrap().with_simulated_ime());
        assert_eq!((step("0"), step("$")), (Some(FIRST), Some(LAST)));
        assert_eq!((step("home"), step("end")), (Some(FIRST), Some(LAST)));
        assert_eq!((step("j"), step("k")), (Some(1), Some(-1)));
        // Shift with the digit, as a keyboard sends it.
        let typed = Keystroke {
            modifiers: gpui::Modifiers::shift(),
            key: "4".into(),
            key_char: Some("$".into()),
        };
        assert_eq!(list_step(&typed), Some(LAST));
        assert_eq!((step("ctrl-0"), step("4")), (None, None));
    }

    /// Space g t opens Tasks through the which-key panel; Backspace steps back, Escape closes.
    #[gpui::test]
    fn the_leader_sequence_runs_its_command(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx);
        cx.simulate_keystrokes("space");
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, Some(Vec::new()));
        });
        assert!(cx.debug_bounds("leader-panel").is_some());
        cx.simulate_keystrokes("g");
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, Some(vec!["g".to_owned()]))
        });
        cx.simulate_keystrokes("backspace g t");
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, None);
            assert_eq!(app.shell.destination, Destination::Tasks);
        });
        cx.simulate_keystrokes("space escape");
        view.read_with(cx, |app, _| assert_eq!(app.leader, None));
        cx.simulate_keystrokes("space q");
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, None);
            assert_eq!(app.toast.as_deref(), Some("Nothing is bound to ␣ q"));
        });
        // Space k opens the palette, and plain keys then go to its query, not the leader.
        cx.simulate_keystrokes("space k");
        view.read_with(cx, |app, _| assert!(app.palette.is_some()));
    }

    /// On Tasks, Space shows the screen's own keys first, then the leader's grouped, with no
    /// moving keys; a screen key pressed in the panel closes it and acts on the screen.
    #[gpui::test]
    fn the_which_key_panel_follows_the_screen(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx);
        view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
        cx.simulate_keystrokes("space");
        let view_before = view.read_with(cx, |app, _| {
            let sections = app.which_key_sections(&[]);
            let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
            assert_eq!(
                titles,
                ["Tasks · press directly", "Everywhere", "Go to", "View"]
            );
            let page = &sections[0].hints;
            assert!(page.iter().any(|h| h.key == "v"), "{page:?}");
            assert!(page.iter().any(|h| h.key == "/"), "{page:?}");
            for moving in ["j", "k", "h", "l", "⏎", "↑", "↓", "j k"] {
                assert!(
                    !page.iter().any(|h| h.key == moving),
                    "{moving} in {page:?}"
                );
            }
            assert!(sections[2].hints.iter().any(|h| h.key == "g" && h.group));
            app.tasks.view
        });
        cx.simulate_keystrokes("v");
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, None);
            assert_ne!(app.tasks.view, view_before);
        });
        // Inside a group the panel shows only that group.
        cx.simulate_keystrokes("space g");
        view.read_with(cx, |app, _| {
            let sections = app.which_key_sections(&["g".to_owned()]);
            assert_eq!(sections.len(), 1);
            assert_eq!(sections[0].title, "Go to");
        });
    }

    /// No key shows twice on any screen, and in Projects n, e and w are the screen's.
    #[gpui::test]
    fn which_key_lines_never_clash(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx);
        for d in Destination::ALL {
            view.update(cx, |app, cx| {
                app.go(d, cx);
                let sections = app.which_key_sections(&[]);
                let mut keys: Vec<&str> = sections
                    .iter()
                    .flat_map(|s| &s.hints)
                    .map(|h| h.key.as_str())
                    .collect();
                keys.sort_unstable();
                let all = keys.len();
                keys.dedup();
                assert_eq!(keys.len(), all, "{d:?}: {sections:?}");
            });
        }
        view.update(cx, |app, cx| app.go(Destination::Projects, cx));
        cx.simulate_keystrokes("space n");
        cx.run_until_parked();
        view.update(cx, |app, _| {
            assert!(app.on_start(), "opens a folder");
            app.start.left();
            assert!(!app.show_archived);
        });
        cx.simulate_keystrokes("space .");
        view.read_with(cx, |app, _| {
            assert!(app.show_archived);
            let sections = app.which_key_sections(&[]);
            let label = |l: &str| sections.iter().flat_map(|s| &s.hints).any(|h| h.label == l);
            assert!(label("Hide archived"));
        });
        cx.simulate_keystrokes("space E");
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.destination, Destination::Activity);
        });
    }

    /// The status bar's and the sidebar's leader buttons open the panel, its lines press their
    /// keys, and a click outside closes it.
    #[gpui::test]
    fn the_which_key_panel_works_by_mouse(cx: &mut TestAppContext) {
        fn click(cx: &mut VisualTestContext, name: &'static str) {
            cx.run_until_parked();
            let b = cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}"));
            cx.simulate_click(b.center(), gpui::Modifiers::none());
            cx.run_until_parked();
        }
        let (view, cx, _tx) = open(cx);
        cx.simulate_resize(gpui::size(px(1280.0), px(820.0)));
        view.update(cx, |app, cx| app.go(Destination::Tasks, cx));
        for button in ["status-leader", "side-leader"] {
            click(cx, button);
            view.read_with(cx, |app, _| assert_eq!(app.leader, Some(Vec::new())));
            // Inside the panel, off its lines: stays open.
            let panel = cx.debug_bounds("leader-panel").unwrap();
            let inside = panel.origin + gpui::point(px(200.0), px(20.0));
            cx.simulate_click(inside, gpui::Modifiers::none());
            view.read_with(cx, |app, _| assert!(app.leader.is_some()));
            // On the button again, which is outside: closes, and doesn't open again.
            click(cx, button);
            view.read_with(cx, |app, _| assert_eq!(app.leader, None));
        }

        let before = view.read_with(cx, |app, _| app.tasks.view);
        click(cx, "status-leader");
        click(cx, "leader-page-v");
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, None);
            assert_ne!(app.tasks.view, before);
        });

        click(cx, "status-leader");
        click(cx, "leader-key-g");
        click(cx, "leader-back");
        view.read_with(cx, |app, _| assert_eq!(app.leader, Some(Vec::new())));
        click(cx, "leader-key-g");
        click(cx, "leader-key-u");
        view.read_with(cx, |app, _| {
            assert_eq!(app.leader, None);
            assert_eq!(app.shell.destination, Destination::Usage);
        });

        // A small window keeps the whole panel on screen.
        cx.simulate_resize(gpui::size(px(800.0), px(480.0)));
        click(cx, "status-leader");
        let panel = cx.debug_bounds("leader-panel").unwrap();
        assert!(panel.top() >= px(0.0) && panel.bottom() <= px(480.0));
    }

    /// ⌘P opens the palette; typing narrows it; Enter runs the row; tasks are found too.
    #[gpui::test]
    fn the_palette_finds_and_runs(cx: &mut TestAppContext) {
        let (view, cx, tx) = open(cx);
        tx.unbounded_send(Update::Finder(Finder {
            tasks: vec![Found {
                label: "SHOP-42 Add CSV export".into(),
                hint: "In progress".into(),
                ..Found::default()
            }],
            ..Finder::default()
        }))
        .unwrap();
        cx.run_until_parked();
        cx.simulate_keystrokes(&platform_keys("cmd-p"));
        view.read_with(cx, |app, _| assert!(app.palette.is_some()));
        cx.simulate_keystrokes("u s a g");
        view.read_with(cx, |app, _| {
            assert_eq!(app.palette.as_ref().map(|p| p.query.as_str()), Some("usag"));
            assert_eq!(app.palette_items()[0].label, "Usage");
        });
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| {
            assert!(app.palette.is_none());
            assert_eq!(app.shell.destination, Destination::Usage);
        });
        cx.simulate_keystrokes(&platform_keys("cmd-p"));
        cx.simulate_keystrokes("s h o p - 4 enter");
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.destination, Destination::Tasks);
            assert_eq!(
                app.detail.as_ref().unwrap().task,
                "SHOP-42",
                "its page opens"
            );
        });
        cx.simulate_keystrokes(&platform_keys("cmd-p"));
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |app, _| assert!(app.palette.is_none()));
    }

    /// The which-key panel stays inside any window, with every key showing or a scroll away.
    #[gpui::test]
    fn the_which_key_panel_stays_in_the_window(cx: &mut TestAppContext) {
        let (view, cx, _tx) = open(cx);
        view.update(cx, |app, cx| app.go(Destination::Sessions, cx));
        // Normal, a quarter tile, a tall strip, a short strip, tiny: columns, and if it scrolls.
        for (w, h, columns, scrolls) in [
            (1280.0, 820.0, 2, false),
            (760.0, 480.0, 2, true),
            (480.0, 1400.0, 1, false),
            (1600.0, 640.0, 4, false),
            (320.0, 300.0, 1, true),
        ] {
            cx.simulate_resize(gpui::size(px(w), px(h)));
            cx.simulate_keystrokes("space");
            cx.run_until_parked();
            let at = format!("{w}x{h}");
            let panel = cx.debug_bounds("leader-panel").expect("panel");
            assert!(panel.left() >= px(16.0), "{at} {panel:?}");
            assert!(panel.right() <= px(w - 16.0), "{at} {panel:?}");
            assert!(panel.top() >= px(24.0), "{at} {panel:?}");
            assert!(panel.bottom() <= px(h - 40.0), "{at} {panel:?}");
            let (most, fit) = view.read_with(cx, |app, _| {
                let sections = app.which_key_sections(&[]);
                let lines: Vec<usize> = sections.iter().map(|s| s.hints.len()).collect();
                (
                    app.leader_scroll.max_offset().y,
                    leader::fit(&lines, true, w - 32.0, h - 64.0),
                )
            });
            // The computed fit, which shows the scroll keys, agrees with the real layout.
            assert_eq!(fit, leader::Fit { columns, scrolls }, "{at}");
            assert_eq!(most > px(0.0), scrolls, "{at} {most:?}");
            if scrolls {
                cx.simulate_keystrokes("end");
                view.read_with(cx, |app, _| {
                    assert_eq!(app.leader_scroll.offset().y, -most);
                });
                cx.simulate_keystrokes("up");
                view.read_with(cx, |app, _| {
                    assert!(app.leader.is_some(), "scrolling keeps the panel open");
                    assert!(app.leader_scroll.offset().y > -most);
                });
            }
            cx.simulate_keystrokes("escape");
        }
    }

    /// The palette's panel is as tall as its rows, scrolls a long list with the selection in
    /// view, and stays inside a small window.
    #[gpui::test]
    fn the_palette_panel_fits_its_rows(cx: &mut TestAppContext) {
        fn bounds(cx: &mut VisualTestContext, name: &'static str) -> gpui::Bounds<gpui::Pixels> {
            cx.run_until_parked();
            cx.debug_bounds(name).unwrap_or_else(|| panic!("no {name}"))
        }
        /// The panel ends right under its footer.
        fn hugs(cx: &mut VisualTestContext) -> gpui::Pixels {
            let panel = bounds(cx, "palette");
            assert_eq!(panel.bottom(), bounds(cx, "palette-footer").bottom());
            panel.size.height
        }
        let (view, cx, _tx) = open(cx);
        cx.simulate_resize(gpui::size(px(1280.0), px(820.0)));
        cx.simulate_keystrokes(&platform_keys("cmd-p"));
        let many = hugs(cx);
        assert_eq!(bounds(cx, "palette-list").size.height, px(400.0));

        // The last row is below the fold until the selection gets there.
        let rows = view.read_with(cx, |app, _| app.palette_items().len());
        for _ in 1..rows {
            cx.simulate_keystrokes("down");
        }
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            let p = app.palette.as_ref().unwrap();
            assert_eq!(p.selected, rows - 1);
            let last = palette::list_child(&app.palette_items(), p.selected);
            let row = p.scroll.bounds_for_item(last).unwrap();
            let bottom = row.bottom() + p.scroll.offset().y;
            assert!(p.scroll.offset().y < px(0.0));
            assert!(bottom <= p.scroll.bounds().bottom(), "{bottom:?}");
        });

        cx.simulate_keystrokes("u s a g");
        let few = hugs(cx);
        assert!(few < many, "{few:?} {many:?}");
        cx.simulate_keystrokes("z z z z");
        view.read_with(cx, |app, _| assert!(app.palette_items().is_empty()));
        assert!(hugs(cx) < many);

        // A small window: the list gives way, the footer stays on screen.
        cx.simulate_keystrokes("escape");
        cx.simulate_resize(gpui::size(px(800.0), px(480.0)));
        cx.simulate_keystrokes(&platform_keys("cmd-p"));
        hugs(cx);
        assert!(bounds(cx, "palette").bottom() <= px(480.0 - 24.0));
    }

    /// takod's rows replace the built-ins; your conflicting row is refused with a message and
    /// your own binding works.
    #[gpui::test]
    fn your_rows_bind_and_a_conflict_is_refused(cx: &mut TestAppContext) {
        let (view, cx, tx) = open(cx);
        let row = |keys: &str, command: &str, screen: Option<&str>| Binding {
            context: "global".into(),
            keys: keys.into(),
            command: command.into(),
            args: screen.map(|s| serde_json::json!({ "screen": s })),
        };
        tx.unbounded_send(Update::Keys {
            rows: vec![
                row("cmd-k", "palette.open", None),
                row("cmd-j", "nav.go", Some("agents")),
                row("cmd-k", "sidebar.cycle", None),
            ],
            leader: "space".into(),
        })
        .unwrap();
        cx.run_until_parked();
        view.read_with(cx, |app, _| {
            let toast = app.toast.as_deref().unwrap_or_default().to_owned();
            assert!(toast.starts_with("Key binding refused: "), "{toast}");
            assert!(toast.contains("Open the command palette"), "{toast}");
        });
        cx.simulate_keystrokes(&platform_keys("cmd-j"));
        view.read_with(cx, |app, _| {
            assert_eq!(app.shell.destination, Destination::Agents)
        });
        // No leader rows: Space does nothing.
        cx.simulate_keystrokes("space");
        view.read_with(cx, |app, _| assert_eq!(app.leader, None));
    }

    /// Every action the menu bar offers is a registered command, so the palette has it too.
    #[test]
    fn every_menu_action_is_in_the_registry() {
        let names: Vec<&str> = COMMANDS.iter().map(|c| (c.action)().name()).collect();
        for menu in menus(0) {
            for item in menu.items {
                if let gpui::MenuItem::Action {
                    action, os_action, ..
                } = item
                    && os_action.is_none()
                {
                    assert!(
                        names.contains(&action.name()),
                        "{} isn't registered",
                        action.name()
                    );
                }
            }
        }
    }
}
