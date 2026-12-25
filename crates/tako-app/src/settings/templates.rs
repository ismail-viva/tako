//! Settings → Prompt templates. The moments (when Tako sends a template) run down the left; the
//! chosen moment's templates are tabs over the body, and beside the body sit the preview and the
//! variables, so nothing about a template is a scroll or a click away.

use std::ops::Range;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClipboardItem, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement as _, Keystroke, Rgba, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, UnderlineStyle, div, px,
};
use tako_core::placeholder::{self, Piece};
use tako_proto::setup::Variable;

use super::model::{self, Field, FormKind, Template};
use super::placeholder_hints;
use crate::agents::OnClick;
use crate::app::TakoApp;
use crate::components::badge::Kbd;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, wash};
use crate::selection::SelectText as _;
use crate::shell::actions::key;
use crate::textedit::Caret;
use crate::theme::{Colors, Theme};

/// The page stacks (a picker in place of the list of moments) below this much room.
const STACK_BELOW: f32 = 700.0;
/// The list of moments' width.
const RAIL: f32 = 216.0;
/// The longest text a find box takes.
pub(super) const FIND_MAX: usize = 60;

/// A find box: its text, the caret in it, and whether keys go to it.
#[derive(Debug, Default)]
pub(crate) struct Find {
    /// What is typed.
    pub(crate) text: String,
    /// The caret in it.
    pub(crate) caret: Caret,
    /// Keys go to it.
    pub(crate) on: bool,
}

impl Find {
    /// What to look for: trimmed, in lower case.
    pub(super) fn query(&self) -> String {
        self.text.trim().to_lowercase()
    }

    /// Empties it and gives the keys back.
    pub(super) fn clear(&mut self) {
        self.text.clear();
        self.caret.reset();
        self.on = false;
    }
}

/// What tells one find box from the other.
#[derive(Clone, Copy)]
pub(super) struct FindLook {
    /// Its element id.
    pub(super) id: &'static str,
    /// What it says while empty.
    pub(super) hint: &'static str,
    /// The command that starts it, for its keycap; empty for none.
    pub(super) keycap: &'static str,
    /// Puts its caret where a click landed.
    pub(super) place: fn(&mut TakoApp, usize, bool),
}

/// How the template a moment uses differs from what Tako ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    /// Tako's own, untouched.
    Shipped,
    /// Tako's own with a changed body.
    Edited,
    /// One you wrote.
    Yours,
}

/// A moment: when Tako sends a template (a template kind), and what it sends then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Moment {
    /// The kind: `launch`, `recap`, ….
    pub(crate) kind: String,
    /// The template in use; empty when it isn't on show.
    pub(crate) in_use: String,
    /// How that one differs from Tako's.
    pub(crate) mark: Mark,
    /// How many templates it has.
    pub(crate) count: usize,
}

/// The moments of `all` (sorted by kind), in order.
pub(crate) fn moments(all: &[Template]) -> Vec<Moment> {
    let mut out: Vec<Moment> = Vec::new();
    for t in all {
        if out.last().is_none_or(|m| m.kind != t.kind) {
            out.push(Moment {
                kind: t.kind.clone(),
                in_use: String::new(),
                mark: Mark::Shipped,
                count: 0,
            });
        }
        let Some(m) = out.last_mut() else {
            continue;
        };
        m.count += 1;
        if t.active {
            m.in_use.clone_from(&t.name);
            m.mark = match (t.builtin, t.edited) {
                (false, _) => Mark::Yours,
                (true, true) => Mark::Edited,
                (true, false) => Mark::Shipped,
            };
        }
    }
    out
}

/// When a kind's template is sent, and the heading its moment sits under.
pub(crate) fn about_kind(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "launch" => ("When an agent starts a task", "Starting and resuming"),
        "recap" => (
            "When an agent picks a task up again",
            "Starting and resuming",
        ),
        "collaboration" => ("Part of every stage, in every workflow", "Working together"),
        _ => ("", "Other"),
    }
}

fn kind_glyph(kind: &str) -> Glyph {
    match kind {
        "launch" => path::ROCKET,
        "recap" => path::HISTORY,
        "collaboration" => path::AGENTS,
        _ => path::DOC,
    }
}

fn kind_color(c: &Colors, kind: &str) -> Rgba {
    match kind {
        "launch" => c.blue,
        "recap" => c.green,
        "collaboration" => c.violet,
        _ => c.gray,
    }
}

/// Whether a moment fits what is typed in the find box (`query`, lower case).
fn moment_fits(kind: &str, query: &str) -> bool {
    let (when, group) = about_kind(kind);
    query.is_empty()
        || [model::kind_label(kind).as_str(), when, group]
            .iter()
            .any(|s| s.to_lowercase().contains(query))
}

/// A variable's group: what stands before its dot.
pub(crate) fn space(name: &str) -> &str {
    name.split_once('.').map_or(name, |(s, _)| s)
}

fn space_color(c: &Colors, name: &str) -> Rgba {
    match space(name) {
        "agent" => c.violet,
        "task" => c.blue,
        "session" => c.green,
        "workspace" => c.orange,
        "project" => c.yellow,
        "team" => c.be,
        "message" => c.fe,
        "approval" => c.red,
        _ => c.gray,
    }
}

/// Where each closed placeholder of `body` is and its name, and whether a `{{` is left open
/// (what follows that one is plain text).
pub(crate) fn spots(body: &str) -> (Vec<(Range<usize>, &str)>, bool) {
    let (pieces, open) = match placeholder::parse(body) {
        Ok(pieces) => (pieces, false),
        Err(e) => (
            body.get(..e.offset)
                .and_then(|head| placeholder::parse(head).ok())
                .unwrap_or_default(),
            true,
        ),
    };
    let spots = pieces
        .into_iter()
        .filter_map(|p| match p {
            Piece::Var { name, offset } => {
                let end = offset + body.get(offset..)?.find("}}")? + 2;
                Some((offset..end, name))
            }
            Piece::Text(_) => None,
        })
        .collect();
    (spots, open)
}

