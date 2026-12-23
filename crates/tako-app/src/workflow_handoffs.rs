//! The workflow builder's Handoffs mode (Ctrl+Shift+H, Cmd+Shift+H on a Mac): one row for every
//! way into a stage, and what that stage receives when the track takes it.
//!
//! Each row uses Tako's own template for it until you change it. You change one by switching
//! single pieces of context on or off, or by editing its text; the preview shows what the
//! stage's agent reads, with sample values. The templates live in the workflow's graph
//! ([`tako_core::workflow::handoff`]), so they are drafted, published and kept by running tasks
//! with the rest of it.
//!
//! Keys: j k move, p picks the next ready-made template (Agent Collaboration is the default), Tab
//! goes between the rows and the context list, Space or Enter there switches a piece on or off,
//! e edits the text (`{{` lists the placeholders, Shift+Enter for a new line, Enter saves, Esc
//! drops it), r goes back to the default, Esc goes back to the list of workflows. A built-in
//! workflow is read only, so the first change makes your own copy and is made there.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use tako_core::placeholder::{self, Piece};
use tako_core::workflow::handoff::{self, Preset, Route, START, Variable};
use tako_core::workflow::{Condition, Handoff, WorkflowGraph};

use crate::agents::{mono_pill, pill};
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::hsla;
use crate::connection::Request;
use crate::keys::TextForm;
use crate::new_task::text_box;
use crate::projects::section_title;
use crate::selection::SelectText as _;
use crate::settings::code_block;
use crate::theme::Theme;
use crate::workflows::{Call, Mode};

/// Where Handoffs mode is.
#[derive(Debug, Default)]
pub(crate) struct HandoffsUi {
    /// The route row.
    pub(crate) row: usize,
    /// The context list has the keys.
    pub(crate) context: bool,
    /// The row of the context list.
    pub(crate) at: usize,
}

/// A handoff change asked for on a built-in workflow, made once your copy of it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum After {
    /// Edit the template's text.
    Edit,
    /// Pick a ready-made template.
    Preset(Preset),
    /// Switch a piece of context on or off.
    Toggle(usize),
}

/// What a route's template is called: the ready-made one it is, or yours.
pub(crate) fn template_name(g: &WorkflowGraph, r: &Route) -> &'static str {
    handoff::preset_of(g, &r.from, &r.to).map_or("Your own text", Preset::name)
}

/// Text of several lines being typed, for the clipboard keys and the editor.
pub(crate) struct Typing<'a>(pub(crate) &'a mut String);

impl TextForm for Typing<'_> {
    fn type_text(&mut self, text: &str) {
        self.0.push_str(text);
    }
    fn field_text(&self) -> Option<String> {
        Some(self.0.clone())
    }
    fn clear_field(&mut self) {
        self.0.clear();
    }
    fn multiline(&self) -> bool {
        true
    }
}

