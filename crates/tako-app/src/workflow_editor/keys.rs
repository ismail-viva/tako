//! What you can do in the workflow editor, by key and by click.
//!
//! In the graph: h j k l or the arrows move the selection, Enter or Tab goes to the inspector,
//! a adds a stage, e starts an edge (move to where it ends, Enter), Space marks a stage and g
//! groups the marked ones, G ungroups, x deletes (asks first), Alt with an arrow moves a stage
//! or group, [ and ] change the profile, = makes the profile the same as Balanced or gives it
//! its own graph, t runs the dry run, Ctrl+Enter (Cmd+Enter on a Mac) publishes, u and U
//! duplicate the workflow, X drops the draft, Esc goes back to the list.
//!
//! In the inspector: j k or Tab pick a field, h l change it, Enter types into a text field
//! (`{{` lists the placeholders a template can hold, Tab completes one, Shift+Enter is a new
//! line, Enter saves, Esc drops the text), p shows a template as its receiver reads it, r
//! puts Tako's own template back, Esc goes back to the graph.

use gpui::{Context, Keystroke};
use tako_core::workflow::edge;
use tako_core::workflow::{Profile, StageType};

use super::fields::{self, Field, Kind, Lists};
use super::layout;
use super::model::{Editor, Sel};
use crate::app::TakoApp;
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::flow::layout::{Rect, toward};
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