/// The variables `body` uses, in order of first use.
pub(crate) fn used(body: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for (_, name) in spots(body).0 {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The names `body` uses that aren't variables, each with the variable it most likely stands
/// for. Empty until the variables are known.
pub(crate) fn unknown(body: &str, known: &[String]) -> Vec<(String, Option<String>)> {
    if known.is_empty() {
        return Vec::new();
    }
    used(body)
        .into_iter()
        .filter(|n| !known.iter().any(|k| k == n))
        .map(|n| {
            let meant = placeholder::nearest(n, known.iter().map(String::as_str));
            (n.to_owned(), meant.map(str::to_owned))
        })
        .collect()
}

/// `body` with every `{{from}}` written as `{{to}}`.
pub(crate) fn renamed(body: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut at = 0;
    for (range, name) in spots(body).0 {
        if name == from {
            out.push_str(body.get(at..range.start).unwrap_or_default());
            out.push_str("{{");
            out.push_str(to);
            out.push_str("}}");
            at = range.end;
        }
    }
    out.push_str(body.get(at..).unwrap_or_default());
    out
}

/// `body` as the agent reads it with the sample values in, and where each value went: `true`
/// for a sample, `false` for a name that isn't a variable (left as written).
pub(crate) fn filled(body: &str, about: &[Variable]) -> (String, Vec<(Range<usize>, bool)>) {
    let mut out = String::with_capacity(body.len());
    let mut marks = Vec::new();
    let mut at = 0;
    for (range, name) in spots(body).0 {
        out.push_str(body.get(at..range.start).unwrap_or_default());
        let start = out.len();
        match about.iter().find(|v| v.name == name) {
            Some(v) => out.push_str(&v.sample),
            None => out.push_str(body.get(range.clone()).unwrap_or_default()),
        }
        if out.len() > start {
            marks.push((start..out.len(), about.iter().any(|v| v.name == name)));
        }
        at = range.end;
    }
    out.push_str(body.get(at..).unwrap_or_default());
    (out, marks)
}

/// The first line of a sample value, with a mark when there is more.
fn first_line(sample: &str) -> String {
    let mut lines = sample.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() {
        format!("{first} …")
    } else {
        first.to_owned()
    }
}

fn plural(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// What the page draws a template from: the saved one, or the form over it.
struct Shown<'a> {
    body: &'a str,
    editing: bool,
    fresh: bool,
}

impl TakoApp {
    /// The templates of the chosen moment.
    fn template_variants(&self) -> Vec<Template> {
        let Some(chosen) = self.chosen_template() else {
            return Vec::new();
        };
        let mut all = self.settings_templates();
        all.retain(|t| t.kind == chosen.kind);
        all
    }

    /// The moments the list shows: those that fit the find box.
    fn moments_shown(&self) -> Vec<Moment> {
        let query = self.settings_ui.moment_find.query();
        let mut all = moments(&self.settings_templates());
        all.retain(|m| moment_fits(&m.kind, &query));
        all
    }

    /// Chooses a moment: the template it uses, else its first.
    pub(crate) fn templates_pick_moment(&mut self, kind: &str) {
        let all = self.settings_templates();
        let mut of_kind = all.iter().filter(|t| t.kind == kind);
        let pick = of_kind
            .clone()
            .find(|t| t.active)
            .or_else(|| of_kind.next());
        if let Some(t) = pick {
            self.settings_ui.template = Some(t.id.clone());
            self.settings_ui.var_group = None;
        }
    }

    /// Moves to the next moment on show (`by` rows down).
    pub(crate) fn templates_move_moment(&mut self, by: isize) {
        let shown = self.moments_shown();
        let kind = self.chosen_template().map(|t| t.kind);
        let at = shown.iter().position(|m| Some(&m.kind) == kind.as_ref());
        let next = match at {
            Some(at) => crate::keys::wrap(at, by, shown.len()),
            None => 0,
        };
        if let Some(m) = shown.get(next) {
            let kind = m.kind.clone();
            self.templates_pick_moment(&kind);
        }
    }

    /// Moves to the next template of the chosen moment.
    pub(crate) fn templates_move_variant(&mut self, by: isize) {
        let all = self.template_variants();
        let at = self
            .chosen_template()
            .and_then(|t| all.iter().position(|x| x.id == t.id))
            .unwrap_or(0);
        self.settings_ui.template = all
            .get(crate::keys::wrap(at, by, all.len()))
            .map(|t| t.id.clone());
    }

    /// Whether a find box of the page takes the keys.
    pub(crate) fn templates_finding(&self) -> bool {
        let ui = &self.settings_ui;
        self.on_settings()
            && self.pane() == model::TEMPLATES
            && (ui.moment_find.on || ui.var_find.on)
    }

    /// Starts typing in the moments' find box.
    pub(crate) fn templates_find_moment(&mut self) {
        self.settings_ui.var_find.on = false;
        self.settings_ui.moment_find.on = true;
        self.settings_ui.moments_open = true;
    }

    /// Starts typing in the variables' find box.
    pub(crate) fn templates_find_variable(&mut self) {
        self.settings_ui.moment_find.on = false;
        self.settings_ui.var_find.on = true;
    }

    /// A keystroke while a find box takes keys; true when used.
    pub(crate) fn templates_find_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let vars = self.settings_ui.var_find.on;
        let ui = &mut self.settings_ui;
        let find = if vars {
            &mut ui.var_find
        } else {
            &mut ui.moment_find
        };
        let m = ks.modifiers;
        let mut pick = false;
        if find.caret.key(&mut find.text, ks, false).is_some() {
            // An editing key: the caret did it.
        } else if crate::keys::clip_key(ks) == Some(crate::keys::Clip::Paste) {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                let text = crate::keys::paste_text(&text, false);
                find.caret.insert(&mut find.text, &text, Some(FIND_MAX));
            }
        } else {
            match ks.key.as_str() {
                "escape" => find.clear(),
                "enter" => {
                    find.on = false;
                    pick = vars;
                }
                "tab" | "down" => find.on = false,
                "space" => find.caret.insert(&mut find.text, " ", Some(FIND_MAX)),
                k => match crate::keys::typed(ks) {
                    Some(c) => find.caret.insert(&mut find.text, c, Some(FIND_MAX)),
                    // Quit and close-window go on to their bindings; other shortcuts wait.
                    None if m.platform || m.control || m.alt => return matches!(k, "q" | "w"),
                    None => {}
                },
            }
        }
        if vars {
            // Enter takes the first variable found.
            if pick && let Some(name) = self.variables_found().first().map(|v| v.name.clone()) {
                self.templates_use_variable(&name, cx);
            }
        } else {
            // The chosen moment stays one of those on show.
            let shown = self.moments_shown();
            let kind = self.chosen_template().map(|t| t.kind);
            if !shown.iter().any(|m| Some(&m.kind) == kind.as_ref())
                && let Some(first) = shown.first()
            {
                let kind = first.kind.clone();
                self.templates_pick_moment(&kind);
            }
            if !self.settings_ui.moment_find.on {
                self.settings_ui.moments_open = false;
            }
            self.settings_ask_preview();
        }
        cx.notify();
        true
    }

    /// The variables the find box asks for: every one whose name or help has the text.
    fn variables_found(&self) -> Vec<Variable> {
        let query = self.settings_ui.var_find.query();
        if query.is_empty() {
            return Vec::new();
        }
        self.settings_ui
            .about
            .iter()
            .filter(|v| v.name.contains(&query) || v.help.to_lowercase().contains(&query))
            .cloned()
            .collect()
    }

    /// A click on a variable: typed at the caret while the body is edited, else copied.
    pub(crate) fn templates_use_variable(&mut self, name: &str, cx: &mut Context<Self>) {
        let text = format!("{{{{{name}}}}}");
        match self
            .settings_ui
            .form
            .as_mut()
            .filter(|f| f.body().is_some())
        {
            Some(form) => {
                form.focus_on(Field::Body);
                form.type_text(&text);
                self.settings_ask_preview();
            }
            None => {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                self.toast(format!("Copied {text}"), cx);
            }
        }
        cx.notify();
    }

    /// The first mistyped variable of the body being edited that has a likely meaning, and it.
    fn template_fix(&self) -> Option<(String, String)> {
        let body = self.settings_ui.form.as_ref()?.body()?;
        unknown(body, &self.settings_ui.known)
            .into_iter()
            .find_map(|(name, meant)| Some((name, meant?)))
    }

    /// Writes the variable a mistyped one stands for; false when there is none to fix.
    pub(crate) fn templates_apply_fix(&mut self, cx: &mut Context<Self>) -> bool {
        let Some((from, to)) = self.template_fix() else {
            return false;
        };
        if let Some(form) = self.settings_ui.form.as_mut() {
            let body = renamed(form.get(Field::Body), &from, &to);
            form.set(Field::Body, body);
            form.error = None;
        }
        self.settings_ask_preview();
        cx.notify();
        true
    }

    /// A variable is being typed at the caret: its `{{` is open on purpose, not by mistake.
    fn template_typing(&self) -> bool {
        self.pane_form().is_some_and(|f| f.typing().is_some())
    }

    /// The Prompt templates page.
    pub(crate) fn settings_templates_view(&self, t: &Arc<Theme>) -> AnyElement {
        let Some(tpl) = self.chosen_template() else {
            return StateView::empty(
                t,
                "No templates",
                format!(
                    "Press {} to add one.",
                    self.keys_of("settings.new@settings")
                ),
            )
            .into_any_element();
        };
        let form = self.pane_form();
        let shown = Shown {
            body: form.and_then(|f| f.body()).unwrap_or(&tpl.body),
            editing: form.is_some(),
            fresh: self.settings_fresh(),
        };
        let stacked = self.settings_ui.room < STACK_BELOW;
        let all = moments(&self.settings_templates());
        let moment = all.iter().find(|m| m.kind == tpl.kind);
        let columns = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(14.0))
            .child(
                wider(div().flex_1().min_w(px(340.0))).child(self.template_card(t, &tpl, &shown)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(280.0))
                    .gap(px(14.0))
                    .child(self.template_preview(t, &shown))
                    .child(self.template_variables(t, &shown)),
            );
        let detail = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(12.0))
            .children(moment.map(|m| moment_head(t, m)))
            .child(columns);
        if stacked {
            let open = self.settings_ui.moments_open;
            return div()
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(self.moment_picker(t, &all, &tpl.kind))
                .when(open, |d| d.child(self.moment_rail(t, &tpl.kind, true)))
                .child(detail)
                .into_any_element();
        }
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(self.moment_rail(t, &tpl.kind, false))
            .child(detail)
            .into_any_element()
    }

    /// A find box.
    pub(super) fn find_box(
        &self,
        t: &Arc<Theme>,
        find: &Find,
        look: &FindLook,
        start: OnClick,
    ) -> gpui::Stateful<gpui::Div> {
        let c = &t.c;
        let FindLook {
            id,
            hint,
            keycap,
            place,
        } = *look;
        let typing = find.on;
        let inner = if typing && !find.text.is_empty() {
            let edit =
                crate::new_task::Editing::of(find.caret, self.settings_ui.weak.clone(), place);
            crate::new_task::edited_text(t, &find.text, edit)
        } else if find.text.is_empty() {
            let caret = div().w(px(1.5)).h(px(14.0)).bg(hsla(c.accent_fg));
            div()
                .flex()
                .flex_row()
                .items_center()
                .text_color(hsla(c.fg3))
                .when(typing, |d| d.child(caret))
                .child(hint)
                .into_any_element()
        } else {
            div().truncate().child(find.text.clone()).into_any_element()
        };
        div()
            .id(id)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.0))
            .h(px(30.0))
            .px(px(9.0))
            .rounded(px(t.radii.input))
            .bg(hsla(c.content))
            .border_1()
            .border_color(hsla(if typing { c.accent_ring } else { c.line2 }))
            .text_size(px(12.5))
            .cursor_text()
            .on_click(start)
            .child(Icon::new(path::SEARCH, c.fg3).size(13.0))
            .child(div().flex_1().min_w_0().child(inner))
            .when(!typing, |d| d.child(Kbd::new(t, self.keys_of(keycap))))
    }

    /// The list of moments: a find box, then each moment under its heading.
    fn moment_rail(&self, t: &Arc<Theme>, chosen: &str, wide: bool) -> AnyElement {
        let c = &t.c;
        let shown = self.moments_shown();
        let start = self.settings_click(|app, _| app.templates_find_moment());
        let find = self.find_box(
            t,
            &self.settings_ui.moment_find,
            &FindLook {
                id: "settings-moment-find",
                hint: "Find a moment",
                keycap: "settings.filter@settings",
                place: |app, at, extend| {
                    let find = &mut app.settings_ui.moment_find;
                    find.caret.place(&find.text, at, extend);
                },
            },
            start,
        );
        let mut list = div().flex().flex_col().gap(px(1.0));
        let mut heading = "";
        for (i, m) in shown.iter().enumerate() {
            let (_, group) = about_kind(&m.kind);
            if group != heading {
                heading = group;
                list = list.child(
                    div()
                        .px(px(8.0))
                        .pt(px(10.0))
                        .pb(px(3.0))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg3))
                        .child(group.to_uppercase()),
                );
            }
            let on = m.kind == chosen;
            let kind = m.kind.clone();
            let pick = self.settings_click(move |app, _| {
                app.templates_pick_moment(&kind);
                app.settings_ui.moments_open = false;
                app.settings_ask_preview();
            });
            let tint = kind_color(c, &m.kind);
            let dot = match m.mark {
                Mark::Shipped => None,
                Mark::Edited => Some(c.orange),
                Mark::Yours => Some(c.violet),
            };
            let row = div()
                .id(("settings-moment", i))
                .debug_selector(|| format!("settings-moment-{}", m.kind))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .min_h(px(44.0))
                .px(px(8.0))
                .py(px(4.0))
                .rounded(px(t.radii.control))
                .border_1()
                .border_color(hsla(if on { c.accent_ring } else { c.raised }))
                .when(on, |d| d.bg(hsla(c.accent_soft)))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .cursor_pointer()
                .on_click(pick)
                .child(icon_tile(m, tint, 26.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.0))
                                .font_weight(if on {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(hsla(c.fg))
                                .child(model::kind_label(&m.kind)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(5.0))
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.0))
                                .text_color(hsla(c.fg2))
                                .child(div().truncate().child(if m.in_use.is_empty() {
                                    "none in use".to_owned()
                                } else {
                                    m.in_use.clone()
                                }))
                                .children(dot.map(|color| {
                                    div()
                                        .flex_none()
                                        .size(px(6.0))
                                        .rounded_full()
                                        .bg(hsla(color))
                                })),
                        ),
                )
                .child(
                    div()
                        .flex_none()
                        .font(t.fonts.mono.clone())
                        .text_size(px(10.5))
                        .text_color(hsla(c.fg3))
                        .child(m.count.to_string()),
                );
            list = list.child(div().child(row).children(self.settings_ui.reveal.mark(on)));
        }
        if shown.is_empty() {
            list = list.child(
                div()
                    .px(px(8.0))
                    .py(px(12.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child("No moment fits. Esc clears the search."),
            );
        }
        let legend = |color: Rgba, text: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .child(div().size(px(6.0)).rounded_full().bg(hsla(color)))
                .child(text)
        };
        let foot = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.0))
            .gap_y(px(3.0))
            .mt(px(6.0))
            .px(px(8.0))
            .pt(px(8.0))
            .pb(px(2.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .text_size(px(11.0))
            .text_color(hsla(c.fg3))
            .child(plural(shown.len(), "moment"))
            .child(legend(c.orange, "edited"))
            .child(legend(c.violet, "yours"));
        div()
            .flex()
            .flex_col()
            .flex_none()
            .when(!wide, |d| d.w(px(RAIL)))
            .when(wide, |d| d.w_full())
            .p(px(8.0))
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.line))
            .child(find)
            .child(list)
            .child(foot)
            .into_any_element()
    }

    /// A narrow window's stand-in for the list: the chosen moment between two arrows; a click
    /// on it opens the list.
    fn moment_picker(&self, t: &Arc<Theme>, all: &[Moment], chosen: &str) -> AnyElement {
        let c = &t.c;
        let at = all.iter().position(|m| m.kind == chosen).unwrap_or(0);
        let arrow = |id: &'static str, glyph: Glyph, by: isize| {
            let go = self.settings_click(move |app, _| {
                app.templates_move_moment(by);
                app.settings_ask_preview();
            });
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(44.0))
                .rounded(px(t.radii.control))
                .bg(hsla(c.raised))
                .border_1()
                .border_color(hsla(c.line2))
                .hover(|s| s.bg(hsla(c.hover)))
                .cursor_pointer()
                .on_click(go)
                .child(Icon::new(glyph, c.fg2).size(14.0))
        };
        let open = self.settings_ui.moments_open;
        let toggle = self.settings_click(|app, _| {
            app.settings_ui.moments_open = !app.settings_ui.moments_open;
        });
        let middle = div()
            .id("settings-moment-picker")
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(10.0))
            .min_h(px(44.0))
            .px(px(12.0))
            .rounded(px(t.radii.control))
            .bg(hsla(c.accent_soft))
            .border_1()
            .border_color(hsla(c.accent_ring))
            .cursor_pointer()
            .on_click(toggle)
            .children(
                all.get(at)
                    .map(|m| icon_tile(m, kind_color(c, &m.kind), 26.0)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(model::kind_label(chosen)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child(format!("Moment {} of {}", at + 1, all.len())),
                    ),
            )
            .child(Icon::new(if open { path::UP } else { path::DOWN }, c.fg2).size(13.0));
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(arrow("settings-moment-prev", path::BACK, -1))
            .child(middle)
            .child(arrow("settings-moment-next", path::FORWARD, 1))
            .into_any_element()
    }

    /// The template: its moment's templates as tabs, the actions, the body and what is wrong
    /// with it.
    fn template_card(&self, t: &Arc<Theme>, tpl: &Template, shown: &Shown<'_>) -> AnyElement {
        let c = &t.c;
        let body = if shown.editing {
            let hints = self.pane_form().and_then(|f| {
                let about = &self.settings_ui.about;
                let lines: Vec<String> = about.iter().map(|v| first_line(&v.sample)).collect();
                let names = about
                    .iter()
                    .zip(&lines)
                    .map(|(v, line)| (v.name.as_str(), line.as_str()));
                let part = placeholder::typing(f.typing()?)?;
                placeholder_hints(t, part, names, self.settings_ui.hint)
            });
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(self.settings_cell(t, Field::Body, div().into_any_element()))
                .children(hints)
                .into_any_element()
        } else {
            body_view(t, shown.body, &self.settings_ui.known)
        };
        div()
            .flex()
            .flex_col()
            .rounded(px(t.radii.window))
            .bg(hsla(c.raised))
            .border_1()
            .border_color(hsla(c.line))
            .child(self.template_tabs(t, tpl, shown))
            .child(if shown.editing {
                self.template_edit_bar(t)
            } else {
                self.template_actions(t, tpl)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .p(px(12.0))
                    .child(body)
                    .child(self.template_notes(t, tpl, shown)),
            )
            .into_any_element()
    }

    /// The chosen moment's templates as tabs, and New.
    fn template_tabs(&self, t: &Arc<Theme>, tpl: &Template, shown: &Shown<'_>) -> AnyElement {
        let c = &t.c;
        let tab = |on: bool| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .h(px(36.0))
                .px(px(12.0))
                .border_b_2()
                .border_color(hsla(if on { c.accent } else { c.raised }))
                .text_color(hsla(if on { c.fg } else { c.fg2 }))
        };
        let name = |text: String| {
            div()
                .font(t.fonts.mono.clone())
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let mut tabs = div().flex().flex_row().flex_wrap().flex_1().min_w_0();
        for (i, x) in self.template_variants().iter().enumerate() {
            let on = x.id == tpl.id && !shown.fresh;
            let id = x.id.clone();
            let pick = self.settings_click(move |app, _| {
                app.settings_ui.template = Some(id.clone());
                app.settings_ask_preview();
            });
            let changed = on
                && shown.editing
                && self.pane_form().is_some_and(|f| {
                    f.get(Field::Name) != x.name.as_str() || f.get(Field::Body) != x.body.as_str()
                });
            let label = if on {
                self.settings_head(&x.name, "").0
            } else {
                x.name.clone()
            };
            tabs = tabs.child(
                tab(on)
                    .id(("settings-template", i))
                    .debug_selector(|| format!("settings-template-{}", x.name))
                    // While a form is open the other tabs wait: it holds one template.
                    .when(!shown.editing, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.text_color(hsla(c.fg)))
                            .on_click(pick)
                    })
                    .when(shown.editing && !on, |d| d.opacity(0.55))
                    .child(name(label))
                    .when(x.active, |d| d.child(tag(t, "In use", c.green, true)))
                    .when(x.builtin, |d| d.child(tag(t, "Built-in", c.blue, false)))
                    .when(!x.builtin, |d| d.child(tag(t, "Yours", c.violet, false)))
                    .when(x.edited && !changed, |d| {
                        d.child(tag(t, "Edited", c.orange, true))
                    })
                    .when(changed, |d| d.child(tag(t, "Unsaved", c.orange, true)))
                    .when(x.archived, |d| d.child(tag(t, "Archived", c.gray, false))),
            );
        }
        if shown.fresh {
            tabs = tabs.child(
                tab(true)
                    .child(name(self.settings_head("", "").0))
                    .child(tag(t, "Unsaved", c.orange, true)),
            );
        }
        let new = self.settings_click(|app, cx| app.settings_new(cx));
        div()
            .flex()
            .flex_row()
            .items_center()
            .px(px(6.0))
            .border_b_1()
            .border_color(hsla(c.line))
            .child(tabs)
            .when(!shown.editing, |d| {
                d.child(
                    Button::new(t, "settings-new", "New")
                        .icon(path::PLUS)
                        .shortcut(self.keys_of("settings.new@settings"))
                        .on_click(move |e, w, cx| new(e, w, cx)),
                )
            })
            .into_any_element()
    }

    /// What can be done with the template on show, always in reach.
    fn template_actions(&self, t: &Arc<Theme>, tpl: &Template) -> AnyElement {
        let c = &t.c;
        let activate = self.settings_click(|app, cx| app.settings_activate(cx));
        let edit = self.settings_click(|app, cx| app.settings_edit(cx));
        let dup = self.settings_click(|app, cx| app.settings_duplicate(cx));
        let reset = self.settings_click(|app, cx| app.settings_reset(cx));
        let archive = self.settings_click(|app, cx| app.archive_selected(cx));
        let moment = model::kind_label(&tpl.kind);
        // The tab and the head say which one is in use; another one offers to take over.
        let activate = (!tpl.active).then(|| {
            Button::new(t, "settings-use", format!("Use for {moment}"))
                .kind(ButtonKind::Primary)
                .icon(path::CHECK)
                .shortcut(self.keys_of("settings.use@settings"))
                .disabled(tpl.archived)
                .on_click(move |e, w, cx| activate(e, w, cx))
        });
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .px(px(12.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(hsla(c.line))
            .children(activate)
            .child(
                Button::new(t, "settings-edit", "Edit")
                    .kind(ButtonKind::Secondary)
                    .icon(path::EDIT)
                    .shortcut(self.keys_of("settings.edit@settings"))
                    .on_click(move |e, w, cx| edit(e, w, cx)),
            )
            .child(
                Button::new(t, "settings-dup", "Duplicate")
                    .kind(ButtonKind::Secondary)
                    .icon(path::LAYERS)
                    .shortcut(self.keys_of("settings.duplicate@settings"))
                    .on_click(move |e, w, cx| dup(e, w, cx)),
            )
            // Reset is offered once there is something to put back.
            .when(tpl.edited, |d| {
                d.child(
                    Button::new(t, "settings-reset", "Reset")
                        .kind(ButtonKind::Secondary)
                        .icon(path::UNDO)
                        .shortcut(self.keys_of("settings.reset@settings"))
                        .on_click(move |e, w, cx| reset(e, w, cx)),
                )
            })
            .child(
                Button::new(
                    t,
                    "settings-archive",
                    super::flow::archive_label(tpl.archived),
                )
                .kind(ButtonKind::Secondary)
                .icon(path::ARCHIVE)
                .shortcut(self.keys_of("settings.remove@settings"))
                .on_click(move |e, w, cx| archive(e, w, cx)),
            )
            .into_any_element()
    }

    /// While a form is open: the name, Cancel and Save, and what the form refused.
    fn template_edit_bar(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let Some(form) = self.pane_form() else {
            return div().into_any_element();
        };
        let cancel =
            self.settings_click(|app, cx| app.drop_form(crate::confirm::OpenForm::Settings, cx));
        let submit = self.settings_click(|app, cx| app.settings_submit(cx));
        let save = match (
            form.submitting,
            matches!(form.kind, FormKind::NewTemplate { .. }),
        ) {
            (true, _) => "Saving…",
            (false, true) => "Create",
            (false, false) => "Save",
        };
        let error = form.error.as_ref().map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .child(format!("{}: {}", form.label(e.field), e.message))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(10.0))
            .border_b_1()
            .border_color(hsla(c.line))
            .bg(wash(c.accent, 0.06))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(hsla(c.fg2))
                            .child("Name"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .max_w(px(220.0))
                            .child(self.settings_cell(t, Field::Name, div().into_any_element())),
                    )
                    .child(div().flex_1().min_w(px(4.0)))
                    .child(
                        Button::new(t, "settings-form-cancel", "Cancel")
                            .kind(ButtonKind::Secondary)
                            .icon(path::CLOSE)
                            .shortcut("esc")
                            .on_click(move |e, w, cx| cancel(e, w, cx)),
                    )
                    .child(
                        Button::new(t, "settings-form-save", save)
                            .kind(ButtonKind::Primary)
                            .icon(path::CHECK)
                            .disabled(form.submitting)
                            .shortcut(key("⏎", "⏎"))
                            .on_click(move |e, w, cx| submit(e, w, cx)),
                    ),
            )
            .children(error)
            .into_any_element()
    }

    /// The line under the body: whether its variables are known, and how much it says.
    fn template_notes(&self, t: &Arc<Theme>, tpl: &Template, shown: &Shown<'_>) -> AnyElement {
        let c = &t.c;
        let (spots, open) = spots(shown.body);
        let open = open && !self.template_typing();
        let wrong = unknown(shown.body, &self.settings_ui.known);
        let note = |glyph: Glyph, color: Rgba, text: String| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_color(hsla(color))
                .child(Icon::new(glyph, color).size(13.0))
                .child(text)
        };
        let state = if open {
            note(path::ALERT, c.red, "A {{ is never closed".to_owned())
        } else if let Some((name, meant)) = wrong.first() {
            let more = match wrong.len() {
                1 => String::new(),
                n => format!(" and {} more", n - 1),
            };
            let meant = meant
                .as_ref()
                .map(|m| format!(" Did you mean {m}?"))
                .unwrap_or_default();
            note(
                path::ALERT,
                c.red,
                format!("{name} is not a variable{more}.{meant}"),
            )
        } else if self.settings_ui.known.is_empty() {
            note(path::CLOCK, c.fg3, "Checking the variables…".to_owned())
        } else if spots.is_empty() {
            note(path::INFO, c.fg3, "No variables".to_owned())
        } else {
            note(path::CHECK, c.green, "Every variable is known".to_owned())
        };
        let variables = used(shown.body).len();
        let mut line = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap_x(px(14.0))
            .gap_y(px(4.0))
            .px(px(2.0))
            .text_size(px(11.5))
            .text_color(hsla(c.fg3))
            .child(state)
            .child(plural(variables, "variable"))
            .child(plural(shown.body.split_whitespace().count(), "word"));
        if shown.editing {
            line = line.child("⇥ next field · ⇧⏎ new line · ⌃G your editor");
        } else if tpl.edited {
            line = line.child("Differs from Tako's: Reset brings that back");
        }
        line.into_any_element()
    }

    /// The body as the agent reads it, sample values in.
    fn template_preview(&self, t: &Arc<Theme>, shown: &Shown<'_>) -> AnyElement {
        let c = &t.c;
        let about = &self.settings_ui.about;
        let sample = about
            .iter()
            .find(|v| v.name == "session.handle")
            .map(|v| v.sample.clone());
        let head =
            card_head(t, path::EYE, "Preview", "what the agent reads").children(sample.map(|s| {
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap(px(5.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .child("Sample:")
                    .child(
                        div()
                            .font(t.fonts.mono.clone())
                            .text_color(hsla(c.fg2))
                            .child(s),
                    )
            }));
        let mut inner = div().flex().flex_col().gap(px(10.0)).p(px(12.0));
        if about.is_empty() {
            // Nothing to fill the variables with yet; takod's refusal, if it sent one.
            let refused = match &self.settings_ui.preview {
                Some((_, Err(message))) => Some(message.clone()),
                _ => None,
            };
            inner = inner.child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(if refused.is_some() { c.red } else { c.fg3 }))
                    .child(refused.unwrap_or_else(|| "Rendering a preview…".to_owned())),
            );
            return card(t).child(head).child(inner).into_any_element();
        }
        let (_, open) = spots(shown.body);
        let open = open && !self.template_typing();
        let wrong = unknown(shown.body, &self.settings_ui.known);
        if open {
            inner = inner.child(banner(
                t,
                "A {{ is never closed. Close it with }} before this can be saved.".to_owned(),
                None,
            ));
        } else if let Some((name, meant)) = wrong.first() {
            let fix = meant.as_ref().filter(|_| shown.editing).map(|to| {
                let apply = self.settings_click(|app, cx| {
                    app.templates_apply_fix(cx);
                });
                Button::new(t, "settings-template-fix", format!("Change to {to}"))
                    .kind(ButtonKind::Secondary)
                    .shortcut(key("⌥⏎", "alt ⏎"))
                    .on_click(move |e, w, cx| apply(e, w, cx))
                    .into_any_element()
            });
            let meant = meant
                .as_ref()
                .map(|m| format!(" Did you mean {m}?"))
                .unwrap_or_default();
            inner = inner.child(banner(
                t,
                format!("{name} is not a variable, so this can't be saved yet.{meant}"),
                fix,
            ));
        }
        let (text, marks) = filled(shown.body.trim_end(), about);
        let marks: Vec<(Range<usize>, HighlightStyle)> = marks
            .into_iter()
            .map(|(range, sample)| {
                let style = if sample {
                    HighlightStyle {
                        background_color: Some(wash(c.accent, 0.10)),
                        underline: Some(UnderlineStyle {
                            thickness: px(1.0),
                            color: Some(hsla(c.accent).opacity(0.7)),
                            wavy: false,
                        }),
                        ..HighlightStyle::default()
                    }
                } else {
                    HighlightStyle {
                        color: Some(hsla(c.red)),
                        background_color: Some(wash(c.red, 0.13)),
                        ..HighlightStyle::default()
                    }
                };
                (range, style)
            })
            .collect();
        let has_values = marks.iter().any(|(_, s)| s.underline.is_some());
        inner = inner
            .child(
                div()
                    .min_w_0()
                    .text_size(px(13.0))
                    .line_height(px(21.0))
                    .text_color(hsla(c.fg))
                    .child(if text.is_empty() {
                        StyledText::new("Nothing yet")
                    } else {
                        StyledText::new(text).with_highlights(marks)
                    }),
            )
            .when(has_values, |d| {
                d.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child("Underlined text is filled in from a variable."),
                )
            });
        card(t).child(head).child(inner).into_any_element()
    }

    /// The variables: those the body uses with their sample values, then the rest by group.
    fn template_variables(&self, t: &Arc<Theme>, shown: &Shown<'_>) -> AnyElement {
        let c = &t.c;
        let about = &self.settings_ui.about;
        let start = self.settings_click(|app, _| app.templates_find_variable());
        let find = self.find_box(
            t,
            &self.settings_ui.var_find,
            &FindLook {
                id: "settings-variable-find",
                hint: "Find a variable",
                keycap: "settings.find@settings",
                place: |app, at, extend| {
                    let find = &mut app.settings_ui.var_find;
                    find.caret.place(&find.text, at, extend);
                },
            },
            start,
        );
        let head = card_head(t, path::TAG, "Variables", "")
            .child(div().flex_none().w(px(170.0)).child(find));
        let label = |text: String| {
            div()
                .px(px(8.0))
                .pt(px(8.0))
                .pb(px(4.0))
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg3))
                .child(text)
        };
        // A variable with what it stands for; a click types or copies it.
        let row = |id: (&'static str, usize), name: &str, note: String, value: String| {
            let color = if about.iter().any(|v| v.name == name) {
                space_color(c, name)
            } else {
                c.red
            };
            let owned = name.to_owned();
            let take = self.settings_click(move |app, cx| app.templates_use_variable(&owned, cx));
            div()
                .id(id)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_h(px(28.0))
                .px(px(8.0))
                .rounded(px(t.radii.control))
                .hover(|s| s.bg(hsla(c.hover)))
                .cursor_pointer()
                .on_click(take)
                .child(var_chip(t, name, color))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.5))
                        .text_color(hsla(c.fg3))
                        .child(note),
                )
                .child(
                    div()
                        .max_w(px(180.0))
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg2))
                        .child(value),
                )
        };
        let sample = |name: &str| {
            about
                .iter()
                .find(|v| v.name == name)
                .map(|v| first_line(&v.sample))
        };
        let mut list = div().flex().flex_col().px(px(6.0)).pb(px(8.0));
        let found = self.variables_found();
        let names = used(shown.body);
        if !self.settings_ui.var_find.query().is_empty() {
            list = list.child(label(format!("FOUND · {}", found.len())));
            for (i, v) in found.iter().enumerate() {
                list = list.child(row(
                    ("settings-var-found", i),
                    &v.name,
                    v.help.clone(),
                    first_line(&v.sample),
                ));
            }
            if found.is_empty() {
                list = list.child(
                    div()
                        .px(px(8.0))
                        .py(px(6.0))
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child("No variable fits. Esc clears the search."),
                );
            }
        } else {
            list = list.child(label(format!("IN THIS TEMPLATE · {}", names.len())));
            for (i, name) in names.iter().enumerate() {
                let value = sample(name).unwrap_or_else(|| "not a variable".to_owned());
                list = list.child(row(("settings-var-used", i), name, String::new(), value));
            }
            if names.is_empty() {
                list = list.child(
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child("None yet"),
                );
            }
            let rest: Vec<&Variable> = about
                .iter()
                .filter(|v| !names.contains(&v.name.as_str()))
                .collect();
            let mut groups: Vec<(&str, usize)> = Vec::new();
            for v in &rest {
                match groups.iter_mut().find(|(g, _)| *g == space(&v.name)) {
                    Some((_, n)) => *n += 1,
                    None => groups.push((space(&v.name), 1)),
                }
            }
            groups.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
            let open = self.settings_ui.var_group.as_deref();
            let mut chips = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .px(px(8.0))
                .pb(px(4.0));
            for (i, (group, n)) in groups.iter().enumerate() {
                let on = open == Some(*group);
                let owned = (*group).to_owned();
                let toggle = self.settings_click(move |app, _| {
                    let ui = &mut app.settings_ui;
                    ui.var_group =
                        (ui.var_group.as_deref() != Some(owned.as_str())).then(|| owned.clone());
                });
                chips = chips.child(
                    div()
                        .id(("settings-var-group", i))
                        .debug_selector(|| format!("settings-var-group-{group}"))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(26.0))
                        .px(px(9.0))
                        .rounded_full()
                        .border_1()
                        .border_color(hsla(if on { c.accent_ring } else { c.line2 }))
                        .when(on, |d| d.bg(hsla(c.accent_soft)))
                        .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                        .cursor_pointer()
                        .on_click(toggle)
                        .child(
                            div()
                                .size(px(6.0))
                                .rounded_full()
                                .bg(hsla(space_color(c, group))),
                        )
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(12.0))
                                .text_color(hsla(c.fg))
                                .child((*group).to_owned()),
                        )
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(10.5))
                                .text_color(hsla(c.fg3))
                                .child(n.to_string()),
                        )
                        .child(
                            Icon::new(if on { path::DOWN } else { path::FORWARD }, c.fg3)
                                .size(10.0),
                        ),
                );
            }
            if !rest.is_empty() {
                list = list
                    .child(label(format!("ALSO AVAILABLE · {}", rest.len())))
                    .child(chips);
            }
            for (i, v) in rest
                .iter()
                .filter(|v| open == Some(space(&v.name)))
                .enumerate()
            {
                list = list.child(row(
                    ("settings-var-more", i),
                    &v.name,
                    v.help.clone(),
                    first_line(&v.sample),
                ));
            }
        }
        let tip = if shown.editing {
            "Click a variable to type it at the caret."
        } else {
            "Click a variable to copy it."
        };
        card(t)
            .child(head)
            .child(list)
            .child(
                div()
                    .px(px(14.0))
                    .pb(px(12.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .child(tip),
            )
            .into_any_element()
    }
}

