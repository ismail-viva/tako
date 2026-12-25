//! How the workflow editor is drawn: the header with the three profiles, the palette of
//! built-in stage types, edge kinds and roles, the graph, the inspector of what is selected,
//! and the bar that says what stops publishing.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    PathBuilder, Pixels, Rgba, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, canvas, div, point, px,
};
use tako_core::workflow::edge;
use tako_core::workflow::handoff::START;
use tako_core::workflow::{Condition, END, Edge, EdgeKind, Graph, Profile};
use tako_proto::setup::WorkflowView;

use super::fields::{self, Field, Kind, Lists};
use super::keys::{PALETTE_TYPES, PROFILES};
use super::layout::{self, BADGE, SMALL_BADGE, Wire};
use super::model::{Blocker, Editor, Sel};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::toggle::Toggle;
use crate::components::{hsla, wash};
use crate::flow::layout::{Rect, Seg};
use crate::new_task::text_box;
use crate::selection::SelectText as _;
use crate::settings::code_block;
use crate::theme::Theme;
use crate::workflows::dry_view;

/// A role's colour: the built-in ones have their own, yours take one by their code.
pub(crate) fn role_color(t: &Theme, role: &str) -> Rgba {
    let c = &t.c;
    match role {
        "lead" => c.violet,
        "developer" => c.blue,
        "tester" => c.green,
        "reviewer" => c.orange,
        "designer" => c.fe,
        "writer" => c.yellow,
        "analyst" => c.be,
        _ => {
            let all = [c.blue, c.green, c.orange, c.violet, c.yellow, c.be, c.fe];
            let n = role.bytes().fold(0_usize, |n, b| n.wrapping_add(b.into()));
            all[n % all.len()]
        }
    }
}

/// The sign of an edge: its kind, or that it is conditional.
pub(crate) fn edge_glyph(e: &Edge) -> Glyph {
    if e.kind == EdgeKind::Continue {
        path::CONTINUE
    } else if e.is_conditional() {
        path::REFRESH
    } else if e.kind == EdgeKind::Collaborate {
        path::COLLABORATE
    } else {
        path::ARROW_RIGHT
    }
}

fn profile_title(p: Profile) -> &'static str {
    match p {
        Profile::Economy => "Economy",
        Profile::Balanced => "Balanced",
        Profile::Performance => "Performance",
    }
}

/// A small heading over a part of the inspector or the palette.
fn caption(t: &Theme, text: &'static str, note: &str) -> Div {
    div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(t.c.fg3))
                .child(text.to_uppercase()),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(hsla(t.c.fg3))
                .child(SharedString::from(note.to_owned())),
        )
}

/// A stage as assistive tech reads it: its name, type and role, and what else is true of it.
pub(crate) fn stage_label(g: &Graph, key: &str) -> String {
    let Some(s) = g.stage(key) else {
        return format!("Stage {key}");
    };
    let role = match (g.group_of(key), &s.role) {
        (Some(group), _) => format!(", role {} from its group", group.role),
        (None, Some(role)) => format!(", role {role}"),
        (None, None) => ", no role yet".to_owned(),
    };
    let open = if s.open { ", open" } else { "" };
    format!("Stage {}, {}{role}{open}", s.name, s.stage_type.title())
}

/// An edge as assistive tech reads it: its kind, both ends, when it is taken and its tries.
pub(crate) fn edge_label(g: &Graph, e: &Edge) -> String {
    let tries = e
        .max_tries
        .map(|n| format!(", at most {n} times"))
        .unwrap_or_default();
    let template = if e.template.trim().is_empty() && e.to != END {
        ", no template yet"
    } else {
        ""
    };
    format!(
        "{} edge from {} to {}, {}{tries}{template}",
        e.kind.title(),
        g.node_name(&e.from),
        g.node_name(&e.to),
        match &e.on {
            Condition::Pass => "on pass".to_owned(),
            Condition::Fail => "on fail".to_owned(),
            Condition::Result(name) => format!("on the result {name}"),
        },
    )
}

/// A choice among a few: pressed when `on`.
fn chip(t: &Theme, id: (&'static str, usize), label: String, on: bool) -> Stateful<Div> {
    let c = &t.c;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .aria_selected(on)
        .h(px(26.0))
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(13.0))
        .border_1()
        .border_color(hsla(if on { c.accent_ring } else { c.line2 }))
        .when(on, |d| d.bg(hsla(c.accent_soft)))
        .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
        .text_size(px(12.0))
        .text_color(hsla(if on { c.accent_fg } else { c.fg2 }))
        .cursor_pointer()
        .child(label)
}

/// A role as a dot and its name.
fn role_mark(t: &Theme, role: &str, size: f32) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .min_w_0()
        .child(
            div()
                .flex_none()
                .size(px(7.0))
                .rounded_full()
                .bg(hsla(role_color(t, role))),
        )
        .child(
            div()
                .truncate()
                .text_size(px(size))
                .text_color(hsla(t.c.fg2))
                .child(status_label(role)),
        )
}

