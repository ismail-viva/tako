//! The editor's state and its rules: what is open, which profile and what is selected, whether
//! there are unsaved changes, and every change you can make to a graph. Nothing here draws or
//! talks to takod.
//!
//! A profile without a graph of its own is "the same as Balanced": it shows the Balanced graph
//! and can't be changed until that is switched off, which gives it a copy to change.

use tako_core::role;
use tako_core::workflow::edge::{self, TemplateKind};
use tako_core::workflow::handoff::START;
use tako_core::workflow::{
    Condition, END, Edge, EdgeKind, Graph, Group, Problem, Profile, Stage, StageType, WorkflowDoc,
};
use tako_proto::setup::{WorkflowSaveParams, WorkflowView};

/// What is selected in the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Sel {
    /// A stage, by key (also one inside a group).
    Stage(String),
    /// A group, by key.
    Group(String),
    /// An edge, by its place in the graph's edge list.
    Edge(usize),
}

/// Something that stops the workflow from being published, and where to fix it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Blocker {
    /// The profile whose graph has it.
    pub(crate) profile: Profile,
    /// What is wrong, as a sentence.
    pub(crate) text: String,
    /// What to select to fix it, when it is one thing.
    pub(crate) at: Option<Sel>,
}

/// One open workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Editor {
    /// The definition's id.
    pub(crate) id: String,
    /// The document as it is being edited.
    pub(crate) doc: WorkflowDoc,
    /// The document as takod last stored it.
    saved: WorkflowDoc,
    /// Saves takod hasn't answered yet.
    in_flight: u32,
    /// The profile on show.
    pub(crate) profile: Profile,
    /// What is selected in that profile's graph.
    pub(crate) sel: Option<Sel>,
    /// A built-in workflow: it can be read and duplicated, not changed.
    pub(crate) read_only: bool,
}

/// Why a change wasn't made, as the status line says it.
pub(crate) type Refused = String;

fn title(p: Profile) -> &'static str {
    match p {
        Profile::Economy => "Economy",
        Profile::Balanced => "Balanced",
        Profile::Performance => "Performance",
    }
}

/// A key no stage or group of `g` has: `base`, then `base_2`, `base_3`...
fn fresh_key(g: &Graph, base: &str) -> String {
    let taken = |k: &str| g.stage(k).is_some() || g.group(k).is_some() || k == END || k == START;
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|k| !taken(k))
        .unwrap_or_else(|| base.to_owned())
}

/// A new edge with its kind's built-in template.
fn edge_between(g: &Graph, from: &str, to: &str, kind: EdgeKind, on: Condition) -> Edge {
    let template = if to == END {
        String::new()
    } else {
        edge::default_template(g, kind.into(), from, to)
    };
    Edge {
        kind,
        on,
        template,
        ..Edge::new(from, to)
    }
}

/// Makes the Continue edges of `group` follow its stage order, keeping the template of an edge
/// that still joins the same two stages.
fn relink(g: &mut Graph, group: &str) {
    let Some(members) = g.group(group).map(|x| x.stages.clone()) else {
        return;
    };
    let old: Vec<Edge> = g
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Continue && members.contains(&e.from))
        .cloned()
        .collect();
    g.edges
        .retain(|e| !(e.kind == EdgeKind::Continue && members.contains(&e.from)));
    for pair in members.windows(2) {
        let kept = old.iter().find(|e| e.from == pair[0] && e.to == pair[1]);
        let edge = match kept {
            Some(e) => e.clone(),
            None => edge_between(g, &pair[0], &pair[1], EdgeKind::Continue, Condition::Pass),
        };
        g.edges.push(edge);
    }
}

/// Drops edges that say the same thing twice (same start and condition), keeping the first.
fn dedupe(g: &mut Graph) {
    let mut seen: Vec<(String, Condition, bool)> = Vec::new();
    g.edges.retain(|e| {
        let key = (e.from.clone(), e.on.clone(), e.kind == EdgeKind::Continue);
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });
}

impl Editor {
    /// Opens what `workflow.get` answered.
    ///
    /// # Errors
    ///
    /// When its document doesn't parse.
    pub(crate) fn open(view: &WorkflowView) -> Result<Self, Refused> {
        let doc: WorkflowDoc = WorkflowDoc::from_json(&view.doc.to_string())
            .map_err(|e| format!("{} can't be read: {e}", view.name))?;
        Ok(Self {
            id: view.id.clone(),
            saved: doc.clone(),
            doc,
            in_flight: 0,
            profile: Profile::Balanced,
            sel: None,
            read_only: view.is_builtin,
        })
    }

    /// The graph on show: the profile's own, else the Balanced one.
    pub(crate) fn graph(&self) -> &Graph {
        self.doc.graph_for(self.profile)
    }

    /// Whether `profile` has no graph of its own.
    pub(crate) fn same_as_balanced(&self, profile: Profile) -> bool {
        self.doc.own(profile).is_none()
    }

    /// Whether there are changes takod hasn't stored.
    pub(crate) fn dirty(&self) -> bool {
        self.in_flight > 0 || self.doc != self.saved
    }

