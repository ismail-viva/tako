//! How the workflow editor is drawn: the header with what isn't saved and the buttons, one card
//! for each profile with its graph, and the key to the arrows. What is selected is drawn by
//! [`super::panel`].

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, BoxShadow, Context, Div, FontWeight, InteractiveElement as _,
    IntoElement as _, PathBuilder, Pixels, Rgba, Stateful, StatefulInteractiveElement as _,
    Styled as _, anchored, canvas, deferred, div, point, px,
};
use tako_core::workflow::{Condition, END, Edge, EdgeKind, Graph, Profile, StageType};
use tako_proto::setup::WorkflowView;

use super::fields::{self, Kind};
use super::keys::{LANE_PAD, PROFILES};
use super::layout::{self, Look, Plan, Spot, Wire};
use super::model::{Blocker, Editor, Sel};
use crate::app::TakoApp;
use crate::components::badge::{Kbd, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::icon::{Glyph, Icon, path};
use crate::components::{hsla, pop_shadow, wash};
use crate::flow::layout::{Rect, Seg};
use crate::selection::SelectText as _;
use crate::theme::{Theme, ink_on};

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

/// The colour of who does a stage: its role's, or yours for an approval.
pub(crate) fn who_color(t: &Theme, role: Option<&str>) -> Rgba {
    role.map_or(t.c.accent_fg, |r| role_color(t, r))
}

/// A profile's name.
pub(crate) fn profile_title(p: Profile) -> &'static str {
    match p {
        Profile::Economy => "Economy",
        Profile::Balanced => "Balanced",
        Profile::Performance => "Performance",
    }
}

/// What a profile is for.
fn purpose(p: Profile) -> &'static str {
    match p {
        Profile::Economy => "Small or cheap work",
        Profile::Balanced => "Most work",
        Profile::Performance => "Hard or risky work",
    }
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

/// The ring around what is selected.
pub(crate) fn ring(t: &Theme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(t.c.accent_ring),
        offset: point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(2.0),
        inset: false,
    }]
}

/// A colour washed over the cards' own, with nothing shining through: the ring of what is
/// selected is drawn under its box.
fn tint(t: &Theme, col: Rgba) -> gpui::Hsla {
    let (base, a) = (t.c.raised, 0.14);
    let mix = |x: f32, y: f32| x + (y - x) * a;
    hsla(Rgba {
        r: mix(base.r, col.r),
        g: mix(base.g, col.g),
        b: mix(base.b, col.b),
        a: 1.0,
    })
}

/// A small round pill with a text in it.
pub(crate) fn pill(col: Rgba, glyph: Option<Glyph>, text: String) -> Div {
    div()
        .h(px(20.0))
        .px(px(8.0))
        .flex()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .rounded_full()
        .bg(wash(col, 0.15))
        .text_size(px(11.5))
        .text_color(hsla(col))
        .children(glyph.map(|g| Icon::new(g, col).size(11.0)))
        .child(text)
}

/// A dot in a colour.
pub(crate) fn dot(col: Rgba, size: f32) -> Div {
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .bg(hsla(col))
}

/// Paints one edge with its arrow, or its two.
fn paint_wire(w: &Wire, color: gpui::Hsla, at: gpui::Point<Pixels>, window: &mut gpui::Window) {
    let p = |(x, y): (f32, f32)| point(at.x + px(x), at.y + px(y));
    let mut line = PathBuilder::stroke(px(1.5));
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
        tip.move_to(p((x - dx * 4.5 - dy * 3.5, y - dy * 4.5 - dx * 3.5)));
        tip.line_to(p((x, y)));
        tip.line_to(p((x - dx * 4.5 + dy * 3.5, y - dy * 4.5 + dx * 3.5)));
        if let Ok(path) = tip.build() {
            window.paint_path(path, color);
        }
    };
    if let Some(head) = w.head {
        arrow(w.end(), head);
    }
    if let Some(tail) = w.tail {
        arrow(w.start, tail);
    }
}

/// A box of the graph.
fn place(r: &Rect) -> Div {
    div()
        .absolute()
        .left(px(r.x))
        .top(px(r.y))
        .w(px(r.w))
        .h(px(r.h))
}

