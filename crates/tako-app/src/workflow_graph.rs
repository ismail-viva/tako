//! The workflow builder's graph mode (step 11.6), toggled with Cmd+Shift+G (Ctrl+Shift+G
//! elsewhere): one node per stage or parallel group, left to right in run order, with the
//! node's own branches and loops listed under it as edges.
//!
//! Keys: ← → move between nodes, ↓ ↑ move into and through the focused node's edges, Enter
//! edits the focused stage in list mode. g joins the node with the next one in a parallel
//! group, G splits a group, e adds an edge (on fail by default), and on an edge ← → pick its
//! target, c its condition (pass, fail, a named result) and − + a loop's limit. h adds an
//! approval gate after the node; x deletes the focused edge or stage (asks first).
//!
//! The graph is the same `WorkflowGraph` list mode edits, so switching modes never changes it.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, Keystroke,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use tako_core::workflow::{
    Condition, END, ExecutionMode, MAX_LOOP_ATTEMPTS, ParallelGroup, Stage, StageType, Transition,
    WorkflowGraph,
};

use crate::app::TakoApp;
use crate::components::badge::status_label;
use crate::components::icon::{Icon, path};
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::keys::{FIRST, LAST, list_step};
use crate::selection::SelectText as _;
use crate::theme::Theme;
use crate::workflows::Mode;

/// A node as the canvas draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Node {
    /// The stage or group key.
    pub(crate) key: String,
    /// The stage's or group's name.
    pub(crate) name: String,
    /// Member stage names (a group), or the stage's type.
    pub(crate) lines: Vec<String>,
    /// A parallel group.
    pub(crate) group: bool,
    /// A Human Approval stage.
    pub(crate) gate: bool,
    /// Indexes into `transitions` of the edges that leave it.
    pub(crate) edges: Vec<usize>,
}

/// The canvas's nodes, in run order.
pub(crate) fn nodes(g: &WorkflowGraph) -> Vec<Node> {
    g.nodes()
        .into_iter()
        .map(|key| {
            let group = g.parallel.iter().find(|p| p.key == key);
            let stage = g.stages.iter().find(|s| s.key == key);
            let name = group.map_or_else(
                || stage.map_or_else(|| key.clone(), |s| s.name.clone()),
                |p| p.name.clone(),
            );
            let lines = match group {
                Some(p) => p
                    .stages
                    .iter()
                    .map(|k| {
                        g.stages
                            .iter()
                            .find(|s| &s.key == k)
                            .map_or_else(|| k.clone(), |s| s.name.clone())
                    })
                    .collect(),
                None => stage
                    .map(|s| vec![status_label(s.stage_type.as_str())])
                    .unwrap_or_default(),
            };
            let edges = g
                .transitions
                .iter()
                .enumerate()
                .filter(|(_, t)| t.from == key)
                .map(|(i, _)| i)
                .collect();
            Node {
                gate: stage.is_some_and(|s| s.stage_type == StageType::HumanApproval),
                group: group.is_some(),
                key,
                name,
                lines,
                edges,
            }
        })
        .collect()
}

/// How an edge reads: `on fail → Fix · loop, up to 3`.
pub(crate) fn edge_text(g: &WorkflowGraph, t: &Transition) -> String {
    let order = g.nodes();
    let to = if t.to == END {
        "the end".to_owned()
    } else {
        nodes(g)
            .into_iter()
            .find(|n| n.key == t.to)
            .map_or_else(|| t.to.clone(), |n| n.name)
    };
    let on = match &t.on {
        Condition::Pass => "on pass".to_owned(),
        Condition::Fail => "on fail".to_owned(),
        Condition::Result(r) => format!("on result {r}"),
    };
    let back = matches!(
        (order.iter().position(|n| *n == t.from), order.iter().position(|n| *n == t.to)),
        (Some(f), Some(to)) if to <= f
    );
    match (back, t.max_attempts) {
        (true, Some(m)) => format!("{on} → {to} · loop, up to {m}"),
        (true, None) => format!("{on} → {to} · loop with no limit"),
        _ => format!("{on} → {to}"),
    }
}

