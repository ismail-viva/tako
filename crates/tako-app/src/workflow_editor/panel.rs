//! What is selected on the Workflows page, under the graphs: what a stage does, gets and passes
//! on, and how it runs; a hand-off and the text it brings; a group; or the last dry run. In
//! your own workflows each part is a field; in a built-in one it is read.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use tako_core::workflow::edge;
use tako_core::workflow::handoff;
use tako_core::workflow::{EdgeKind, Graph, Profile, StageType};
use tako_proto::setup::DryRun;

use super::fields::{self, Field, Lists};
use super::model::{Blocker, Editor, Sel};
use super::view::{dot, hint, pill, profile_title, ring, role_color, who_color};
use crate::app::TakoApp;
use crate::components::badge::status_label;
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::new_task::text_box;
use crate::selection::SelectText as _;
use crate::settings::code_block;
use crate::theme::Theme;

/// A small heading over a part.
fn caption(t: &Theme, text: &str) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(hsla(t.c.fg3))
        .child(text.to_owned())
}

/// A list with a dot before each line.
fn bullets(t: &Theme, lines: Vec<String>, none: &str) -> Div {
    let c = &t.c;
    let empty = lines
        .is_empty()
        .then(|| div().text_color(hsla(c.fg3)).child(none.to_owned()));
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .text_size(px(12.5))
        .text_color(hsla(c.fg))
        .children(empty)
        .children(lines.into_iter().map(|line| {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(7.0))
                .child(div().pt(px(7.0)).child(dot(c.fg3, 4.0)))
                .child(div().flex_1().min_w_0().whitespace_normal().child(line))
        }))
}

/// One of the columns, wrapped under the last one where there is no room beside it.
fn column(grow: f32) -> Div {
    let mut d = div().min_w(px(170.0)).flex().flex_col().gap(px(6.0));
    let style = d.style();
    style.flex_grow = Some(grow);
    style.flex_shrink = Some(1.0);
    d.flex_basis(px(170.0))
}

/// What a stage passes on, in words.
fn passes_on(s: &tako_core::workflow::Stage) -> Vec<String> {
    let mut out: Vec<String> = handoff::passes(s)
        .iter()
        .map(|o| {
            if o.required {
                format!("{} (always)", o.about)
            } else {
                o.about.clone()
            }
        })
        .collect();
    out.push(if s.stage_type == StageType::HumanApproval {
        "Your yes or no, and why".to_owned()
    } else {
        "A short summary".to_owned()
    });
    out
}