/// A column that takes a larger share of the row than its neighbour.
fn wider(mut column: gpui::Div) -> gpui::Div {
    column.style().flex_grow = Some(1.3);
    column
}

/// A card of the page.
pub(super) fn card(t: &Arc<Theme>) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(px(t.radii.window))
        .bg(hsla(t.c.raised))
        .border_1()
        .border_color(hsla(t.c.line))
}

/// A card's head: its icon, title and a quiet note; more goes on the right.
fn card_head(t: &Arc<Theme>, glyph: Glyph, title: &'static str, note: &'static str) -> gpui::Div {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_h(px(42.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(hsla(c.line))
        .child(Icon::new(glyph, c.accent_fg).size(14.0))
        .child(
            div()
                .flex_none()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg))
                .child(title),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.5))
                .text_color(hsla(c.fg3))
                .child(note),
        )
}

/// A moment's icon on its tint.
fn icon_tile(m: &Moment, tint: Rgba, size: f32) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded(px(7.0))
        .bg(wash(tint, 0.16))
        .child(Icon::new(kind_glyph(&m.kind), tint).size(size * 0.54))
}

/// The chosen moment over its templates: what it is, when it is sent and what is in use.
fn moment_head(t: &Arc<Theme>, m: &Moment) -> AnyElement {
    let c = &t.c;
    let (when, _) = about_kind(&m.kind);
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap_x(px(10.0))
        .gap_y(px(6.0))
        .child(icon_tile(m, kind_color(c, &m.kind), 30.0))
        .child(
            div()
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg))
                .child(model::kind_label(&m.kind)),
        )
        .child(div().text_color(hsla(c.fg2)).child(when))
        .child(div().flex_1().min_w(px(4.0)))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(hsla(c.fg2))
                .child(
                    div()
                        .size(px(7.0))
                        .rounded_full()
                        .bg(hsla(if m.in_use.is_empty() { c.gray } else { c.green })),
                )
                .child(if m.in_use.is_empty() {
                    "None in use".to_owned()
                } else {
                    "In use:".to_owned()
                })
                .child(
                    div()
                        .font(t.fonts.mono.clone())
                        .text_color(hsla(c.fg))
                        .child(m.in_use.clone()),
                )
                .child(format!("· {}", plural(m.count, "template"))),
        )
        .into_any_element()
}