fn fresh(g: &WorkflowGraph, base: &str) -> String {
    let used =
        |k: &str| g.stages.iter().any(|s| s.key == k) || g.parallel.iter().any(|p| p.key == k);
    if !used(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|k| !used(k))
        .unwrap_or_default()
}

/// Points every edge that names `from` at `to` instead, dropping ones that would loop on
/// themselves or repeat a condition.
fn retarget(g: &mut WorkflowGraph, from: &str, to: &str) {
    for t in &mut g.transitions {
        if t.from == from {
            to.clone_into(&mut t.from);
        }
        if t.to == from {
            to.clone_into(&mut t.to);
        }
    }
    for h in &mut g.handoffs {
        if h.from == from {
            to.clone_into(&mut h.from);
        }
    }
    let mut kept: Vec<(String, String)> = Vec::new();
    g.handoffs.retain(|h| {
        let k = (h.from.clone(), h.to.clone());
        let new = !kept.contains(&k);
        kept.push(k);
        new
    });
    let mut seen: Vec<(String, Condition)> = Vec::new();
    g.transitions.retain(|t| {
        if t.from == t.to && t.max_attempts.is_none() {
            return false;
        }
        let k = (t.from.clone(), t.on.clone());
        if seen.contains(&k) {
            return false;
        }
        seen.push(k);
        true
    });
}

/// Joins node `at` with the next one in a parallel group.
///
/// # Errors
///
/// When there is no next node.
pub(crate) fn join(g: &mut WorkflowGraph, at: usize) -> Result<String, String> {
    let order = g.nodes();
    let (Some(a), Some(b)) = (order.get(at).cloned(), order.get(at + 1).cloned()) else {
        return Err("there is no next stage to run alongside".into());
    };
    let is_group = |k: &str, g: &WorkflowGraph| g.parallel.iter().any(|p| p.key == k);
    let members = |k: &str, g: &WorkflowGraph| -> Vec<String> {
        g.parallel
            .iter()
            .find(|p| p.key == k)
            .map_or_else(|| vec![k.to_owned()], |p| p.stages.clone())
    };
    let (ma, mb) = (members(&a, g), members(&b, g));
    let key = match (is_group(&a, g), is_group(&b, g)) {
        (true, _) => a.clone(),
        (false, true) => b.clone(),
        (false, false) => fresh(g, "together"),
    };
    let names: Vec<String> = ma
        .iter()
        .chain(&mb)
        .map(|k| {
            g.stages
                .iter()
                .find(|s| &s.key == k)
                .map_or_else(|| k.clone(), |s| s.name.clone())
        })
        .collect();
    g.parallel.retain(|p| p.key != a && p.key != b);
    g.parallel.push(ParallelGroup {
        key: key.clone(),
        name: names.join(" + "),
        stages: ma.iter().chain(&mb).cloned().collect(),
    });
    for old in [&a, &b] {
        if *old != key {
            retarget(g, old, &key);
        }
    }
    Ok(key)
}

/// Splits group node `at` back into its stages, in order: edges into it go to the first
/// member, edges out of it leave from the last.
pub(crate) fn split(g: &mut WorkflowGraph, at: usize) -> bool {
    let order = g.nodes();
    let Some(key) = order.get(at) else {
        return false;
    };
    let Some(i) = g.parallel.iter().position(|p| &p.key == key) else {
        return false;
    };
    let p = g.parallel.remove(i);
    let (first, last) = (
        p.stages.first().cloned().unwrap_or_default(),
        p.stages.last().cloned().unwrap_or_default(),
    );
    for t in &mut g.transitions {
        if t.from == p.key {
            t.from.clone_from(&last);
        }
        if t.to == p.key {
            t.to.clone_from(&first);
        }
    }
    for h in &mut g.handoffs {
        if h.from == p.key {
            h.from.clone_from(&last);
        }
    }
    true
}