/// When a route is taken: `on pass`, `on fail`, `at the start`.
pub(crate) fn when(r: &Route) -> String {
    if !r.used {
        return "not used now".to_owned();
    }
    if r.from == START {
        return "at the start".to_owned();
    }
    r.on.iter()
        .map(|c| match c {
            Condition::Pass => "on pass".to_owned(),
            Condition::Fail => "on fail".to_owned(),
            Condition::Result(name) => format!("on {name}"),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The pieces of context the list offers for a route: everything with content of its own but
/// what the receiving stage said itself and what `from` already covers, and anything its
/// template uses anyway.
pub(crate) fn offered(g: &WorkflowGraph, r: &Route) -> Vec<Variable> {
    let (template, _) = handoff::template(g, &r.from, &r.to);
    let used: Vec<String> = handoff::check(g, &r.from, &template)
        .map(|u| u.into_iter().map(str::to_owned).collect())
        .unwrap_or_default();
    handoff::variables(g, &r.from)
        .into_iter()
        .filter(|v| !handoff::is_label(&v.name) && v.name != "stage.name")
        .filter(|v| {
            let own = v
                .name
                .strip_prefix("stages.")
                .and_then(|n| n.split_once('.'))
                .is_some_and(|(key, _)| key == r.to || handoff::node_of(g, key) == r.from);
            !own || used.contains(&v.name)
        })
        .collect()
}

/// Writes your template for a route; one that reads as Tako's own is no longer yours.
pub(crate) fn set_template(g: &mut WorkflowGraph, r: &Route, template: &str) {
    g.handoffs.retain(|h| h.from != r.from || h.to != r.to);
    if !r.used || template.trim() != handoff::default_template(g, &r.from, &r.to) {
        g.handoffs.push(Handoff {
            from: r.from.clone(),
            to: r.to.clone(),
            template: template.trim().to_owned(),
        });
    }
}

/// Goes back to Tako's own template; false when the route already uses it.
pub(crate) fn reset_template(g: &mut WorkflowGraph, r: &Route) -> bool {
    let n = g.handoffs.len();
    g.handoffs.retain(|h| h.from != r.from || h.to != r.to);
    g.handoffs.len() < n
}

impl TakoApp {
    fn hand_routes(&self) -> Vec<Route> {
        self.workflows
            .graph
            .as_ref()
            .map(handoff::routes)
            .unwrap_or_default()
    }

    fn hand_route(&self) -> Option<Route> {
        let all = self.hand_routes();
        let at = self.workflows.hand.row.min(all.len().saturating_sub(1));
        all.into_iter().nth(at)
    }

    /// The template on show for the picked route.
    fn hand_template(&self) -> Option<(Route, String, bool)> {
        let r = self.hand_route()?;
        let g = self.workflows.graph.as_ref()?;
        let (text, own) = handoff::template(g, &r.from, &r.to);
        let text = text.into_owned();
        Some((r, text, own))
    }

    /// Whether the open workflow can be changed. A built-in one can't: your own copy of it is
    /// made, and `after` is done there as soon as it opens.
    fn hand_own(&mut self, after: After, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.workflows.open.as_ref().filter(|o| o.is_builtin) else {
            return true;
        };
        let copy = tako_proto::setup::WorkflowDuplicateParams {
            id: open.id.clone(),
            name: open.name.clone(),
            scope: "global".into(),
            scope_id: String::new(),
        };
        self.workflows.after = Some(after);
        self.wf_send(Request::Workflow(Call::Duplicate(copy)), cx);
        false
    }

    /// Makes the change that waited for your copy of a built-in workflow.
    pub(crate) fn hand_after(&mut self, after: After, cx: &mut Context<Self>) {
        match after {
            After::Edit => self.hand_edit(cx),
            After::Preset(p) => self.hand_preset(p, cx),
            After::Toggle(i) => self.hand_toggle(i, cx),
        }
    }

    /// Gives the picked route the ready-made template `preset`.
    pub(crate) fn hand_preset(&mut self, preset: Preset, cx: &mut Context<Self>) {
        self.workflows.editing = true;
        let Some(r) = self.hand_route() else {
            return;
        };
        if !self.hand_own(After::Preset(preset), cx) {
            return;
        }
        self.workflows.typing = None;
        self.wf_edit(cx, |g, _| {
            let text = handoff::preset_template(g, &r.from, &r.to, preset);
            set_template(g, &r, &text);
        });
    }

    /// Picks the ready-made template after the one the route has.
    fn hand_next_preset(&mut self, cx: &mut Context<Self>) {
        let now = match (&self.workflows.graph, self.hand_route()) {
            (Some(g), Some(r)) => handoff::preset_of(g, &r.from, &r.to),
            _ => return,
        };
        let at = now.and_then(|p| Preset::ALL.iter().position(|x| *x == p));
        let next = Preset::ALL[at.map_or(0, |i| (i + 1) % Preset::ALL.len())];
        self.hand_preset(next, cx);
    }

    /// Picks route `i`; a template being typed is dropped (as Esc does).
    pub(crate) fn hand_pick(&mut self, i: usize, cx: &mut Context<Self>) {
        self.workflows.editing = true;
        self.workflows.typing = None;
        self.workflows.hand.row = i;
        self.workflows.hand.at = 0;
        self.workflows.hand.context = false;
        cx.notify();
    }

    /// Starts typing the picked route's template.
    pub(crate) fn hand_edit(&mut self, cx: &mut Context<Self>) {
        self.workflows.editing = true;
        if self.hand_own(After::Edit, cx) {
            self.workflows.typing = self.hand_template().map(|(_, text, _)| text);
        }
        cx.notify();
    }

    /// Saves the typed template, unless something in it can't be filled in: then it stays open
    /// with the reason under it.
    pub(crate) fn hand_save(&mut self, cx: &mut Context<Self>) {
        let (Some(text), Some(r)) = (self.workflows.typing.clone(), self.hand_route()) else {
            return;
        };
        let wrong = self
            .workflows
            .graph
            .as_ref()
            .and_then(|g| handoff::check(g, &r.from, &text).err());
        if let Some(e) = wrong {
            self.toast(format!("Not saved: {e}"), cx);
            return;
        }
        self.workflows.typing = None;
        self.wf_edit(cx, |g, _| set_template(g, &r, &text));
    }

    /// Switches the context list's row `i` on or off for the picked route, in the text being
    /// typed when there is one.
    pub(crate) fn hand_toggle(&mut self, i: usize, cx: &mut Context<Self>) {
        self.workflows.editing = true;
        self.workflows.hand.context = true;
        self.workflows.hand.at = i;
        let Some((r, saved, _)) = self.hand_template() else {
            return;
        };
        if !self.hand_own(After::Toggle(i), cx) {
            return;
        }
        let typed = self.workflows.typing.clone();
        let Some(v) = self
            .workflows
            .graph
            .as_ref()
            .and_then(|g| offered(g, &r).into_iter().nth(i))
        else {
            return;
        };
        match handoff::toggle(typed.as_ref().unwrap_or(&saved), &v) {
            Some(next) if typed.is_some() => self.workflows.typing = Some(next),
            Some(next) => self.wf_edit(cx, |g, _| set_template(g, &r, &next)),
            None => self.toast(
                format!(
                    "{} shares a paragraph with other context: press e to edit the text",
                    v.name
                ),
                cx,
            ),
        }
        cx.notify();
    }

    /// Puts the picked route back on Tako's own template.
    pub(crate) fn hand_reset(&mut self, cx: &mut Context<Self>) {
        self.workflows.editing = true;
        let Some((r, _, own)) = self.hand_template() else {
            return;
        };
        if own {
            self.workflows.typing = None;
            self.wf_edit(cx, |g, _| {
                reset_template(g, &r);
            });
        } else {
            self.toast("This handoff already uses the default template".into(), cx);
        }
    }

    /// A key while the template is typed; true when it was used.
    pub(crate) fn hand_typing_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.workflows.typing.as_mut() else {
            return false;
        };
        if crate::keys::form_clipboard(&mut Typing(text), ks, cx) {
            cx.notify();
            return true;
        }
        let m = ks.modifiers;
        // Publishing would drop the text, so the same key keeps it first.
        let command = m.platform || m.control;
        if command && ks.key != "enter" && crate::keys::typed(ks).is_none() {
            return false;
        }
        // The placeholders listed for an open `{{`: the arrows pick one, Tab completes it.
        let hint = std::mem::take(&mut self.settings_ui.hint);
        if matches!(ks.key.as_str(), "up" | "down" | "tab") {
            let vars = match (&self.workflows.graph, self.hand_route()) {
                (Some(g), Some(r)) => handoff::variables(g, &r.from),
                _ => Vec::new(),
            };
            let names = || vars.iter().map(|v| v.name.as_str());
            if let Some(text) = self.workflows.typing.as_mut() {
                let fits = placeholder::fitting(text, names()).len();
                if ks.key == "tab" {
                    if let Some(rest) = placeholder::complete(text, names(), hint) {
                        text.push_str(&rest);
                    }
                } else if fits > 0 {
                    let by = if ks.key == "up" { -1 } else { 1 };
                    self.settings_ui.hint = crate::keys::wrap(hint.min(fits - 1), by, fits);
                }
            }
            cx.notify();
            return true;
        }
        let Some(text) = self.workflows.typing.as_mut() else {
            return false;
        };
        match ks.key.as_str() {
            "escape" => self.workflows.typing = None,
            "enter" if m.shift => text.push('\n'),
            "enter" => self.hand_save(cx),
            "backspace" => {
                text.pop();
            }
            _ => {
                if let Some(ch) = crate::keys::typed(ks) {
                    text.push_str(ch);
                }
            }
        }
        cx.notify();
        true
    }

    /// A key in Handoffs mode; true when it was used.
    pub(crate) fn hand_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let routes = self.hand_routes().len();
        let pieces = match (&self.workflows.graph, self.hand_route()) {
            (Some(g), Some(r)) => offered(g, &r).len(),
            _ => 0,
        };
        let ui = &mut self.workflows.hand;
        let (at, n) = if ui.context {
            (&mut ui.at, pieces)
        } else {
            (&mut ui.row, routes)
        };
        let step = crate::keys::list_step(ks);
        if let Some(by) = step {
            *at = crate::keys::wrap(*at, by, n);
            self.settings_ui.reveal.follow(by);
        }
        match ks.key.as_str() {
            _ if step.is_some() => {}
            "tab" => {
                ui.context = !ui.context;
                ui.at = ui.at.min(pieces.saturating_sub(1));
            }
            "space" | "enter" if ui.context => {
                let i = ui.at;
                self.hand_toggle(i, cx);
            }
            "e" | "enter" => self.hand_edit(cx),
            "p" => self.hand_next_preset(cx),
            "r" => self.hand_reset(cx),
            "escape" if ui.context => ui.context = false,
            "escape" => {
                self.workflows.editing = false;
                self.workflows.dry = None;
            }
            _ => return false,
        }
        if !self.workflows.hand.context {
            self.workflows.hand.at = 0;
        }
        cx.notify();
        true
    }

    /// Opens Handoffs mode, or goes back to the stage list.
    pub(crate) fn wf_toggle_handoffs(&mut self, cx: &mut Context<Self>) {
        let mode = if self.workflows.mode == Mode::Handoffs {
            Mode::List
        } else {
            Mode::Handoffs
        };
        self.wf_mode(mode, cx);
    }

    // ---------- drawing ----------

    /// The mode's two columns.
    pub(crate) fn handoffs_view(
        &self,
        t: &Arc<Theme>,
        g: &WorkflowGraph,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let picked = self.hand_route();
        let ui = &self.workflows.hand;
        let rows = handoff::routes(g).into_iter().enumerate().map(|(i, r)| {
            let on = picked.as_ref() == Some(&r);
            let (_, own) = handoff::template(g, &r.from, &r.to);
            div()
                .id(("wf-hand", i))
                .children(self.settings_ui.reveal.mark(on && !ui.context))
                .flex()
                .flex_col()
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .border_1()
                .border_color(hsla(if on && !ui.context { c.accent } else { c.line }))
                .bg(hsla(if on { c.sel } else { c.raised }))
                .when(!r.used, |d| d.border_dashed().opacity(0.7))
                .cursor_pointer()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(c.fg))
                        .whitespace_normal()
                        .child(format!(
                            "{} → {}",
                            handoff::node_name(g, &r.from),
                            handoff::node_name(g, &r.to)
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(if own { c.accent_fg } else { c.fg3 }))
                        .child(format!("{} · {}", when(&r), template_name(g, &r))),
                )
                .on_click(cx.listener(move |app, _, _, cx| app.hand_pick(i, cx)))
        });
        let list = div()
            .w(px(230.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .children(rows)
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .whitespace_normal()
                    .child("p template · e edit text · tab context · space on or off · r default"),
            );
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(list)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .children(picked.map(|r| self.handoff_panel(t, g, &r, cx))),
            )
            .into_any_element()
    }

    fn handoff_panel(
        &self,
        t: &Arc<Theme>,
        g: &WorkflowGraph,
        r: &Route,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let (saved, own) = handoff::template(g, &r.from, &r.to);
        let typing = self.workflows.typing.as_deref();
        let text = typing.unwrap_or(&saved);
        let to = handoff::node_name(g, &r.to);
        let from = handoff::node_name(g, &r.from);
        let head = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(if r.from == START {
                        format!("What {to} receives at the start")
                    } else {
                        format!("What {to} receives from {from}")
                    }),
            )
            .child(pill(
                t,
                template_name(g, r),
                if own { c.accent } else { c.gray },
            ));
        // The ready-made templates: the one in use is marked, a click or p picks another.
        let now = handoff::preset_of(g, &r.from, &r.to);
        let presets = div().flex().flex_row().flex_wrap().gap(px(6.0)).children(
            Preset::ALL.into_iter().enumerate().map(|(i, p)| {
                let on = now == Some(p);
                div()
                    .id(("wf-hand-preset", i))
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(hsla(if on { c.accent_ring } else { c.line }))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .text_size(px(12.0))
                    .text_color(hsla(if on { c.accent_fg } else { c.fg2 }))
                    .cursor_pointer()
                    .child(p.name())
                    .on_click(cx.listener(move |app, _, _, cx| app.hand_preset(p, cx)))
            }),
        );
        let about = div()
            .text_size(px(11.5))
            .text_color(hsla(c.fg3))
            .whitespace_normal()
            .child(now.map_or(
                "Text of your own. Pick a template to replace it.",
                Preset::about,
            ));
        let buttons = if typing.is_some() {
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    Button::new(t, "hand-save", "Save")
                        .kind(ButtonKind::Primary)
                        .shortcut("⏎")
                        .on_click(cx.listener(|app, _, _, cx| app.hand_save(cx))),
                )
                .child(
                    Button::new(t, "hand-cancel", "Cancel")
                        .kind(ButtonKind::Secondary)
                        .shortcut("esc")
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.workflows.typing = None;
                            cx.notify();
                        })),
                )
        } else {
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    Button::new(t, "hand-edit", "Edit text")
                        .kind(ButtonKind::Secondary)
                        .shortcut("e")
                        .on_click(cx.listener(|app, _, _, cx| app.hand_edit(cx))),
                )
                .when(own, |d| {
                    d.child(
                        Button::new(t, "hand-reset", "Use the default")
                            .kind(ButtonKind::Secondary)
                            .shortcut("r")
                            .on_click(cx.listener(|app, _, _, cx| app.hand_reset(cx))),
                    )
                })
        };
        let body = if typing.is_some() {
            let vars = handoff::variables(g, &r.from);
            let hints = placeholder::typing(text).and_then(|part| {
                let all = vars.iter().map(|v| (v.name.as_str(), v.help.as_str()));
                crate::settings::placeholder_hints(t, part, all, self.settings_ui.hint)
            });
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(div().font(t.fonts.mono.clone()).child(text_box(
                    t,
                    text,
                    "Empty hands over nothing",
                    true,
                    true,
                )))
                .children(hints)
                .into_any_element()
        } else {
            code_block(t, if text.is_empty() { "(nothing)" } else { text })
        };
        let preview = match handoff::preview(g, &r.from, text) {
            Ok(p) => code_block(t, if p.is_empty() { "(nothing)" } else { &p }),
            Err(e) => div()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(t.radii.input))
                .bg(crate::components::wash(c.red, 0.10))
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .whitespace_normal()
                .child(e)
                .into_any_element(),
        };
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(head)
            .child(section_title(t, "Template", "p picks the next", ""))
            .child(presets)
            .child(about)
            .child(buttons)
            .child(self.context_view(t, g, r, text, cx))
            .child(section_title(
                t,
                "Text",
                "type {{ to list what it can hold",
                "",
            ))
            .child(body)
            .child(section_title(
                t,
                "Preview",
                "with sample values; empty parts are left out",
                "",
            ))
            .child(preview)
            .into_any_element()
    }

    /// The context list: every piece a stage can receive here, by where it comes from.
    fn context_view(
        &self,
        t: &Arc<Theme>,
        g: &WorkflowGraph,
        r: &Route,
        text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        // Not `check`: one wrong name while typing shouldn't put every chip out.
        let used: Vec<&str> = placeholder::parse(text)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|p| match p {
                Piece::Var { name, .. } => Some(name),
                Piece::Text(_) => None,
            })
            .collect();
        let ui = &self.workflows.hand;
        let mut groups: Vec<(String, Vec<AnyElement>)> = Vec::new();
        for (i, v) in offered(g, r).into_iter().enumerate() {
            let (area, rest) = v.name.split_once('.').unwrap_or(("", &v.name));
            let (title, short) = match area {
                "task" | "project" => ("Task".to_owned(), rest),
                "from" => (handoff::node_name(g, &r.from), rest),
                "stages" => rest.split_once('.').map_or_else(
                    || (String::new(), rest),
                    |(key, field)| (handoff::node_name(g, key), field),
                ),
                "stage" => ("This stage".to_owned(), rest),
                _ => ("Workflow".to_owned(), rest),
            };
            let on = used.contains(&v.name.as_str());
            let here = self.workflows.editing && ui.context && ui.at == i;
            let chip = div()
                .id(("wf-hand-var", i))
                .children(self.settings_ui.reveal.mark(here))
                .flex()
                .items_center()
                .h(px(22.0))
                .px(px(8.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(hsla(if here {
                    c.accent
                } else if on {
                    c.accent_ring
                } else {
                    c.line
                }))
                .when(on, |d| d.bg(hsla(c.accent_soft)))
                .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                .text_size(px(11.5))
                .text_color(hsla(if on { c.accent_fg } else { c.fg3 }))
                .cursor_pointer()
                .child(short.replace('_', " "))
                .on_click(cx.listener(move |app, _, _, cx| app.hand_toggle(i, cx)))
                .into_any_element();
            match groups.iter_mut().find(|(g, _)| *g == title) {
                Some((_, all)) => all.push(chip),
                None => groups.push((title, vec![chip])),
            }
        }
        let help = offered(g, r)
            .into_iter()
            .nth(ui.at)
            .filter(|_| ui.context)
            .map(|v| {
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(mono_pill(t, &format!("{{{{{}}}}}", v.name)))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg2))
                            .child(v.help),
                    )
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_title(
                t,
                "Context",
                "what is lit goes in; click to switch it",
                "",
            ))
            .children(groups.into_iter().map(|(title, chips)| {
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w(px(92.0))
                            .flex_none()
                            .pt(px(3.0))
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg3))
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(chips),
                    )
            }))
            .children(help)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use serde_json::json;
    use tako_core::workflow::templates;
    use tako_proto::setup::WorkflowView;

    use super::*;
    use crate::connection::{Control, Request};
    use crate::shell::nav::Destination;
    use crate::store::{Setup, Update};
    use crate::workflows::Call;

    fn route(g: &WorkflowGraph, from: &str, to: &str) -> Route {
        handoff::routes(g)
            .into_iter()
            .find(|r| r.from == from && r.to == to)
            .unwrap()
    }

    #[test]
    fn a_template_is_yours_only_while_it_differs() {
        let mut g = templates::standard();
        let r = route(&g, "build", "test");
        assert_eq!(when(&r), "on pass");
        assert_eq!(when(&route(&g, "test", "build")), "on fail");
        let own = handoff::default_template(&g, "build", "test");
        set_template(&mut g, &r, "Only {{from.summary}}");
        set_template(&mut g, &r, "Only {{from.changes}}");
        assert_eq!(g.handoffs.len(), 1);
        assert_eq!(g.handoffs[0].template, "Only {{from.changes}}");
        set_template(&mut g, &r, &own);
        assert!(g.handoffs.is_empty());
        assert!(!reset_template(&mut g, &r));
    }

    #[test]
    fn the_context_list_leaves_out_labels_and_repeats() {
        let g = templates::standard();
        let names: Vec<String> = offered(&g, &route(&g, "build", "test"))
            .into_iter()
            .map(|v| v.name)
            .collect();
        for yes in ["task.brief", "from.how_to_test", "stages.plan.steps"] {
            assert!(names.iter().any(|n| n == yes), "{yes}");
        }
        for no in ["from.name", "stages.build.summary", "stages.test.summary"] {
            assert!(!names.iter().any(|n| n == no), "{no}");
        }
    }

    fn saved(asked: &mut UnboundedReceiver<Request>) -> WorkflowGraph {
        loop {
            match asked.try_recv() {
                Ok(Request::Workflow(Call::Save(p))) => {
                    return serde_json::from_value(p.graph).unwrap();
                }
                Ok(_) => {}
                Err(_) => panic!("nothing was saved"),
            }
        }
    }

    /// Ctrl/Cmd+Shift+H opens the handoffs; the context list switches a piece off, e types a
    /// template (a bad one is refused and stays open), and r goes back to Tako's own.
    #[gpui::test]
    fn handoffs_are_switched_typed_and_reset(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = unbounded();
        let (control, mut asked) = Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Setup(Box::new(Setup {
            workflows: vec![
                json!({"id": "w2", "name": "Ours", "scope": "global", "is_builtin": 0, "current_version_id": "v2"}),
            ],
            ..Setup::default()
        })))
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |app, cx| {
            app.go(Destination::Settings, cx);
            app.settings_ui.section = crate::settings::model::WORKFLOWS;
            app.workflow_result(
                Ok(Box::new(WorkflowView {
                    id: "w2".into(),
                    name: "Ours".into(),
                    scope: "global".into(),
                    current_version: Some(1),
                    graph: serde_json::to_value(templates::standard()).unwrap(),
                    ..WorkflowView::default()
                })),
                cx,
            );
        });
        let mac = cfg!(target_os = "macos");
        cx.simulate_keystrokes(if mac { "cmd-shift-h" } else { "ctrl-shift-h" });
        view.read_with(cx, |app, _| {
            assert_eq!(app.workflows.mode, Mode::Handoffs);
        });
        // Row 5 is Build to Test, after the start, Plan and the three ways into Build.
        cx.simulate_keystrokes("j j j j j");
        let (row, criteria) = view.read_with(cx, |app, _| {
            let r = app.hand_route().unwrap();
            let g = app.workflows.graph.as_ref().unwrap();
            let at = offered(g, &r)
                .iter()
                .position(|v| v.name == "task.acceptance_criteria")
                .unwrap();
            ((r.from, r.to), at)
        });
        assert_eq!(row, ("build".to_owned(), "test".to_owned()));
        cx.simulate_keystrokes("tab");
        for _ in 0..criteria {
            cx.simulate_keystrokes("j");
        }
        cx.simulate_keystrokes("space");
        let g = saved(&mut asked);
        assert_eq!(g.handoffs.len(), 1);
        assert!(!g.handoffs[0].template.contains("acceptance_criteria"));
        assert!(g.handoffs[0].template.contains("{{from.summary}}"));
        cx.update(|window, cx| window.draw(cx).clear(cx));

        cx.simulate_keystrokes("tab e");
        view.update(cx, |app, _| {
            app.workflows.typing = Some(String::new());
        });
        cx.simulate_input("{{nope}}");
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| {
            assert!(app.toast.as_deref().unwrap().contains("Not saved"));
            assert_eq!(app.workflows.typing.as_deref(), Some("{{nope}}"));
        });
        // A click on a piece while typing goes into the text, and nothing is saved.
        view.update(cx, |app, cx| {
            app.workflows.typing = Some("Mine".into());
            app.hand_toggle(0, cx);
            let typed = app.workflows.typing.as_deref().unwrap();
            assert!(typed.starts_with("Mine\n\n") && typed.contains("{{task.title}}"));
        });
        assert!(asked.try_recv().is_err());
        view.update(cx, |app, _| {
            app.workflows.typing = Some("Check".into());
        });
        cx.simulate_keystrokes("shift-enter");
        cx.simulate_input("{{from.how_to_test}}");
        cx.simulate_keystrokes("enter");
        let g = saved(&mut asked);
        assert_eq!(g.handoffs[0].template, "Check\n{{from.how_to_test}}");
        assert_eq!(g.problems(), []);
        cx.update(|window, cx| window.draw(cx).clear(cx));

        cx.simulate_keystrokes("r");
        assert!(saved(&mut asked).handoffs.is_empty());
    }

    /// On a built-in workflow the first change makes your copy and is made there: e opens the
    /// text, `{{` lists what fits, the arrows pick and Tab completes, and p picks a ready-made
    /// template.
    #[gpui::test]
    fn a_built_in_is_copied_and_placeholders_complete(cx: &mut gpui::TestAppContext) {
        let (tx, rx) = unbounded();
        let (control, mut asked) = Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Setup(Box::<Setup>::default()))
            .unwrap();
        cx.run_until_parked();
        let open = |id: &str, builtin: bool| {
            Ok(Box::new(WorkflowView {
                id: id.into(),
                name: "Standard Development".into(),
                scope: "global".into(),
                is_builtin: builtin,
                current_version: Some(1),
                graph: serde_json::to_value(templates::standard()).unwrap(),
                ..WorkflowView::default()
            }))
        };
        view.update(cx, |app, cx| {
            app.go(Destination::Settings, cx);
            app.settings_ui.section = crate::settings::model::WORKFLOWS;
            app.workflow_result(open("w1", true), cx);
        });
        let mac = cfg!(target_os = "macos");
        cx.simulate_keystrokes(if mac { "cmd-shift-h" } else { "ctrl-shift-h" });
        cx.simulate_keystrokes("j j j j j e");
        // Nothing is typed into the built-in: a copy is asked for, and the edit waits for it.
        let copied = loop {
            match asked.try_recv() {
                Ok(Request::Workflow(Call::Duplicate(p))) => break p,
                Ok(_) => {}
                Err(_) => panic!("no copy was asked for"),
            }
        };
        assert_eq!(
            (copied.id.as_str(), copied.scope.as_str()),
            ("w1", "global")
        );
        view.update(cx, |app, cx| {
            assert_eq!(app.workflows.typing, None);
            app.workflow_result(open("w9", false), cx);
            assert!(
                app.workflows.typing.is_some(),
                "the copy opens ready to type"
            );
            app.workflows.typing = Some("Ask ".into());
        });
        cx.simulate_input("{{from.");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let names: Vec<String> = view.read_with(cx, |app, _| {
            let g = app.workflows.graph.as_ref().unwrap();
            handoff::variables(g, "build")
                .into_iter()
                .map(|v| v.name)
                .filter(|n| n.starts_with("from."))
                .collect()
        });
        cx.simulate_keystrokes("down tab");
        view.read_with(cx, |app, _| {
            let typed = app.workflows.typing.clone().unwrap();
            assert_eq!(typed, format!("Ask {{{{{}}}}}", names[1]));
        });
        cx.simulate_keystrokes("escape");

        // p goes through the ready-made templates and back to the default.
        cx.simulate_keystrokes("p");
        let g = saved(&mut asked);
        assert_eq!(
            handoff::preset_of(&g, "build", "test"),
            Some(Preset::WholeTask)
        );
        view.update(cx, |app, _| app.workflows.graph = Some(g));
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("p");
        let g = saved(&mut asked);
        assert_eq!(
            handoff::preset_of(&g, "build", "test"),
            Some(Preset::SummaryOnly)
        );
        view.update(cx, |app, _| app.workflows.graph = Some(g));
        cx.simulate_keystrokes("p");
        assert!(
            saved(&mut asked).handoffs.is_empty(),
            "Agent Collaboration is the default"
        );
    }
}
