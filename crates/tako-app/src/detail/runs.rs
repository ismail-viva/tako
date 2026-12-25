//! The task page's tabs, selection and keys, and what you can do to a stage: Retry (r),
//! Reassign (R), Skip (optional stages, >), Resume (u), Approve (a) and Send back (x). Retry and
//! reassign ask first while an attempt is still going, since its work is lost.

use gpui::{Context, Keystroke};
use serde_json::Value;
use tako_proto::detail::{Detail, StageActionParams};

use super::graph;
use super::stage::{self, Panel};
use crate::app::TakoApp;
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::flow::Graph;
use crate::flow::layout::{Direction, plan, toward};
use crate::keys::{FIRST, LAST, list_step};

/// The page's tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// Goal, criteria, results, notes.
    #[default]
    Overview,
    /// The workflow's graph.
    Run,
    /// The delivery's graph.
    Delivery,
    /// Every commit, per workspace.
    Git,
    /// What happened.
    Activity,
}

impl Tab {
    /// The tab bar's order.
    pub(crate) const ALL: [Self; 5] = [
        Self::Overview,
        Self::Run,
        Self::Delivery,
        Self::Git,
        Self::Activity,
    ];

    /// Its label.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Run => "Run",
            Self::Delivery => "Delivery",
            Self::Git => "Git",
            Self::Activity => "Activity",
        }
    }

    /// Whether it shows a graph.
    pub(crate) const fn graph(self) -> bool {
        matches!(self, Self::Run | Self::Delivery)
    }
}

/// What a tab with a graph shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Work {
    /// The graph.
    pub(crate) graph: Graph,
    /// The selected node.
    pub(crate) at: usize,
    /// Its details.
    pub(crate) panel: Option<Panel>,
}

/// The node to look at first: one that waits for you, then one that failed or runs, then the
/// last one that ended.
fn telling(g: &Graph) -> usize {
    let find = |want: &[&str]| {
        g.nodes
            .iter()
            .position(|n| want.contains(&n.status.as_str()))
    };
    // A stage that failed and was fixed since has a newer attempt, so these are open failures.
    find(&["waiting"])
        .or_else(|| find(&["running"]))
        .or_else(|| find(&["failed", "timed_out"]))
        .or_else(|| {
            g.nodes
                .iter()
                .rposition(|n| !matches!(n.status.as_str(), "not_started" | "pending"))
        })
        .unwrap_or(0)
}

/// The Run tab for run `run` (0 the newest), on `focus` or the most telling stage.
pub(crate) fn run_tab(
    d: &Detail,
    run: usize,
    focus: Option<usize>,
    attempt: Option<usize>,
) -> Work {
    let Some(r) = d.runs.get(run.min(d.runs.len().saturating_sub(1))) else {
        return Work::default();
    };
    let (graph, stops) = graph::run(d, r);
    let at = focus
        .unwrap_or_else(|| telling(&graph))
        .min(graph.nodes.len().saturating_sub(1));
    let panel = stops.get(at).and_then(|s| stage::stage(d, r, *s, attempt));
    Work { graph, at, panel }
}

/// The Delivery tab, on `focus` or the most telling step.
pub(crate) fn delivery_tab(d: &Detail, focus: Option<usize>) -> Work {
    let graph = graph::delivery(d);
    let at = focus
        .unwrap_or_else(|| telling(&graph))
        .min(graph.nodes.len().saturating_sub(1));
    Work {
        panel: stage::step(d, at),
        graph,
        at,
    }
}