/// Adds an edge from node `at`: on fail when it has none, else on a named result, to the next
/// node (or back to the first when it is the last).
pub(crate) fn add_edge(g: &mut WorkflowGraph, at: usize) -> Option<usize> {
    let order = g.nodes();
    let from = order.get(at)?.clone();
    let has = |on: &Condition, g: &WorkflowGraph| {
        g.transitions.iter().any(|t| t.from == from && &t.on == on)
    };
    let on = if has(&Condition::Fail, g) {
        let mut n = 1;
        loop {
            let c = Condition::Result(if n == 1 {
                "needs_fix".into()
            } else {
                format!("needs_fix_{n}")
            });
            if !has(&c, g) {
                break c;
            }
            n += 1;
        }
    } else {
        Condition::Fail
    };
    let (to, back) = match order.get(at + 1) {
        Some(n) => (n.clone(), false),
        None => (
            order.first().cloned().unwrap_or_else(|| END.to_owned()),
            true,
        ),
    };
    g.transitions.push(Transition {
        from,
        to,
        on,
        max_attempts: back.then_some(3),
    });
    Some(g.transitions.len() - 1)
}

/// Moves edge `i`'s target one node along (the end comes after the last node); a loop gets a
/// limit of 3 and a forward edge none.
pub(crate) fn edge_target(g: &mut WorkflowGraph, i: usize, back: bool) {
    let mut order = g.nodes();
    order.push(END.to_owned());
    let Some(t) = g.transitions.get_mut(i) else {
        return;
    };
    let n = order.len();
    let at = order.iter().position(|k| *k == t.to).unwrap_or(0);
    let next = if back { (at + n - 1) % n } else { (at + 1) % n };
    order[next].clone_into(&mut t.to);
    let from = order.iter().position(|k| *k == t.from).unwrap_or(0);
    let is_loop = t.to != END && next <= from;
    t.max_attempts = if is_loop {
        Some(t.max_attempts.unwrap_or(3))
    } else {
        None
    };
}

/// Cycles edge `i`'s condition: pass, fail, a named result.
pub(crate) fn edge_condition(g: &mut WorkflowGraph, i: usize) {
    if let Some(t) = g.transitions.get_mut(i) {
        t.on = match &t.on {
            Condition::Pass => Condition::Fail,
            Condition::Fail => Condition::Result("needs_fix".into()),
            Condition::Result(_) => Condition::Pass,
        };
    }
}

/// Raises or lowers a loop's limit, within 1 and the most tako-core allows.
pub(crate) fn edge_limit(g: &mut WorkflowGraph, i: usize, up: bool) {
    if let Some(t) = g.transitions.get_mut(i)
        && let Some(m) = t.max_attempts
    {
        t.max_attempts = Some(if up {
            (m + 1).min(MAX_LOOP_ATTEMPTS)
        } else {
            m.saturating_sub(1).max(1)
        });
    }
}

/// Adds a Human Approval gate after node `at`; answers its stage index.
pub(crate) fn add_gate(g: &mut WorkflowGraph, at: usize) -> usize {
    let order = g.nodes();
    let after = order.get(at).map_or(g.stages.len(), |k| {
        let members: Vec<String> = g
            .parallel
            .iter()
            .find(|p| &p.key == k)
            .map_or_else(|| vec![k.clone()], |p| p.stages.clone());
        g.stages
            .iter()
            .rposition(|s| members.contains(&s.key))
            .map_or(g.stages.len(), |i| i + 1)
    });
    let mut gate = Stage::new(&fresh(g, "approval"), "Approval", StageType::HumanApproval);
    gate.mode = ExecutionMode::Manual;
    g.stages.insert(after, gate);
    after
}