/// A row of an open list: a colour, what it is, and a word on it.
pub(crate) type Row = (Option<Rgba>, String, String);

impl TakoApp {
    /// The keys an editor command is on, as the app shows them; empty when it has none.
    pub(crate) fn wf_key(&self, command: &str) -> String {
        self.keymap
            .hint(&format!("{command}@workflow"))
            .unwrap_or_default()
    }

    /// The open workflow: its name and buttons, which stay, over its graphs and details, which
    /// scroll.
    pub(crate) fn editor_view(
        &self,
        t: &Arc<Theme>,
        open: &WorkflowView,
        ed: &Editor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let lists = self.wf_lists();
        let blockers = ed.blockers(&lists.roles, &lists.kinds);
        let plans = self.wf_plans(ed, cx);
        let compact = plans.iter().any(|p| p.compact);
        let mut cards = Vec::new();
        for (n, (profile, plan)) in PROFILES.into_iter().zip(&plans).enumerate() {
            cards.push(self.wf_lane(t, n, profile, ed, plan, &blockers, cx));
        }
        let details = self.wf_details(t, ed, &lists, &blockers, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(self.wf_header(t, open, ed, &blockers, cx))
            .child(
                div()
                    .id("wf-page")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(self.workflows.canvas.handle())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(7.0))
                            // Room for the ring of a selected card's edge, and under the end.
                            .px(px(1.0))
                            .pb(px(22.0))
                            .children(cards)
                            .child(self.wf_legend(t, ed, compact))
                            .child(details),
                    ),
            )
            .into_any_element()
    }

    /// The workflow's name, what isn't saved or published, its buttons, and a line on what that
    /// means.
    fn wf_header(
        &self,
        t: &Arc<Theme>,
        open: &WorkflowView,
        ed: &Editor,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let dirty = ed.dirty();
        let state = |col: Rgba, glyph: Option<Glyph>, text: String| {
            div()
                .flex()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .text_size(px(12.0))
                .text_color(hsla(col))
                .child(match glyph {
                    Some(g) => Icon::new(g, col).size(12.0).into_any_element(),
                    None => dot(col, 6.0).into_any_element(),
                })
                .child(text)
        };
        let mut states = Vec::new();
        if !ed.read_only {
            if !blockers.is_empty() {
                let n = blockers.len();
                states.push(state(
                    c.red,
                    Some(path::ALERT),
                    if n == 1 {
                        "1 thing to fix".to_owned()
                    } else {
                        format!("{n} things to fix")
                    },
                ));
            }
            if dirty {
                states.push(state(c.orange, None, "Not saved".to_owned()));
            } else if ed.saving() {
                states.push(state(c.fg3, None, "Saving…".to_owned()));
            } else if blockers.is_empty() {
                let text = match (open.is_draft, open.current_version) {
                    (true, _) | (false, None) => "Saved, not published".to_owned(),
                    (false, Some(v)) => format!("Published, version {v}"),
                };
                states.push(state(c.green, Some(path::CHECK), text));
            }
        }
        // In a narrow window the line over this one has the name.
        let wide = self.wf_room().1;
        let title = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(9.0))
            .gap_y(px(2.0))
            .when(wide, |d| {
                d.child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(c.fg))
                        .child(open.name.clone()),
                )
            })
            .when(ed.read_only, |d| {
                d.child(pill(c.fg2, Some(path::LOCK), "Built-in".into()))
            })
            .children(states)
            .when(open.running > 0 && ed.read_only, |d| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(c.fg3))
                        .child(format!("{} running", open.running)),
                )
            });
        let button = |id: &'static str, label: &'static str, glyph: Glyph, command: &str| {
            Button::new(t, id, label)
                .kind(ButtonKind::Secondary)
                .icon(glyph)
                .shortcut(self.wf_key(command))
                .height(Some(28.0))
        };
        let dry = button("wf-dry", "Dry run", path::PLAY, "workflow.dry_run")
            .on_click(cx.listener(|app, _, _, cx| app.wf_dry_run(cx)));
        let mut buttons = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .flex_none()
            .max_w_full()
            .items_center()
            .gap(px(6.0));
        if ed.read_only {
            buttons = buttons.child(dry).child(
                button(
                    "wf-use",
                    "Make a copy to edit",
                    path::LAYERS,
                    "workflow.duplicate:global",
                )
                .kind(ButtonKind::Primary)
                .on_click(cx.listener(|app, _, _, cx| app.wf_use_template(false, cx))),
            );
        } else {
            let news = dirty || open.is_draft;
            let ready = news && blockers.is_empty() && !ed.saving();
            buttons = buttons
                .child(
                    button("wf-undo", "Undo", path::UNDO, "workflow.undo")
                        .icon_only()
                        .when(!wide, |b| b.shortcut(""))
                        .disabled(!ed.can_undo())
                        .on_click(cx.listener(|app, _, _, cx| app.wf_travel(false, cx))),
                )
                .child(
                    button("wf-redo", "Redo", path::REDO, "workflow.redo")
                        .icon_only()
                        .when(!wide, |b| b.shortcut(""))
                        .disabled(!ed.can_redo())
                        .on_click(cx.listener(|app, _, _, cx| app.wf_travel(true, cx))),
                )
                .child(dry)
                .child(
                    button("wf-save", "Save", path::SAVE, "workflow.save")
                        .when(dirty, |b| b.kind(ButtonKind::Primary))
                        .disabled(!dirty)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.wf_commit(cx);
                            app.wf_save(cx);
                        })),
                )
                .child(
                    button("wf-publish", "Publish", path::ROCKET, "workflow.publish")
                        .when(ready && !dirty, |b| b.kind(ButtonKind::Primary))
                        .disabled(!ready)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.wf_commit(cx);
                            app.wf_publish(cx);
                        })),
                );
        }
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.0))
                    .gap_y(px(6.0))
                    .child(div().flex_1().min_w(px(170.0)).child(title))
                    .child(buttons),
            )
            .children(self.wf_status(t, open, ed, blockers, cx))
    }

    /// The line under the name: what you are in the middle of, what stops publishing, or who
    /// uses what is on show.
    fn wf_status(
        &self,
        t: &Arc<Theme>,
        open: &WorkflowView,
        ed: &Editor,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let c = &t.c;
        let w = &self.workflows;
        let line = |col: Rgba, text: String| {
            div()
                .text_size(px(12.0))
                .text_color(hsla(col))
                .whitespace_normal()
                .child(text)
        };
        if let Some(from) = &w.edge_from {
            return Some(
                line(
                    c.accent_fg,
                    format!(
                        "Hand-off from {}: go to where it ends and press Enter, or click it. Esc \
                         cancels.",
                        fields::end_name(ed.graph(), from)
                    ),
                )
                .into_any_element(),
            );
        }
        if !w.marked.is_empty() {
            let n = w.marked.len();
            return Some(
                line(
                    c.accent_fg,
                    format!(
                        "{n} {} marked: {} makes them one group, done by one agent in one \
                         session. Esc takes the marks off.",
                        if n == 1 { "stage" } else { "stages" },
                        self.wf_key("workflow.group"),
                    ),
                )
                .into_any_element(),
            );
        }
        if ed.read_only {
            return None;
        }
        if !blockers.is_empty() {
            let at = w.blocker.saturating_sub(1).min(blockers.len() - 1);
            let b = &blockers[at];
            return Some(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(line(
                        c.fg2,
                        format!(
                            "{}: {} You can save now, and publish once it is fixed.",
                            profile_title(b.profile),
                            b.text
                        ),
                    ))
                    .child(
                        div()
                            .id("wf-blockers")
                            .role(gpui::Role::Button)
                            .aria_label("Go to what has to be fixed")
                            .cursor_pointer()
                            .text_size(px(12.0))
                            .text_color(hsla(c.accent_fg))
                            .child("Go to it")
                            .on_click(cx.listener(|app, _, _, cx| app.wf_jump(cx))),
                    )
                    .into_any_element(),
            );
        }
        let now = match open.current_version {
            Some(v) if self.wf_in_use(&open.id) => format!("New tasks use version {v}."),
            Some(v) => format!("Tasks you pick it for use version {v}."),
            None => "No task can use it until you publish it.".to_owned(),
        };
        let then = if ed.dirty() {
            " Save keeps your changes here, and Publish gives them to new tasks.".to_owned()
        } else if open.is_draft && open.current_version.is_some() {
            " Your changes are kept, and Publish gives them to new tasks.".to_owned()
        } else if open.running > 0 {
            format!(
                " {} running now, each on the version it started with.",
                open.running
            )
        } else {
            String::new()
        };
        Some(line(c.fg3, format!("{now}{then}")).into_any_element())
    }

    /// One profile's card: its name, what it is for, where failed work goes or the tools, and
    /// its graph.
    #[allow(clippy::too_many_arguments)] // What the page has worked out once for all three.
    fn wf_lane(
        &self,
        t: &Arc<Theme>,
        n: usize,
        profile: Profile,
        ed: &Editor,
        plan: &Plan,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let on = ed.profile == profile;
        let same = profile != Profile::Balanced && ed.same_as_balanced(profile);
        let mut head = div()
            .min_h(px(26.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .gap_y(px(4.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                    .child(profile_title(profile)),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child(purpose(profile)),
            )
            .when(profile == Profile::Balanced, |d| {
                d.child(pill(c.fg2, None, "Default".into()))
            })
            .child(div().flex_1());
        let tool = |id: &'static str, label: &'static str, glyph: Glyph, command: &str| {
            Button::new(t, id, label)
                .kind(ButtonKind::Secondary)
                .icon(glyph)
                .shortcut(self.wf_key(command))
        };
        if same {
            head = head.child(
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(c.fg3))
                    .child("Same as Balanced"),
            );
            if !ed.read_only {
                head = head.child(
                    Button::new(t, ("wf-own", n), "Give it its own")
                        .kind(ButtonKind::Secondary)
                        .shortcut(self.wf_key("workflow.same_as_balanced"))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.wf_show(profile, cx);
                            app.wf_same(false, cx);
                            app.wf_enter(cx);
                        })),
                );
            }
        } else if on && ed.editable() {
            let grouped = match &ed.sel {
                Some(Sel::Group(_)) => true,
                Some(Sel::Stage(k)) => ed.graph().group_of(k).is_some(),
                _ => false,
            } && self.workflows.marked.is_empty();
            // Together, so in a narrow window they take a line of their own.
            let tools = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(
                    div()
                        .relative()
                        .child(
                            tool("wf-add-stage", "Stage", path::PLUS, "workflow.add_stage")
                                .on_click(cx.listener(|app, _, _, cx| app.wf_add_menu(cx))),
                        )
                        .children(self.wf_add_list(t, cx)),
                )
                .child(
                    tool("wf-add-edge", "Hand-off", path::PLUS, "workflow.add_edge").on_click(
                        cx.listener(|app, _, _, cx| {
                            app.workflows.editing = true;
                            app.wf_begin_edge(cx);
                        }),
                    ),
                )
                .child(if grouped {
                    tool("wf-ungroup", "Ungroup", path::LAYERS, "workflow.ungroup")
                        .on_click(cx.listener(|app, _, _, cx| app.wf_ungroup(cx)))
                } else {
                    tool("wf-group", "Group", path::LAYERS, "workflow.group")
                        .on_click(cx.listener(|app, _, _, cx| app.wf_group(cx)))
                })
                .when(profile != Profile::Balanced, |d| {
                    d.child(
                        tool(
                            "wf-same",
                            "Use Balanced",
                            path::EQUAL,
                            "workflow.same_as_balanced",
                        )
                        .on_click(cx.listener(|app, _, _, cx| app.wf_ask_same(true, cx))),
                    )
                });
            head = head.child(tools);
        } else {
            head = head.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .text_size(px(12.0))
                    .text_color(hsla(c.orange))
                    .child(Icon::new(path::REFRESH, c.orange).size(11.0))
                    .child(fields::if_fails(ed.doc.graph_for(profile))),
            );
        }
        let drawing = self.wf_graph(t, n, profile, ed, plan, blockers, cx);
        div()
            .id(("wf-lane", n))
            .role(gpui::Role::Group)
            .aria_label(format!("{} graph", profile_title(profile)))
            .aria_selected(on)
            .flex()
            .flex_col()
            .px(px(LANE_PAD - 4.0))
            .pt(px(5.0))
            .pb(px(4.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(if on {
                wash(c.accent, 0.6)
            } else {
                hsla(c.line)
            })
            .bg(hsla(c.raised))
            .child(head.px(px(4.0)))
            .child(
                div()
                    .id(("wf-scroll", n))
                    .overflow_x_scroll()
                    .when(on, |d| d.track_scroll(self.workflows.lane.handle()))
                    .child(drawing.when(same, |d| d.opacity(0.45))),
            )
            .into_any_element()
    }

    /// One graph.
    #[allow(clippy::too_many_arguments)] // As its card.
    #[allow(clippy::too_many_lines)] // One drawing: frames, lines, stages and what is on them.
    fn wf_graph(
        &self,
        t: &Arc<Theme>,
        n: usize,
        profile: Profile,
        ed: &Editor,
        plan: &Plan,
        blockers: &[Blocker],
        cx: &mut Context<Self>,
    ) -> Div {
        let c = &t.c;
        let g = ed.doc.graph_for(profile);
        let w = &self.workflows;
        let active = ed.profile == profile;
        let follow = active && w.editing && !w.inspecting && w.dry.is_none();
        let bad = |sel: &Sel| {
            blockers
                .iter()
                .any(|b| b.profile == profile && b.at.as_ref() == Some(sel))
        };
        let is = |sel: &Sel| active && ed.sel.as_ref() == Some(sel);
        // An element's number, the same in no other graph.
        let id = |i: usize| n * 1000 + i;
        let mark = |on: bool| {
            let show = on && follow;
            (w.canvas.mark(show), w.lane.mark(show))
        };

        let mut drawing = div()
            .relative()
            .flex_none()
            .w(px(plan.size.0))
            .h(px(plan.size.1));
        for (i, (key, r)) in plan.groups.iter().enumerate() {
            let sel = Sel::Group(key.clone());
            let on = is(&sel);
            let from = active && w.edge_from.as_deref() == Some(key.as_str());
            let role = g.group(key).map(|x| x.role.clone()).unwrap_or_default();
            let col = role_color(t, &role);
            let (down, along) = mark(on);
            let label = format!(
                "Group {}, role {role}, one agent and one session",
                g.node_name(key)
            );
            drawing = drawing.child(
                place(r)
                    .id(("wf-group-frame", id(i)))
                    .role(gpui::Role::Group)
                    .aria_label(label)
                    .aria_selected(on)
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(if bad(&sel) {
                        hsla(c.red)
                    } else if on || from {
                        hsla(c.accent)
                    } else {
                        wash(col, 0.42)
                    })
                    .when(on, |d| d.shadow(ring(t)))
                    .bg(tint(t, col))
                    .cursor_pointer()
                    .children(down)
                    .children(along)
                    .child(
                        div()
                            .h(px(17.0))
                            .px(px(9.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(5.0))
                            .child(dot(col, 5.0))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(layout::ROLE))
                                    .text_color(hsla(c.fg2))
                                    .child(layout::group_heading(&role, plan.compact)),
                            ),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.wf_pick(profile, sel.clone(), cx);
                    })),
            );
        }

        let lines: Vec<(Wire, gpui::Hsla)> = plan
            .wires
            .iter()
            .zip(&g.edges)
            .enumerate()
            .filter(|(_, (wire, _))| !matches!(wire.look, Look::Hidden | Look::Inner))
            .map(|(i, (wire, e))| {
                let sel = Sel::Edge(i);
                let col = if bad(&sel) {
                    c.red
                } else if is(&sel) {
                    c.accent
                } else {
                    match wire.look {
                        Look::Back => c.orange,
                        _ if e.kind == EdgeKind::Collaborate => c.accent_fg,
                        _ => c.fg3,
                    }
                };
                (wire.clone(), hsla(col))
            })
            .collect();
        drawing = drawing.child(
            canvas(
                |_, _, _| {},
                move |b: Bounds<Pixels>, (), window, _| {
                    for (wire, col) in &lines {
                        paint_wire(wire, *col, b.origin, window);
                    }
                },
            )
            .absolute()
            .size_full(),
        );

        for (i, (wire, e)) in plan.wires.iter().zip(&g.edges).enumerate() {
            if wire.look == Look::Hidden {
                continue;
            }
            let sel = Sel::Edge(i);
            let on = is(&sel);
            let (down, along) = mark(on);
            let col = if bad(&sel) {
                c.red
            } else if on {
                c.accent
            } else {
                c.fg3
            };
            let plus = on && wire.look == Look::Next && ed.editable();
            drawing = drawing.child(
                place(&wire.hit)
                    .id(("wf-edge", id(i)))
                    .role(gpui::Role::Button)
                    .aria_label(edge_label(g, e))
                    .aria_selected(on)
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .when(!plus, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .when(on && !plus, |d| d.bg(wash(c.accent, 0.2)))
                    .children(down)
                    .children(along)
                    .when(wire.look == Look::Inner, |d| {
                        d.child(Icon::new(path::FORWARD, col).size(12.0))
                    })
                    .when(plus, |d| {
                        d.child(
                            div()
                                .id(("wf-plus", id(i)))
                                .role(gpui::Role::Button)
                                .aria_label("Add a stage here")
                                .size(px(17.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .bg(hsla(c.accent))
                                .child(Icon::new(path::PLUS, ink_on(c.accent)).size(12.0))
                                .on_click(cx.listener(|app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.wf_add_menu(cx);
                                })),
                        )
                    })
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.wf_pick(profile, sel.clone(), cx);
                    })),
            );
        }

        for (i, spot) in plan.stages.iter().enumerate() {
            drawing = drawing.child(self.wf_stage(t, id(i), profile, ed, plan, spot, &bad, cx));
        }

        // What stands on the lines: how often, a result, or the end.
        let on_line = |edge: usize, r: &Rect, text: String, col: Rgba, k: usize| {
            let sel = Sel::Edge(edge);
            let on = is(&sel);
            let col = if bad(&sel) {
                c.red
            } else if on {
                c.accent_fg
            } else {
                col
            };
            place(r)
                .id(("wf-note", id(k)))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .border_1()
                .border_color(wash(col, 0.8))
                .bg(hsla(c.raised))
                .text_size(px(layout::ROLE))
                .text_color(hsla(col))
                .cursor_pointer()
                .child(text)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.wf_pick(profile, sel.clone(), cx);
                }))
        };
        let color = |edge: usize| match plan.wires[edge].look {
            Look::Back => c.orange,
            _ => c.fg2,
        };
        for (k, note) in plan.notes.iter().enumerate() {
            let col = color(note.edge);
            drawing = drawing.child(on_line(note.edge, &note.rect, note.text.clone(), col, k));
        }
        for (k, (edge, r)) in plan.ends.iter().enumerate() {
            drawing = drawing.child(on_line(*edge, r, "End".into(), color(*edge), 500 + k));
        }
        drawing
    }

    /// One stage's box.
    #[allow(clippy::too_many_arguments)] // As its graph.
    fn wf_stage(
        &self,
        t: &Arc<Theme>,
        id: usize,
        profile: Profile,
        ed: &Editor,
        plan: &Plan,
        spot: &Spot,
        bad: &dyn Fn(&Sel) -> bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let c = &t.c;
        let g = ed.doc.graph_for(profile);
        let w = &self.workflows;
        let active = ed.profile == profile;
        let key = &spot.key;
        let sel = Sel::Stage(key.clone());
        let on = active && ed.sel.as_ref() == Some(&sel);
        let follow = on && w.editing && !w.inspecting && w.dry.is_none();
        let stage = g.stage(key);
        let member = g.group_of(key).is_some();
        let from = active && !member && w.edge_from.as_deref() == Some(key.as_str());
        let marked = active && w.marked.contains(key);
        let optional = stage.is_some_and(|s| s.optional) || spot.side;
        let col = who_color(t, stage.and_then(|s| s.role.as_deref()));
        let name = |line: &String| {
            div()
                .text_size(px(if spot.side {
                    11.0
                } else if plan.compact {
                    layout::NAME.1
                } else {
                    layout::NAME.0
                }))
                .line_height(px(14.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(hsla(c.fg))
                .whitespace_nowrap()
                .child(line.clone())
        };
        let named = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .when(spot.side, |d| d.child(dot(col, 5.0)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .children(spot.lines.iter().map(name)),
            )
            .when(stage.is_some_and(|s| s.open), |d| {
                d.child(Icon::new(path::MESSAGE, c.fg2).size(11.0))
            });
        place(&spot.rect)
            .id(("wf-stage-box", id))
            .role(gpui::Role::Button)
            .aria_label(stage_label(g, key))
            .aria_selected(on || marked)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(1.0))
            .rounded(px(if member || spot.side { 7.0 } else { 8.0 }))
            .border_1()
            .when(optional || marked, |d| d.border_dashed())
            .border_color(if bad(&sel) {
                hsla(c.red)
            } else if on || marked || from {
                hsla(c.accent)
            } else if member {
                hsla(c.line2)
            } else {
                wash(col, 0.42)
            })
            .when(on, |d| d.shadow(ring(t)))
            .bg(if member {
                hsla(Rgba { a: 1.0, ..c.raised })
            } else {
                tint(t, col)
            })
            .cursor_pointer()
            .children(w.canvas.mark(follow))
            .children(w.lane.mark(follow))
            .child(named)
            .when(!member && !spot.side && !plan.compact, |d| {
                let who = layout::who(g, key, stage.is_some_and(|s| s.optional));
                d.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(dot(col, 5.0))
                        .child(
                            div()
                                .text_size(px(layout::ROLE))
                                .line_height(px(13.0))
                                .text_color(hsla(c.fg2))
                                .whitespace_nowrap()
                                .child(who),
                        ),
                )
            })
            .when(marked, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-6.0))
                        .left(px(-6.0))
                        .size(px(14.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(hsla(c.accent))
                        .child(Icon::new(path::CHECK, ink_on(c.accent)).size(9.0)),
                )
            })
            .on_click(cx.listener(move |app, _, _, cx| {
                app.wf_pick(profile, sel.clone(), cx);
            }))
    }

    /// What the arrows and boxes mean; the roles' colours too where their names aren't drawn.
    fn wf_legend(&self, t: &Arc<Theme>, ed: &Editor, compact: bool) -> Div {
        let c = &t.c;
        let item = |lead: AnyElement, text: String| {
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(lead)
                .child(text)
        };
        let sign = |g: Glyph, col: Rgba| Icon::new(g, col).size(13.0).into_any_element();
        let mut roles: Vec<Option<String>> = Vec::new();
        if compact {
            for g in PROFILES.map(|p| ed.doc.graph_for(p)) {
                for node in g.nodes() {
                    let role = g.role_of(node).map(str::to_owned);
                    if !roles.contains(&role) {
                        roles.push(role);
                    }
                }
            }
        }
        let skip = div()
            .w(px(14.0))
            .h(px(10.0))
            .rounded(px(3.0))
            .border_1()
            .border_dashed()
            .border_color(hsla(c.fg3))
            .into_any_element();
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(14.0))
            .gap_y(px(4.0))
            .px(px(LANE_PAD))
            .py(px(2.0))
            .text_size(px(11.5))
            .text_color(hsla(c.fg3))
            .children(roles.into_iter().map(|role| {
                let col = who_color(t, role.as_deref());
                let name = role.map_or_else(|| "You".to_owned(), |r| status_label(&r));
                item(dot(col, 6.0).into_any_element(), name)
            }))
            .child(item(sign(path::ARROW_RIGHT, c.fg3), "hands over".into()))
            .child(item(
                sign(path::COLLABORATE, c.accent_fg),
                "hands over, and both can ask each other".into(),
            ))
            .child(item(
                sign(path::MESSAGE, c.fg3),
                "can ask anyone on the task".into(),
            ))
            .child(item(skip, "only when needed".into()))
    }

    /// The list of stages to add, while it is open.
    fn wf_add_list(&self, t: &Arc<Theme>, cx: &mut Context<Self>) -> Option<Div> {
        let at = self.workflows.adding?;
        let rows = self
            .wf_new_kinds()
            .iter()
            .map(|k: &Kind| {
                let who = k.who();
                let name = who.map_or_else(|| "You".to_owned(), status_label);
                (Some(who_color(t, who)), k.name(), name)
            })
            .collect();
        Some(self.wf_menu(t, rows, at, 30.0, cx, |app, i, cx| {
            if let Some(kind) = app.wf_new_kinds().get(i) {
                app.wf_add_stage(kind, cx);
            }
        }))
    }

    /// An open list under what opened it, `top` below: a click on a row takes it, a click
    /// anywhere else closes the list.
    pub(crate) fn wf_menu(
        &self,
        t: &Arc<Theme>,
        rows: Vec<Row>,
        at: usize,
        top: f32,
        cx: &mut Context<Self>,
        pick: impl Fn(&mut Self, usize, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let c = t.c;
        let options = &self.workflows.options;
        let mut list = div()
            .id("wf-menu")
            .occlude()
            .min_w(px(170.0))
            .max_h(px(300.0))
            .overflow_y_scroll()
            .track_scroll(options.handle())
            .p(px(5.0))
            .rounded(px(t.radii.panel + 1.0))
            .bg(hsla(c.raised2))
            .shadow(pop_shadow(t.is_dark()))
            .text_size(px(t.sizes.ui))
            .flex()
            .flex_col();
        for (i, (col, label, note)) in rows.into_iter().enumerate() {
            let pick = pick.clone();
            let on = i == at;
            list = list.child(
                div()
                    .id(("wf-menu-row", i))
                    .role(gpui::Role::MenuItem)
                    .aria_label(label.clone())
                    .aria_selected(on)
                    .children(options.mark(on))
                    .relative()
                    .h(px(26.0))
                    .flex_none()
                    .px(px(8.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_color(hsla(c.fg))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .children(col.map(|col| dot(col, 7.0)))
                    .child(div().flex_1().whitespace_nowrap().child(label))
                    .child(
                        div()
                            .pl(px(12.0))
                            .text_size(px(11.0))
                            .text_color(hsla(c.fg3))
                            .whitespace_nowrap()
                            .child(note),
                    )
                    .on_click(cx.listener(move |app, _, _, cx| {
                        cx.stop_propagation();
                        pick(app, i, cx);
                    })),
            );
        }
        // Over the whole window, so a click beside the list only closes it.
        let shade = div()
            .id("wf-menu-shade")
            .occlude()
            .w(px(9000.0))
            .h(px(9000.0))
            .on_any_mouse_down(cx.listener(|app, _: &gpui::MouseDownEvent, _, cx| {
                cx.stop_propagation();
                (app.workflows.adding, app.workflows.choosing) = (None, None);
                cx.notify();
            }));
        div()
            .absolute()
            .top(px(top))
            .left_0()
            .child(
                deferred(anchored().position(point(px(0.0), px(0.0))).child(shade))
                    .with_priority(1),
            )
            .child(deferred(anchored().snap_to_window().child(list)).with_priority(2))
    }

    /// Whether the stage `s` has its text from Tako's own type or from one of yours: what that
    /// type tells its agent.
    pub(crate) fn wf_guidance(&self, s: &tako_core::workflow::Stage) -> Option<String> {
        let code = s
            .kind
            .as_deref()
            .filter(|_| s.stage_type == StageType::Custom)?;
        let rows = &self.store.setup.as_ref()?.stage_types;
        let row = rows.iter().find(|r| r["code"].as_str() == Some(code))?;
        row["guidance"].as_str().map(str::to_owned)
    }
}

/// A key and what it does, for a line of hints.
pub(crate) fn hint(t: &Arc<Theme>, key: &str, what: &'static str) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.0))
        .text_color(hsla(t.c.fg3))
        .child(Kbd::new(t, key.to_owned()))
        .child(what)
}