impl TakoApp {
    /// Switches the tab.
    pub(crate) fn detail_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.tab = tab;
            d.picker = None;
            d.attempt = None;
            d.reveal.top();
            d.view.follow(1);
        }
        self.git_ask(true);
        cx.notify();
    }

    /// Shows node `at` of `tab`'s graph.
    pub(crate) fn detail_show(&mut self, tab: Tab, run: usize, at: usize, cx: &mut Context<Self>) {
        self.detail_tab(tab, cx);
        if let Some(d) = self.detail.as_mut()
            && tab == Tab::Run
        {
            d.run = run;
        }
        self.detail_focus_at(at, cx);
    }

    /// The graph tab on show, once read.
    pub(crate) fn detail_work(&self) -> Option<Work> {
        let d = self.detail.as_ref()?;
        let Some(Ok(detail)) = self.store.detail.as_ref() else {
            return None;
        };
        match d.tab {
            Tab::Run => Some(run_tab(detail, d.run, d.focus, d.attempt)),
            Tab::Delivery => Some(delivery_tab(detail, d.step)),
            Tab::Overview | Tab::Git | Tab::Activity => None,
        }
    }

    /// The selected stage on the Run tab.
    pub(crate) fn stage_panel(&self) -> Option<Panel> {
        self.detail
            .as_ref()
            .filter(|d| d.tab == Tab::Run)
            .and_then(|_| self.detail_work())?
            .panel
    }

    /// The direction the graph on show runs: yours, else across when it fits.
    pub(crate) fn detail_direction(&self, g: &Graph) -> Direction {
        let Some(d) = self.detail.as_ref() else {
            return Direction::Across;
        };
        d.direction.unwrap_or_else(|| {
            let (room, _) = d.room.get();
            let wide = plan(&g.lanes, Direction::Across).size.0;
            // Not measured before the first frame.
            if room <= 0.0 || room - 2.0 * crate::flow::view::MARGIN >= wide * 0.92 {
                Direction::Across
            } else {
                Direction::Down
            }
        })
    }

    /// Selects the nearest stage in a direction, or an end of the graph.
    fn detail_move(&mut self, dir: (f32, f32), end: Option<isize>, cx: &mut Context<Self>) {
        let Some(w) = self.detail_work().filter(|w| !w.graph.nodes.is_empty()) else {
            return;
        };
        let last = w.graph.nodes.len() - 1;
        let to = match end {
            Some(FIRST) => Some(0),
            Some(_) => Some(last),
            None => {
                let p = plan(&w.graph.lanes, self.detail_direction(&w.graph));
                toward(&p.nodes, w.at, dir)
            }
        };
        self.detail_focus_at(to.unwrap_or(w.at), cx);
    }

    /// Selects node `at` (a click on it).
    pub(crate) fn detail_focus_at(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            match d.tab {
                Tab::Delivery => d.step = Some(at),
                _ => d.focus = Some(at),
            }
            d.attempt = None;
            d.picker = None;
            d.view.follow(1);
        }
        self.parts.panel.top();
        cx.notify();
    }

    /// Shows run `at`, 0 the newest.
    pub(crate) fn detail_run_at(&mut self, at: usize, cx: &mut Context<Self>) {
        let count = match self.store.detail.as_ref() {
            Some(Ok(d)) => d.runs.len(),
            _ => 0,
        };
        if let Some(d) = self.detail.as_mut()
            && count > 0
        {
            d.run = at.min(count - 1);
            d.focus = None;
            d.attempt = None;
            d.picker = None;
            d.view.follow(1);
        }
        cx.notify();
    }

    /// Shows attempt `at` of the selected stage, 0 the first.
    pub(crate) fn detail_attempt_at(&mut self, at: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.attempt = Some(at);
        }
        self.parts.panel.top();
        cx.notify();
    }

    fn detail_attempt(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(p) = self.stage_panel()
            && !p.attempts.is_empty()
        {
            let to = p
                .attempt
                .saturating_add_signed(by)
                .min(p.attempts.len() - 1);
            self.detail_attempt_at(to, cx);
        }
    }

    /// Zooms the graph in (true) or out by a tenth, from the size it shows at.
    pub(crate) fn detail_zoom(&mut self, closer: bool, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            let now = d.shown.get();
            let to = if closer { now + 0.1 } else { now - 0.1 };
            d.zoom = Some(to.clamp(0.5, 1.6));
        }
        cx.notify();
    }

    /// Fits the graph to the window again.
    pub(crate) fn detail_fit(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.zoom = None;
            d.view.follow(1);
        }
        cx.notify();
    }

    /// Turns the graph.
    pub(crate) fn detail_turn(&mut self, to: Direction, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.direction = Some(to);
            d.view.follow(1);
        }
        cx.notify();
    }

    /// Unfolds or folds what the stage received.
    pub(crate) fn detail_brief(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.brief = !d.brief;
        }
        cx.notify();
    }

    /// Shows the goal as its Markdown source, or set.
    pub(crate) fn detail_source(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.source = !d.source;
        }
        cx.notify();
    }

    /// A key on the task page; true when it was used.
    pub(crate) fn detail_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if ks.modifiers.platform || ks.modifiers.control || ks.modifiers.alt {
            return false;
        }
        let Some(state) = self.detail.as_ref() else {
            return false;
        };
        let key = ks.key.as_str();
        let shift = ks.modifiers.shift;
        // The agent picker takes every key while open.
        if let Some(i) = state.picker {
            let agents = self.active_agents();
            if let Some(by) = list_step(ks) {
                self.set_picker(Some(crate::keys::wrap(i, by, agents.len())), cx);
                return true;
            }
            match key {
                "escape" => self.set_picker(None, cx),
                "enter" => {
                    self.set_picker(None, cx);
                    if let Some((code, name)) = agents.get(i).cloned() {
                        self.stage_reassign(&code, &name, cx);
                    }
                }
                _ => {}
            }
            return true;
        }
        let tab = state.tab;
        match (key, shift) {
            // J and K go over a commit's files; with one or none they scroll as elsewhere.
            _ if tab == Tab::Git && self.git_key(ks, cx) => {}
            ("j", true) => self.detail_scroll(1, cx),
            ("k", true) => self.detail_scroll(-1, cx),
            _ if tab.graph() => return self.work_key(ks, cx),
            _ => return false,
        }
        true
    }

    /// A key on a tab with a graph: they move over its stages.
    fn work_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        if let Some(by) = list_step(ks) {
            match by {
                FIRST | LAST => self.detail_move((0.0, 0.0), Some(by), cx),
                1 => self.detail_move((0.0, 1.0), None, cx),
                _ => self.detail_move((0.0, -1.0), None, cx),
            }
            return true;
        }
        match (ks.key.as_str(), ks.modifiers.shift) {
            ("l" | "right", false) => self.detail_move((1.0, 0.0), None, cx),
            ("h" | "left", false) => self.detail_move((-1.0, 0.0), None, cx),
            _ => return false,
        }
        true
    }

    /// Runs a `task.` command of the task page; false for one the tab on show doesn't have.
    pub(crate) fn detail_run(&mut self, verb: &str, arg: &str, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.detail.as_ref().map(|d| d.tab) else {
            return false;
        };
        let (run, git) = (tab == Tab::Run, tab == Tab::Git);
        let back = arg == "prev";
        match verb {
            "tab" => {
                let to = Tab::ALL
                    .into_iter()
                    .find(|t| t.label().eq_ignore_ascii_case(arg))
                    .unwrap_or_default();
                self.detail_tab(to, cx);
            }
            "rewrite" => self.rewrite_open(cx),
            "needs" => self.detail_needs(cx),
            "source" if tab == Tab::Overview => self.detail_source(cx),
            "filter" if tab == Tab::Activity => self.detail_filter(None, cx),
            "copy" if git => self.git_copy(false, cx),
            "copy_branch" if git => self.git_copy(true, cx),
            "stage" if git => self.git_stage(cx),
            "turn" if tab.graph() => {
                let to = self.detail_work().map(|w| self.detail_direction(&w.graph));
                self.detail_turn(
                    match to {
                        Some(Direction::Across) => Direction::Down,
                        _ => Direction::Across,
                    },
                    cx,
                );
            }
            "fit" if tab.graph() => self.detail_fit(cx),
            "zoom_in" if tab.graph() => self.detail_zoom(true, cx),
            "zoom_out" if tab.graph() => self.detail_zoom(false, cx),
            "attempt" if run => self.detail_attempt(if back { -1 } else { 1 }, cx),
            "run" if run => {
                let at = self.detail.as_ref().map_or(0, |d| d.run);
                let to = if back { at.saturating_sub(1) } else { at + 1 };
                self.detail_run_at(to, cx);
            }
            "brief" if run => self.detail_brief(cx),
            "retry" | "skip" | "resume" if run => self.stage_action(verb, cx),
            "reassign" if run => self.set_picker(Some(0), cx),
            _ => return false,
        }
        true
    }

    /// a and x on a task: its stage that waits for you, which only the Run tab shows.
    pub(crate) fn detail_decide(&mut self, approve: bool, cx: &mut Context<Self>) {
        let on_run = self.detail.as_ref().is_some_and(|d| d.tab == Tab::Run);
        if on_run && self.stage_panel().is_some() {
            self.stage_decide(approve, cx);
        } else {
            self.toast("Nothing here waits for your decision".into(), cx);
        }
    }

    /// n: the thing on this task that waits for you.
    pub(crate) fn detail_needs(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(d)) = self.store.detail.as_ref() else {
            return;
        };
        let (key, need) = (d.task.key.clone(), super::model::need(d));
        match need.map(|n| n.to) {
            Some(super::model::Goto::Run(run, at)) => self.detail_show(Tab::Run, run, at, cx),
            Some(super::model::Goto::Delivery(at)) => {
                self.detail_show(Tab::Delivery, 0, at, cx);
            }
            Some(super::model::Goto::Needs) => self.needs_open_from_detail(cx),
            None => self.toast(format!("{key} has nothing waiting for you"), cx),
        }
    }

    /// Scrolls the details (J and K).
    fn detail_scroll(&mut self, by: isize, cx: &mut Context<Self>) {
        crate::parts::scroll_by(self.parts.panel.handle(), by);
        cx.notify();
    }

    /// Shows the activity of one kind, or the next kind with none named.
    pub(crate) fn detail_filter(&mut self, to: Option<super::model::Kind>, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            let all = super::model::Kind::ALL;
            let at = all.iter().position(|k| *k == d.filter).unwrap_or(0);
            d.filter = to.unwrap_or(all[(at + 1) % all.len()]);
            d.reveal.top();
        }
        cx.notify();
    }

    pub(super) fn set_picker(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let can = self.stage_panel().is_some_and(|p| p.can_retry);
        if let Some(d) = self.detail.as_mut() {
            d.picker = if can { at } else { None };
        }
        if at.is_some() && !can {
            self.toast("This run is over: nothing to reassign".into(), cx);
        }
        cx.notify();
    }

    /// Active agents as (code name, name).
    pub(super) fn active_agents(&self) -> Vec<(String, String)> {
        self.store
            .setup
            .as_ref()
            .map(|s| {
                s.agents
                    .iter()
                    .filter(|a| a.get("status").and_then(Value::as_str) == Some("active"))
                    .filter_map(|a| {
                        Some((
                            a.get("code_name")?.as_str()?.to_owned(),
                            a.get("name")?.as_str()?.to_owned(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Retry, skip or resume the focused stage. Skipping asks first, as does a retry while an
    /// attempt is going.
    pub(crate) fn stage_action(&mut self, action: &str, cx: &mut Context<Self>) {
        let Some(p) = self.stage_panel() else {
            return;
        };
        let allowed = match action {
            "retry" => p.can_retry,
            "skip" => p.can_skip,
            _ => p.can_resume,
        };
        if !allowed {
            let why = match action {
                "retry" => format!("{} can't be retried: this run is over", p.key),
                "skip" => format!(
                    "{} can't be skipped: only optional stages that haven't passed",
                    p.key
                ),
                _ => format!("{} has nothing to resume", p.key),
            };
            self.toast(why, cx);
            return;
        }
        let params = StageActionParams {
            action: action.to_owned(),
            track: p.track.clone(),
            stage: p.key.clone(),
            agent: None,
            note: None,
        };
        if (p.going && action != "resume") || action == "skip" {
            let name = p.name.clone();
            let (title, verb) = if action == "retry" {
                (format!("Retry {name}?"), "Retry")
            } else {
                (format!("Skip {name}?"), "Skip")
            };
            self.ask(
                Confirm {
                    title: title.into(),
                    body: if p.going {
                        format!(
                            "Attempt in {} is still going. It stops now and its unsaved work is \
                             lost.",
                            p.workspace
                        )
                    } else {
                        format!(
                            "{} goes on without it: nothing it checks or makes is there for the \
                             stages after it.",
                            p.workspace
                        )
                    }
                    .into(),
                    label: verb.into(),
                    danger: true,
                    action: ConfirmAction::Stage(params),
                },
                cx,
            );
            return;
        }
        self.stage_send(params, cx);
    }

    /// Whether the focused stage waits for your decision.
    pub(crate) fn stage_waits(&self) -> bool {
        self.stage_panel().is_some_and(|p| p.can_decide)
    }

    /// Approves (`a`) or sends back (`x`, asked first) the focused stage when it waits for you.
    pub(crate) fn stage_decide(&mut self, approve: bool, cx: &mut Context<Self>) {
        let Some(p) = self.stage_panel() else {
            return;
        };
        if !p.can_decide {
            self.toast(format!("{} isn't waiting for you", p.key), cx);
            return;
        }
        let params = StageActionParams {
            action: if approve { "approve" } else { "reject" }.to_owned(),
            track: p.track.clone(),
            stage: p.key.clone(),
            agent: None,
            note: None,
        };
        if approve {
            self.stage_send(params, cx);
            return;
        }
        let name = p.name.clone();
        self.ask(
            Confirm {
                title: format!("Send {name} back?").into(),
                body: format!(
                    "{name} in {} fails: the workflow retries it, follows its fail path or blocks the task.",
                    p.workspace
                )
                .into(),
                label: "Send back".into(),
                danger: true,
                action: ConfirmAction::Stage(params),
            },
            cx,
        );
    }

    pub(super) fn stage_reassign(&mut self, code: &str, name: &str, cx: &mut Context<Self>) {
        let Some(p) = self.stage_panel() else {
            return;
        };
        if p.agent.as_deref() == Some(name) && p.going {
            self.toast(format!("{name} already runs {}", p.key), cx);
            return;
        }
        let params = StageActionParams {
            action: "reassign".into(),
            track: p.track.clone(),
            stage: p.key.clone(),
            agent: Some(code.to_owned()),
            note: None,
        };
        let stage = p.name.clone();
        let body = if p.going {
            format!(
                "{} stops {stage} now and its unsaved work is lost. {name} starts a new attempt.",
                p.agent
                    .clone()
                    .unwrap_or_else(|| "The current agent".into())
            )
        } else {
            format!(
                "{name} runs the next attempt of {stage} in {}.",
                p.workspace
            )
        };
        self.ask(
            Confirm {
                title: format!("Reassign {stage} to {name}?").into(),
                body: body.into(),
                label: "Reassign".into(),
                danger: p.going,
                action: ConfirmAction::Stage(params),
            },
            cx,
        );
    }

    /// Sends a stage action to takod.
    pub(crate) fn stage_send(&mut self, params: StageActionParams, cx: &mut Context<Self>) {
        if !self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::StageAction(params)))
        {
            self.toast_error("Can't reach takod".into(), cx);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_proto::detail::{
        DetailApproval, DetailAttempt, DetailCheck, DetailDelivery, DetailDeliveryStep, DetailEdge,
        DetailFile, DetailHandoff, DetailRun, DetailStage, DetailTrack,
    };

    use super::*;

    fn attempt(id: &str, key: &str, n: u32, status: &str, agent: &str) -> DetailAttempt {
        DetailAttempt {
            id: id.into(),
            stage_key: key.into(),
            attempt: n,
            agent: Some(agent.into()),
            session_id: Some(format!("s-{id}")),
            session: Some(format!("{}@SHOP-42.be", agent.to_lowercase())),
            status: status.into(),
            inputs_json: "{}".into(),
            outputs_json: r#"{"summary":"done it"}"#.into(),
            artifacts_json: r#"["target/report.html"]"#.into(),
            started_at: Some(1_000),
            finished_at: (status != "running").then_some(61_000),
            ..DetailAttempt::default()
        }
    }

    fn stage(key: &str, name: &str, group: Option<&str>, optional: bool) -> DetailStage {
        DetailStage {
            key: key.into(),
            name: name.into(),
            kind: key.into(),
            optional,
            group: group.map(Into::into),
            retries: 1,
            ..DetailStage::default()
        }
    }

    fn edge(from: &str, to: &str, on: &str, max: Option<u32>) -> DetailEdge {
        DetailEdge {
            from: from.into(),
            to: to.into(),
            on: on.into(),
            max_attempts: max,
            kind: String::new(),
        }
    }

    /// A run that looped once: Build, Test failed, Fix, Test again (running); lint and docs
    /// are a group, done in turn by one agent.
    pub(crate) fn looping() -> Detail {
        let mut d = crate::detail::model::tests::full();
        d.now = 600_000;
        d.runs = vec![
            DetailRun {
                id: "R2".into(),
                run_no: 2,
                status: "running".into(),
                profile: "performance".into(),
                tracks: vec![DetailTrack {
                    id: "WE1".into(),
                    workspace: "be".into(),
                    workflow: "TDD".into(),
                    version: 3,
                    resolved_from: "project_workspace".into(),
                    status: "running".into(),
                    progress: 60,
                    current_stage_key: Some("test".into()),
                    stages: vec![
                        stage("build", "Build", None, false),
                        stage("lint", "Lint", Some("checks"), false),
                        stage("docs", "Docs", Some("checks"), true),
                        stage("test", "Test", None, false),
                        stage("fix", "Fix", None, true),
                    ],
                    edges: vec![
                        edge("build", "checks", "pass", None),
                        edge("checks", "test", "pass", None),
                        edge("test", "end", "pass", None),
                        edge("fix", "test", "pass", Some(3)),
                        edge("test", "fix", "fail", None),
                        DetailEdge {
                            kind: "continue".into(),
                            ..edge("lint", "docs", "pass", None)
                        },
                    ],
                    attempts: vec![
                        attempt("S1", "build", 1, "passed", "Nova"),
                        attempt("S2", "lint", 1, "passed", "Nova"),
                        attempt("S3", "docs", 1, "skipped", "Nova"),
                        attempt("S4", "test", 1, "failed", "Rex"),
                        attempt("S5", "fix", 1, "passed", "Nova"),
                        attempt("S6", "test", 2, "running", "Rex"),
                    ],
                    handoffs: vec![DetailHandoff {
                        from_id: "S5".into(),
                        to_id: Some("S6".into()),
                        from_agent: Some("Nova".into()),
                        to_agent: Some("Rex".into()),
                        summary: "Fixed the token expiry; re-run the auth suite".into(),
                        created_at: 61_000,
                    }],
                }],
                ..DetailRun::default()
            },
            DetailRun {
                id: "R1".into(),
                run_no: 1,
                status: "superseded".into(),
                ..DetailRun::default()
            },
        ];
        d
    }

    use crate::detail::model::{Goto, need};
    use crate::detail::stage::{Block, Named};
    use crate::flow::State;

    #[test]
    fn a_looping_run_is_a_graph_with_its_paths() {
        let d = looping();
        let w = run_tab(&d, 0, None, None);
        let g = &w.graph;
        assert_eq!(g.heads[0].note, "TDD v3 · Performance");
        assert_eq!(g.heads[0].name, "Backend");
        assert_eq!(g.nodes[w.at].name, "Test", "the one that runs");
        assert_eq!(g.nodes[3].sub, "Rex · 9m · ×2");
        assert_eq!(g.nodes[2].sub, "Skipped");
        // A group's stages are one after the other, joined by "same agent"; a path to the group
        // reaches its first stage and a path from it leaves its last.
        assert_eq!(g.lanes[0].units.len(), 5);
        assert!(g.lanes[0].units.iter().all(|u| !u.group));
        let ends: Vec<(usize, usize)> = g.lanes[0].links.iter().map(|l| (l.from, l.to)).collect();
        assert_eq!(ends, [(0, 1), (2, 3), (4, 3), (3, 4), (1, 2)]);
        let words: Vec<String> = g.paths[0].iter().map(crate::flow::Path::text).collect();
        assert_eq!(words, ["", "", "1 of 3", "on fail", "same agent"]);
        let p = plan(&g.lanes, Direction::Across);
        let states: Vec<State> = p.wires.iter().map(|w| g.state(w)).collect();
        assert_eq!(
            states,
            [
                State::Taken,
                State::Live,
                State::Looped,
                State::Failed,
                State::Taken
            ]
        );
        // An old run without tracks, and a task without runs, have nothing to show.
        assert!(run_tab(&d, 1, None, None).panel.is_none());
        assert!(run_tab(&Detail::default(), 0, None, None).panel.is_none());
    }

    #[test]
    fn a_stages_details_are_blocks_by_kind() {
        let mut d = looping();
        let t = &mut d.runs[0].tracks[0];
        t.attempts[3].error = Some("2 of 48 failed\ntest quotes ... FAILED".into());
        t.attempts[3].files = vec![DetailFile {
            path: "src/a.rs".into(),
            kind: "modified".into(),
            added: Some(3),
            removed: Some(1),
        }];
        t.attempts[3].start_commit = Some("0123456789".into());
        t.attempts[5].received = "Run the suite".into();
        d.checks = vec![DetailCheck {
            stage: Some("S4".into()),
            kind: "test".into(),
            status: "failed".into(),
            criteria_json: Some(r#"[{"criterion":"It pays","met":false}]"#.into()),
            ..DetailCheck::default()
        }];

        let p = run_tab(&d, 0, Some(3), None).panel.unwrap();
        assert_eq!((p.key.as_str(), p.attempt), ("test", 1));
        assert_eq!(p.attempts, [(1, "failed".into()), (2, "running".into())]);
        assert!(p.going && p.can_retry && !p.can_resume && !p.can_skip);
        assert!(
            p.facts
                .iter()
                .any(|f| f.to == Named::Session("s-S6".into()) && f.value == "rex@SHOP-42.be")
        );
        let says = |p: &Panel, want: &dyn Fn(&Block) -> bool| p.blocks.iter().any(want);
        assert!(says(
            &p,
            &|b| matches!(b, Block::Result { status, .. } if status == "running")
        ));
        assert!(says(
            &p,
            &|b| matches!(b, Block::Message { from, to, text, .. }
            if from == "Nova" && to == "Rex" && text.starts_with("Fixed the token"))
        ));
        assert!(says(
            &p,
            &|b| matches!(b, Block::Files { title, .. } if title == "Made")
        ));
        assert!(says(&p, &|b| *b == Block::Brief("Run the suite".into())));

        // The attempt before it: why it failed, its checks and what it changed.
        let p = run_tab(&d, 0, Some(3), Some(0)).panel.unwrap();
        assert!(says(&p, &|b| matches!(b, Block::Result { title, text, .. }
            if title == "Failed" && text == "2 of 48 failed")));
        assert!(says(
            &p,
            &|b| matches!(b, Block::Error { text, .. } if text.contains("quotes"))
        ));
        assert!(says(
            &p,
            &|b| matches!(b, Block::Checks(c) if c[0].name == "Test")
        ));
        assert!(says(&p, &|b| *b
            == Block::Criteria(vec![(false, "It pays".into())])));
        assert!(says(&p, &|b| matches!(b, Block::Files { files, .. }
            if files[0].lines == Some((3, 1)))));

        // The optional Fix passed and Docs was skipped, so neither can be skipped now.
        for at in [2, 4] {
            assert!(!run_tab(&d, 0, Some(at), None).panel.unwrap().can_skip);
        }
    }

    /// A stage that waits shows its question, and the banner leads to it.
    #[test]
    fn what_waits_for_you_is_named_and_found() {
        let mut d = looping();
        d.task.blocked_reason = None;
        assert_eq!(need(&d), None);
        let t = &mut d.runs[0].tracks[0];
        t.stages[3].manual = true;
        t.attempts[5].status = "waiting".into();
        d.approvals = vec![DetailApproval {
            id: "A1".into(),
            title: "Is the export right?".into(),
            options_json: Some(r#"["Yes",{"label":"Move it"}]"#.into()),
            status: "pending".into(),
            stage: Some("S6".into()),
            ..DetailApproval::default()
        }];
        let n = need(&d).unwrap();
        assert_eq!(
            (n.title.as_str(), n.to),
            ("Test waits for you.", Goto::Run(0, 3))
        );
        let w = run_tab(&d, 0, None, None);
        let p = w.panel.unwrap();
        assert!(p.can_decide);
        let Block::Ask { options, .. } = &p.blocks[0] else {
            panic!("{:?}", p.blocks[0]);
        };
        assert_eq!(options, &["Yes", "Move it"]);
    }

    fn step(kind: &str, workspace: Option<&str>, status: &str, json: &str) -> DetailDeliveryStep {
        DetailDeliveryStep {
            step: kind.into(),
            workspace: workspace.map(Into::into),
            status: status.into(),
            detail_json: json.into(),
            target_branch: workspace.map(|_| "main".into()),
            ..DetailDeliveryStep::default()
        }
    }

    #[test]
    fn a_delivery_is_a_graph_with_its_merges_side_by_side() {
        let mut d = looping();
        assert!(delivery_tab(&d, None).graph.nodes.is_empty(), "not begun");
        let done = r#"{"health":"make smoke","merge_commit":"0123456789ab"}"#;
        d.delivery = Some(DetailDelivery {
            id: "D1".into(),
            status: "failed".into(),
            started_at: Some(1_000),
            steps: vec![
                step("changes_ready", None, "passed", "{}"),
                step("merge", Some("be"), "passed", done),
                step(
                    "merge",
                    Some("fe"),
                    "failed",
                    r#"{"error":"conflict in a.ts"}"#,
                ),
                step("cleanup", None, "pending", "{}"),
            ],
            ..DetailDelivery::default()
        });
        let w = delivery_tab(&d, None);
        assert_eq!(w.graph.heads[0].note, "into main");
        let sizes: Vec<usize> = w.graph.lanes[0]
            .units
            .iter()
            .map(|u| u.nodes.len())
            .collect();
        assert_eq!(sizes, [1, 2, 1]);
        assert_eq!(w.graph.nodes[w.at].name, "Merge fe", "the one that failed");
        assert!(
            matches!(&w.panel.unwrap().blocks[0], Block::Result { title, text, .. }
            if title == "Merge stopped" && text == "conflict in a.ts")
        );
        let be = delivery_tab(&d, Some(1)).panel.unwrap();
        assert_eq!(be.name, "Merge Backend");
        assert!(matches!(&be.blocks[0], Block::Result { text, .. }
            if text == "Went into `main` as `01234567`."));
        assert!(matches!(&be.blocks[1], Block::Command { text, .. } if text == "make smoke"));

        d.task.status = "blocked".into();
        assert_eq!(need(&d).unwrap().to, Goto::Delivery(2));
        let run = d.delivery.as_mut().unwrap();
        run.status = "awaiting_approval".into();
        run.steps = vec![step("merge_approval", None, "running", "{}")];
        assert_eq!(need(&d).unwrap().title, "The merge waits for you.");
        assert_eq!(delivery_tab(&d, None).graph.nodes[0].sub, "Waits for you");
    }

    /// 2 opens Run on the stage that runs, h and l move along the graph, r on a running attempt asks first and Enter sends the
    /// retry; Shift+R opens the agent picker; 3 opens Delivery.
    #[gpui::test]
    fn runs_tab_keys_retry_and_reassign(cx: &mut gpui::TestAppContext) {
        use crate::connection::Request;
        use crate::store::Update;
        let (view, cx, mut asked) = crate::tasks::tests::open(5, cx);
        view.update(cx, |app, cx| app.open_detail("SHOP-42".into(), cx));
        cx.run_until_parked();
        let _open = asked.try_recv();
        view.update(cx, |app, cx| {
            app.store.apply(Update::Detail(Ok(Box::new(looping()))));
            app.store.setup = Some(Box::new(crate::store::Setup {
                agents: vec![
                    serde_json::json!({"code_name": "orion", "name": "Orion", "status": "active"}),
                ],
                ..crate::store::Setup::default()
            }));
            cx.notify();
        });
        cx.simulate_keystrokes("2");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Run);
        });
        let on = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |app, _| app.stage_panel().unwrap().key)
        };
        assert_eq!(on(cx), "test", "it runs");
        cx.simulate_keystrokes("v v 0");
        assert_eq!(on(cx), "build");
        cx.simulate_keystrokes("l");
        assert_eq!(on(cx), "lint");
        cx.simulate_keystrokes("l");
        assert_eq!(on(cx), "docs");
        cx.simulate_keystrokes("l j");
        assert_eq!(on(cx), "fix");
        cx.simulate_keystrokes("k");
        assert_eq!(on(cx), "test");
        // { shows the attempt before, } the newest again.
        let shown = |cx: &mut gpui::VisualTestContext| {
            view.read_with(cx, |app, _| app.stage_panel().unwrap().attempt)
        };
        assert_eq!(shown(cx), 1);
        cx.simulate_keystrokes("{");
        assert_eq!(shown(cx), 0);
        cx.simulate_keystrokes("} i + f");
        assert_eq!(shown(cx), 1);
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("r");
        view.read_with(cx, |app, _| {
            assert_eq!(app.confirm.as_ref().unwrap().title.as_ref(), "Retry Test?");
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let Request::StageAction(p) = asked.try_recv().unwrap() else {
            panic!("not a stage action")
        };
        assert_eq!(
            (p.action.as_str(), p.stage.as_str(), p.track.as_str()),
            ("retry", "test", "WE1")
        );

        cx.simulate_keystrokes("shift-r");
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail.as_ref().unwrap().picker, Some(0))
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_keystrokes("enter");
        view.read_with(cx, |app, _| {
            assert_eq!(
                app.confirm.as_ref().unwrap().title.as_ref(),
                "Reassign Test to Orion?"
            );
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let Request::StageAction(p) = asked.try_recv().unwrap() else {
            panic!("not a stage action")
        };
        assert_eq!(
            (p.action.as_str(), p.agent.as_deref()),
            ("reassign", Some("orion"))
        );

        // Skipping an optional stage asks, and a decision only goes to a stage that waits.
        view.update(cx, |app, cx| {
            let mut d = looping();
            for s in d
                .runs
                .iter_mut()
                .flat_map(|r| &mut r.tracks)
                .flat_map(|t| &mut t.stages)
            {
                s.optional = true;
            }
            app.store.apply(Update::Detail(Ok(Box::new(d))));
            cx.notify();
        });
        cx.simulate_keystrokes("a x");
        assert!(asked.try_recv().is_err(), "Test isn't waiting");
        cx.simulate_keystrokes(">");
        assert!(asked.try_recv().is_err(), "nothing is sent yet");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let Request::StageAction(p) = asked.try_recv().unwrap() else {
            panic!("not a stage action")
        };
        assert_eq!((p.action.as_str(), p.stage.as_str()), ("skip", "test"));

        cx.simulate_keystrokes("3");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Delivery);
        });
        // Activity's f goes through its kinds; m shows Overview's Markdown.
        cx.simulate_keystrokes("5 f 1 m");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            let d = app.detail.as_ref().unwrap();
            assert_eq!(d.filter, crate::detail::model::Kind::Work);
            assert!(d.source && d.tab == Tab::Overview);
        });
        // Git: h and l pick a workspace, j a row.
        cx.simulate_keystrokes("4 l j j j j j");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            let g = app.git_tab().unwrap();
            assert_eq!(g.only, Some(0));
            assert!(g.at.ends_with(":base"), "{}", g.at);
        });
        cx.simulate_keystrokes("h 1");
    }
}