    /// The save to send. takod's answer to it is told with [`Self::answered`], and its next
    /// read of the workflow with [`Self::sync`].
    ///
    /// # Errors
    ///
    /// Never in practice: the document is plain data.
    pub(crate) fn save(&mut self) -> Result<WorkflowSaveParams, Refused> {
        let graph = serde_json::to_value(&self.doc).map_err(|e| e.to_string())?;
        self.in_flight += 1;
        Ok(WorkflowSaveParams {
            id: self.id.clone(),
            graph,
        })
    }

    /// takod answered a save, well or not.
    pub(crate) fn answered(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
    }

    /// takod's read of the workflow. It replaces what is being edited unless a save is still
    /// on its way (then the next read does); `force` replaces it anyway, after a save takod
    /// refused or a dropped draft.
    ///
    /// # Errors
    ///
    /// When its document doesn't parse; nothing changes then.
    pub(crate) fn sync(&mut self, view: &WorkflowView, force: bool) -> Result<(), Refused> {
        let doc: WorkflowDoc = WorkflowDoc::from_json(&view.doc.to_string())
            .map_err(|e| format!("{} can't be read: {e}", view.name))?;
        if force {
            self.in_flight = 0;
        }
        if self.in_flight == 0 {
            self.doc = doc.clone();
            self.keep_selection();
        }
        self.saved = doc;
        self.read_only = view.is_builtin;
        Ok(())
    }

    /// Drops a selection that names nothing in the graph on show.
    fn keep_selection(&mut self) {
        let g = self.graph();
        let there = match &self.sel {
            Some(Sel::Stage(k)) => g.stage(k).is_some(),
            Some(Sel::Group(k)) => g.group(k).is_some(),
            Some(Sel::Edge(i)) => *i < g.edges.len(),
            None => true,
        };
        if !there {
            self.sel = None;
        }
    }

    /// Changes the graph on show with `f`.
    ///
    /// # Errors
    ///
    /// For a built-in workflow, and for a profile that is the same as Balanced.
    pub(crate) fn change<R>(&mut self, f: impl FnOnce(&mut Graph) -> R) -> Result<R, Refused> {
        let g = self.graph_mut()?;
        let default =
            |g: &Graph, e: &Edge| edge::default_template(g, e.kind.into(), &e.from, &e.to);
        let tako: Vec<Edge> = g
            .edges
            .iter()
            .filter(|e| e.template.trim() == default(g, e).trim())
            .cloned()
            .collect();
        let out = f(g);
        // Tako's own templates name what the stages pass on, so they follow the change.
        for i in 0..g.edges.len() {
            if tako.contains(&g.edges[i]) {
                g.edges[i].template = default(g, &g.edges[i]);
            }
        }
        self.keep_selection();
        Ok(out)
    }

    /// Shows another profile. The selection goes: it belongs to a graph.
    pub(crate) fn show(&mut self, profile: Profile) {
        if self.profile != profile {
            self.profile = profile;
            self.sel = None;
        }
    }

    /// Makes the profile on show the same as Balanced (`true`: its own graph is dropped) or
    /// gives it its own copy of the Balanced graph (`false`).
    ///
    /// # Errors
    ///
    /// For a built-in workflow, and for Balanced itself.
    pub(crate) fn set_same(&mut self, same: bool) -> Result<(), Refused> {
        self.writable()?;
        if self.profile == Profile::Balanced {
            return Err("Balanced is the graph the others are compared with".to_owned());
        }
        if same != self.same_as_balanced(self.profile) {
            let graph = (!same).then(|| self.doc.balanced.clone());
            self.doc.set(self.profile, graph);
            self.sel = None;
        }
        Ok(())
    }

    fn writable(&self) -> Result<(), Refused> {
        if self.read_only {
            Err("A built-in workflow can't be changed: duplicate it and change the copy".to_owned())
        } else {
            Ok(())
        }
    }

    /// The graph on show, to change.
    fn graph_mut(&mut self) -> Result<&mut Graph, Refused> {
        self.writable()?;
        let profile = self.profile;
        match profile {
            Profile::Balanced => Some(&mut self.doc.balanced),
            Profile::Economy => self.doc.economy.as_mut(),
            Profile::Performance => self.doc.performance.as_mut(),
        }
        .ok_or_else(|| {
            format!(
                "{} is the same as Balanced: switch that off to change it here",
                title(profile)
            )
        })
    }

    /// Everything that can be selected, in the order the arrow keys walk it: each node (a
    /// group, then its stages), then the edges.
    pub(crate) fn items(&self) -> Vec<Sel> {
        let g = self.graph();
        let mut out = Vec::new();
        for node in g.nodes() {
            match g.group(node) {
                Some(group) => {
                    out.push(Sel::Group(group.key.clone()));
                    out.extend(group.stages.iter().cloned().map(Sel::Stage));
                }
                None => out.push(Sel::Stage(node.to_owned())),
            }
        }
        out.extend((0..g.edges.len()).map(Sel::Edge));
        out
    }

