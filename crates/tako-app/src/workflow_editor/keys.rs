//! What you can do in the workflow editor, by key and by click.
//!
//! In the graphs: h j k l or the arrows move the selection, j and k also from one profile to the
//! next, Enter or Tab goes to the details, n lists the stages to add, e starts a hand-off (move
//! to where it ends, Enter), Space marks a stage and g groups the marked ones, G ungroups, x
//! deletes (asks first), Alt with an arrow moves a stage or group, [ and ] change the profile, =
//! makes the profile the same as Balanced or gives it its own graph, t runs the dry run, u and
//! Ctrl+R undo and redo (Ctrl+Z and Ctrl+Shift+Z too), Ctrl+Enter saves, Ctrl+Shift+Enter
//! publishes, d and D copy the workflow, X drops the draft, Esc goes back to the list. Nothing
//! is saved by itself.
//!
//! Moving, Enter, Tab and Esc are fixed. The rest are the keybindings' `workflow` rows, so
//! Settings, Keybindings can move them; the keys here are the ones Tako starts with, as are
//! p and r below.
//!
//! In the details: j k or Tab pick a field, h l change it, Enter lists its choices or types into
//! a text field (`{{` lists the placeholders a text can hold, Tab completes one, Shift+Enter is
//! a new line, Enter keeps it, Esc drops it), p shows a text as its receiver reads it, r puts
//! Tako's own text back, Esc goes back to the graphs. In a workflow you can only read, Enter and
//! p show the exact text the selected stage gets.

use gpui::{App, Context, FontWeight, InteractiveElement as _, Keystroke, px};
use tako_core::workflow::edge;
use tako_core::workflow::{Profile, StageType};

use super::fields::{self, Field, Kind, Lists};
use super::layout::{self, Look, Plan};
use super::model::{Editor, Sel};
use crate::app::TakoApp;
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::flow::layout::Rect;
use crate::workflows::{Call, Typing};

/// The profiles, in tab order.
pub(crate) const PROFILES: [Profile; 3] =
    [Profile::Economy, Profile::Balanced, Profile::Performance];

/// One line of text being typed, for the clipboard keys and the editor.
struct Line<'a>(&'a mut String);

impl crate::keys::TextForm for Line<'_> {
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

/// The list, the gap and the frame beside the graphs, in a window wide enough for the list.
pub(crate) const LIST: f32 = 196.0;
/// Between the list and the workflow.
pub(crate) const GAP: f32 = 16.0;
/// Padding inside a profile's card.
pub(crate) const LANE_PAD: f32 = 12.0;
/// The widest the page gets.
pub(crate) const PAGE: f32 = 1640.0;
/// With less room than this the list is one line over the workflow.
const NARROW: f32 = 760.0;

/// Where each selectable thing of the three graphs is, for moving the selection by direction:
/// the profiles stand under each other.
fn places(ed: &Editor, plans: &[Plan; 3]) -> Vec<(Profile, Sel, Rect)> {
    let mut out = Vec::new();
    let mut top = 0.0;
    for (profile, plan) in PROFILES.into_iter().zip(plans) {
        let g = ed.doc.graph_for(profile);
        let mut put = |sel: Sel, r: Rect| {
            out.push((profile, sel, Rect { y: r.y + top, ..r }));
        };
        for (key, frame) in &plan.groups {
            // A frame's heading, so its stages lie below it.
            put(Sel::Group(key.clone()), Rect { h: 16.0, ..*frame });
        }
        for s in &plan.stages {
            put(Sel::Stage(s.key.clone()), s.rect);
        }
        for (i, wire) in plan.wires.iter().enumerate().take(g.edges.len()) {
            if wire.look != Look::Hidden {
                put(Sel::Edge(i), wire.hit);
            }
        }
        top += plan.size.1 + 60.0;
    }
    out
}