/// Where each selectable thing is, for moving the selection by direction.
fn places(ed: &Editor) -> Vec<(Sel, Rect)> {
    let g = ed.graph();
    let plan = layout::plan(g);
    ed.items()
        .into_iter()
        .filter_map(|sel| {
            let rect = match &sel {
                Sel::Stage(key) => plan.stage(key)?,
                // A frame's heading, so its stages lie below it.
                Sel::Group(key) => {
                    let frame = plan.group(key)?;
                    Rect { h: 20.0, ..frame }
                }
                Sel::Edge(i) => plan.wires.get(*i)?.badge_rect(layout::BADGE),
            };
            Some((sel, rect))
        })
        .collect()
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
            })
            .unwrap_or_default()
    }

    /// The field of the inspector that has the keys.
    pub(crate) fn wf_field(&self) -> Option<Field> {
        let ed = self.workflows.ed.as_ref()?;
        let all = fields::fields(ed.graph(), ed.sel.as_ref()?);
        all.get(self.workflows.field.min(all.len().saturating_sub(1)))
            .copied()
    }

    /// Changes the open workflow with `f` and saves the draft; a change the editor refuses is
    /// said in a toast.
    pub(crate) fn wf_change(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Editor) -> Result<(), String>,
    ) {
        let Some(ed) = self.workflows.ed.as_mut() else {
            return;
        };
        let before = ed.doc.clone();
        let saved = f(ed).and_then(|()| {
            if ed.doc == before {
                Ok(None)
            } else {
                ed.save().map(Some)
            }
        });
        match saved {
            Ok(Some(params)) => {
                if let Some(open) = self.workflows.open.as_mut() {
                    open.is_draft = true;
                }
                self.workflows.dry = None;
                self.wf_send(Request::Workflow(Call::Save(params)), cx);
            }
            Ok(None) => {}
            Err(e) => self.toast(e, cx),
        }
        // What a change selects (a new stage, a new group) comes into view.
        self.workflows.canvas.follow(1);
        cx.notify();
    }

    /// A click on a stage, a group or an edge. While an edge is being added, a click on a
    /// stage or group ends it there.
    pub(crate) fn wf_pick(&mut self, sel: Sel, cx: &mut Context<Self>) {
        self.workflows.typing = None;
        self.workflows.editing = true;
        self.workflows.inspecting = false;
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
        self.workflows.dry = None;
        if let Some(ed) = self.workflows.ed.as_mut() {
            ed.show(profile);
        }
        cx.notify();
    }

    /// Makes the profile on show the same as Balanced, or gives it its own graph.
    pub(crate) fn wf_same(&mut self, same: bool, cx: &mut Context<Self>) {
        self.wf_settle();
        self.wf_change(cx, |ed| ed.set_same(same));
    }

    /// Adds a stage after what is selected, of `kind` when one is given.
    pub(crate) fn wf_add_stage(&mut self, kind: Option<Kind>, cx: &mut Context<Self>) {
        self.workflows.inspecting = false;
        self.workflows.field = 0;
        self.wf_change(cx, |ed| {
            let key = ed.add_stage()?;
            if let Some(kind) = kind {
                ed.change(|g| {
                    if let Some(s) = g.stages.iter_mut().find(|s| s.key == key) {
                        kind.set(s);
                        s.name = kind.name();
                    }
                    g.fill_templates();
                })?;
            }
            Ok(())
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
            None => self.toast(
                "Select the stage or group the edge starts from first".into(),
                cx,
            ),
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

    /// Asks before deleting what is selected; an edge goes at once.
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
                "The edges into it go on to where it went. The draft keeps the change until you publish or drop it.",
            ),
            Some(Sel::Group(key)) => (
                g.group(key).map(|x| x.name.clone()),
                "Its stages go with it, and the edges into it go on to where it went. The draft keeps the change until you publish or drop it.",
            ),
            Some(Sel::Edge(_)) => {
                self.wf_delete(cx);
                return;
            }
            None => {
                self.toast("Select a stage, a group or an edge first".into(), cx);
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

    /// Runs the dry run of the graph on show.
    pub(crate) fn wf_dry_run(&mut self, cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        let params = tako_proto::setup::WorkflowDryRunParams {
            id: ed.id.clone(),
            profile: Some(ed.profile.as_str().to_owned()),
        };
        self.wf_send(Request::WorkflowDryRun(params), cx);
    }

    /// Publishes the draft, or says what stops it.
    pub(crate) fn wf_publish(&mut self, cx: &mut Context<Self>) {
        let lists = self.wf_lists();
        let Some(ed) = self.workflows.ed.as_ref() else {
            return;
        };
        if ed.read_only {
            self.toast(
                "A built-in workflow is already published: duplicate it to change it".into(),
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
        self.wf_send(Request::Workflow(Call::Publish(id)), cx);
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
        self.workflows.canvas.follow(1);
        self.wf_settle();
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

    /// Gives the inspector's field number `i` the keys; a text field starts being typed.
    pub(crate) fn wf_focus(&mut self, i: usize, edit: bool, cx: &mut Context<Self>) {
        self.workflows.typing = None;
        self.workflows.editing = true;
        self.workflows.inspecting = true;
        self.workflows.field = i;
        self.settings_ui.reveal.follow(1);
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
        if ed.read_only || ed.same_as_balanced(ed.profile) && ed.profile != Profile::Balanced {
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
        self.settings_ui.reveal.follow(1);
        self.workflows.text.follow(1);
        cx.notify();
    }

    /// Writes the typed text into its field.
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

    /// Moves the selection one way (one of the four axes).
    fn wf_move(&mut self, dir: (f32, f32), cx: &mut Context<Self>) {
        let Some(ed) = self.workflows.ed.as_mut() else {
            return;
        };
        let all = places(ed);
        let at = ed
            .sel
            .as_ref()
            .and_then(|sel| all.iter().position(|(s, _)| s == sel));
        match at {
            Some(at) => {
                let rects: Vec<Rect> = all.iter().map(|(_, r)| *r).collect();
                match toward(&rects, at, dir) {
                    Some(to) => ed.sel = Some(all[to].0.clone()),
                    // Nothing lies that way: along the row, go on in its order.
                    None if dir.1 == 0.0 => ed.step(dir.0 < 0.0),
                    None => {}
                }
            }
            None => ed.step(dir.0 < 0.0 || dir.1 < 0.0),
        }
        self.workflows.field = 0;
        self.workflows.preview = false;
        self.workflows.canvas.follow(1);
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
        // and go on as usual, so a field left open never holds the keyboard. Publishing would
        // drop the text, so that key keeps it first.
        let command = m.platform || m.control;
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
        let at = self.workflows.field.min(count - 1);
        let field = self.wf_field();
        let m = ks.modifiers;
        match (ks.key.as_str(), m.shift) {
            ("escape", _) => {
                self.workflows.inspecting = false;
                self.workflows.preview = false;
            }
            ("tab", false) | ("j" | "down", _) => {
                self.workflows.field = (at + 1) % count;
                self.workflows.preview = false;
                self.settings_ui.reveal.follow(1);
            }
            ("tab", true) | ("k" | "up", _) => {
                self.workflows.field = (at + count - 1) % count;
                self.workflows.preview = false;
                self.settings_ui.reveal.follow(-1);
            }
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
            ("enter" | "space", _) => match field {
                Some(f) if f.text() => self.wf_type(cx),
                Some(f) => self.wf_step(f, false, cx),
                None => {}
            },
            ("p", _) if field.is_some_and(Field::template) => {
                self.workflows.preview = !self.workflows.preview;
            }
            ("r", _) if field.is_some_and(Field::template) => self.wf_builtin_template(cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// A key in the editor; true when it was used.
    pub(crate) fn editor_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.workflows.typing.is_some() && self.wf_typing_key(ks, cx) {
            return true;
        }
        let m = ks.modifiers;
        if (m.platform || m.control) && ks.key == "enter" {
            self.wf_publish(cx);
            return true;
        }
        if m.platform || m.control {
            return false;
        }
        // What the key types (G, X, [), else its name (enter, left).
        let typed = crate::keys::plain_key(ks).unwrap_or_else(|| ks.key.clone());
        let k = typed.as_str();
        if self.workflows.inspecting && self.wf_inspector_key(ks, cx) {
            return true;
        }
        let profile = self.workflows.ed.as_ref().map(|ed| ed.profile);
        let turn = |by: usize| {
            let at = PROFILES
                .iter()
                .position(|p| Some(*p) == profile)
                .unwrap_or(1);
            PROFILES[(at + by) % PROFILES.len()]
        };
        match (k, m.alt) {
            ("escape", _) => {
                if self.workflows.edge_from.take().is_none()
                    && std::mem::take(&mut self.workflows.marked).is_empty()
                {
                    self.wf_close(cx);
                }
            }
            ("left" | "up", true) => self.wf_change(cx, |ed| ed.reorder(true)),
            ("right" | "down", true) => self.wf_change(cx, |ed| ed.reorder(false)),
            ("h" | "left", false) => self.wf_move((-1.0, 0.0), cx),
            ("l" | "right", false) => self.wf_move((1.0, 0.0), cx),
            ("j" | "down", false) => self.wf_move((0.0, 1.0), cx),
            ("k" | "up", false) => self.wf_move((0.0, -1.0), cx),
            ("enter" | "tab", _) => {
                let sel = self.workflows.ed.as_ref().and_then(|ed| ed.sel.clone());
                match (sel, self.workflows.edge_from.is_some()) {
                    (Some(sel @ (Sel::Stage(_) | Sel::Group(_))), true) => self.wf_pick(sel, cx),
                    (Some(_), _) => {
                        self.workflows.edge_from = None;
                        self.workflows.inspecting = true;
                        self.workflows.field = 0;
                    }
                    (None, _) => self.wf_move((1.0, 0.0), cx),
                }
            }
            ("a", _) => self.wf_add_stage(None, cx),
            ("e", _) => self.wf_begin_edge(cx),
            ("space", _) => self.wf_mark(cx),
            ("g", _) => self.wf_group(cx),
            ("G", _) => self.wf_ungroup(cx),
            ("x", _) => self.wf_ask_delete(cx),
            ("[", _) => self.wf_show(turn(PROFILES.len() - 1), cx),
            ("]", _) => self.wf_show(turn(1), cx),
            ("=", _) => {
                let same = self
                    .workflows
                    .ed
                    .as_ref()
                    .is_some_and(|ed| ed.same_as_balanced(ed.profile));
                self.wf_same(!same, cx);
            }
            ("t", _) => self.wf_dry_run(cx),
            ("u", _) => self.wf_use_template(false, cx),
            ("U", _) => self.wf_use_template(true, cx),
            ("X", _) => self.wf_ask_discard(cx),
            _ => return false,
        }
        cx.notify();
        true
    }
}

/// The built-in stage types the palette offers, in the order a workflow usually has them.
pub(crate) const PALETTE_TYPES: [StageType; 7] = [
    StageType::Analyze,
    StageType::Plan,
    StageType::Build,
    StageType::Test,
    StageType::Review,
    StageType::Validate,
    StageType::HumanApproval,
];