impl TakoApp {
    /// The card under the graphs.
    pub(crate) fn wf_details(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        lists: &Lists,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let card = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised));
        if let Some(d) = &self.workflows.dry {
            return card
                .relative()
                .children(self.workflows.canvas.mark(true))
                .child(self.wf_dry(t, ed, d, cx))
                .into_any_element();
        }
        let Some(sel) = ed.sel.as_ref() else {
            return card
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg3))
                        .child("Pick a stage or an arrow to see what it does."),
                )
                .into_any_element();
        };
        let wrong = blockers
            .iter()
            .find(|b| b.profile == ed.profile && b.at.as_ref() == Some(sel))
            .map(|b| {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.red))
                    .whitespace_normal()
                    .child(b.text.clone())
            });
        let card = card
            .child(self.wf_details_head(t, ed, sel, cx))
            .children(wrong);
        // A text being read or written takes the whole card.
        let w = &self.workflows;
        let long = (w.inspecting && (w.preview || w.typing.is_some()))
            .then(|| self.wf_field())
            .flatten()
            .filter(|f| f.template());
        let g = ed.graph();
        if let Some(field) = long {
            return card
                .child(self.wf_text(t, g, sel, field, cx))
                .into_any_element();
        }
        let body = match sel {
            Sel::Stage(key) if ed.editable() => self.wf_stage_fields(t, ed, key, lists, cx),
            Sel::Stage(key) => self.wf_stage_facts(t, g, key),
            Sel::Group(key) => self.wf_group_details(t, ed, key, lists, cx),
            Sel::Edge(i) => self.wf_edge_details(t, ed, *i, lists, cx),
        };
        card.child(body).into_any_element()
    }

    /// The name of what is selected, where it is, and what can be done to it.
    fn wf_details_head(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        sel: &Sel,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let g = ed.graph();
        let name = |text: String| {
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg))
                .child(text)
        };
        let title = div()
            .flex()
            .flex_1()
            .min_w(px(200.0))
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0));
        let (title, sub) = match sel {
            Sel::Stage(key) => {
                let order: Vec<&str> = g
                    .nodes()
                    .iter()
                    .flat_map(|n| g.members(n))
                    .map(|s| s.key.as_str())
                    .collect();
                let at = order.iter().position(|k| k == key).unwrap_or(0) + 1;
                let role = g.role_of(g.node_of(key));
                let who = role.map_or_else(|| "You".to_owned(), status_label);
                let stage = g.stage(key).map(|s| s.name.clone()).unwrap_or_default();
                (
                    title.child(dot(who_color(t, role), 8.0)).child(name(stage)),
                    format!(
                        "{who}, stage {at} of {} in {}",
                        order.len(),
                        profile_title(ed.profile)
                    ),
                )
            }
            Sel::Group(key) => {
                let role = g.group(key).map(|x| x.role.clone()).unwrap_or_default();
                (
                    title
                        .child(dot(role_color(t, &role), 8.0))
                        .child(name(g.node_name(key))),
                    format!(
                        "{} stages by one agent in one session, in {}",
                        g.members(key).len(),
                        profile_title(ed.profile)
                    ),
                )
            }
            Sel::Edge(i) => {
                let Some(e) = g.edges.get(*i) else {
                    return title;
                };
                let glyph = match e.kind {
                    EdgeKind::Collaborate => path::COLLABORATE,
                    EdgeKind::HandOff => path::ARROW_RIGHT,
                    EdgeKind::Continue => path::FORWARD,
                };
                (
                    title
                        .child(name(fields::end_name(g, &e.from)))
                        .child(Icon::new(glyph, c.fg3).size(15.0))
                        .child(name(fields::end_name(g, &e.to))),
                    fields::edge_note(g, *i),
                )
            }
        };
        let own = ed.profile == Profile::Balanced || !ed.same_as_balanced(ed.profile);
        let sub = if own || ed.read_only {
            sub
        } else {
            format!("{sub}, the same as Balanced")
        };
        let mut buttons = div().flex().flex_row().flex_none().gap(px(6.0));
        if ed.editable() {
            buttons = buttons.child(
                Button::new(t, "wf-delete", "Delete")
                    .kind(ButtonKind::Danger)
                    .icon(path::CLOSE)
                    .shortcut(self.wf_key("workflow.delete"))
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.workflows.editing = true;
                        app.wf_ask_delete(cx);
                    })),
            );
        } else if self.wf_text_field().is_some() {
            buttons = buttons.child(
                Button::new(
                    t,
                    "wf-exact",
                    if self.workflows.preview {
                        "Back"
                    } else {
                        "Exact text"
                    },
                )
                .kind(ButtonKind::Secondary)
                .icon(path::EYE)
                .shortcut(self.wf_key("workflow.preview_template"))
                .on_click(cx.listener(|app, _, _, cx| app.wf_toggle_preview(cx))),
            );
        }
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(title.child(div().text_size(px(12.0)).text_color(hsla(c.fg3)).child(sub)))
            .child(buttons)
    }

    /// A stage that can only be read, in three columns and a line of facts.
    fn wf_stage_facts(&self, t: &Arc<Theme>, g: &Graph, key: &str) -> AnyElement {
        let c = &t.c;
        let Some(s) = g.stage(key) else {
            return div().into_any_element();
        };
        let (does, _) = fields::does(s, self.wf_guidance(s).as_deref());
        let gets = fields::arrives(g, key)
            .and_then(|i| g.edges.get(i))
            .map(|e| fields::gets(g, e))
            .unwrap_or_default();
        let gate = s.stage_type == StageType::HumanApproval;
        let session = match g.group_of(key) {
            _ if gate => None,
            Some(x) => {
                let others: Vec<String> = x
                    .stages
                    .iter()
                    .filter(|k| *k != key)
                    .map(|k| fields::end_name(g, k))
                    .collect();
                Some(format!("the same as {}", others.join(" and ")))
            }
            None => Some("its own".to_owned()),
        };
        let sel = Sel::Stage(key.to_owned());
        let value = |f: Field| fields::shown(g, &sel, f);
        let mut facts: Vec<(&str, String)> = Vec::new();
        facts.extend(session.map(|v| ("Session", v)));
        facts.push((
            "Starts",
            if gate {
                "when it is your turn".into()
            } else {
                value(Field::Mode)
            },
        ));
        facts.push(("Time limit", value(Field::Timeout)));
        if s.max_retries > 0 {
            facts.push(("Retries", value(Field::Retries)));
        }
        if !s.success_criteria.is_empty() {
            facts.push(("Done when", value(Field::Criteria)));
        }
        facts.push(("If it fails", fields::stage_fails(g, key)));
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(20.0))
                    .gap_y(px(12.0))
                    .child(
                        column(1.0).child(caption(t, "What it does")).child(
                            div()
                                .text_size(px(12.5))
                                .text_color(hsla(c.fg))
                                .whitespace_normal()
                                .child(does),
                        ),
                    )
                    .child(column(1.0).child(caption(t, "What it gets")).child(bullets(
                        t,
                        gets,
                        "Only the text written for it",
                    )))
                    .child(
                        column(1.0)
                            .child(caption(t, "What it passes on"))
                            .child(bullets(t, passes_on(s), "")),
                    ),
            )
            .child(
                div()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(18.0))
                    .gap_y(px(4.0))
                    .text_size(px(12.0))
                    .children(facts.into_iter().map(|(label, value)| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.0))
                            .child(div().text_color(hsla(c.fg3)).child(label))
                            .child(div().text_color(hsla(c.fg)).child(value))
                    })),
            )
            .into_any_element()
    }

    /// A stage of yours: its fields, in the order Tab goes through them.
    fn wf_stage_fields(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        key: &str,
        lists: &Lists,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let g = ed.graph();
        let Some(s) = g.stage(key) else {
            return div().into_any_element();
        };
        let sel = Sel::Stage(key.to_owned());
        let role = g.role_of(g.node_of(key));
        let mut who = self.wf_box(t, ed, &sel, Field::Role, lists, false, cx);
        if let Some(x) = g.group_of(key) {
            who = Some(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg2))
                    .whitespace_normal()
                    .child(format!(
                        "{}, with the rest of {}",
                        status_label(&x.role),
                        x.name
                    ))
                    .into_any_element(),
            );
        }
        let agent = role.map(|r| self.wf_agent(t, ed, r));
        let left = column(1.0)
            .child(caption(t, "Name"))
            .children(self.wf_box(t, ed, &sel, Field::Name, lists, false, cx))
            .when_some(who, |d, who| {
                d.child(caption(t, "Who does it").pt(px(4.0))).child(who)
            })
            .children(agent)
            .child(caption(t, "Type").pt(px(4.0)))
            .children(self.wf_box(t, ed, &sel, Field::Type, lists, false, cx));
        let middle = column(1.6)
            .child(caption(t, "What it does"))
            .children(self.wf_box(t, ed, &sel, Field::Instructions, lists, false, cx));
        let mut right = column(1.6);
        if let Some(e) = fields::arrives(g, key).and_then(|i| g.edges.get(i)) {
            right = right.child(caption(t, "What it gets")).child(self.wf_gets(
                t,
                ed,
                &sel,
                Field::Gets,
                fields::gets(g, e),
                cx,
            ));
        }
        right = right
            .child(caption(t, "What it passes on").pt(px(4.0)))
            .child(bullets(t, passes_on(s), ""))
            .children(self.wf_box(t, ed, &sel, Field::Passes, lists, false, cx));
        let rows = [
            Field::Mode,
            Field::Optional,
            Field::Open,
            Field::OpenTemplate,
            Field::Retries,
            Field::Timeout,
            Field::Criteria,
            Field::OnFailure,
        ];
        let mut options = div()
            .pt(px(10.0))
            .border_t_1()
            .border_color(hsla(c.line))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(14.0))
            .gap_y(px(8.0));
        for f in rows {
            options = options.children(self.wf_option(t, ed, &sel, f, lists, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_start()
                    .gap(px(16.0))
                    .gap_y(px(12.0))
                    .child(left)
                    .child(middle)
                    .child(right),
            )
            .child(options)
            .into_any_element()
    }

    /// A field with its label before it.
    fn wf_option(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        sel: &Sel,
        f: Field,
        lists: &Lists,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let value = self.wf_box(t, ed, sel, f, lists, true, cx)?;
        let label = div().flex_none().text_color(hsla(t.c.fg3)).child(f.label());
        Some(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.0))
                .child(label)
                .child(value),
        )
    }

    /// The box of one field: a text to type in, or a choice with its list. None when the
    /// selected thing doesn't have the field.
    #[allow(clippy::too_many_arguments)] // What the card has worked out once for every field.
    fn wf_box(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        sel: &Sel,
        f: Field,
        lists: &Lists,
        small: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = &t.c;
        let g = ed.graph();
        let w = &self.workflows;
        let i = fields::fields(g, sel).iter().position(|x| *x == f)?;
        let on = w.inspecting && w.field == i;
        let typing = w.typing.as_deref().filter(|_| on);
        let value = fields::shown(g, sel, f);
        let frame = div()
            .id(("wf-field", i))
            .role(gpui::Role::Button)
            .aria_label(format!("{}: {value}", f.label()))
            .aria_selected(on)
            .relative()
            .rounded(px(t.radii.input))
            .when(on, |d| d.shadow(ring(t)))
            .when(!small, |d| d.w_full())
            .children(w.canvas.mark(on))
            .cursor_pointer();
        if f.text() && typing.is_some() {
            let hint = match f {
                Field::Passes => "key: what to write; next_key!: ...",
                Field::Criteria => "Tests pass; no warnings",
                Field::Instructions => "What Tako's own text doesn't say",
                _ => "Type, then Enter",
            };
            let text = typing.unwrap_or_default();
            return Some(
                frame
                    .when(small, |d| d.min_w(px(230.0)))
                    .child(text_box(t, text, hint, true, f.multiline()))
                    .into_any_element(),
            );
        }
        // What stands in the box when nothing of your own does.
        let (shown, own) = match f {
            Field::Instructions => {
                let s = match sel {
                    Sel::Stage(key) => g.stage(key),
                    _ => None,
                };
                s.map(|s| {
                    let (text, tako) = fields::does(s, self.wf_guidance(s).as_deref());
                    (text, !tako)
                })
                .unwrap_or_default()
            }
            Field::Passes => ("Change what it passes on".to_owned(), false),
            Field::OpenTemplate => {
                let same = fields::built_in(g, sel, f).is_some_and(|b| b.trim() == value.trim());
                (
                    if same { "Tako's text" } else { "your text" }.to_owned(),
                    true,
                )
            }
            _ if value.is_empty() => ("none".to_owned(), false),
            _ => (value.clone(), true),
        };
        let ink = if own { c.fg } else { c.fg2 };
        let inside = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .px(px(if small { 8.0 } else { 10.0 }))
            .min_h(px(if small { 24.0 } else { 28.0 }))
            .py(px(if f.multiline() && !small { 7.0 } else { 3.0 }))
            .when(f == Field::Instructions, |d| {
                d.min_h(px(96.0)).items_start()
            })
            .rounded(px(t.radii.input))
            .bg(hsla(c.content))
            .border_1()
            .border_color(hsla(if on { c.accent } else { c.line2 }))
            .hover(|s| s.border_color(hsla(c.fg3)))
            .text_size(px(if small { 12.0 } else { 12.5 }))
            .text_color(hsla(ink))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(f != Field::Instructions, |d| d.max_w(px(320.0)).truncate())
                    .when(f == Field::Instructions, |d| d.whitespace_normal())
                    .child(shown),
            )
            .child(Icon::new(if f.text() { path::EDIT } else { path::DOWN }, c.fg3).size(12.0));
        let menu = w.choosing.filter(|_| on && !f.text()).map(|at| {
            let rows = fields::choices(g, sel, f, lists)
                .0
                .into_iter()
                .enumerate()
                .map(|(n, label)| {
                    let col = (f == Field::Role)
                        .then(|| lists.roles.get(n).map(|r| role_color(t, r)))
                        .flatten();
                    (col, label, String::new())
                })
                .collect();
            let top = if small { 27.0 } else { 31.0 };
            self.wf_menu(t, rows, at, top, cx, |app, n, cx| app.wf_choose(n, cx))
        });
        Some(
            frame
                .child(inside)
                .children(menu)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.wf_focus(i, false, cx);
                    app.wf_open_field(cx);
                }))
                .into_any_element(),
        )
    }

    /// What the text of a hand-off brings, in words, and the buttons that change it.
    fn wf_gets(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        sel: &Sel,
        f: Field,
        lines: Vec<String>,
        cx: &mut Context<Self>,
    ) -> Div {
        let g = ed.graph();
        let w = &self.workflows;
        let at = fields::fields(g, sel).iter().position(|x| *x == f);
        let on = w.inspecting && Some(w.field) == at;
        let text = fields::shown(g, sel, f);
        let tako = fields::built_in(g, sel, f).is_some_and(|b| b.trim() == text.trim());
        div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(t.radii.input))
            .when(on, |d| d.shadow(ring(t)).bg(hsla(t.c.raised)))
            .children(w.canvas.mark(on))
            .child(bullets(t, lines, "Only the text written for it"))
            .when_some(at.filter(|_| ed.editable()), |d, at| {
                d.child(self.wf_text_buttons(t, at, !tako, false, cx))
            })
    }

    /// Change, preview and reset, for the text in field number `at`.
    fn wf_text_buttons(
        &self,
        t: &Arc<Theme>,
        at: usize,
        reset: bool,
        shown: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(6.0))
            .child(
                Button::new(t, ("wf-change", at), "Change text")
                    .kind(ButtonKind::Secondary)
                    .icon(path::EDIT)
                    .shortcut("⏎")
                    .on_click(cx.listener(move |app, _, _, cx| app.wf_focus(at, true, cx))),
            )
            .child(
                Button::new(
                    t,
                    ("wf-preview", at),
                    if shown { "Back" } else { "Preview" },
                )
                .kind(ButtonKind::Secondary)
                .icon(path::EYE)
                .shortcut(self.wf_key("workflow.preview_template"))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.wf_focus(at, false, cx);
                    app.wf_toggle_preview(cx);
                })),
            )
            .when(reset, |d| {
                d.child(
                    Button::new(t, ("wf-builtin", at), "Tako's text")
                        .kind(ButtonKind::Secondary)
                        .icon(path::UNDO)
                        .shortcut(self.wf_key("workflow.builtin_template"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.wf_focus(at, false, cx);
                            app.wf_builtin_template(cx);
                        })),
                )
            })
    }

    /// A text with placeholders, as wide as the card: typed, or as its receiver reads it.
    fn wf_text(
        &self,
        t: &Arc<Theme>,
        g: &Graph,
        sel: &Sel,
        f: Field,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let w = &self.workflows;
        let value = fields::shown(g, sel, f);
        let typing = w.typing.as_deref();
        let text = typing.unwrap_or(&value);
        let kind = fields::template_of(g, sel, f);
        let checked = kind
            .as_ref()
            .map(|(kind, from)| edge::check(g, *kind, from, text).map(drop));
        let wrong = match (&checked, text.trim().is_empty()) {
            (_, true) => Some("It needs a text.".to_owned()),
            (Some(Err(e)), _) => Some(e.clone()),
            _ => None,
        };
        let to = match sel {
            Sel::Stage(key) | Sel::Group(key) => fields::end_name(g, key),
            Sel::Edge(i) => g
                .edges
                .get(*i)
                .map(|e| fields::end_name(g, &e.to))
                .unwrap_or_default(),
        };
        let about = if f == Field::OpenTemplate {
            format!("How {to} asks")
        } else {
            format!("What {to} gets")
        };
        let head = |more: &str| caption(t, &format!("{about}, {more}"));
        let wrong = wrong.map(|e| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(c.red))
                .whitespace_normal()
                .child(e)
        });
        let at = w.field;
        let own = fields::built_in(g, sel, f).is_none_or(|b| b.trim() != value.trim());
        let body = div().flex().flex_col().gap(px(8.0));
        if typing.is_none() {
            let read = kind
                .as_ref()
                .and_then(|(kind, from)| edge::preview(g, *kind, from, text).ok())
                .unwrap_or_else(|| text.to_owned());
            return body
                .child(head("with a made-up task"))
                .child(code_block(
                    t,
                    if read.is_empty() { "(nothing)" } else { &read },
                ))
                .children(wrong)
                .when(self.wf_editable(), |d| {
                    d.child(self.wf_text_buttons(t, at, own, true, cx))
                })
                .into_any_element();
        }
        let vars = kind
            .as_ref()
            .map(|(kind, from)| edge::variables(g, *kind, from))
            .unwrap_or_default();
        let hints = tako_core::placeholder::typing(text).and_then(|part| {
            let all = vars.iter().map(|v| (v.name.as_str(), v.help.as_str()));
            crate::settings::placeholder_hints(t, part, all, self.settings_ui.hint)
        });
        body.child(head("word for word"))
            .child(
                // A long text scrolls inside its box, with the end, where the typing is, kept
                // in view.
                div()
                    .id("wf-template-text")
                    .max_h(px(300.0))
                    .overflow_y_scroll()
                    .track_scroll(w.text.handle())
                    .font(t.fonts.mono.clone())
                    .child(text_box(
                        t,
                        text,
                        "Type {{ to list what it can hold",
                        true,
                        true,
                    ))
                    .child(div().relative().h(px(1.0)).children(w.text.mark(true))),
            )
            .children(hints)
            .children(wrong)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(hint(t, "⏎", "keep it"))
                    .child(hint(t, "⇧⏎", "new line"))
                    .child(hint(t, "{{", "what it can hold"))
                    .child(hint(t, "esc", "drop it")),
            )
            .into_any_element()
    }

    /// The agent a role picks, and the model it uses on the profile on show.
    fn wf_agent(&self, t: &Arc<Theme>, ed: &Editor, role: &str) -> Div {
        let c = &t.c;
        let agent = self.store.setup.as_ref().and_then(|s| {
            s.agents
                .iter()
                .filter(|a| {
                    a["archived_at"].is_null()
                        && a["role"].as_str().is_some_and(|r| fields::fits(role, r))
                })
                .min_by_key(|a| a["rank"].as_i64().unwrap_or(i64::MAX))
        });
        let text = match agent {
            Some(a) => {
                let name = a["name"].as_str().unwrap_or("An agent");
                let column = match ed.profile {
                    Profile::Economy => "model_economy",
                    Profile::Balanced => "model",
                    Profile::Performance => "model_performance",
                };
                let model = a[column]
                    .as_str()
                    .filter(|m| !m.is_empty())
                    .or_else(|| a["model"].as_str().filter(|m| !m.is_empty()));
                match model {
                    Some(m) => format!(
                        "{name} by default, on {m} for {}.",
                        profile_title(ed.profile)
                    ),
                    None => format!("{name} by default, on its CLI's own model."),
                }
            }
            None => format!(
                "No agent has the role {} yet: add one on Agents.",
                status_label(role)
            ),
        };
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(6.0))
            .text_size(px(11.5))
            .text_color(hsla(if agent.is_some() { c.fg3 } else { c.orange }))
            .child(Icon::new(path::ROBOT, c.fg3).size(12.0))
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
    }

    /// A group: its name and role, its stages in the order it runs them, and what it gets.
    fn wf_group_details(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        key: &str,
        lists: &Lists,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let g = ed.graph();
        let profile = ed.profile;
        let sel = Sel::Group(key.to_owned());
        let rows = g.members(key).into_iter().enumerate().map(|(i, s)| {
            let stage = s.key.clone();
            div()
                .id(("wf-member", i))
                .h(px(28.0))
                .px(px(10.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .rounded(px(7.0))
                .border_1()
                .border_color(hsla(c.line))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.hover)))
                .text_size(px(12.5))
                .text_color(hsla(c.fg))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child((i + 1).to_string()),
                )
                .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.wf_pick(profile, Sel::Stage(stage.clone()), cx);
                }))
        });
        let mut stages = column(1.0).child(caption(t, "Its stages, in order"));
        for row in rows {
            stages = stages.child(row);
        }
        let gets = fields::arrives(g, key)
            .and_then(|i| g.edges.get(i))
            .map(|e| fields::gets(g, e))
            .unwrap_or_default();
        let role = g.group(key).map(|x| x.role.clone()).unwrap_or_default();
        let page = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(16.0))
            .gap_y(px(12.0));
        let page = if ed.editable() {
            page.child(
                column(1.0)
                    .child(caption(t, "Name"))
                    .children(self.wf_box(t, ed, &sel, Field::Name, lists, false, cx))
                    .child(caption(t, "Who does it").pt(px(4.0)))
                    .children(self.wf_box(t, ed, &sel, Field::Role, lists, false, cx))
                    .child(self.wf_agent(t, ed, &role)),
            )
        } else {
            page
        };
        page.child(stages)
            .child(
                column(1.4)
                    .child(caption(t, "What the first one gets"))
                    .child(self.wf_gets(t, ed, &sel, Field::Gets, gets, cx)),
            )
            .into_any_element()
    }

    /// A hand-off: whether both sides may ask, when it is taken and how often, and the text it
    /// brings.
    fn wf_edge_details(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        i: usize,
        lists: &Lists,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let g = ed.graph();
        let sel = Sel::Edge(i);
        let Some(e) = g.edges.get(i) else {
            return div().into_any_element();
        };
        let to = fields::end_name(g, &e.to);
        let mut left = column(1.0).gap(px(8.0));
        let mut any = false;
        for f in [Field::Kind, Field::When, Field::ResultName, Field::Tries] {
            if !fields::fields(g, &sel).contains(&f) {
                continue;
            }
            any = true;
            left = left.child(caption(t, f.label()));
            left = if ed.editable() {
                left.children(self.wf_box(t, ed, &sel, f, lists, false, cx))
            } else {
                left.child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(t.c.fg))
                        .child(fields::shown(g, &sel, f)),
                )
            };
        }
        let mut page = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(16.0))
            .gap_y(px(12.0));
        if any {
            page = page.child(left);
        }
        if fields::fields(g, &sel).contains(&Field::Template) {
            page = page.child(
                column(2.0)
                    .child(caption(t, &format!("What {to} gets")))
                    .child(self.wf_gets(t, ed, &sel, Field::Template, fields::gets(g, e), cx)),
            );
        }
        page.into_any_element()
    }

    /// The dry run: the way a task takes when all goes well, and when a check fails once.
    fn wf_dry(&self, t: &Arc<Theme>, ed: &Editor, d: &DryRun, cx: &mut Context<Self>) -> Div {
        let c = &t.c;
        let way = |title: &str, steps: &[String]| {
            let mut row = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(5.0));
            for (i, s) in steps.iter().enumerate() {
                if i > 0 {
                    row = row.child(Icon::new(path::FORWARD, c.fg3).size(11.0));
                }
                let col = if s.ends_with(" fails") || s.starts_with("Blocked") {
                    c.red
                } else if s == "Done" {
                    c.green
                } else {
                    c.fg2
                };
                row = row.child(pill(col, None, s.clone()).bg(wash(col, 0.12)));
            }
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(caption(t, title))
                .child(row)
        };
        let n = d.problems.len();
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(format!("Dry run of {}", profile_title(ed.profile))),
                    )
                    .child(if n == 0 {
                        pill(c.green, Some(path::CHECK), "It works".into())
                    } else {
                        pill(
                            c.red,
                            Some(path::ALERT),
                            if n == 1 {
                                "1 thing to fix".to_owned()
                            } else {
                                format!("{n} things to fix")
                            },
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new(t, "wf-dry-close", "Back")
                            .kind(ButtonKind::Secondary)
                            .shortcut("esc")
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.workflows.dry = None;
                                cx.notify();
                            })),
                    ),
            )
            .children(d.problems.iter().map(|p| {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.red))
                    .whitespace_normal()
                    .child(p.clone())
            }))
            .child(way("Every stage passes", &d.happy))
            .child(way("The first check fails once", &d.with_failure))
    }
}