/// A small status label, with a dot when the status is a state and not a kind.
pub(super) fn tag(t: &Arc<Theme>, text: &'static str, color: Rgba, dot: bool) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(5.0))
        .px(px(7.0))
        .py(px(1.0))
        .rounded(px(t.radii.chip))
        .bg(wash(color, 0.14))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(hsla(color))
        .when(dot, |d| {
            d.child(div().size(px(6.0)).rounded_full().bg(hsla(color)))
        })
        .child(text)
}

/// A variable's name on its group's tint.
fn var_chip(t: &Arc<Theme>, name: &str, color: Rgba) -> gpui::Div {
    div()
        .flex_none()
        .px(px(5.0))
        .rounded(px(4.0))
        .bg(wash(color, 0.13))
        .font(t.fonts.mono.clone())
        .text_size(px(11.5))
        .text_color(hsla(color))
        .child(name.to_owned())
}

/// What stops the body from being saved, with the way out when there is one.
fn banner(t: &Arc<Theme>, text: String, action: Option<AnyElement>) -> gpui::Div {
    let c = &t.c;
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(t.radii.input))
        .bg(wash(c.red, 0.10))
        .border_1()
        .border_color(wash(c.red, 0.40))
        .text_size(px(12.0))
        .text_color(hsla(c.fg))
        .child(Icon::new(path::ALERT, c.red).size(14.0))
        .child(div().flex_1().min_w(px(160.0)).child(text))
        .children(action)
}