    /// Moves the selection one item on (or back), stopping at the ends; with nothing selected
    /// it takes the first (or last).
    pub(crate) fn step(&mut self, back: bool) {
        let items = self.items();
        if items.is_empty() {
            self.sel = None;
            return;
        }
        let at = self
            .sel
            .as_ref()
            .and_then(|s| items.iter().position(|i| i == s));
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => items.len() - 1,
            (Some(i), false) => (i + 1).min(items.len() - 1),
            (Some(i), true) => i.saturating_sub(1),
        };
        self.sel = items.get(next).cloned();
    }

    /// The node the selection stands for: the stage or group itself, a stage's group.
    fn selected_node(&self) -> Option<String> {
        let g = self.graph();
        match self.sel.as_ref()? {
            Sel::Stage(k) => Some(g.node_of(k).to_owned()),
            Sel::Group(k) => Some(k.clone()),
            Sel::Edge(_) => None,
        }
    }

    /// Adds a stage after the selected node, on its pass edge when it has one (A → B becomes
    /// A → new → B); with nothing selected it goes last. The new stage is selected.
    ///
    /// # Errors
    ///
    /// When the graph can't be changed.
    pub(crate) fn add_stage(&mut self) -> Result<String, Refused> {
        let after = self.selected_node();
        let g = self.graph_mut()?;
        let key = fresh_key(g, "stage");
        let mut stage = Stage::new(&key, "New stage", StageType::Custom);
        stage.role = Some(role::DEVELOPER.to_owned());
        let after = after.or_else(|| {
            // The node whose pass edge ends the workflow.
            g.flow()
                .find(|e| e.to == END && e.on == Condition::Pass)
                .map(|e| e.from.clone())
        });
        let place = after
            .as_deref()
            .and_then(|n| {
                let last = g.members(n).last().map(|s| s.key.clone())?;
                g.stages.iter().position(|s| s.key == last)
            })
            .map_or(g.stages.len(), |i| i + 1);
        g.stages.insert(place, stage);
        match after {
            Some(node) => {
                let next = g.edges.iter().position(|e| {
                    e.from == node && e.on == Condition::Pass && e.kind != EdgeKind::Continue
                });
                match next {
                    Some(i) => {
                        let to = std::mem::replace(&mut g.edges[i].to, key.clone());
                        g.edges[i].template =
                            edge::default_template(g, g.edges[i].kind.into(), &node, &key);
                        let out = edge_between(g, &key, &to, EdgeKind::HandOff, Condition::Pass);
                        g.edges.insert(i + 1, out);
                    }
                    None => {
                        let into = edge_between(g, &node, &key, EdgeKind::HandOff, Condition::Pass);
                        g.edges.push(into);
                        g.edges.push(Edge::new(&key, END));
                    }
                }
            }
            None => {
                let into = edge_between(g, START, &key, EdgeKind::HandOff, Condition::Pass);
                g.edges.push(into);
                g.edges.push(Edge::new(&key, END));
            }
        }
        self.sel = Some(Sel::Stage(key.clone()));
        Ok(key)
    }

    /// Adds an edge from node `from` to node `to` (or the end), on the first outcome `from` has
    /// no edge for yet: pass, then fail. The new edge is selected.
    ///
    /// # Errors
    ///
    /// When either end isn't a node, both are the same group's stages, or `from` already has an
    /// edge for passing and one for failing (name a result on one of them instead).
    pub(crate) fn add_edge(&mut self, from: &str, to: &str) -> Result<usize, Refused> {
        let g = self.graph_mut()?;
        let node = |k: &str| g.nodes().contains(&k);
        if !node(from) || !(node(to) || to == END) {
            return Err(
                "An edge joins two stages or groups, or one of them and the end".to_owned(),
            );
        }
        let on = [Condition::Pass, Condition::Fail]
            .into_iter()
            .find(|on| g.next(from, on).is_none())
            .ok_or_else(|| {
                format!(
                    "{} already has an edge for passing and one for failing",
                    g.node_name(from)
                )
            })?;
        let new = edge_between(g, from, to, EdgeKind::HandOff, on);
        g.edges.push(new);
        let at = g.edges.len() - 1;
        self.sel = Some(Sel::Edge(at));
        Ok(at)
    }

    /// Groups `stages`: one role, one agent and one session run them in the order given. The
    /// group takes the first stage's role, the edges of its stages, and a Continue edge between
    /// each two. The group is selected.
    ///
    /// # Errors
    ///
    /// With fewer than two stages, a stage that is already grouped, or a stage that waits for
    /// you (an approval is never part of a group).
    pub(crate) fn group(&mut self, stages: &[String]) -> Result<String, Refused> {
        let g = self.graph_mut()?;
        if stages.len() < 2 {
            return Err("A group needs at least two stages".to_owned());
        }
        for k in stages {
            let Some(s) = g.stage(k) else {
                return Err(format!("There is no stage {k}"));
            };
            if g.group_of(k).is_some() {
                return Err(format!("{} is already in a group", s.name));
            }
            if s.stage_type == StageType::HumanApproval {
                return Err(format!("{} waits for you, so it can't be grouped", s.name));
            }
        }
        let key = fresh_key(g, "group");
        let role = g
            .stage(&stages[0])
            .and_then(|s| s.role.clone())
            .unwrap_or_else(|| role::DEVELOPER.to_owned());
        for s in &mut g.stages {
            if stages.contains(&s.key) {
                s.role = None;
            }
        }
        // Edges between the members go; the rest now start or end at the group.
        g.edges
            .retain(|e| !(stages.contains(&e.from) && stages.contains(&e.to)));
        for e in &mut g.edges {
            if stages.contains(&e.from) {
                e.from.clone_from(&key);
            }
            if stages.contains(&e.to) {
                e.to.clone_from(&key);
            }
        }
        g.groups.push(Group {
            key: key.clone(),
            name: "Group".to_owned(),
            role,
            stages: stages.to_vec(),
        });
        dedupe(g);
        relink(g, &key);
        self.sel = Some(Sel::Group(key.clone()));
        Ok(key)
    }

    /// Takes the group `key` apart: its stages get its role, its Continue edges become
    /// hand-offs, and its other edges go to its first stage and leave from its last.
    ///
    /// # Errors
    ///
    /// When there is no such group.
    pub(crate) fn ungroup(&mut self, key: &str) -> Result<(), Refused> {
        let g = self.graph_mut()?;
        let Some(at) = g.groups.iter().position(|x| x.key == key) else {
            return Err(format!("There is no group {key}"));
        };
        let group = g.groups.remove(at);
        let (first, last) = (group.stages.first().cloned(), group.stages.last().cloned());
        for s in &mut g.stages {
            if group.stages.contains(&s.key) {
                s.role = Some(group.role.clone());
            }
        }
        for i in 0..g.edges.len() {
            if g.edges[i].kind == EdgeKind::Continue && group.stages.contains(&g.edges[i].from) {
                let (from, to) = (g.edges[i].from.clone(), g.edges[i].to.clone());
                g.edges[i] = edge_between(g, &from, &to, EdgeKind::HandOff, Condition::Pass);
                continue;
            }
            if g.edges[i].to == key
                && let Some(first) = &first
            {
                g.edges[i].to.clone_from(first);
            }
            if g.edges[i].from == key
                && let Some(last) = &last
            {
                g.edges[i].from.clone_from(last);
            }
        }
        self.sel = first.map(Sel::Stage);
        Ok(())
    }

    /// Deletes what is selected. A stage's incoming edges go on to where it went when it
    /// passed, so the workflow stays joined; a group goes with its stages; an edge just goes.
    ///
    /// # Errors
    ///
    /// With nothing selected, or when the last stage would go.
    pub(crate) fn delete(&mut self) -> Result<(), Refused> {
        let Some(sel) = self.sel.clone() else {
            return Err("Select a stage, a group or an edge first".to_owned());
        };
        let g = self.graph_mut()?;
        match sel {
            Sel::Edge(i) => {
                if i < g.edges.len() {
                    g.edges.remove(i);
                }
            }
            Sel::Group(key) => {
                let members = g.group(&key).map(|x| x.stages.clone()).unwrap_or_default();
                if members.len() >= g.stages.len() {
                    return Err("A workflow needs at least one stage".to_owned());
                }
                g.edges
                    .retain(|e| !(e.kind == EdgeKind::Continue && members.contains(&e.from)));
                g.groups.retain(|x| x.key != key);
                g.stages.retain(|s| !members.contains(&s.key));
                for s in &mut g.stages {
                    s.inputs.retain(|i| !members.contains(i));
                }
                bridge(g, &key);
            }
            Sel::Stage(key) => {
                if g.stages.len() <= 1 {
                    return Err("A workflow needs at least one stage".to_owned());
                }
                let group = g.group_of(&key).map(|x| x.key.clone());
                g.stages.retain(|s| s.key != key);
                for s in &mut g.stages {
                    s.inputs.retain(|i| *i != key);
                }
                match group {
                    Some(group) => {
                        if let Some(x) = g.groups.iter_mut().find(|x| x.key == group) {
                            x.stages.retain(|k| *k != key);
                        }
                        g.edges.retain(|e| {
                            !(e.kind == EdgeKind::Continue && (e.from == key || e.to == key))
                        });
                        // One stage is no group: it stands alone again, with the group's role.
                        if g.group(&group).is_some_and(|x| x.stages.len() < 2) {
                            let left = g.groups.iter().position(|x| x.key == group);
                            if let Some(left) = left {
                                let x = g.groups.remove(left);
                                if let Some(only) = x.stages.first() {
                                    for s in &mut g.stages {
                                        if s.key == *only {
                                            s.role = Some(x.role.clone());
                                        }
                                    }
                                    for e in &mut g.edges {
                                        if e.from == x.key {
                                            e.from.clone_from(only);
                                        }
                                        if e.to == x.key {
                                            e.to.clone_from(only);
                                        }
                                    }
                                }
                            }
                        } else {
                            relink(g, &group);
                        }
                    }
                    None => bridge(g, &key),
                }
            }
        }
        self.sel = None;
        Ok(())
    }

    /// Moves the selected stage one place earlier (`up`) or later: inside its group, in the
    /// group's order (its Continue edges follow); otherwise among the nodes as they are listed.
    ///
    /// # Errors
    ///
    /// With no stage or group selected.
    pub(crate) fn reorder(&mut self, up: bool) -> Result<(), Refused> {
        let sel = self.sel.clone();
        let g = self.graph_mut()?;
        let key = match &sel {
            Some(Sel::Stage(k) | Sel::Group(k)) => k.clone(),
            _ => return Err("Select a stage or a group to move".to_owned()),
        };
        if let (Some(Sel::Stage(_)), Some(group)) = (&sel, g.group_of(&key).map(|x| x.key.clone()))
        {
            if let Some(x) = g.groups.iter_mut().find(|x| x.key == group) {
                let Some(i) = x.stages.iter().position(|k| *k == key) else {
                    return Ok(());
                };
                let j = if up { i.checked_sub(1) } else { Some(i + 1) };
                if let Some(j) = j.filter(|j| *j < x.stages.len()) {
                    x.stages.swap(i, j);
                }
            }
            relink(g, &group);
            return Ok(());
        }
        let nodes: Vec<String> = g.nodes().into_iter().map(str::to_owned).collect();
        let Some(i) = nodes.iter().position(|n| *n == key) else {
            return Ok(());
        };
        let j = if up { i.checked_sub(1) } else { Some(i + 1) };
        let Some(j) = j.filter(|j| *j < nodes.len()) else {
            return Ok(());
        };
        let mut order = nodes;
        order.swap(i, j);
        // Lay the stages out again by node order; a group's stages keep their own order.
        let mut stages = Vec::with_capacity(g.stages.len());
        for node in &order {
            let members: Vec<String> = match g.group(node) {
                Some(x) => x.stages.clone(),
                None => vec![node.clone()],
            };
            for k in members {
                if let Some(s) = g.stage(&k) {
                    stages.push(s.clone());
                }
            }
        }
        if stages.len() == g.stages.len() {
            g.stages = stages;
        }
        Ok(())
    }

    /// Everything that stops publishing, Balanced first. `roles` and `kinds` are the codes of
    /// the roles and of your stage types that exist and aren't archived.
    pub(crate) fn blockers(&self, roles: &[String], kinds: &[String]) -> Vec<Blocker> {
        let mut out: Vec<Blocker> = self
            .doc
            .problems()
            .into_iter()
            .map(|p| Blocker {
                profile: p.profile,
                at: locate(self.doc.graph_for(p.profile), &p.problem),
                text: sentence(&p.problem.to_string()),
            })
            .collect();
        for profile in [Profile::Balanced, Profile::Economy, Profile::Performance] {
            let Some(g) = self.doc.own(profile) else {
                continue;
            };
            for role in g.roles() {
                if !roles.iter().any(|r| r == role) {
                    let at = g
                        .groups
                        .iter()
                        .find(|x| x.role == role)
                        .map(|x| Sel::Group(x.key.clone()))
                        .or_else(|| {
                            g.stages
                                .iter()
                                .find(|s| s.role.as_deref() == Some(role))
                                .map(|s| Sel::Stage(s.key.clone()))
                        });
                    out.push(Blocker {
                        profile,
                        text: format!("There is no role \"{role}\"."),
                        at,
                    });
                }
            }
            for kind in g.kinds() {
                if !kinds.iter().any(|k| k == kind) {
                    out.push(Blocker {
                        profile,
                        text: format!("There is no stage type \"{kind}\"."),
                        at: g
                            .stages
                            .iter()
                            .find(|s| s.kind.as_deref() == Some(kind))
                            .map(|s| Sel::Stage(s.key.clone())),
                    });
                }
            }
        }
        out
    }

    /// Goes to a blocker: its profile, with what it names selected.
    pub(crate) fn jump(&mut self, to: &Blocker) {
        self.profile = to.profile;
        self.sel.clone_from(&to.at);
    }
}