impl TakoApp {
    /// Flips list and graph mode (Cmd/Ctrl+Shift+G).
    pub(crate) fn wf_toggle_graph(&mut self, cx: &mut Context<Self>) {
        let w = &mut self.workflows;
        w.mode = if w.mode == Mode::Graph {
            Mode::List
        } else {
            Mode::Graph
        };
        w.edge = None;
        w.typing = None;
        // Keep the focus on the same stage across modes.
        if let Some(g) = &w.graph {
            if w.mode == Mode::Graph {
                let key = g.stages.get(w.stage).map(|s| {
                    g.group_of(&s.key)
                        .map_or_else(|| s.key.clone(), |p| p.key.clone())
                });
                w.node = key
                    .and_then(|k| g.nodes().iter().position(|n| *n == k))
                    .unwrap_or(0);
            } else if let Some(k) = g.nodes().get(w.node) {
                let first = g
                    .parallel
                    .iter()
                    .find(|p| &p.key == k)
                    .and_then(|p| p.stages.first().cloned())
                    .unwrap_or_else(|| k.clone());
                w.stage = g.stages.iter().position(|s| s.key == first).unwrap_or(0);
            }
        }
        cx.notify();
    }

    /// A key in graph mode; true when it was used.
    pub(crate) fn graph_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(g) = self.workflows.graph.as_ref() else {
            return false;
        };
        let list = nodes(g);
        let node = self.workflows.node.min(list.len().saturating_sub(1));
        let edges = list.get(node).map(|n| n.edges.clone()).unwrap_or_default();
        let edge = self.workflows.edge.and_then(|e| edges.get(e).copied());
        let k = ks.key.as_str();
        if let Some(by @ (FIRST | LAST)) = list_step(ks) {
            // To the first or last box, off the edges.
            self.workflows.edge = None;
            self.workflows.node = crate::keys::wrap(node, by, list.len());
            self.settings_ui.reveal.follow(by);
            cx.notify();
            return true;
        }
        match (k, ks.modifiers.shift) {
            ("escape", _) if self.workflows.edge.is_some() => self.workflows.edge = None,
            ("escape", _) => {
                self.workflows.editing = false;
                self.workflows.dry = None;
            }
            ("left" | "h", false) if edge.is_none() => {
                self.workflows.node = crate::keys::wrap(node, -1, list.len());
            }
            ("right" | "l", false) if edge.is_none() => {
                self.workflows.node = crate::keys::wrap(node, 1, list.len());
            }
            ("left" | "right" | "h" | "l", false) => {
                let back = matches!(k, "left" | "h");
                if let Some(i) = edge {
                    self.wf_edit(cx, |g, _| edge_target(g, i, back));
                }
            }
            ("down" | "j" | "up" | "k", _) => {
                // The box itself, then its edges.
                let at = self.workflows.edge.map_or(0, |e| e + 1);
                let by = if matches!(k, "down" | "j") { 1 } else { -1 };
                self.workflows.edge = crate::keys::wrap(at, by, edges.len() + 1).checked_sub(1);
            }
            ("c", false) => {
                if let Some(i) = edge {
                    self.wf_edit(cx, |g, _| edge_condition(g, i));
                }
            }
            ("-" | "+" | "=", _) => {
                if let Some(i) = edge {
                    self.wf_edit(cx, |g, _| edge_limit(g, i, k != "-"));
                }
            }
            ("enter", _) => {
                // Edit the node's stage (a group's first member) in list mode.
                self.wf_toggle_graph(cx);
            }
            ("g", true) => {
                let mut ok = true;
                self.wf_edit(cx, |g, _| ok = split(g, node));
                if !ok {
                    self.toast("Only a parallel group can be split".into(), cx);
                }
            }
            ("g", false) => {
                let mut why = None;
                self.wf_edit(cx, |g, _| {
                    if let Err(e) = join(g, node) {
                        why = Some(e);
                    }
                });
                if let Some(e) = why {
                    self.toast_error(e, cx);
                }
            }
            ("e", false) => {
                let mut added = None;
                self.wf_edit(cx, |g, _| added = add_edge(g, node));
                if added.is_some() {
                    let n = self
                        .workflows
                        .graph
                        .as_ref()
                        .and_then(|g| nodes(g).get(node).map(|n| n.edges.len()))
                        .unwrap_or(0);
                    self.workflows.edge = n.checked_sub(1);
                }
            }
            ("h", true) | ("a", false) => {
                self.wf_edit(cx, |g, sel| *sel = add_gate(g, node));
                self.workflows.node = (node + 1).min(
                    self.workflows
                        .graph
                        .as_ref()
                        .map_or(0, |g| g.nodes().len().saturating_sub(1)),
                );
            }
            ("x", false) => self.graph_ask_delete(&list, node, edge, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn graph_ask_delete(
        &mut self,
        list: &[Node],
        node: usize,
        edge: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.workflows.open.as_ref().is_some_and(|o| o.is_builtin) {
            self.wf_edit(cx, |_, _| {});
            return;
        }
        let Some(n) = list.get(node) else {
            return;
        };
        if let Some(i) = edge {
            let text = self
                .workflows
                .graph
                .as_ref()
                .and_then(|g| g.transitions.get(i).map(|t| edge_text(g, t)))
                .unwrap_or_default();
            self.ask(
                Confirm {
                    title: format!("Delete the edge from {}?", n.name).into(),
                    body: format!("{text}. Without it, {} goes on in order.", n.name).into(),
                    label: "Delete".into(),
                    danger: true,
                    action: ConfirmAction::DeleteEdge { at: i },
                },
                cx,
            );
            return;
        }
        if n.group {
            self.toast(
                "Split the group first (Shift+G), then delete a stage".into(),
                cx,
            );
            return;
        }
        let at = self
            .workflows
            .graph
            .as_ref()
            .and_then(|g| g.stages.iter().position(|s| s.key == n.key))
            .unwrap_or(0);
        self.workflows.stage = at;
        self.wf_ask_delete(cx);
    }

    /// Runs a confirmed edge delete.
    pub(crate) fn wf_delete_edge(&mut self, at: usize, cx: &mut Context<Self>) {
        self.workflows.edge = None;
        self.wf_edit(cx, |g, _| {
            if at < g.transitions.len() {
                g.transitions.remove(at);
            }
        });
    }

    /// The canvas.
    pub(crate) fn graph_view(
        &self,
        t: &Arc<Theme>,
        g: &WorkflowGraph,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &t.c;
        let list = nodes(g);
        let focus = self.workflows.node.min(list.len().saturating_sub(1));
        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_start()
            .gap(px(4.0))
            .gap_y(px(10.0));
        for (i, n) in list.iter().enumerate() {
            if i > 0 {
                row = row.child(
                    div()
                        .pt(px(22.0))
                        .child(Icon::new(path::FORWARD, c.fg3).size(14.0)),
                );
            }
            let on = i == focus && self.workflows.editing;
            let col = if n.gate {
                c.orange
            } else if n.group {
                c.violet
            } else {
                c.accent
            };
            let edges = n.edges.iter().enumerate().map(|(e, &ti)| {
                let sel = on && self.workflows.edge == Some(e);
                let text = g
                    .transitions
                    .get(ti)
                    .map(|tr| edge_text(g, tr))
                    .unwrap_or_default();
                let warn = text.contains("no limit");
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded(px(5.0))
                    .text_size(px(11.0))
                    .text_color(hsla(if warn { c.red } else { c.fg2 }))
                    .bg(hsla(if sel { c.sel } else { c.hover }))
                    .when(sel, |d| d.border_1().border_color(hsla(c.accent)))
                    .child(
                        Icon::new(
                            if text.contains("loop") {
                                path::REFRESH
                            } else {
                                path::BRANCH
                            },
                            c.fg3,
                        )
                        .size(11.0),
                    )
                    .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            });
            row = row.child(
                div()
                    .id(("wf-node", i))
                    .children(self.settings_ui.reveal.mark(on))
                    .w(px(140.0))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .p(px(9.0))
                            .rounded(px(9.0))
                            .border_1()
                            .border_color(hsla(if on { c.accent } else { c.line2 }))
                            .bg(wash(col, if on { 0.16 } else { 0.08 }))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(div().size(px(7.0)).rounded_full().bg(hsla(col)))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(hsla(c.fg))
                                            .truncate()
                                            .child(n.name.clone()),
                                    ),
                            )
                            .children(n.lines.iter().map(|l| {
                                div()
                                    .text_size(px(11.0))
                                    .text_color(hsla(c.fg3))
                                    .truncate()
                                    .child(if n.group {
                                        format!("‖ {l}")
                                    } else {
                                        l.clone()
                                    })
                            })),
                    )
                    .children(edges)
                    .cursor_pointer()
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.workflows.typing = None;
                        app.workflows.editing = true;
                        app.workflows.node = i;
                        app.workflows.edge = None;
                        cx.notify();
                    })),
            );
        }
        row = row
            .child(
                div()
                    .pt(px(22.0))
                    .child(Icon::new(path::FORWARD, c.fg3).size(14.0)),
            )
            .child(
                div()
                    .mt(px(14.0))
                    .px(px(10.0))
                    .h(px(26.0))
                    .flex()
                    .items_center()
                    .rounded(px(13.0))
                    .bg(wash(c.green, 0.14))
                    .text_size(px(11.5))
                    .text_color(hsla(c.green))
                    .child("End"),
            );
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .id("wf-canvas")
                    .p(px(10.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(hsla(c.line))
                    .bg(hsla(c.win))
                    .child(row),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(hsla(c.fg3))
                    .child("← → node · ↓ ↑ edges · g group · ⇧G split · e edge · c condition · − + loop limit · a gate · x delete · ⏎ edit stage"),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_core::workflow::templates;

    use super::*;

    fn tdd() -> WorkflowGraph {
        templates::tdd()
    }

    #[test]
    fn the_tdd_template_reads_as_nodes_with_its_loop() {
        let g = tdd();
        let n = nodes(&g);
        assert_eq!(n.len(), g.nodes().len());
        let looped: Vec<String> = n
            .iter()
            .flat_map(|x| x.edges.iter().map(|&i| edge_text(&g, &g.transitions[i])))
            .collect();
        assert!(
            looped.iter().any(|t| t.contains("loop, up to")),
            "{looped:?}"
        );
    }

    #[test]
    fn join_split_and_edges_keep_the_graph_valid() {
        let mut g = WorkflowGraph::sequential(vec![
            Stage::new("build", "Build", StageType::Build),
            Stage::new("lint", "Lint", StageType::Test),
            Stage::new("docs", "Docs", StageType::Custom),
            Stage::new("test", "Test", StageType::Test),
        ]);
        let key = join(&mut g, 1).unwrap();
        assert_eq!(g.parallel[0].stages, ["lint", "docs"]);
        assert_eq!(g.nodes(), ["build", key.as_str(), "test"]);
        g.validate().unwrap();
        // A loop from Test back to the group, limited.
        let e = add_edge(&mut g, 2).unwrap();
        assert_eq!(g.transitions[e].on, Condition::Fail);
        assert_eq!(
            g.transitions[e].to, "build",
            "the last node loops to the first"
        );
        edge_target(&mut g, e, false);
        assert_eq!(g.transitions[e].to, key);
        assert_eq!(g.transitions[e].max_attempts, Some(3));
        edge_limit(&mut g, e, false);
        assert_eq!(g.transitions[e].max_attempts, Some(2));
        g.validate().unwrap();
        edge_target(&mut g, e, false);
        edge_target(&mut g, e, false);
        assert_eq!(g.transitions[e].to, END);
        assert_eq!(g.transitions[e].max_attempts, None, "the end is no loop");
        edge_condition(&mut g, e);
        assert!(matches!(g.transitions[e].on, Condition::Result(_)));
        // An approval gate after Build is manual with no role.
        let at = add_gate(&mut g, 0);
        assert_eq!(g.stages[at].stage_type, StageType::HumanApproval);
        g.validate().unwrap();
        // Splitting the group moves its edges to its stages.
        edge_target(&mut g, e, true);
        let gi = g.nodes().iter().position(|n| *n == key).unwrap();
        assert!(split(&mut g, gi));
        assert!(g.parallel.is_empty());
        assert!(g.transitions.iter().all(|t| t.to != key && t.from != key));
        g.validate().unwrap();
    }

    /// The TDD template's copy round-trips through both modes unchanged; g in graph mode
    /// saves a parallel group; x on an edge asks first.
    #[gpui::test]
    fn tdd_round_trips_through_both_modes(cx: &mut gpui::TestAppContext) {
        use futures::channel::mpsc::unbounded;
        use serde_json::json;
        use tako_proto::setup::WorkflowView;

        use crate::connection::{Control, Request};
        use crate::shell::nav::Destination;
        use crate::store::{Setup, Update};
        use crate::workflows::Call;

        let (tx, rx) = unbounded();
        let (control, mut asked) = Control::for_test();
        let (view, cx) = cx.add_window_view(move |window, cx| {
            let mut app = TakoApp::new(rx, None, window, cx);
            app.control = Some(control);
            app
        });
        tx.unbounded_send(Update::Setup(Box::new(Setup {
            workflows: vec![
                json!({"id": "w2", "name": "Our TDD", "scope": "global", "is_builtin": 0}),
            ],
            ..Setup::default()
        })))
        .unwrap();
        cx.run_until_parked();
        view.update(cx, |app, cx| {
            app.go(Destination::Settings, cx);
            app.settings_ui.section = crate::settings::model::WORKFLOWS;
        });
        let next = |asked: &mut futures::channel::mpsc::UnboundedReceiver<Request>| loop {
            match asked.try_recv() {
                Ok(Request::Preview(_)) => {}
                Ok(r) => return Some(r),
                Err(_) => return None,
            }
        };
        let original = tdd();
        cx.simulate_keystrokes("enter");
        assert_eq!(next(&mut asked), Some(Request::WorkflowGet("w2".into())));
        view.update(cx, |app, cx| {
            app.workflow_result(
                Ok(Box::new(WorkflowView {
                    id: "w2".into(),
                    name: "Our TDD".into(),
                    graph: serde_json::to_value(&original).unwrap(),
                    ..WorkflowView::default()
                })),
                cx,
            );
        });
        let toggle = if cfg!(target_os = "macos") {
            "cmd-shift-g"
        } else {
            "ctrl-shift-g"
        };
        cx.simulate_keystrokes(toggle);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| assert_eq!(app.workflows.mode, Mode::Graph));
        cx.simulate_keystrokes("right left");
        cx.simulate_keystrokes(toggle);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.workflows.mode, Mode::List);
            assert_eq!(
                app.workflows.graph.as_ref().unwrap(),
                &original,
                "unchanged"
            );
        });
        assert_eq!(next(&mut asked), None, "switching modes saves nothing");

        // g joins the first two nodes into a parallel group and saves.
        cx.simulate_keystrokes(toggle);
        cx.simulate_keystrokes("g");
        let Some(Request::Workflow(Call::Save(p))) = next(&mut asked) else {
            panic!("not a save")
        };
        let saved: WorkflowGraph = serde_json::from_value(p.graph).unwrap();
        assert_eq!(saved.parallel.len(), original.parallel.len() + 1);
        // x on the node's first edge, if it has one, asks first.
        view.update(cx, |app, cx| {
            app.workflows.node = app
                .workflows
                .graph
                .as_ref()
                .map(|g| {
                    nodes(g)
                        .iter()
                        .position(|n| !n.edges.is_empty())
                        .unwrap_or(0)
                })
                .unwrap_or(0);
            cx.notify();
        });
        cx.simulate_keystrokes("down x");
        view.read_with(cx, |app, _| {
            let c = app.confirm.as_ref().unwrap();
            assert!(c.title.starts_with("Delete the edge from"), "{}", c.title);
        });
    }
}