/// Paints one edge with its arrow, or its two.
fn paint_wire(
    w: &Wire,
    color: gpui::Hsla,
    dashed: bool,
    z: f32,
    at: gpui::Point<Pixels>,
    window: &mut gpui::Window,
) {
    let p = |(x, y): (f32, f32)| point(at.x + px(x * z), at.y + px(y * z));
    let mut line = PathBuilder::stroke(px(1.5));
    if dashed {
        line = line.dash_array(&[px(4.0), px(4.0)]);
    }
    line.move_to(p(w.start));
    for g in &w.segs {
        match *g {
            Seg::Line(b) => line.line_to(p(b)),
            Seg::Curve(b, c1, c2) => line.cubic_bezier_to(p(b), p(c1), p(c2)),
        }
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
    let mut arrow = |(x, y): (f32, f32), (dx, dy): (f32, f32)| {
        let mut tip = PathBuilder::stroke(px(1.5));
        tip.move_to(p((x - dx * 6.0 - dy * 4.0, y - dy * 6.0 - dx * 4.0)));
        tip.line_to(p((x, y)));
        tip.line_to(p((x - dx * 6.0 + dy * 4.0, y - dy * 6.0 + dx * 4.0)));
        if let Ok(path) = tip.build() {
            window.paint_path(path, color);
        }
    };
    arrow(w.end(), w.head);
    if let Some(tail) = w.tail {
        arrow(w.start, tail);
    }
}

/// A box of the graph, drawn at zoom `z`.
fn place(r: &Rect, z: f32) -> Div {
    div()
        .absolute()
        .left(px(r.x * z))
        .top(px(r.y * z))
        .w(px(r.w * z))
        .h(px(r.h * z))
}

impl TakoApp {
    /// The editor of the open workflow.
    /// The keys an editor command is on, as the app shows them; empty when it has none.
    pub(crate) fn wf_key(&self, command: &str) -> String {
        self.keymap
            .hint(&format!("{command}@workflow"))
            .unwrap_or_default()
    }

    pub(crate) fn editor_view(
        &self,
        t: &Arc<Theme>,
        open: &WorkflowView,
        ed: &Editor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lists = self.wf_lists();
        let blockers = ed.blockers(&lists.roles, &lists.kinds);
        let c = &t.c;
        let mut page = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(self.ed_header(t, open, ed, &blockers, cx));
        if ed.profile != Profile::Balanced {
            page = page.child(self.ed_banner(t, ed, cx));
        }
        // Three columns where there is room for them; else the graph takes the width and
        // the palette and the inspector stand under it.
        let room = self.workflows.page.get();
        let wide = room == 0.0 || room >= 1160.0;
        let page_width = std::rc::Rc::clone(&self.workflows.page);
        let measure = canvas(
            move |b: Bounds<Pixels>, window, cx| {
                let width = f32::from(b.size.width);
                if (page_width.get() - width).abs() > 1.0 {
                    page_width.set(width);
                    window.defer(cx, |window, _| window.refresh());
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        let palette = self.ed_palette(t, ed, &lists, cx);
        let graph = self.ed_canvas(t, ed, &blockers, cx);
        let inspector = self.ed_inspector(t, ed, &lists, &blockers, cx);
        let body = if wide {
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(12.0))
                .child(palette)
                .child(div().flex_1().min_w_0().child(graph))
                .child(inspector.w(px(320.0)).flex_none())
        } else {
            div().flex().flex_col().gap(px(12.0)).child(graph).child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(12.0))
                    .child(palette)
                    .child(inspector.flex_1().min_w_0()),
            )
        };
        let key = |id: &str| self.wf_key(id);
        let hint = |keys: &[String], what: &'static str| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .children(
                    keys.iter()
                        .filter(|k| !k.is_empty())
                        .map(|k| Kbd::new(t, k.clone())),
                )
                .child(what)
        };
        let hints = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(12.0))
            .text_size(px(11.0))
            .text_color(hsla(c.fg3))
            .child(hint(&["h", "j", "k", "l"].map(String::from), "move"))
            .child(hint(&["⏎".to_owned()], "edit"))
            .child(hint(&[key("workflow.mark")], "mark for a group"))
            .child(hint(
                &[key("workflow.profile:prev"), key("workflow.profile:next")],
                "profile",
            ))
            .child(hint(
                &[key("workflow.same_as_balanced")],
                "same as Balanced",
            ))
            .child(hint(
                &[key("workflow.duplicate:global")],
                "duplicate workflow",
            ))
            .child(hint(&[key("workflow.delete")], "delete"))
            .child(hint(&["esc".to_owned()], "back"));
        page.child(measure)
            .child(body)
            .child(hints)
            .into_any_element()
    }

    fn ed_header(
        &self,
        t: &Arc<Theme>,
        open: &WorkflowView,
        ed: &Editor,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let badge = |text: String, col: Rgba| {
            div()
                .h(px(20.0))
                .px(px(8.0))
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(10.0))
                .bg(wash(col, 0.15))
                .text_color(hsla(col))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .child(text)
        };
        let version = match (open.is_draft, open.current_version) {
            (true, Some(v)) => format!("Draft of version {}", v + 1),
            (true, None) => "Draft, not published".to_owned(),
            (false, Some(v)) => format!("Version {v} published"),
            (false, None) => "Not published".to_owned(),
        };
        let title = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .min_w_0()
            .child(
                div()
                    .id("wf-back")
                    .role(gpui::Role::Button)
                    .aria_label("Back to the workflows")
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .cursor_pointer()
                    .hover(|s| s.text_color(hsla(c.fg)))
                    .child(Icon::new(path::BACK, c.fg3).size(11.0))
                    .child("Workflows")
                    .on_click(cx.listener(|app, _, _, cx| app.wf_close(cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(c.fg))
                            .child(open.name.clone()),
                    )
                    .child(if open.is_builtin {
                        badge("Built-in, read only".into(), c.gray)
                    } else if open.template_code.is_some() {
                        badge("Your copy".into(), c.blue)
                    } else {
                        badge(status_label(&open.scope), c.blue)
                    })
                    .when(!open.is_builtin, |d| {
                        d.child(badge(
                            version,
                            if open.is_draft { c.orange } else { c.green },
                        ))
                    })
                    .when(ed.dirty(), |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg3))
                                .child("Saving…"),
                        )
                    })
                    .when(open.running > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(c.fg3))
                                .child(format!("{} running on their version", open.running)),
                        )
                    }),
            );
        let tabs = div()
            .flex()
            .flex_row()
            .flex_none()
            .p(px(3.0))
            .gap(px(2.0))
            .rounded(px(9.0))
            .bg(hsla(c.raised2))
            .children(PROFILES.into_iter().enumerate().map(|(i, p)| {
                let on = ed.profile == p;
                let same = p != Profile::Balanced && ed.same_as_balanced(p);
                div()
                    .id(("wf-profile", i))
                    .role(gpui::Role::Tab)
                    .aria_label(if same {
                        format!("{} graph, same as Balanced", profile_title(p))
                    } else {
                        format!("{} graph", profile_title(p))
                    })
                    .aria_selected(on)
                    .h(px(28.0))
                    .px(px(12.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(7.0))
                    .when(on, |d| {
                        d.bg(hsla(c.win)).border_1().border_color(hsla(c.line2))
                    })
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .text_size(px(12.5))
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(hsla(if on { c.fg } else { c.fg2 }))
                    .cursor_pointer()
                    .child(profile_title(p))
                    .when(same, |d| {
                        d.child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::NORMAL)
                                .text_color(hsla(c.fg3))
                                .child("same as Balanced"),
                        )
                    })
                    .on_click(cx.listener(move |app, _, _, cx| app.wf_show(p, cx)))
            }));
        let publish = if open.is_builtin {
            Button::new(t, "wf-use", "Duplicate")
                .kind(ButtonKind::Primary)
                .icon(path::PLUS)
                .shortcut(self.wf_key("workflow.duplicate:global"))
                .on_click(cx.listener(|app, _, _, cx| app.wf_use_template(false, cx)))
        } else {
            Button::new(t, "wf-publish", "Publish")
                .kind(ButtonKind::Primary)
                .icon(path::CHECK)
                .shortcut(self.wf_key("workflow.publish"))
                .disabled(!open.is_draft || !blockers.is_empty())
                .on_click(cx.listener(|app, _, _, cx| app.wf_publish(cx)))
        };
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_end()
            .gap(px(10.0))
            .gap_y(px(8.0))
            .child(div().flex_1().min_w(px(240.0)).child(title))
            .child(tabs)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .gap(px(8.0))
                    .child(
                        Button::new(t, "wf-dry", "Dry run")
                            .kind(ButtonKind::Secondary)
                            .icon(path::PLAY)
                            .shortcut(self.wf_key("workflow.dry_run"))
                            .on_click(cx.listener(|app, _, _, cx| app.wf_dry_run(cx))),
                    )
                    .child(publish),
            )
    }

    /// Under the header on Economy and Performance: whether the profile has its own graph.
    fn ed_banner(&self, t: &Arc<Theme>, ed: &Editor, cx: &mut Context<Self>) -> Div {
        let c = &t.c;
        let name = profile_title(ed.profile);
        let same = ed.same_as_balanced(ed.profile);
        let text = if same {
            format!("{name} uses the Balanced graph. Give it its own graph to change it here.")
        } else {
            format!("{name} has its own graph. Tasks on {name} run it instead of Balanced.")
        };
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .child(Icon::new(path::LINK, c.fg3).size(13.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.0))
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg2))
                    .whitespace_normal()
                    .child(text),
            )
            .when(!ed.read_only, |d| {
                d.child(
                    Button::new(
                        t,
                        "wf-same",
                        if same {
                            format!("Give {name} its own graph")
                        } else {
                            "Use the Balanced graph here too".to_owned()
                        },
                    )
                    .kind(ButtonKind::Secondary)
                    .shortcut(self.wf_key("workflow.same_as_balanced"))
                    .on_click(cx.listener(move |app, _, _, cx| app.wf_ask_same(!same, cx))),
                )
            })
    }

    /// The built-in stage types, edge kinds and roles: a click adds or applies one.
    fn ed_palette(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        lists: &Lists,
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let row = |id: (&'static str, usize), lead: AnyElement, label: String| {
            div()
                .id(id)
                .role(gpui::Role::Button)
                .aria_label(format!("Add {label}"))
                .h(px(27.0))
                .px(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .rounded(px(6.0))
                .text_size(px(12.5))
                .text_color(hsla(c.fg2))
                .cursor_pointer()
                .hover(|s| s.bg(hsla(c.hover)).text_color(hsla(c.fg)))
                .child(lead)
                .child(div().flex_1().min_w_0().truncate().child(label))
        };
        let lead = |g: Glyph| Icon::new(g, c.fg3).size(12.0).into_any_element();
        let mut kinds: Vec<Kind> = PALETTE_TYPES.into_iter().map(Kind::Built).collect();
        kinds.extend(lists.kinds.iter().cloned().map(Kind::Yours));
        let stages = kinds.into_iter().enumerate().map(|(i, kind)| {
            let name = kind.name();
            row(("wf-pal-stage", i), lead(path::GRIP), name).on_click(cx.listener(
                move |app, _, _, cx| {
                    app.wf_add_stage(Some(kind.clone()), cx);
                },
            ))
        });
        let selected_edge = match &ed.sel {
            Some(Sel::Edge(i)) => ed.graph().edges.get(*i).map(|e| (*i, e.clone())),
            _ => None,
        };
        let edge_rows = [
            ("Hand-off", path::ARROW_RIGHT),
            ("Collaborate", path::COLLABORATE),
            ("Conditional", path::REFRESH),
            ("Continue", path::CONTINUE),
            ("Open", path::ASTERISK),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (name, glyph))| {
            let edge = selected_edge.clone();
            row(("wf-pal-edge", i), lead(glyph), name.to_owned()).on_click(cx.listener(
                move |app, _, _, cx| match (i, &edge) {
                    (0, Some((at, _))) => {
                        let at = *at;
                        app.wf_set(cx, |g, _| fields::set_kind(g, at, EdgeKind::HandOff));
                    }
                    (1, Some((at, _))) => {
                        let at = *at;
                        app.wf_set(cx, |g, _| fields::set_kind(g, at, EdgeKind::Collaborate));
                    }
                    (0 | 1, None) => app.wf_begin_edge(cx),
                    (2, Some((at, e))) => {
                        let (at, pass) = (*at, e.on == Condition::Pass);
                        app.wf_set(cx, |g, _| {
                            if pass {
                                fields::set_when(g, at, Condition::Fail);
                            }
                            if let Some(e) = g.edges.get_mut(at)
                                && e.max_tries.is_none()
                            {
                                e.max_tries = Some(2);
                            }
                        });
                    }
                    (2, None) => app.toast(
                        "Select an edge to make it conditional: taken on fail or on a result, a set number of times".into(),
                        cx,
                    ),
                    (3, _) => app.toast(
                        "A Continue edge joins the stages of a group: mark stages with Space and press g".into(),
                        cx,
                    ),
                    _ => {
                        let open = match app.workflows.ed.as_ref().and_then(|ed| ed.sel.clone()) {
                            Some(Sel::Stage(key)) => Some(key),
                            _ => None,
                        };
                        match open {
                            Some(key) => app.wf_set(cx, |g, _| {
                                let on = g.stage(&key).is_some_and(|s| s.open);
                                fields::set_open(g, &key, !on);
                            }),
                            None => app.toast(
                                "Select a stage to make it Open: it may then ask anyone on the task".into(),
                                cx,
                            ),
                        }
                    }
                },
            ))
        });
        let roles = lists.roles.iter().enumerate().map(|(i, role)| {
            let code = role.clone();
            let dot = div()
                .flex_none()
                .size(px(7.0))
                .rounded_full()
                .bg(hsla(role_color(t, role)))
                .into_any_element();
            row(("wf-pal-role", i), dot, status_label(role)).on_click(cx.listener(
                move |app, _, _, cx| {
                    let code = code.clone();
                    app.wf_set(cx, |g, sel| fields::set_role(g, sel, &code));
                },
            ))
        });
        div()
            .w(px(176.0))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(8.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .child(div().px(px(8.0)).py(px(4.0)).child(caption(t, "Stages", "")))
            .children(stages)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .child(caption(t, "Edges", "")),
            )
            .children(edge_rows)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .pb(px(4.0))
                    .child(caption(t, "Roles", "")),
            )
            .children(roles)
            .child(
                div()
                    .px(px(8.0))
                    .pt(px(10.0))
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .whitespace_normal()
                    .child("Click a stage type to add it after what is selected. An edge kind or a role is given to what is selected."),
            )
    }

    /// The graph on show, its toolbar, and the bar that says what stops publishing.
    #[allow(clippy::too_many_lines)] // One drawing: frames, stages, lines and badges.
    fn ed_canvas(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let g = ed.graph();
        let plan = layout::plan(g);
        let w = &self.workflows;
        let active = w.editing && !w.inspecting;
        // As large as the room there was last frame allows, down to where it still reads.
        let room = w.fit.get();
        let z = if room > 0.0 {
            (room / plan.size.0).clamp(0.8, 1.0)
        } else {
            1.0
        };
        let fit = std::rc::Rc::clone(&w.fit);
        let measure = canvas(
            move |b: Bounds<Pixels>, window, cx| {
                let width = f32::from(b.size.width);
                if (fit.get() - width).abs() > 1.0 {
                    fit.set(width);
                    window.defer(cx, |window, _| window.refresh());
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full();
        let bad = |sel: &Sel| {
            blockers
                .iter()
                .any(|b| b.profile == ed.profile && b.at.as_ref() == Some(sel))
        };
        let tool = |id: &'static str, label: &'static str, command: &str, glyph: Glyph| {
            Button::new(t, id, label)
                .kind(ButtonKind::Secondary)
                .icon(glyph)
                .shortcut(self.wf_key(command))
                .height(Some(28.0))
        };
        let toolbar = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .px(px(12.0))
            .py(px(8.0))
            .border_b_1()
            .border_color(hsla(c.line))
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.0))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(format!("{} graph", profile_title(ed.profile))),
            )
            .child(
                tool("wf-add-stage", "Stage", "workflow.add_stage", path::PLUS)
                    .on_click(cx.listener(|app, _, _, cx| app.wf_add_stage(None, cx))),
            )
            .child(
                tool("wf-add-edge", "Edge", "workflow.add_edge", path::BRANCH)
                    .on_click(cx.listener(|app, _, _, cx| app.wf_begin_edge(cx))),
            )
            .child(
                tool("wf-group", "Group", "workflow.group", path::LAYERS)
                    .on_click(cx.listener(|app, _, _, cx| app.wf_group(cx))),
            )
            .child(
                tool("wf-ungroup", "Ungroup", "workflow.ungroup", path::CLOSE)
                    .on_click(cx.listener(|app, _, _, cx| app.wf_ungroup(cx))),
            );

        let frames = plan.groups.iter().enumerate().map(|(i, (key, r))| {
            let sel = Sel::Group(key.clone());
            let on = ed.sel.as_ref() == Some(&sel);
            let from = w.edge_from.as_deref() == Some(key.as_str());
            let role = g.group(key).map(|x| x.role.clone()).unwrap_or_default();
            let line = if bad(&sel) {
                c.red
            } else if from {
                c.green
            } else if on {
                c.accent
            } else {
                c.line2
            };
            place(r, z)
                .id(("wf-group-frame", i))
                .role(gpui::Role::Group)
                .aria_label(format!(
                    "Group {}, role {role}, one agent and one session",
                    g.node_name(key)
                ))
                .aria_selected(on)
                .rounded(px(12.0))
                .border_1()
                .when(on || from, |d| d.border_2())
                .border_color(hsla(line))
                .bg(hsla(if on { c.sel } else { c.hover }))
                .cursor_pointer()
                .children(w.canvas.mark(on && active))
                .child(
                    div()
                        .h(px(30.0 * z))
                        .px(px(12.0 * z))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .child(Icon::new(path::LAYERS, c.fg3).size(12.0 * z))
                        .child(role_mark(t, &role, 11.5 * z))
                        .child(div().flex_1())
                        .when(r.w > 250.0, |d| {
                            d.child(
                                div()
                                    .text_size(px(10.5 * z))
                                    .text_color(hsla(c.fg3))
                                    .child("one agent, one session"),
                            )
                        }),
                )
                .on_click(cx.listener(move |app, _, _, cx| app.wf_pick(sel.clone(), cx)))
        });
        let stages = plan.stages.iter().enumerate().map(|(i, (key, r))| {
            let sel = Sel::Stage(key.clone());
            let on = ed.sel.as_ref() == Some(&sel);
            let stage = g.stage(key);
            let alone = g.group_of(key).is_none();
            let from = alone && w.edge_from.as_deref() == Some(key.as_str());
            let marked = w.marked.contains(key);
            let open = stage.is_some_and(|s| s.open);
            let line = if bad(&sel) {
                c.red
            } else if from {
                c.green
            } else if on || marked {
                c.accent
            } else {
                c.line2
            };
            place(r, z)
                .id(("wf-stage-box", i))
                .role(gpui::Role::Button)
                .aria_label(stage_label(g, key))
                .aria_selected(on || marked)
                .flex()
                .flex_col()
                .justify_center()
                .gap(px(2.0))
                .px(px(12.0 * z))
                .rounded(px(9.0))
                .border_1()
                .when(on || from, |d| d.border_2())
                .when(marked && !on, |d| d.border_dashed())
                .border_color(hsla(line))
                .bg(hsla(if on { c.sel } else { c.raised }))
                .cursor_pointer()
                .children(w.canvas.mark(on && active))
                .child(
                    div()
                        .truncate()
                        .text_size(px(13.0 * z))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg))
                        .child(stage.map(|s| s.name.clone()).unwrap_or_default()),
                )
                .children(
                    stage
                        .and_then(|s| s.role.as_deref())
                        .filter(|_| alone)
                        .map(|role| role_mark(t, role, 11.0 * z)),
                )
                .when(open, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-9.0))
                            .right(px(-9.0))
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(hsla(c.accent))
                            .child(Icon::new(path::ASTERISK, t.readable(c.accent)).size(10.0)),
                    )
                })
                .when(marked, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-9.0))
                            .left(px(-9.0))
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(hsla(c.accent))
                            .child(Icon::new(path::CHECK, t.readable(c.accent)).size(10.0)),
                    )
                })
                .on_click(cx.listener(move |app, _, _, cx| app.wf_pick(sel.clone(), cx)))
        });
        let lines: Vec<(Wire, gpui::Hsla, bool)> = plan
            .wires
            .iter()
            .zip(&g.edges)
            .enumerate()
            .map(|(i, (wire, e))| {
                let sel = Sel::Edge(i);
                let col = if bad(&sel) {
                    c.red
                } else if ed.sel.as_ref() == Some(&sel) {
                    c.accent
                } else {
                    c.fg3
                };
                (wire.clone(), hsla(col), e.kind == EdgeKind::Continue)
            })
            .collect();
        let badges = plan
            .wires
            .iter()
            .zip(&g.edges)
            .enumerate()
            .map(|(i, (wire, e))| {
                let sel = Sel::Edge(i);
                let on = ed.sel.as_ref() == Some(&sel);
                let wrong = bad(&sel);
                let size = if e.kind == EdgeKind::Continue {
                    SMALL_BADGE
                } else {
                    BADGE
                };
                let tries = e.max_tries.filter(|_| e.kind != EdgeKind::Continue);
                let mut r = wire.badge_rect(size);
                if tries.is_some() {
                    r.x -= 8.0;
                    r.w += 16.0;
                }
                let (bg, fg) = if wrong {
                    (c.red, t.readable(c.red))
                } else if on {
                    (c.accent, t.readable(c.accent))
                } else {
                    (c.win, c.fg2)
                };
                place(&r, z)
                    .id(("wf-edge-badge", i))
                    .role(gpui::Role::Button)
                    .aria_label(edge_label(g, e))
                    .aria_selected(on)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .rounded_full()
                    .border_1()
                    .border_color(hsla(if on || wrong { bg } else { c.line2 }))
                    .bg(hsla(bg))
                    .cursor_pointer()
                    .children(w.canvas.mark(on && active))
                    .child(Icon::new(edge_glyph(e), fg).size(size * 0.52 * z))
                    .children(tries.map(|n| {
                        div()
                            .text_size(px(10.5 * z))
                            .text_color(hsla(fg))
                            .child(n.to_string())
                    }))
                    .on_click(cx.listener(move |app, _, _, cx| app.wf_pick(sel.clone(), cx)))
            });
        let drawing = div()
            .relative()
            .flex_none()
            .w(px(plan.size.0 * z))
            .h(px(plan.size.1 * z))
            .child(
                place(&plan.start, z)
                    .rounded_full()
                    .border_2()
                    .border_color(hsla(c.fg3)),
            )
            .child(
                place(&plan.end, z)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(wash(c.green, 0.14))
                    .text_size(px(11.5 * z))
                    .text_color(hsla(c.green))
                    .child("End"),
            )
            .children(frames)
            .child(
                canvas(
                    |_, _, _| {},
                    move |b: Bounds<Pixels>, (), window, _| {
                        for (wire, col, dashed) in &lines {
                            paint_wire(wire, *col, *dashed, z, b.origin, window);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(stages)
            .children(badges);

        let status = self.ed_status(t, ed, blockers, cx);
        let legend = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(10.0))
            .text_size(px(11.0))
            .text_color(hsla(c.fg3))
            .children(
                [
                    (path::ARROW_RIGHT, "hand-off"),
                    (path::COLLABORATE, "collaborate"),
                    (path::REFRESH, "conditional"),
                    (path::CONTINUE, "continue"),
                    (path::ASTERISK, "open"),
                ]
                .into_iter()
                .map(|(glyph, name)| {
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(Icon::new(glyph, c.fg3).size(11.0))
                        .child(name)
                }),
            );
        let mut card = div()
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised))
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .min_h(px(200.0))
                    .bg(hsla(c.content))
                    .child(crate::flow::view::dots(t))
                    .child(measure)
                    .child(
                        div()
                            .id("wf-canvas")
                            .relative()
                            .overflow_x_scroll()
                            .track_scroll(w.canvas.handle())
                            .child(drawing),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .child(div().flex_1().min_w(px(220.0)).child(status))
                    .child(legend),
            );
        if let Some(d) = &w.dry {
            card = card.child(div().px(px(12.0)).pb(px(10.0)).child(dry_view(t, d)));
        }
        card
    }

    /// What the bar under the graph says: what is being done, or what stops publishing.
    fn ed_status(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let w = &self.workflows;
        let line = |glyph: Glyph, col: Rgba, text: String| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .text_size(px(12.0))
                .text_color(hsla(col))
                .child(Icon::new(glyph, col).size(12.0))
                .child(div().flex_1().min_w_0().whitespace_normal().child(text))
        };
        if let Some(from) = &w.edge_from {
            return line(
                path::BRANCH,
                c.green,
                format!(
                    "New edge from {}: go to the stage or group where it ends and press Enter, or click it. Esc cancels.",
                    ed.graph().node_name(from)
                ),
            )
            .into_any_element();
        }
        if !w.marked.is_empty() {
            let n = w.marked.len();
            return line(
                path::CHECK,
                c.accent_fg,
                format!(
                    "{n} {} marked: g groups them, Esc takes the marks off.",
                    if n == 1 { "stage" } else { "stages" }
                ),
            )
            .into_any_element();
        }
        if ed.read_only {
            return line(
                path::LOCK,
                c.fg3,
                match self.wf_key("workflow.duplicate:global").as_str() {
                    "" => "A built-in workflow is read only. Duplicate it to change the copy."
                        .to_owned(),
                    key => format!(
                        "A built-in workflow is read only. Duplicate it ({key}) to change the copy."
                    ),
                },
            )
            .into_any_element();
        }
        if blockers.is_empty() {
            return line(
                path::CHECK,
                c.green,
                "Ready to publish: every stage has a role, every edge a template.".into(),
            )
            .into_any_element();
        }
        let at = w.blocker.saturating_sub(1).min(blockers.len() - 1);
        let b = &blockers[at];
        let n = blockers.len();
        let head = if n == 1 {
            "Can't publish: 1 thing to fix.".to_owned()
        } else {
            format!("Can't publish: {n} things to fix.")
        };
        let place = if b.profile == ed.profile {
            String::new()
        } else {
            format!(" (in {})", profile_title(b.profile))
        };
        div()
            .id("wf-blockers")
            .cursor_pointer()
            .child(line(
                path::ALERT,
                c.red,
                format!("{head} {}{place}", b.text),
            ))
            .on_click(cx.listener(|app, _, _, cx| app.wf_jump(cx)))
            .into_any_element()
    }

    /// What is selected, field by field.
    #[allow(clippy::too_many_lines)] // One card: a part for each kind of field.
    fn ed_inspector(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        lists: &Lists,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let g = ed.graph();
        let w = &self.workflows;
        let card = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(14.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(c.line))
            .bg(hsla(c.raised));
        let Some(sel) = ed.sel.as_ref() else {
            return card.child(
                div()
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg3))
                    .whitespace_normal()
                    .child("Select a stage, a group or an edge to see and change it here."),
            );
        };
        let (title, sub) = match sel {
            Sel::Stage(key) => (
                "Stage",
                match (g.stage(key), g.group_of(key)) {
                    (Some(s), Some(x)) => format!("{}, in {}", s.name, x.name),
                    (Some(s), None) => s.name.clone(),
                    _ => String::new(),
                },
            ),
            Sel::Group(key) => (
                "Group",
                g.group(key).map_or_else(String::new, |x| {
                    format!("{} stages, run in order by one agent", x.stages.len())
                }),
            ),
            Sel::Edge(i) => ("Edge", fields::edge_title(g, *i)),
        };
        let mut card = card.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(c.fg2))
                        .whitespace_normal()
                        .child(sub),
                ),
        );
        let all = fields::fields(g, sel);
        let focus = w
            .inspecting
            .then(|| w.field.min(all.len().saturating_sub(1)));
        for (i, field) in all.iter().copied().enumerate() {
            let on = focus == Some(i);
            let typing = w.typing.as_deref().filter(|_| on);
            let value = fields::shown(g, sel, field);
            let part: AnyElement = match field {
                Field::Kind => {
                    let now = match sel {
                        Sel::Edge(at) => g.edges.get(*at).map(|e| (*at, e.kind)),
                        _ => None,
                    };
                    let chips = [EdgeKind::HandOff, EdgeKind::Collaborate]
                        .into_iter()
                        .enumerate()
                        .map(|(n, kind)| {
                            chip(
                                t,
                                ("wf-kind", n),
                                kind.title().to_owned(),
                                now.is_some_and(|(_, k)| k == kind),
                            )
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    app.wf_focus(i, false, cx);
                                    if let Some((at, _)) = now {
                                        app.wf_set(cx, |g, _| fields::set_kind(g, at, kind));
                                    }
                                },
                            ))
                        });
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(caption(
                            t,
                            "Kind",
                            if now.is_some_and(|(_, k)| k == EdgeKind::Collaborate) {
                                "both sides may ask each other"
                            } else {
                                "one way"
                            },
                        ))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(chips),
                        )
                        .into_any_element()
                }
                Field::When => {
                    let now = match sel {
                        Sel::Edge(at) => g.edges.get(*at).map(|e| (*at, e.on.clone())),
                        _ => None,
                    };
                    let all = [
                        ("On pass", Condition::Pass),
                        ("On fail", Condition::Fail),
                        ("On result", Condition::Result("result".into())),
                    ];
                    let chips = all.into_iter().enumerate().map(|(n, (label, on_))| {
                        let same = now.as_ref().is_some_and(|(_, have)| {
                            std::mem::discriminant(have) == std::mem::discriminant(&on_)
                        });
                        let at = now.as_ref().map(|(at, _)| *at);
                        chip(t, ("wf-when", n), label.to_owned(), same).on_click(cx.listener(
                            move |app, _, _, cx| {
                                app.wf_focus(i, false, cx);
                                if let Some(at) = at.filter(|_| !same) {
                                    let on_ = on_.clone();
                                    app.wf_set(cx, |g, _| fields::set_when(g, at, on_));
                                }
                            },
                        ))
                    });
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(caption(t, "When", ""))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(chips),
                        )
                        .into_any_element()
                }
                Field::Role => {
                    let now = match sel {
                        Sel::Stage(key) => g.stage(key).and_then(|s| s.role.clone()),
                        Sel::Group(key) => g.group(key).map(|x| x.role.clone()),
                        Sel::Edge(_) => None,
                    };
                    let mut codes = lists.roles.clone();
                    if let Some(now) = &now
                        && !codes.contains(now)
                    {
                        codes.push(now.clone());
                    }
                    let chips = codes.into_iter().enumerate().map(|(n, code)| {
                        let same = now.as_deref() == Some(code.as_str());
                        let dot = div()
                            .flex_none()
                            .size(px(7.0))
                            .rounded_full()
                            .bg(hsla(role_color(t, &code)));
                        let mut one = chip(t, ("wf-role", n), String::new(), same);
                        one = one.child(dot).child(status_label(&code));
                        one.on_click(cx.listener(move |app, _, _, cx| {
                            app.wf_focus(i, false, cx);
                            let code = code.clone();
                            app.wf_set(cx, |g, sel| fields::set_role(g, sel, &code));
                        }))
                    });
                    let agent = now.as_deref().map(|role| self.ed_agent(t, ed, role));
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(caption(t, "Role", "exactly one"))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(chips),
                        )
                        .children(agent)
                        .into_any_element()
                }
                Field::Open => {
                    let key = match sel {
                        Sel::Stage(key) => key.clone(),
                        _ => String::new(),
                    };
                    let open = value == "Yes";
                    let weak = cx.entity().downgrade();
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(6.0))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(hsla(c.fg))
                                        .child(Icon::new(path::ASTERISK, c.fg2).size(11.0))
                                        .child("Open stage"),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(hsla(c.fg3))
                                        .whitespace_normal()
                                        .child("May ask any stage in any workspace of this task. Whoever is asked must reply."),
                                ),
                        )
                        .child(Toggle::new(t, "wf-open", open).on_toggle(move |on, _, cx| {
                            let key = key.clone();
                            let _gone = weak.update(cx, |app, cx| {
                                app.wf_focus(i, false, cx);
                                app.wf_set(cx, |g, _| fields::set_open(g, &key, on));
                            });
                        }))
                        .into_any_element()
                }
                f if f.template() => {
                    let kind = fields::template_of(g, sel, f);
                    let text = typing.unwrap_or(&value);
                    let checked = kind
                        .as_ref()
                        .map(|(kind, from)| edge::check(g, *kind, from, text).map(drop));
                    let wrong = match (&checked, text.trim().is_empty()) {
                        (_, true) => Some("A template is required.".to_owned()),
                        (Some(Err(e)), _) => Some(e.clone()),
                        _ => None,
                    };
                    let body: AnyElement = if typing.is_some() {
                        let vars = kind
                            .as_ref()
                            .map(|(kind, from)| edge::variables(g, *kind, from))
                            .unwrap_or_default();
                        let hints = tako_core::placeholder::typing(text).and_then(|part| {
                            let all = vars.iter().map(|v| (v.name.as_str(), v.help.as_str()));
                            crate::settings::placeholder_hints(t, part, all, self.settings_ui.hint)
                        });
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                // A long template scrolls inside its box, with the end,
                                // where the typing is, kept in view.
                                div()
                                    .id(("wf-template-text", i))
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
                            .into_any_element()
                    } else if w.preview && on {
                        match kind
                            .as_ref()
                            .map(|(kind, from)| edge::preview(g, *kind, from, text))
                        {
                            Some(Ok(p)) => {
                                code_block(t, if p.is_empty() { "(nothing)" } else { &p })
                            }
                            _ => code_block(t, text),
                        }
                    } else {
                        div()
                            .id(("wf-template", i))
                            .max_h(px(220.0))
                            .overflow_y_scroll()
                            .cursor_pointer()
                            .child(code_block(
                                t,
                                if text.is_empty() { "(empty)" } else { text },
                            ))
                            .on_click(cx.listener(move |app, _, _, cx| app.wf_focus(i, true, cx)))
                            .into_any_element()
                    };
                    let buttons = div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(
                            Button::new(
                                t,
                                ("wf-preview", i),
                                if w.preview && on {
                                    "Show the text"
                                } else {
                                    "Preview"
                                },
                            )
                            .kind(ButtonKind::Secondary)
                            .icon(path::EYE)
                            .shortcut(self.wf_key("workflow.preview_template"))
                            .height(Some(28.0))
                            .on_click(cx.listener(
                                move |app, _, _, cx| {
                                    let show = !(app.workflows.preview
                                        && app.workflows.inspecting
                                        && app.workflows.field == i);
                                    app.wf_focus(i, false, cx);
                                    app.workflows.preview = show;
                                },
                            )),
                        )
                        .child(
                            Button::new(t, ("wf-builtin", i), "Use the built-in template")
                                .kind(ButtonKind::Secondary)
                                .icon(path::UNDO)
                                .shortcut(self.wf_key("workflow.builtin_template"))
                                .height(Some(28.0))
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    app.wf_focus(i, false, cx);
                                    app.wf_builtin_template(cx);
                                })),
                        );
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(caption(
                            t,
                            if f == Field::OpenTemplate {
                                "Open message template"
                            } else {
                                "Template"
                            },
                            if w.preview && on {
                                "as its receiver reads it"
                            } else {
                                "required"
                            },
                        ))
                        .child(body)
                        .children(wrong.map(|e| {
                            div()
                                .text_size(px(11.5))
                                .text_color(hsla(c.red))
                                .whitespace_normal()
                                .child(e)
                        }))
                        .child(buttons)
                        .into_any_element()
                }
                f => {
                    // A plain row: its label, then a value to step or to type.
                    let shown: AnyElement = match typing {
                        Some(text) => text_box(t, text, "Type, then Enter", true, f.multiline()),
                        None => div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .when(on && !f.text(), |d| {
                                d.child(Icon::new(path::BACK, c.fg3).size(11.0))
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_color(hsla(if value.is_empty() { c.fg3 } else { c.fg }))
                                    .child(if value.is_empty() {
                                        "—".to_owned()
                                    } else {
                                        value.clone()
                                    }),
                            )
                            .when(on && !f.text(), |d| {
                                d.child(Icon::new(path::FORWARD, c.fg3).size(11.0))
                            })
                            .when(on && f.text(), |d| d.child(Kbd::new(t, "⏎")))
                            .into_any_element(),
                    };
                    div()
                        .id(("wf-field", i))
                        .role(gpui::Role::Button)
                        .aria_label(f.label())
                        .aria_selected(on)
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(10.0))
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .child(
                            div()
                                .w(px(96.0))
                                .flex_none()
                                .text_color(hsla(c.fg3))
                                .child(f.label()),
                        )
                        .child(div().flex_1().min_w_0().child(shown))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            let text = app.wf_field_at(i).is_some_and(Field::text);
                            app.wf_focus(i, text, cx);
                            if !text && let Some(f) = app.wf_field_at(i) {
                                app.wf_step(f, false, cx);
                            }
                        }))
                        .into_any_element()
                }
            };
            card = card.child(
                div()
                    .id(("wf-part", i))
                    .children(self.settings_ui.reveal.mark(on))
                    .px(px(8.0))
                    .py(px(6.0))
                    .mx(px(-8.0))
                    .rounded(px(8.0))
                    .when(on, |d| d.bg(hsla(c.hover)))
                    .child(part),
            );
        }
        match sel {
            Sel::Group(key) => card.child(self.ed_group_stages(t, g, key, cx)),
            Sel::Stage(key) => card.child(self.ed_stage_edges(t, ed, key, blockers, cx)),
            Sel::Edge(_) => card,
        }
    }

    /// The field number `i` of the inspector.
    pub(crate) fn wf_field_at(&self, i: usize) -> Option<Field> {
        let ed = self.workflows.ed.as_ref()?;
        fields::fields(ed.graph(), ed.sel.as_ref()?).get(i).copied()
    }

    /// The agent a role picks, and the model it uses on the profile on show.
    fn ed_agent(&self, t: &Arc<Theme>, ed: &Editor, role: &str) -> Div {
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
            .items_center()
            .gap(px(7.0))
            .text_size(px(11.5))
            .text_color(hsla(if agent.is_some() { c.fg3 } else { c.orange }))
            .child(Icon::new(path::ROBOT, c.fg3).size(12.0))
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
    }

    /// A group's stages in the order it runs them, and Ungroup.
    fn ed_group_stages(&self, t: &Arc<Theme>, g: &Graph, key: &str, cx: &mut Context<Self>) -> Div {
        let c = &t.c;
        let members = g.group(key).map(|x| x.stages.clone()).unwrap_or_default();
        let rows = members.into_iter().enumerate().map(|(i, stage)| {
            let name = g.stage(&stage).map(|s| s.name.clone()).unwrap_or_default();
            div()
                .id(("wf-member", i))
                .h(px(32.0))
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
                .child(Icon::new(path::GRIP, c.fg3).size(11.0))
                .child(div().flex_1().min_w_0().truncate().child(name))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(c.fg3))
                        .child((i + 1).to_string()),
                )
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.wf_pick(Sel::Stage(stage.clone()), cx);
                }))
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(caption(t, "Stages", "select one, Alt+← → reorders"))
            .children(rows)
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(hsla(c.fg3))
                    .whitespace_normal()
                    .child("One session for the whole group. Nothing is handed off inside it; each stage gets a short next-step note."),
            )
            .child(
                div().flex().flex_row().child(
                    Button::new(t, "wf-ungroup-here", "Ungroup")
                        .kind(ButtonKind::Secondary)
                        .icon(path::CLOSE)
                        .shortcut(self.wf_key("workflow.ungroup"))
                        .height(Some(28.0))
                        .on_click(cx.listener(|app, _, _, cx| app.wf_ungroup(cx))),
                ),
            )
    }

    /// The edges into and out of a stage (or its group): a click selects one.
    fn ed_stage_edges(
        &self,
        t: &Arc<Theme>,
        ed: &Editor,
        key: &str,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let g = ed.graph();
        let node = g.node_of(key);
        let rows = g
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                [e.from.as_str(), e.to.as_str()]
                    .iter()
                    .any(|end| *end == key || *end == node)
            })
            .map(|(i, e)| {
                let out = e.from == key || e.from == node;
                let other = if out { &e.to } else { &e.from };
                let name = match other.as_str() {
                    START => "the start".to_owned(),
                    END => "the end".to_owned(),
                    other => g
                        .stage(other)
                        .map_or_else(|| g.node_name(other), |s| s.name.clone()),
                };
                let wrong = blockers
                    .iter()
                    .find(|b| b.profile == ed.profile && b.at == Some(Sel::Edge(i)));
                div()
                    .id(("wf-stage-edge", i))
                    .min_h(px(32.0))
                    .px(px(10.0))
                    .py(px(5.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(hsla(if wrong.is_some() { c.red } else { c.line }))
                    .cursor_pointer()
                    .hover(|s| s.bg(hsla(c.hover)))
                    .text_size(px(12.5))
                    .text_color(hsla(c.fg))
                    .child(Icon::new(edge_glyph(e), c.fg3).size(12.0))
                    .child(div().flex_1().min_w_0().truncate().child(if out {
                        format!("To {name}")
                    } else {
                        format!("From {name}")
                    }))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(hsla(if wrong.is_some() { c.red } else { c.fg3 }))
                            .child(if wrong.is_some() {
                                "needs fixing".to_owned()
                            } else {
                                fields::edge_note(g, i)
                            }),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| app.wf_pick(Sel::Edge(i), cx)))
            });
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(caption(t, "Edges", "in and out"))
            .children(rows)
    }
}