/// After node `gone` left: edges into it go on to where it went on pass (unless they would
/// then loop on themselves or repeat an edge), and its own edges go.
fn bridge(g: &mut Graph, gone: &str) {
    let onward = g
        .edges
        .iter()
        .find(|e| e.from == gone && e.on == Condition::Pass && e.kind != EdgeKind::Continue)
        .map(|e| e.to.clone());
    g.edges.retain(|e| e.from != gone);
    match onward {
        Some(to) => {
            for i in 0..g.edges.len() {
                if g.edges[i].to == gone {
                    g.edges[i].to.clone_from(&to);
                    let (from, kind) = (g.edges[i].from.clone(), g.edges[i].kind);
                    g.edges[i].template = if to == END {
                        String::new()
                    } else {
                        edge::default_template(g, TemplateKind::from(kind), &from, &to)
                    };
                }
            }
            g.edges
                .retain(|e| e.from != e.to || e.on != Condition::Pass);
        }
        None => g.edges.retain(|e| e.to != gone),
    }
    dedupe(g);
}

/// A problem as a sentence: a capital first and a full stop.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    };
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// What to select for `problem` in `g`, when it names one stage, group or edge.
fn locate(g: &Graph, problem: &Problem) -> Option<Sel> {
    let node = |k: &str| {
        if g.group(k).is_some() {
            Some(Sel::Group(k.to_owned()))
        } else if g.stage(k).is_some() {
            Some(Sel::Stage(k.to_owned()))
        } else {
            None
        }
    };
    // A problem names an edge's ends by key or as they are shown.
    let is = |key: &str, said: &str| key == said || g.node_name(key) == said;
    let edge = |from: &str, to: &str| {
        g.edges
            .iter()
            .position(|e| is(&e.from, from) && is(&e.to, to))
            .map(Sel::Edge)
    };
    match problem {
        Problem::BadKey(k)
        | Problem::DuplicateKey(k)
        | Problem::EmptyName(k)
        | Problem::TooManyRetries(k)
        | Problem::ZeroTimeout(k)
        | Problem::SkipNotOptional(k)
        | Problem::BadApprovalGate(k)
        | Problem::ApprovalInGroup(k)
        | Problem::NoRole(k)
        | Problem::MemberRole(k)
        | Problem::BadKind(k)
        | Problem::SmallGroup(k)
        | Problem::StageInTwoGroups(k)
        | Problem::EdgeInsideGroup(k)
        | Problem::NoOpenTemplate(k)
        | Problem::NoPassEdge(k)
        | Problem::Unreachable(k)
        | Problem::NoWayToEnd(k)
        | Problem::UnboundedLoop(k) => node(k),
        Problem::BadRole { node: k, .. }
        | Problem::BadOutput { stage: k, .. }
        | Problem::DuplicateOutput { stage: k, .. }
        | Problem::BadOpenTemplate { stage: k, .. } => node(k),
        Problem::EmptyResult(from) => g
            .edges
            .iter()
            .position(|e| {
                e.from == *from && matches!(&e.on, Condition::Result(n) if n.trim().is_empty())
            })
            .map(Sel::Edge),
        Problem::DuplicateEdge { from, on } => g
            .edges
            .iter()
            .rposition(|e| e.from == *from && e.on == *on)
            .map(Sel::Edge),
        Problem::BadContinue { from, to }
        | Problem::BadTries { from, to }
        | Problem::NoTemplate { from, to }
        | Problem::BadTemplate { from, to, .. } => edge(from, to),
        Problem::MissingContinue { group, .. } => node(group),
        Problem::UnknownKey { .. }
        | Problem::UnsupportedFormat(_)
        | Problem::NoStages
        | Problem::NoStart
        | Problem::BadStart
        | Problem::FromEnd => None,
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn staged(key: &str, name: &str, kind: StageType, role: &str) -> Stage {
        let mut s = Stage::new(key, name, kind);
        s.role = Some(role.to_owned());
        s
    }

    /// Plan → Build → Test, each with its own role.
    fn doc() -> WorkflowDoc {
        WorkflowDoc::new(Graph::sequential(vec![
            staged("plan", "Plan", StageType::Plan, "developer"),
            staged("build", "Build", StageType::Build, "developer"),
            staged("test", "Test", StageType::Test, "tester"),
        ]))
    }

    fn view(doc: &WorkflowDoc, builtin: bool) -> WorkflowView {
        WorkflowView {
            id: "wf1".into(),
            name: "Ours".into(),
            is_builtin: builtin,
            doc: serde_json::to_value(doc).unwrap(),
            ..WorkflowView::default()
        }
    }

    fn open() -> Editor {
        Editor::open(&view(&doc(), false)).unwrap()
    }

    fn roles() -> Vec<String> {
        vec!["developer".into(), "tester".into(), "lead".into()]
    }

    fn valid(e: &Editor) {
        assert_eq!(e.blockers(&roles(), &[]), [], "{:#?}", e.doc);
    }

    #[test]
    fn the_selection_walks_nodes_then_edges_and_belongs_to_a_profile() {
        let mut e = open();
        assert_eq!(e.sel, None);
        e.step(false);
        assert_eq!(e.sel, Some(Sel::Stage("plan".into())));
        e.step(true);
        assert_eq!(
            e.sel,
            Some(Sel::Stage("plan".into())),
            "it stops at the start"
        );
        for _ in 0..3 {
            e.step(false);
        }
        assert_eq!(e.sel, Some(Sel::Edge(0)));
        for _ in 0..9 {
            e.step(false);
        }
        assert_eq!(e.sel, Some(Sel::Edge(3)), "and at the end");
        e.show(Profile::Economy);
        assert_eq!(e.sel, None);
        e.step(true);
        assert_eq!(e.sel, Some(Sel::Edge(3)));
    }

    #[test]
    fn unsaved_changes_show_until_takod_has_them() {
        let mut e = open();
        assert!(!e.dirty());
        e.add_stage().unwrap();
        assert!(e.dirty());
        let sent = e.save().unwrap();
        assert_eq!(sent.id, "wf1");
        assert_eq!(sent.graph["format"], 2);
        // A change made while the save is on its way is kept when takod's read of the first
        // one comes back, and is still unsaved.
        let first = view(&e.doc, false);
        e.add_stage().unwrap();
        e.sel = Some(Sel::Stage("stage_2".into()));
        let second = e.save().unwrap();
        e.answered();
        e.sync(&first, false).unwrap();
        assert_eq!(e.graph().stages.len(), 5);
        assert_eq!(e.sel, Some(Sel::Stage("stage_2".into())));
        assert!(e.dirty());
        e.answered();
        let mut stored = view(&e.doc, false);
        stored.doc = second.graph;
        e.sync(&stored, false).unwrap();
        assert!(!e.dirty());

        // With nothing on its way, takod's read wins, and a selection it no longer has goes.
        e.sync(&view(&doc(), false), false).unwrap();
        assert_eq!((e.graph().stages.len(), &e.sel), (3, &None));
        // So does a forced one, after a save takod refused.
        e.add_stage().unwrap();
        e.save().unwrap();
        e.sync(&view(&doc(), false), true).unwrap();
        assert!(!e.dirty());
        assert_eq!(e.graph().stages.len(), 3);
    }

    #[test]
    fn a_profile_is_the_same_as_balanced_until_it_gets_its_own_graph() {
        let mut e = open();
        assert!(!e.same_as_balanced(Profile::Balanced));
        assert!(e.set_same(true).is_err(), "Balanced always has a graph");
        e.show(Profile::Economy);
        assert!(e.same_as_balanced(Profile::Economy));
        assert_eq!(e.graph(), &e.doc.balanced);
        let err = e.add_stage().unwrap_err();
        assert!(err.contains("Economy is the same as Balanced"), "{err}");
        assert!(!e.dirty());

        e.set_same(false).unwrap();
        assert!(!e.same_as_balanced(Profile::Economy) && e.dirty());
        e.sel = Some(Sel::Stage("test".into()));
        e.delete().unwrap();
        assert_eq!(e.change(|g| g.stages.len()), Ok(2));
        assert_eq!(e.doc.balanced.stages.len(), 3, "Balanced is untouched");
        valid(&e);

        e.set_same(true).unwrap();
        assert!(e.same_as_balanced(Profile::Economy));
        assert!(!e.dirty(), "back to what is stored");
    }

    #[test]
    fn a_built_in_workflow_is_read_only() {
        let mut e = Editor::open(&view(&doc(), true)).unwrap();
        for err in [
            e.add_stage().map(drop),
            e.add_edge("plan", "test").map(drop),
            e.group(&["plan".into(), "build".into()]).map(drop),
            e.set_same(false),
        ] {
            assert!(err.unwrap_err().contains("duplicate it"));
        }
        e.step(false);
        assert!(e.delete().is_err() && e.reorder(false).is_err());
        assert!(!e.dirty());
    }

    #[test]
    fn a_new_stage_goes_onto_the_pass_edge_of_the_selected_node() {
        let mut e = open();
        e.sel = Some(Sel::Stage("plan".into()));
        let key = e.add_stage().unwrap();
        assert_eq!(e.sel, Some(Sel::Stage(key.clone())));
        let g = e.graph();
        let keys: Vec<&str> = g.stages.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["plan", "stage", "build", "test"]);
        assert_eq!(g.goes("plan", &Condition::Pass).as_deref(), Some("stage"));
        assert_eq!(g.goes("stage", &Condition::Pass).as_deref(), Some("build"));
        valid(&e);
        // With nothing selected it goes last, before the end.
        e.sel = None;
        let last = e.add_stage().unwrap();
        assert_eq!(last, "stage_2");
        let g = e.graph();
        assert_eq!(g.goes("test", &Condition::Pass).as_deref(), Some("stage_2"));
        assert_eq!(g.goes("stage_2", &Condition::Pass).as_deref(), Some(END));
        valid(&e);
    }

    #[test]
    fn an_edge_takes_the_first_free_outcome() {
        let mut e = open();
        let at = e.add_edge("test", "build").unwrap();
        assert_eq!(e.sel, Some(Sel::Edge(at)));
        let edge = &e.graph().edges[at];
        assert_eq!(
            (edge.on.clone(), edge.kind),
            (Condition::Fail, EdgeKind::HandOff)
        );
        assert!(!edge.template.is_empty());
        // A way back with no limit is the one thing left to fix, and the bar points at it.
        let blockers = e.blockers(&roles(), &[]);
        assert_eq!(blockers.len(), 1, "{blockers:?}");
        assert!(blockers[0].text.ends_with('.'));
        let err = e.add_edge("test", "plan").unwrap_err();
        assert!(err.contains("Test already has an edge for passing and one for failing"));
        assert!(e.add_edge("test", "nowhere").is_err());
    }

    #[test]
    fn grouping_and_ungrouping_keep_the_workflow_joined() {
        let mut e = open();
        assert!(e.group(&["plan".into()]).is_err());
        let key = e.group(&["plan".into(), "build".into()]).unwrap();
        assert_eq!(e.sel, Some(Sel::Group(key.clone())));
        let g = e.graph();
        assert_eq!(g.group(&key).unwrap().role, "developer");
        assert!(g.stage("plan").unwrap().role.is_none());
        assert_eq!(g.start(), Some(key.as_str()));
        assert_eq!(g.goes(&key, &Condition::Pass).as_deref(), Some("test"));
        assert_eq!(g.continues("plan").map(|e| e.to.as_str()), Some("build"));
        valid(&e);
        assert_eq!(
            e.items()[..3],
            [
                Sel::Group(key.clone()),
                Sel::Stage("plan".into()),
                Sel::Stage("build".into())
            ]
        );
        assert!(e.group(&["build".into(), "test".into()]).is_err());

        // Inside a group the order is the group's, and its Continue edge follows.
        e.sel = Some(Sel::Stage("build".into()));
        e.reorder(true).unwrap();
        let g = e.graph();
        assert_eq!(g.group(&key).unwrap().stages, ["build", "plan"]);
        assert_eq!(g.continues("build").map(|e| e.to.as_str()), Some("plan"));
        valid(&e);
        e.reorder(false).unwrap();

        e.ungroup(&key).unwrap();
        let g = e.graph();
        assert!(g.groups.is_empty());
        assert_eq!(g.stage("build").unwrap().role.as_deref(), Some("developer"));
        assert_eq!(g.start(), Some("plan"));
        assert_eq!(g.goes("plan", &Condition::Pass).as_deref(), Some("build"));
        assert_eq!(g.goes("build", &Condition::Pass).as_deref(), Some("test"));
        valid(&e);
    }

    #[test]
    fn deleting_bridges_the_gap_and_never_takes_the_last_stage() {
        let mut e = open();
        e.sel = Some(Sel::Stage("build".into()));
        e.delete().unwrap();
        assert_eq!(e.sel, None);
        assert_eq!(
            e.graph().goes("plan", &Condition::Pass).as_deref(),
            Some("test")
        );
        valid(&e);

        // A group goes with its stages; one stage left of a group stands alone again.
        let mut e = open();
        let key = e.group(&["plan".into(), "build".into()]).unwrap();
        e.sel = Some(Sel::Stage("plan".into()));
        e.delete().unwrap();
        let g = e.graph();
        assert!(g.groups.is_empty());
        assert_eq!(g.stage("build").unwrap().role.as_deref(), Some("developer"));
        assert_eq!(g.start(), Some("build"));
        valid(&e);

        let mut e = open();
        e.group(&["plan".into(), "build".into()]).unwrap();
        e.sel = Some(Sel::Group(key));
        e.delete().unwrap();
        assert_eq!(e.graph().start(), Some("test"));
        valid(&e);
        e.sel = Some(Sel::Stage("test".into()));
        assert!(e.delete().unwrap_err().contains("at least one stage"));

        let mut e = open();
        e.sel = Some(Sel::Edge(1));
        e.delete().unwrap();
        let blockers = e.blockers(&roles(), &[]);
        assert!(!blockers.is_empty());
    }

    #[test]
    fn moving_a_node_changes_only_the_order_it_is_listed_in() {
        let mut e = open();
        e.sel = Some(Sel::Stage("test".into()));
        e.reorder(true).unwrap();
        let keys: Vec<&str> = e.graph().stages.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["plan", "test", "build"]);
        assert_eq!(
            e.graph().goes("plan", &Condition::Pass).as_deref(),
            Some("build")
        );
        e.reorder(true).unwrap();
        e.reorder(true).unwrap();
        let keys: Vec<&str> = e.graph().stages.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["test", "plan", "build"]);
        valid(&e);
    }

    #[test]
    fn blockers_name_their_profile_and_what_to_select() {
        // An edge without a template, in a profile's own graph.
        let mut e = open();
        e.show(Profile::Performance);
        e.set_same(false).unwrap();
        e.doc.performance.as_mut().unwrap().edges[1].template = String::new();
        let found = e.blockers(&roles(), &[]);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].text.contains("has no template"), "{found:#?}");
        assert_eq!(
            (found[0].profile, found[0].at.clone()),
            (Profile::Performance, Some(Sel::Edge(1)))
        );
        e.show(Profile::Balanced);
        e.jump(&found[0].clone());
        assert_eq!(
            (e.profile, &e.sel),
            (Profile::Performance, &Some(Sel::Edge(1)))
        );

        let mut e = open();
        e.doc.balanced.stages[1].name = String::new();
        e.doc.balanced.stages[2].role = Some("auditor".into());
        e.doc.balanced.stages[0].stage_type = StageType::Custom;
        e.doc.balanced.stages[0].kind = Some("spike".into());
        let found = e.blockers(&roles(), &[]);
        let at = |text: &str| {
            found
                .iter()
                .find(|b| b.text.contains(text))
                .map(|b| (b.profile, b.at.clone()))
                .unwrap_or_else(|| panic!("{text} in {found:#?}"))
        };
        assert_eq!(
            at("no role \"auditor\""),
            (Profile::Balanced, Some(Sel::Stage("test".into())))
        );
        assert_eq!(
            at("no stage type \"spike\""),
            (Profile::Balanced, Some(Sel::Stage("plan".into())))
        );
        assert_eq!(
            at("needs a name"),
            (Profile::Balanced, Some(Sel::Stage("build".into())))
        );
        // Known roles and types are no blockers.
        let roles = [roles(), vec!["auditor".into()]].concat();
        let found = e.blockers(&roles, &["spike".into()]);
        assert!(found.iter().all(|b| !b.text.contains("There is no")));
    }
}