/// The nearest place from `at` that lies in the direction `dir` (one of the four axes), by the
/// middles of the boxes. Left and right stay in the same graph.
fn nearest(all: &[(Profile, Sel, Rect)], at: usize, dir: (f32, f32)) -> Option<usize> {
    let mid = |r: &Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (lane, _, here) = all.get(at)?;
    let here = mid(here);
    let flat = dir.1 == 0.0;
    all.iter()
        .enumerate()
        .filter(|(_, (p, _, _))| !flat || p == lane)
        .filter_map(|(i, (_, _, r))| {
            let (dx, dy) = (mid(r).0 - here.0, mid(r).1 - here.1);
            let along = dx * dir.0 + dy * dir.1;
            let aside = if flat { dy.abs() * 3.0 } else { dx.abs() };
            (along > 6.0).then_some((i, along + aside))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

impl TakoApp {
    /// The roles and stage types the open workflow may name.
    pub(crate) fn wf_lists(&self) -> Lists {
        self.store
            .setup
            .as_ref()
            .map(|s| Lists {
                roles: s.role_codes(),
                kinds: s.stage_type_codes(),
                passes: s.stage_type_passes(),
            })
            .unwrap_or_default()
    }

    /// The room the page has, and whether the list stands beside the workflow in it.
    pub(crate) fn wf_room(&self) -> (f32, bool) {
        let room = self.settings_ui.room.min(PAGE);
        if room >= NARROW {
            (room - LIST - GAP, true)
        } else {
            (room, false)
        }
    }

    /// The three graphs of the open workflow, placed: all without the roles' names when one of
    /// them doesn't fit with them.
    pub(crate) fn wf_plans(&self, ed: &Editor, cx: &App) -> [Plan; 3] {
        let mut font = self.theme.fonts.ui.clone();
        font.weight = FontWeight::SEMIBOLD;
        let text = cx.text_system();
        let id = text.resolve_font(&font);
        let ruler = |s: &str, size: f32| {
            s.chars()
                .map(|ch| {
                    text.advance(id, px(size), ch)
                        .map_or(size * 0.6, |a| f32::from(a.width))
                })
                .sum()
        };
        let all = |compact| PROFILES.map(|p| layout::plan(ed.doc.graph_for(p), compact, &ruler));
        let room = self.wf_room().0 - 2.0 * LANE_PAD - 2.0;
        let plans = all(false);
        if plans.iter().all(|p| p.size.0 <= room) {
            plans
        } else {
            all(true)
        }
    }

    /// Whether the open graph can be changed here.
    pub(crate) fn wf_editable(&self) -> bool {
        self.workflows.ed.as_ref().is_some_and(Editor::editable)
    }

    /// The field of the inspector that has the keys.
    pub(crate) fn wf_field(&self) -> Option<Field> {
        let ed = self.workflows.ed.as_ref()?;
        let all = fields::fields(ed.graph(), ed.sel.as_ref()?);
        all.get(self.workflows.field.min(all.len().saturating_sub(1)))
            .copied()
    }

    /// Changes the open workflow with `f`, as one step for undo; a change the editor refuses is
    /// said in a toast. Nothing is saved: that waits for [`Self::wf_save`].
    pub(crate) fn wf_change(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Editor) -> Result<(), String>,
    ) {
        let Some(ed) = self.workflows.ed.as_mut() else {
            return;
        };
        match ed.act(f) {
            Ok(true) => (self.workflows.dry, self.workflows.dry_of) = (None, None),
            Ok(false) => {}
            Err(e) => self.toast(e, cx),
        }
        // What a change selects (a new stage, a new group) comes into view.
        self.wf_follow();
        cx.notify();
    }

    /// The next frame shows what is selected, down the page and along its graph.
    pub(crate) fn wf_follow(&self) {
        self.workflows.canvas.follow(1);
        self.workflows.lane.follow(1);
    }

    /// Takes the last change back, or makes it again. A field being typed is dropped first: its
    /// text isn't a change yet.
    pub(crate) fn wf_travel(&mut self, again: bool, cx: &mut Context<Self>) {
        self.wf_settle();
        let moved = self
            .workflows
            .ed
            .as_mut()
            .is_some_and(|ed| ed.travel(again));
        if !moved {
            let what = if again { "redo" } else { "undo" };
            self.toast(format!("Nothing to {what}"), cx);
        }
        self.wf_follow();
        cx.notify();
    }

    /// Saves the open workflow's changes as its draft: for you, not yet for new tasks.
    pub(crate) fn wf_save(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        if ed.read_only {
            self.toast(
                "A built-in workflow can't be changed: make a copy and change that".into(),
                cx,
            );
            return;
        }
        if !ed.dirty() {
            self.toast("Everything is saved".into(), cx);
            return;
        }
        let id = ed.id.clone();
        self.wf_store(&id, cx);
    }

    /// A click on a stage, a group or an edge. While an edge is being added, a click on a
    /// stage or group ends it there.
    pub(crate) fn wf_pick(&mut self, profile: Profile, sel: Sel, cx: &mut Context<Self>) {
        self.wf_commit(cx);
        let w = &mut self.workflows;
        (w.typing, w.choosing, w.adding, w.dry) = (None, None, None, None);
        (w.editing, w.inspecting, w.menu) = (true, false, false);
        if w.ed.as_ref().is_some_and(|ed| ed.profile != profile) {
            // A hand-off or a group stays inside one graph.
            w.edge_from = None;
            w.marked.clear();
            if let Some(ed) = w.ed.as_mut() {
                ed.show(profile);
            }
        }
        if self.workflows.edge_from.is_some()
            && let Some(ed) = self.workflows.ed.as_ref()
        {
            let to = match &sel {
                Sel::Stage(key) => Some(ed.graph().node_of(key).to_owned()),
                Sel::Group(key) => Some(key.clone()),
                Sel::Edge(_) => None,
            };
            if let Some(to) = to {
                self.wf_end_edge(&to, cx);
                return;
            }
        }
        if let Some(ed) = self.workflows.ed.as_mut()
            && ed.sel.as_ref() != Some(&sel)
        {
            ed.sel = Some(sel);
            self.workflows.field = 0;
            self.workflows.preview = false;
        }
        cx.notify();
    }

    /// Shows another profile's graph.
    pub(crate) fn wf_show(&mut self, profile: Profile, cx: &mut Context<Self>) {
        self.wf_settle();
        if let Some(ed) = self.workflows.ed.as_mut() {
            ed.show(profile);
            ed.begin();
        }
        self.wf_follow();
        cx.notify();
    }

    /// As [`Self::wf_same`], but asks before a graph of its own is dropped.
    pub(crate) fn wf_ask_same(&mut self, same: bool, cx: &mut Context<Self>) {
        let own = self
            .workflows
            .ed
            .as_ref()
            .filter(|ed| same && !ed.read_only && !ed.same_as_balanced(ed.profile));
        let Some(profile) = own.map(|ed| ed.profile.as_str()) else {
            self.wf_same(same, cx);
            return;
        };
        self.ask(
            Confirm {
                title: format!("Use the Balanced graph for {profile}?").into(),
                body: format!("The graph {profile} has now goes. Undo brings it back.").into(),
                label: "Use Balanced".into(),
                danger: true,
                action: ConfirmAction::SameAsBalanced,
            },
            cx,
        );
    }

    /// Makes the profile on show the same as Balanced, or gives it its own graph.
    pub(crate) fn wf_same(&mut self, same: bool, cx: &mut Context<Self>) {
        self.wf_settle();
        self.wf_change(cx, |ed| {
            ed.set_same(same)?;
            ed.begin();
            Ok(())
        });
    }

    /// The stages that can be added: Tako's, then yours.
    pub(crate) fn wf_new_kinds(&self) -> Vec<Kind> {
        PALETTE_TYPES
            .into_iter()
            .map(Kind::Built)
            .chain(self.wf_lists().kinds.into_iter().map(Kind::Yours))
            .collect()
    }

    /// Lists the stages to add, or closes that list.
    pub(crate) fn wf_add_menu(&mut self, cx: &mut Context<Self>) {
        if self.workflows.adding.take().is_none() {
            if self.wf_editable() {
                self.wf_settle();
                self.workflows.editing = true;
                self.workflows.adding = Some(0);
            } else {
                // Says why, as any other change would.
                self.wf_change(cx, |ed| ed.change(|_| ()));
            }
        }
        cx.notify();
    }

    /// Adds a stage of `kind` after what is selected: on the arrow, when one is.
    pub(crate) fn wf_add_stage(&mut self, kind: &Kind, cx: &mut Context<Self>) {
        self.wf_settle();
        let lists = self.wf_lists();
        self.wf_change(cx, |ed| {
            let key = ed.add_stage()?;
            ed.change(|g| {
                if let Some(s) = g.stages.iter_mut().find(|s| s.key == key) {
                    kind.set(s, &lists);
                    s.role = kind.who().map(str::to_owned);
                    s.name = kind.name();
                }
                g.fill_templates();
            })
        });
    }

    /// Starts an edge at the selected stage or group; the next stage or group picked ends it.
    pub(crate) fn wf_begin_edge(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        let from = match &ed.sel {
            Some(Sel::Stage(key)) => Some(ed.graph().node_of(key).to_owned()),
            Some(Sel::Group(key)) => Some(key.clone()),
            _ => None,
        };
        match from {
            Some(from) => {
                self.workflows.inspecting = false;
                self.workflows.edge_from = Some(from);
            }
            None => self.toast("Select the stage or group it starts from first".into(), cx),
        }
        cx.notify();
    }

    fn wf_end_edge(&mut self, to: &str, cx: &mut Context<Self>) {
        let Some(from) = self.workflows.edge_from.take() else {
            return;
        };
        self.workflows.field = 0;
        self.wf_change(cx, |ed| ed.add_edge(&from, to).map(drop));
    }

    /// Marks the selected stage to become part of a group, or takes the mark off.
    pub(crate) fn wf_mark(&mut self, cx: &mut Context<Self>) {
        let key = match self.workflows.ed.as_ref().and_then(|ed| ed.sel.as_ref()) {
            Some(Sel::Stage(key)) => key.clone(),
            _ => {
                self.toast("Select a stage to mark it for a group".into(), cx);
                return;
            }
        };
        let marked = &mut self.workflows.marked;
        match marked.iter().position(|k| *k == key) {
            Some(i) => {
                marked.remove(i);
            }
            None => marked.push(key),
        }
        cx.notify();
    }

    /// Groups the marked stages; with none marked, the selected stage and the one after it.
    pub(crate) fn wf_group(&mut self, cx: &mut Context<Self>) {
        let mut stages = std::mem::take(&mut self.workflows.marked);
        if stages.is_empty()
            && let Some(ed) = self.workflows.ed.as_ref()
            && let Some(Sel::Stage(key)) = &ed.sel
        {
            let g = ed.graph();
            let nodes = g.nodes();
            let next = nodes
                .iter()
                .position(|n| *n == key.as_str())
                .and_then(|i| nodes.get(i + 1))
                .filter(|n| g.group(n).is_none());
            stages = std::iter::once(key.clone())
                .chain(next.map(|n| (*n).to_owned()))
                .collect();
        }
        // In the order the workflow lists them, whatever order they were marked in.
        if let Some(ed) = self.workflows.ed.as_ref() {
            let order = ed.graph().nodes();
            stages.sort_by_key(|k| order.iter().position(|n| *n == k.as_str()));
        }
        self.workflows.field = 0;
        self.wf_change(cx, |ed| ed.group(&stages).map(drop));
    }

    /// Takes the selected group, or the group of the selected stage, apart.
    pub(crate) fn wf_ungroup(&mut self, cx: &mut Context<Self>) {
        let key = self.workflows.ed.as_ref().and_then(|ed| match &ed.sel {
            Some(Sel::Group(key)) => Some(key.clone()),
            Some(Sel::Stage(key)) => ed.graph().group_of(key).map(|x| x.key.clone()),
            _ => None,
        });
        match key {
            Some(key) => {
                self.workflows.field = 0;
                self.wf_change(cx, |ed| ed.ungroup(&key));
            }
            None => self.toast("Select a group to ungroup it".into(), cx),
        }
    }

    /// Asks before deleting what is selected.
    pub(crate) fn wf_ask_delete(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        if ed.read_only {
            self.wf_change(cx, Editor::delete);
            return;
        }
        let g = ed.graph();
        let (title, body) = match &ed.sel {
            Some(Sel::Stage(key)) => (
                g.stage(key).map(|s| s.name.clone()),
                "The arrows into it go on to where it went. Undo brings it back.",
            ),
            Some(Sel::Group(key)) => (
                g.group(key).map(|x| x.name.clone()),
                "Its stages go with it, and the arrows into it go on to where it went. Undo brings them back.",
            ),
            Some(Sel::Edge(_)) => (
                Some("this arrow".to_owned()),
                "The workflow no longer goes that way. Undo brings it back.",
            ),
            None => {
                self.toast("Select a stage, a group or an arrow first".into(), cx);
                return;
            }
        };
        let Some(title) = title else {
            return;
        };
        self.ask(
            Confirm {
                title: format!("Delete {title}?").into(),
                body: body.into(),
                label: "Delete".into(),
                danger: true,
                action: ConfirmAction::DeleteSelected,
            },
            cx,
        );
    }

    /// Deletes what is selected.
    pub(crate) fn wf_delete(&mut self, cx: &mut Context<Self>) {
        self.workflows.inspecting = false;
        self.workflows.field = 0;
        self.workflows.marked.clear();
        self.wf_change(cx, Editor::delete);
    }

    /// Runs the dry run of the graph on show, with what isn't saved.
    pub(crate) fn wf_dry_run(&mut self, cx: &mut Context<Self>) {
        self.wf_commit(cx);
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        let params = tako_proto::setup::WorkflowDryRunParams {
            id: ed.id.clone(),
            profile: Some(ed.profile.as_str().to_owned()),
            graph: ed
                .dirty()
                .then(|| serde_json::to_value(&ed.doc).ok())
                .flatten(),
        };
        self.workflows.dry_of = Some((ed.id.clone(), ed.profile));
        self.wf_send(Request::WorkflowDryRun(params), cx);
    }

    /// Publishes the workflow, saving it first when it has changes, or says what stops it.
    pub(crate) fn wf_publish(&mut self, cx: &mut Context<Self>) {
        let lists = self.wf_lists();
        let Some((ed, open)) = self.workflows.ed.as_ref().zip(self.workflows.open.as_ref()) else {
            return;
        };
        if ed.read_only {
            self.toast(
                "A built-in workflow is already in use: make a copy to change it".into(),
                cx,
            );
            return;
        }
        if let Some(first) = ed.blockers(&lists.roles, &lists.kinds).first() {
            self.toast(format!("Can't publish yet. {}", first.text), cx);
            self.wf_jump(cx);
            return;
        }
        let id = ed.id.clone();
        if ed.dirty() || ed.saving() {
            // takod publishes what it has, so the save goes first and its answer sends this.
            self.workflows.publish_next = Some(id);
            if self.workflows.ed.as_ref().is_some_and(Editor::dirty) {
                self.wf_save(cx);
            }
        } else if open.is_draft {
            self.wf_send(Request::Workflow(Call::Publish(id)), cx);
        } else {
            self.toast("Nothing new to publish".into(), cx);
        }
    }

    /// Goes to the next thing that blocks publishing.
    pub(crate) fn wf_jump(&mut self, cx: &mut Context<Self>) {
        let lists = self.wf_lists();
        let at = self.workflows.blocker;
        let Some(ed) = self.workflows.ed.as_mut() else {
            return;
        };
        let all = ed.blockers(&lists.roles, &lists.kinds);
        if all.is_empty() {
            return;
        }
        let at = at % all.len();
        ed.jump(&all[at]);
        self.wf_follow();
        self.wf_settle();
        self.workflows.editing = true;
        self.workflows.blocker = (at + 1) % all.len();
        cx.notify();
    }

    /// Steps the inspector's `field` one way.
    pub(crate) fn wf_step(&mut self, field: Field, back: bool, cx: &mut Context<Self>) {
        let lists = self.wf_lists();
        self.wf_change(cx, |ed| {
            let Some(sel) = ed.sel.clone() else {
                return Ok(());
            };
            ed.change(|g| fields::step(g, &sel, field, back, &lists))
        });
    }

    /// Changes the selected thing's graph with `f`.
    pub(crate) fn wf_set(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut tako_core::workflow::Graph, &Sel),
    ) {
        self.wf_change(cx, |ed| {
            let Some(sel) = ed.sel.clone() else {
                return Ok(());
            };
            ed.change(|g| f(g, &sel))
        });
    }

    /// Gives the details' field number `i` the keys; a text field starts being typed.
    pub(crate) fn wf_focus(&mut self, i: usize, edit: bool, cx: &mut Context<Self>) {
        self.wf_commit(cx);
        let w = &mut self.workflows;
        (w.typing, w.choosing, w.adding) = (None, None, None);
        (w.editing, w.inspecting, w.menu) = (true, true, false);
        w.field = i;
        w.canvas.follow(1);
        if edit {
            self.wf_type(cx);
        }
        cx.notify();
    }

    /// Starts typing into the focused text field.
    pub(crate) fn wf_type(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.wf_field().filter(|f| f.text()) else {
            return;
        };
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        if !ed.editable() {
            // Says why, as any other change would.
            self.wf_change(cx, |ed| ed.change(|_| ()));
            return;
        }
        let now = ed
            .sel
            .as_ref()
            .map(|sel| fields::shown(ed.graph(), sel, field))
            .unwrap_or_default();
        self.workflows.typing = Some(now);
        self.workflows.preview = false;
        self.settings_ui.hint = 0;
        self.workflows.canvas.follow(1);
        self.workflows.text.follow(1);
        cx.notify();
    }

    /// Lists what the focused choice can be, on the one it is; a text field is typed.
    pub(crate) fn wf_open_field(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.wf_field() else {
            return;
        };
        if field.text() {
            self.wf_type(cx);
        } else if self.wf_editable() {
            let lists = self.wf_lists();
            let now = self.workflows.ed.as_ref().and_then(|ed| {
                Some(fields::choices(ed.graph(), ed.sel.as_ref()?, field, &lists).1)
            });
            self.workflows.choosing = now;
            self.workflows.options.follow(1);
        } else {
            self.wf_change(cx, |ed| ed.change(|_| ()));
        }
        cx.notify();
    }

    /// Gives the focused choice the one at row `i` of its list.
    pub(crate) fn wf_choose(&mut self, i: usize, cx: &mut Context<Self>) {
        self.workflows.choosing = None;
        let Some(field) = self.wf_field() else {
            return;
        };
        let lists = self.wf_lists();
        self.wf_set(cx, |g, sel| fields::choose(g, sel, field, i, &lists));
    }

    /// A key while a list of choices is open: all of them are the list's.
    fn wf_menu_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) {
        let kinds = self.wf_new_kinds();
        let n = match (self.workflows.adding, self.wf_field()) {
            (Some(_), _) => kinds.len(),
            (None, Some(field)) => {
                let lists = self.wf_lists();
                let ed = self.workflows.ed.as_ref();
                ed.and_then(|ed| {
                    let sel = ed.sel.as_ref()?;
                    Some(fields::choices(ed.graph(), sel, field, &lists).0.len())
                })
                .unwrap_or(0)
            }
            (None, None) => 0,
        };
        let w = &mut self.workflows;
        let at = w.adding.or(w.choosing).unwrap_or(0).min(n.max(1) - 1);
        if let Some(by) = crate::keys::list_step(ks) {
            let to = Some(crate::keys::wrap(at, by, n));
            if w.adding.is_some() {
                w.adding = to;
            } else {
                w.choosing = to;
            }
            w.options.follow(by);
        } else {
            match ks.key.as_str() {
                "enter" | "space" => match (w.adding, kinds.get(at)) {
                    (Some(_), Some(kind)) => self.wf_add_stage(kind, cx),
                    _ => self.wf_choose(at, cx),
                },
                "escape" => (w.adding, w.choosing) = (None, None),
                _ => {}
            }
        }
        cx.notify();
    }

    /// Writes the typed text into its field. Going elsewhere keeps it too, and undo takes it
    /// back; Esc drops it.
    pub(crate) fn wf_commit(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.workflows.typing.take() else {
            return;
        };
        let Some(field) = self.wf_field() else {
            return;
        };
        // A template with a placeholder it can't hold stays open, with the reason.
        if field.template()
            && let Some(ed) = self.workflows.ed.as_ref()
            && let Some(sel) = ed.sel.as_ref()
            && let Some((kind, from)) = fields::template_of(ed.graph(), sel, field)
            && let Err(e) = edge::check(ed.graph(), kind, &from, &text)
        {
            self.toast_error(e, cx);
            self.workflows.typing = Some(text);
            return;
        }
        self.wf_set(cx, |g, sel| fields::write(g, sel, field, &text));
    }

    /// Puts Tako's own template back into the focused template field.
    pub(crate) fn wf_builtin_template(&mut self, cx: &mut Context<Self>) {
        let Some(field) = self.wf_field().filter(|f| f.template()) else {
            return;
        };
        self.workflows.typing = None;
        self.wf_set(cx, |g, sel| {
            if let Some(text) = fields::built_in(g, sel, field) {
                fields::write(g, sel, field, &text);
            }
        });
    }

    /// Moves the selection one way (one of the four axes), up and down also into the graph of
    /// the profile above or below.
    fn wf_move(&mut self, dir: (f32, f32), cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        let all = places(ed, &self.wf_plans(ed, cx));
        let at = all
            .iter()
            .position(|(p, s, _)| *p == ed.profile && Some(s) == ed.sel.as_ref());
        let to = at.and_then(|at| nearest(&all, at, dir));
        let w = &mut self.workflows;
        if let (Some((profile, sel, _)), Some(ed)) = (to.map(|i| &all[i]), w.ed.as_mut()) {
            if ed.profile != *profile {
                ed.show(*profile);
                w.edge_from = None;
                w.marked.clear();
            }
            ed.sel = Some(sel.clone());
        } else if let (None, Some(ed)) = (at, w.ed.as_mut()) {
            ed.begin();
        }
        w.field = 0;
        (w.preview, w.inspecting, w.dry) = (false, false, None);
        self.wf_follow();
        cx.notify();
    }

    /// A key while a field is typed; true when it was used.
    fn wf_typing_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(field) = self.wf_field() else {
            self.workflows.typing = None;
            return false;
        };
        self.workflows.text.follow(1);
        let Some(text) = self.workflows.typing.as_mut() else {
            return false;
        };
        let used = if field.multiline() {
            crate::keys::form_clipboard(&mut Typing(text), ks, cx)
        } else {
            crate::keys::form_clipboard(&mut Line(text), ks, cx)
        };
        if used {
            cx.notify();
            return true;
        }
        let m = ks.modifiers;
        // The app's own shortcuts (Ctrl or Cmd with a key that types nothing) end the typing
        // and go on as usual, so a field left open never holds the keyboard. Saving and
        // publishing would leave the text out, so those keys keep it first; undo takes back
        // just the text.
        let command = m.platform || m.control;
        if command && ks.key == "z" {
            self.workflows.typing = None;
            cx.notify();
            return true;
        }
        if command && ks.key == "enter" {
            self.wf_commit(cx);
            return false;
        }
        if command && crate::keys::typed(ks).is_none() {
            self.workflows.typing = None;
            cx.notify();
            return false;
        }
        // The placeholders listed for an open `{{`: the arrows pick one, Tab completes it.
        if field.template() && matches!(ks.key.as_str(), "up" | "down" | "tab") {
            let hint = std::mem::take(&mut self.settings_ui.hint);
            let vars = self
                .workflows
                .ed
                .as_ref()
                .and_then(|ed| {
                    let sel = ed.sel.as_ref()?;
                    let (kind, from) = fields::template_of(ed.graph(), sel, field)?;
                    Some(edge::variables(ed.graph(), kind, &from))
                })
                .unwrap_or_default();
            let names = || vars.iter().map(|v| v.name.as_str());
            if let Some(text) = self.workflows.typing.as_mut() {
                let fits = tako_core::placeholder::fitting(text, names()).len();
                if ks.key == "tab" {
                    if let Some(rest) = tako_core::placeholder::complete(text, names(), hint) {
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
            "enter" if m.shift && field.multiline() => text.push('\n'),
            "enter" => self.wf_commit(cx),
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

    /// A key in the inspector; true when it was used.
    fn wf_inspector_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let count = self
            .workflows
            .ed
            .as_ref()
            .and_then(|ed| Some(fields::fields(ed.graph(), ed.sel.as_ref()?).len()))
            .unwrap_or(0);
        if count == 0 {
            self.workflows.inspecting = false;
            return false;
        }
        // What can only be read has one thing to show: the exact text. Any other key goes on
        // in the graphs.
        if !self.wf_editable() {
            let done = matches!(ks.key.as_str(), "escape" | "enter" | "tab");
            (self.workflows.inspecting, self.workflows.preview) = (false, false);
            cx.notify();
            return done;
        }
        let at = self.workflows.field.min(count - 1);
        let field = self.wf_field();
        let m = ks.modifiers;
        let go = |app: &mut Self, to: usize, by: isize| {
            app.workflows.field = to;
            app.workflows.preview = false;
            app.workflows.canvas.follow(by);
        };
        match (ks.key.as_str(), m.shift) {
            ("escape", _) if self.workflows.preview => self.workflows.preview = false,
            ("escape", _) => self.workflows.inspecting = false,
            ("tab", false) | ("j" | "down", _) => go(self, (at + 1) % count, 1),
            ("tab", true) | ("k" | "up", _) => go(self, (at + count - 1) % count, -1),
            ("h" | "left", _) => {
                if let Some(f) = field.filter(|f| !f.text()) {
                    self.wf_step(f, true, cx);
                }
            }
            ("l" | "right", _) => {
                if let Some(f) = field.filter(|f| !f.text()) {
                    self.wf_step(f, false, cx);
                }
            }
            ("enter" | "space", _) => self.wf_open_field(cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Turns to the profile before (`by` -1) or after the one on show.
    fn wf_turn(&mut self, by: isize, cx: &mut Context<Self>) {
        let profile = self.workflows.ed.as_ref().map(|ed| ed.profile);
        let at = PROFILES
            .iter()
            .position(|p| Some(*p) == profile)
            .unwrap_or(1);
        self.wf_show(PROFILES[crate::keys::wrap(at, by, PROFILES.len())], cx);
    }

    /// The place of the text the selected thing gets, among its fields.
    pub(crate) fn wf_text_field(&self) -> Option<usize> {
        let ed = self.workflows.ed.as_ref()?;
        fields::fields(ed.graph(), ed.sel.as_ref()?)
            .iter()
            .position(|f| matches!(f, Field::Gets | Field::Template))
    }

    /// Shows a text as its receiver reads it, or the fields again: the focused text, else the
    /// one the selected stage or arrow brings.
    pub(crate) fn wf_toggle_preview(&mut self, cx: &mut Context<Self>) {
        if self.workflows.preview {
            self.workflows.preview = false;
            self.workflows.inspecting &= self.wf_editable();
        } else {
            let focused = self.workflows.inspecting && self.wf_field().is_some_and(Field::template);
            let Some(at) = self
                .wf_text_field()
                .filter(|_| !focused)
                .or(focused.then_some(self.workflows.field))
            else {
                self.toast("Nothing is handed over here".into(), cx);
                return;
            };
            self.wf_focus(at, false, cx);
            self.workflows.preview = true;
        }
        self.workflows.dry = None;
        cx.notify();
    }

    /// Puts the built-in template back in the selected template field.
    fn wf_reset_template(&mut self, cx: &mut Context<Self>) {
        if self.workflows.inspecting && self.wf_field().is_some_and(Field::template) {
            self.wf_builtin_template(cx);
        }
    }

    /// Whether the editor is on show and no field is being typed: where its commands run.
    fn wf_commands_on(&self) -> bool {
        self.on_workflows()
            && self.workflows.editing
            && self.workflows.typing.is_none()
            && self.workflows.ed.is_some()
    }

    /// The editor's actions, for the palette and the leader's panel; the keys themselves are
    /// read by [`Self::editor_key`].
    pub(crate) fn workflow_actions(
        &self,
        mut root: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use crate::shell::actions as act;
        macro_rules! on {
            ($action:ty, $id:literal) => {
                root = root.on_action(cx.listener(|app, _: &$action, _, cx| {
                    if app.wf_commands_on()
                        && let Some((_, run)) = EDITOR_KEYS.iter().find(|(id, _)| *id == $id)
                    {
                        run(app, cx);
                        cx.notify();
                    }
                }));
            };
        }
        on!(act::WorkflowAddStage, "workflow.add_stage");
        on!(act::WorkflowAddEdge, "workflow.add_edge");
        on!(act::WorkflowMark, "workflow.mark");
        on!(act::WorkflowGroup, "workflow.group");
        on!(act::WorkflowUngroup, "workflow.ungroup");
        on!(act::WorkflowDelete, "workflow.delete");
        on!(act::WorkflowMoveEarlier, "workflow.move:earlier");
        on!(act::WorkflowMoveLater, "workflow.move:later");
        on!(act::WorkflowProfilePrev, "workflow.profile:prev");
        on!(act::WorkflowProfileNext, "workflow.profile:next");
        on!(act::WorkflowSameAsBalanced, "workflow.same_as_balanced");
        on!(act::WorkflowDryRun, "workflow.dry_run");
        on!(act::WorkflowDuplicate, "workflow.duplicate:global");
        on!(act::WorkflowDuplicateProject, "workflow.duplicate:project");
        on!(act::WorkflowDiscardDraft, "workflow.discard_draft");
        on!(act::WorkflowSave, "workflow.save");
        on!(act::WorkflowPublish, "workflow.publish");
        on!(act::WorkflowUndo, "workflow.undo");
        on!(act::WorkflowRedo, "workflow.redo");
        // The Edit menu's own.
        on!(act::Undo, "workflow.undo");
        on!(act::Redo, "workflow.redo");
        on!(act::WorkflowPreviewTemplate, "workflow.preview_template");
        on!(act::WorkflowBuiltinTemplate, "workflow.builtin_template");
        root
    }

    /// What the stroke `ks` runs in the editor, as the keybindings have it.
    fn wf_bound(&self, ks: &Keystroke) -> Option<Run> {
        let command = self.keymap.stroke(ks, "workflow")?;
        let id = command.id();
        let id = id.strip_suffix("@workflow").unwrap_or(&id);
        EDITOR_KEYS
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, run)| *run)
    }

    /// A key in the editor; true when it was used. Moving, Enter, Tab and Esc are fixed; the
    /// rest is read from the keybindings' `workflow` rows, so it can be rebound.
    pub(crate) fn editor_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.workflows.adding.or(self.workflows.choosing).is_some() {
            let m = ks.modifiers;
            if !(m.platform || m.control) {
                self.wf_menu_key(ks, cx);
                return true;
            }
            (self.workflows.adding, self.workflows.choosing) = (None, None);
        }
        if self.workflows.typing.is_some() && self.wf_typing_key(ks, cx) {
            return true;
        }
        if self.workflows.typing.is_some() {
            return false;
        }
        let m = ks.modifiers;
        let command = m.platform || m.control;
        if !command && self.workflows.inspecting && self.wf_inspector_key(ks, cx) {
            return true;
        }
        if let Some(run) = self.wf_bound(ks) {
            run(self, cx);
            cx.notify();
            return true;
        }
        if command || m.alt {
            return false;
        }
        // What the key types, else its name (enter, left).
        let typed = crate::keys::plain_key(ks).unwrap_or_else(|| ks.key.clone());
        match typed.as_str() {
            "escape" => {
                if self.workflows.dry.take().is_none()
                    && self.workflows.edge_from.take().is_none()
                    && std::mem::take(&mut self.workflows.marked).is_empty()
                {
                    self.wf_close(cx);
                }
            }
            "h" | "left" => self.wf_move((-1.0, 0.0), cx),
            "l" | "right" => self.wf_move((1.0, 0.0), cx),
            "j" | "down" => self.wf_move((0.0, 1.0), cx),
            "k" | "up" => self.wf_move((0.0, -1.0), cx),
            "enter" | "tab" => {
                let at = self
                    .workflows
                    .ed
                    .as_ref()
                    .map(|ed| (ed.profile, ed.sel.clone()));
                let ends = self.workflows.edge_from.is_some();
                match at {
                    Some((p, Some(sel @ (Sel::Stage(_) | Sel::Group(_))))) if ends => {
                        self.wf_pick(p, sel, cx);
                    }
                    Some((_, Some(_))) if self.wf_editable() => {
                        self.workflows.edge_from = None;
                        self.workflows.dry = None;
                        self.wf_focus(0, false, cx);
                    }
                    Some((_, Some(_))) => self.wf_toggle_preview(cx),
                    _ => self.wf_move((1.0, 0.0), cx),
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }
}

/// What an editor command does.
type Run = fn(&mut TakoApp, &mut Context<TakoApp>);

/// What the editor does for each of its commands, by the command's id (its name, then `:` and
/// its argument when it has one).
const EDITOR_KEYS: [(&str, Run); 21] = [
    ("workflow.add_stage", |a, cx| a.wf_add_menu(cx)),
    ("workflow.add_edge", |a, cx| a.wf_begin_edge(cx)),
    ("workflow.mark", |a, cx| a.wf_mark(cx)),
    ("workflow.group", |a, cx| a.wf_group(cx)),
    ("workflow.ungroup", |a, cx| a.wf_ungroup(cx)),
    ("workflow.delete", |a, cx| a.wf_ask_delete(cx)),
    ("workflow.move:earlier", |a, cx| {
        a.wf_change(cx, |ed| ed.reorder(true));
    }),
    ("workflow.move:later", |a, cx| {
        a.wf_change(cx, |ed| ed.reorder(false));
    }),
    ("workflow.profile:prev", |a, cx| a.wf_turn(-1, cx)),
    ("workflow.profile:next", |a, cx| a.wf_turn(1, cx)),
    ("workflow.same_as_balanced", |a, cx| {
        let same = a
            .workflows
            .ed
            .as_ref()
            .is_some_and(|ed| ed.same_as_balanced(ed.profile));
        a.wf_ask_same(!same, cx);
    }),
    ("workflow.dry_run", |a, cx| a.wf_dry_run(cx)),
    ("workflow.duplicate:global", |a, cx| {
        a.wf_use_template(false, cx);
    }),
    ("workflow.duplicate:project", |a, cx| {
        a.wf_use_template(true, cx);
    }),
    ("workflow.discard_draft", |a, cx| a.wf_ask_discard(cx)),
    ("workflow.undo", |a, cx| a.wf_travel(false, cx)),
    ("workflow.redo", |a, cx| a.wf_travel(true, cx)),
    ("workflow.save", |a, cx| a.wf_save(cx)),
    ("workflow.publish", |a, cx| a.wf_publish(cx)),
    ("workflow.preview_template", |a, cx| a.wf_toggle_preview(cx)),
    ("workflow.builtin_template", |a, cx| a.wf_reset_template(cx)),
];

/// The built-in stage types on offer, in the order a workflow usually has them.
const PALETTE_TYPES: [StageType; 9] = [
    StageType::Analyze,
    StageType::Plan,
    StageType::GenerateTests,
    StageType::Build,
    StageType::Test,
    StageType::Review,
    StageType::Fix,
    StageType::Validate,
    StageType::HumanApproval,
];