/// A template body as numbered lines, each variable on its group's tint and a name that isn't
/// one in red.
fn body_view(t: &Arc<Theme>, body: &str, known: &[String]) -> AnyElement {
    let c = &t.c;
    let (spots, _) = spots(body);
    let mut lines = div().flex().flex_col();
    let mut start = 0;
    for (i, line) in body.trim_end_matches('\n').split('\n').enumerate() {
        let end = start + line.len();
        let marks: Vec<(Range<usize>, HighlightStyle)> = spots
            .iter()
            .filter(|(r, _)| r.start < end && r.end > start)
            .map(|(r, name)| {
                let is_known = known.is_empty() || known.iter().any(|k| k == name);
                let color = if is_known {
                    space_color(c, name)
                } else {
                    c.red
                };
                let style = HighlightStyle {
                    color: Some(hsla(color)),
                    background_color: Some(wash(color, 0.13)),
                    underline: (!is_known).then(|| UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(hsla(c.red)),
                        wavy: true,
                    }),
                    ..HighlightStyle::default()
                };
                (r.start.max(start) - start..r.end.min(end) - start, style)
            })
            .collect();
        let text = if line.is_empty() {
            StyledText::new(" ")
        } else {
            StyledText::new(line.to_owned()).with_highlights(marks)
        };
        lines = lines.child(
            div()
                .flex()
                .flex_row()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_none()
                        .w(px(18.0))
                        .text_color(hsla(c.fg3))
                        .child(SharedString::from(format!("{:>2}", i + 1))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(line.starts_with('#'), |d| d.font_weight(FontWeight::BOLD))
                        .child(text),
                ),
        );
        start = end + 1;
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
        .text_size(px(12.5))
        .line_height(px(21.0))
        .text_color(hsla(c.fg))
        .child(lines)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(kind: &str, name: &str, builtin: bool, active: bool, edited: bool) -> Template {
        Template {
            id: format!("{kind}-{name}"),
            kind: kind.to_owned(),
            name: name.to_owned(),
            builtin,
            active,
            edited,
            ..Template::default()
        }
    }

    fn about() -> Vec<Variable> {
        [("agent.name", "Nova"), ("task.key", "SHOP-42")]
            .into_iter()
            .map(|(name, sample)| Variable {
                name: name.to_owned(),
                sample: sample.to_owned(),
                help: String::new(),
            })
            .collect()
    }

    /// Each kind is one moment that says which template it uses and how that one differs
    /// from Tako's.
    #[test]
    fn moments_say_what_each_kind_sends() {
        let all = [
            template("launch", "default", true, false, false),
            template("launch", "terse", false, true, false),
            template("recap", "default", true, true, true),
            template("collaboration", "default", true, true, false),
        ];
        let got: Vec<_> = moments(&all)
            .into_iter()
            .map(|m| (m.kind, m.in_use, m.mark, m.count))
            .collect();
        assert_eq!(
            got,
            [
                ("launch".into(), "terse".into(), Mark::Yours, 2),
                ("recap".into(), "default".into(), Mark::Edited, 1),
                ("collaboration".into(), "default".into(), Mark::Shipped, 1),
            ]
        );
        // The find box looks in the name, in when it is sent and in the heading.
        assert!(moment_fits("launch", "starts a task"));
        assert!(moment_fits("collaboration", "agent coll"));
        assert!(moment_fits("recap", "resuming"));
        assert!(!moment_fits("recap", "workflow"));
        assert!(moment_fits("anything", ""));
    }

    /// The placeholders are found where they are, up to one left open.
    #[test]
    fn placeholders_are_found_in_the_body() {
        let body = "Hi {{agent.name}} on {{ task.key }}.";
        let (found, open) = spots(body);
        assert!(!open);
        let texts: Vec<_> = found.iter().map(|(r, n)| (&body[r.clone()], *n)).collect();
        assert_eq!(
            texts,
            [
                ("{{agent.name}}", "agent.name"),
                ("{{ task.key }}", "task.key")
            ]
        );
        let (found, open) = spots("Hi {{agent.name}} and {{ta");
        assert!(open);
        assert_eq!(found.len(), 1);
        assert_eq!(used("{{a}} {{b}} {{a}}"), ["a", "b"]);
    }

    /// A name that isn't a variable is listed with the one it most likely stands for, and
    /// rewriting it touches only that placeholder.
    #[test]
    fn a_mistyped_variable_is_named_and_fixed() {
        let known: Vec<String> = about().into_iter().map(|v| v.name).collect();
        let body = "On {{task.keyy}} as {{agent.name}}; task.keyy, {{ task.keyy }} and {{zzz}}";
        assert_eq!(
            unknown(body, &known),
            [
                ("task.keyy".to_owned(), Some("task.key".to_owned())),
                ("zzz".to_owned(), None)
            ]
        );
        assert!(unknown(body, &[]).is_empty(), "nothing is known yet");
        assert_eq!(
            renamed(body, "task.keyy", "task.key"),
            "On {{task.key}} as {{agent.name}}; task.keyy, {{task.key}} and {{zzz}}"
        );
    }

    /// The preview puts each sample where its variable stood and leaves other names as written.
    #[test]
    fn the_preview_marks_what_was_filled_in() {
        let (text, marks) = filled("{{agent.name}} on {{task.keyy}}!", &about());
        assert_eq!(text, "Nova on {{task.keyy}}!");
        let got: Vec<_> = marks.iter().map(|(r, s)| (&text[r.clone()], *s)).collect();
        assert_eq!(got, [("Nova", true), ("{{task.keyy}}", false)]);
        assert_eq!(first_line("a\nb"), "a …");
        assert_eq!(first_line("a"), "a");
    }
}
