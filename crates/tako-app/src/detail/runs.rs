//! The task detail's Runs and Delivery tabs (step 11.4).
//!
//! Runs: a run selector, then one lane per workspace with stage pills left to right; the
//! members of a parallel group stack in one column, and a loop shows as a return arrow with how
//! often it was taken. The focused stage's panel lists its agent, session, status, times,
//! inputs, outputs, artifacts, attempts and handoff notes, with Retry (r), Reassign (R), Skip
//! (optional stages, x) and Resume (u). Retry and reassign ask first while an attempt is still
//! going, since its work is lost. Delivery (d): per-workspace rows (branch and target, merge,
//! checks, deploy, release, cleanup) and the coordinated steps of the whole task.
//!
//! The model is pure: built from takod's `task.detail` and tested without a window.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, Keystroke, Rgba,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::Value;
use tako_proto::detail::{
    Detail, DetailAttempt, DetailDeliveryStep, DetailTrack, StageActionParams,
};

use crate::app::TakoApp;
use crate::components::badge::{StatusBadge, status_label};
use crate::components::button::{Button, ButtonKind};
use crate::components::card::Card;
use crate::components::icon::{Icon, path};
use crate::components::segmented::Segmented;
use crate::components::{hsla, wash};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::Request;
use crate::dashboard::model::age;
use crate::refs::Ref;
use crate::selection::SelectText as _;
use crate::theme::Theme;

/// The detail's tabs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// Goal, scope, work items, checks, approvals and the timeline.
    #[default]
    Overview,
    /// Workflow runs.
    Runs,
    /// The delivery pipeline.
    Delivery,
}

impl Tab {
    /// The tab bar's order.
    pub(crate) const ALL: [Self; 3] = [Self::Overview, Self::Runs, Self::Delivery];

    /// Its label.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Runs => "Runs",
            Self::Delivery => "Delivery",
        }
    }
}

/// One stage as a pill in a lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pill {
    /// Its key.
    pub(crate) key: String,
    /// Its name.
    pub(crate) name: String,
    /// Its newest attempt's status, or `not_started`.
    pub(crate) status: String,
    /// How many attempts it has had.
    pub(crate) attempts: u32,
    /// May be skipped.
    pub(crate) optional: bool,
    /// Waits for you to start it.
    pub(crate) manual: bool,
    /// The track is on it now.
    pub(crate) current: bool,
    /// Its place in the run's focus order.
    pub(crate) focus: usize,
}

/// A loop edge, as the lane's return arrow says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Loop {
    /// `Fix → Test`.
    pub(crate) text: String,
    /// How often it was taken.
    pub(crate) taken: u32,
    /// Its limit.
    pub(crate) max: Option<u32>,
}

/// One workspace's lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lane {
    /// The track's id.
    pub(crate) track: String,
    /// The workspace's short code.
    pub(crate) workspace: String,
    /// `TDD v3`.
    pub(crate) workflow: String,
    /// Where the workflow came from (`global`, `task`...).
    pub(crate) resolved_from: String,
    /// The track's status.
    pub(crate) status: String,
    /// Percent done.
    pub(crate) progress: u32,
    /// Columns left to right; a parallel group stacks its members in one column.
    pub(crate) columns: Vec<Vec<Pill>>,
    /// Its loops.
    pub(crate) loops: Vec<Loop>,
}

/// One attempt in the stage panel's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attempt {
    /// 1, 2, 3...
    pub(crate) n: u32,
    /// Its status.
    pub(crate) status: String,
    /// Its session's id and handle.
    pub(crate) session: Option<(String, String)>,
    /// Who ran it.
    pub(crate) agent: String,
    /// When it ended (or started).
    pub(crate) when: String,
    /// The summary or the error.
    pub(crate) note: String,
}

/// The focused stage's panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Panel {
    /// The track's id.
    pub(crate) track: String,
    /// The stage's key.
    pub(crate) key: String,
    /// `Test · test`.
    pub(crate) title: String,
    /// The workspace's short code.
    pub(crate) workspace: String,
    /// The newest attempt's status.
    pub(crate) status: String,
    /// Its agent.
    pub(crate) agent: Option<String>,
    /// Its session's id and handle.
    pub(crate) session: Option<(String, String)>,
    /// `started 5m ago · took 3m`.
    pub(crate) times: String,
    /// `attempt 2 · 1 retry allowed`.
    pub(crate) retries: String,
    /// Input stage keys.
    pub(crate) inputs: Vec<String>,
    /// Output lines (`summary: …`).
    pub(crate) outputs: Vec<String>,
    /// Artifacts.
    pub(crate) artifacts: Vec<String>,
    /// Why it failed.
    pub(crate) error: Option<String>,
    /// The handoff note into it, with who handed off.
    pub(crate) handoff: Option<String>,
    /// What it received, as its agent read it.
    pub(crate) received: String,
    /// Every attempt, newest first.
    pub(crate) history: Vec<Attempt>,
    /// Retry or resume may run (the run is going).
    pub(crate) can_retry: bool,
    /// Resume: the track is blocked or waiting here and nothing is going.
    pub(crate) can_resume: bool,
    /// Skip: optional and not passed.
    pub(crate) can_skip: bool,
    /// Approve or reject: a manual stage (Human Approval) waiting for you.
    pub(crate) can_decide: bool,
    /// An attempt is going (retry and reassign lose its work).
    pub(crate) going: bool,
}

/// The Runs tab.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Runs {
    /// `Run 2 · running`, newest first.
    pub(crate) runs: Vec<(String, String)>,
    /// The chosen run's lanes.
    pub(crate) lanes: Vec<Lane>,
    /// The focused stage.
    pub(crate) panel: Option<Panel>,
    /// How many stages can take focus.
    pub(crate) stops: usize,
}

const OPEN: [&str; 3] = ["pending", "running", "waiting"];

/// The Runs tab for run `run` (0 = newest) with stage `focus` focused.
pub(crate) fn runs(d: &Detail, run: usize, focus: usize) -> Runs {
    let labels = d
        .runs
        .iter()
        .map(|r| (format!("Run {}", r.run_no), r.status.clone()))
        .collect();
    let Some(r) = d.runs.get(run.min(d.runs.len().saturating_sub(1))) else {
        return Runs::default();
    };
    let running = r.status == "running";
    let mut stops = 0;
    let mut panel = None;
    let lanes = r
        .tracks
        .iter()
        .map(|t| {
            let lane = lane(t, &mut stops);
            for p in lane.columns.iter().flatten() {
                if p.focus == focus {
                    panel = Some(stage_panel(d.now, t, &p.key, running));
                }
            }
            lane
        })
        .collect();
    Runs {
        runs: labels,
        lanes,
        panel,
        stops,
    }
}

fn lane(t: &DetailTrack, stops: &mut usize) -> Lane {
    let newest = |key: &str| t.attempts.iter().rev().find(|a| a.stage_key == key);
    let count = |key: &str| {
        u32::try_from(t.attempts.iter().filter(|a| a.stage_key == key).count()).unwrap_or(0)
    };
    let current = t.current_stage_key.as_deref();
    let mut columns: Vec<Vec<Pill>> = Vec::new();
    let mut group: Option<&str> = None;
    for s in &t.stages {
        let pill = Pill {
            key: s.key.clone(),
            name: s.name.clone(),
            status: newest(&s.key).map_or_else(|| "not_started".to_owned(), |a| a.status.clone()),
            attempts: count(&s.key),
            optional: s.optional,
            manual: s.manual,
            current: current == Some(s.key.as_str())
                || (s.group.is_some() && current == s.group.as_deref()),
            focus: *stops,
        };
        *stops += 1;
        match (&s.group, group) {
            (Some(g), Some(open)) if g == open => {
                if let Some(col) = columns.last_mut() {
                    col.push(pill);
                }
            }
            _ => columns.push(vec![pill]),
        }
        group = s.group.as_deref();
    }
    let name_of = |key: &str| {
        t.stages
            .iter()
            .find(|s| s.key == key)
            .map_or_else(|| key.to_owned(), |s| s.name.clone())
    };
    let loops = t
        .loops
        .iter()
        .map(|l| {
            // Each return starts another attempt of the stage it goes back to.
            let first = t
                .stages
                .iter()
                .find(|s| s.key == l.to || s.group.as_deref() == Some(l.to.as_str()))
                .map_or(l.to.as_str(), |s| s.key.as_str());
            Loop {
                text: format!("{} → {}", name_of(&l.from), name_of(&l.to)),
                taken: count(first).saturating_sub(1),
                max: l.max_attempts,
            }
        })
        .collect();
    Lane {
        track: t.id.clone(),
        workspace: t.workspace.clone(),
        workflow: format!("{} v{}", t.workflow, t.version),
        resolved_from: t.resolved_from.replace('_', " "),
        status: t.status.clone(),
        progress: t.progress,
        columns,
        loops,
    }
}

/// The JSON object's entries as `key: value` lines (strings bare).
fn lines(json: &str) -> Vec<String> {
    match serde_json::from_str::<Value>(json) {
        Ok(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => format!("{k}: {s}"),
                Value::Object(o) => match o.get("summary").and_then(Value::as_str) {
                    Some(s) => format!("{k}: {s}"),
                    None => format!("{k}: {v}"),
                },
                other => format!("{k}: {other}"),
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn session_of(a: &DetailAttempt) -> Option<(String, String)> {
    a.session_id.clone().zip(a.session.clone())
}

fn stage_panel(now: i64, t: &DetailTrack, key: &str, running: bool) -> Panel {
    let stage = t.stages.iter().find(|s| s.key == key);
    let all: Vec<&DetailAttempt> = t.attempts.iter().filter(|a| a.stage_key == key).collect();
    let last = all.last().copied();
    let status = last.map_or_else(|| "not_started".to_owned(), |a| a.status.clone());
    let going = last.is_some_and(|a| OPEN.contains(&a.status.as_str()));
    let times = match last {
        Some(a) => match (a.started_at, a.finished_at) {
            (Some(s), Some(f)) => format!(
                "started {} · took {}",
                age(now, s),
                age(f, s).trim_end_matches(" ago")
            ),
            (Some(s), None) => format!("started {}", age(now, s)),
            _ => format!("queued {}", age(now, a.finished_at.unwrap_or(now))),
        },
        None => "not started yet".to_owned(),
    };
    let retries = stage.map_or(0, |s| s.retries);
    let n = last.map_or(0, |a| a.attempt);
    let retries = match retries {
        0 => format!("attempt {n} · no retries"),
        1 => format!("attempt {n} · 1 retry allowed"),
        r => format!("attempt {n} · {r} retries allowed"),
    };
    let handoff = last.and_then(|a| {
        t.handoffs
            .iter()
            .rev()
            .find(|h| h.to_id.as_deref() == Some(a.id.as_str()) || h.from_id == a.id)
            .map(|h| {
                let from = h.from_agent.clone().unwrap_or_else(|| "Tako".into());
                let to = h
                    .to_agent
                    .clone()
                    .unwrap_or_else(|| "the next agent".into());
                format!("{from} → {to}: {}", h.summary)
            })
    });
    let history = all
        .iter()
        .rev()
        .map(|a| Attempt {
            n: a.attempt,
            status: a.status.clone(),
            session: session_of(a),
            agent: a.agent.clone().unwrap_or_else(|| "Tako".into()),
            when: a
                .finished_at
                .or(a.started_at)
                .map_or_else(String::new, |at| age(now, at)),
            note: a.error.clone().unwrap_or_else(|| {
                serde_json::from_str::<Value>(&a.outputs_json)
                    .ok()
                    .and_then(|v| v.get("summary").and_then(Value::as_str).map(str::to_owned))
                    .unwrap_or_default()
            }),
        })
        .collect();
    let artifacts = last
        .and_then(|a| serde_json::from_str::<Vec<Value>>(&a.artifacts_json).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
        .collect();
    let here = t.current_stage_key.as_deref() == Some(key)
        || stage.and_then(|s| s.group.as_deref()) == t.current_stage_key.as_deref();
    let optional = stage.is_some_and(|s| s.optional);
    Panel {
        track: t.id.clone(),
        key: key.to_owned(),
        title: stage.map_or_else(
            || key.to_owned(),
            |s| {
                if s.name.eq_ignore_ascii_case(&s.kind) {
                    s.name.clone()
                } else {
                    format!("{} · {}", s.name, status_label(&s.kind))
                }
            },
        ),
        workspace: t.workspace.clone(),
        status: status.clone(),
        agent: last.and_then(|a| a.agent.clone()),
        session: last.and_then(session_of),
        times,
        retries,
        inputs: last.map(|a| lines(&a.inputs_json)).unwrap_or_default(),
        outputs: last.map(|a| lines(&a.outputs_json)).unwrap_or_default(),
        artifacts,
        error: last.and_then(|a| a.error.clone()),
        handoff,
        received: last.map(|a| a.received.clone()).unwrap_or_default(),
        history,
        can_retry: running,
        can_resume: running
            && here
            && !going
            && matches!(t.status.as_str(), "blocked" | "waiting" | "failed"),
        can_skip: running && optional && !matches!(status.as_str(), "passed" | "skipped"),
        can_decide: running && stage.is_some_and(|s| s.manual) && status == "waiting",
        going,
    }
}

/// One workspace's delivery row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeliveryRow {
    /// Short code.
    pub(crate) workspace: String,
    /// `tako/shop-42 → main`.
    pub(crate) branch: String,
    /// Checks: the health command's state.
    pub(crate) checks: String,
    /// Merge step status.
    pub(crate) merge: String,
    /// Merge commit or error.
    pub(crate) merge_note: String,
    /// Deploy step status, or `off` when the workspace has no deploy command.
    pub(crate) deploy: String,
    /// Release step status.
    pub(crate) release: String,
    /// Cleanup step status.
    pub(crate) cleanup: String,
}

/// The Delivery tab.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Delivery {
    /// The run's status (none: delivery hasn't begun).
    pub(crate) status: Option<String>,
    /// `started 2h ago`.
    pub(crate) when: String,
    /// Per workspace.
    pub(crate) rows: Vec<DeliveryRow>,
    /// The coordinated steps of the whole task, in order: (label, status, note).
    pub(crate) steps: Vec<(String, String, String)>,
}

fn step_label(step: &str) -> String {
    match step {
        "changes_ready" => "Changes ready".into(),
        "merge_approval" => "Merge approval".into(),
        "complete" => "Complete".into(),
        other => status_label(other),
    }
}

fn note_of(s: &DetailDeliveryStep) -> String {
    let v: Value = serde_json::from_str(&s.detail_json).unwrap_or(Value::Null);
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        return e.to_owned();
    }
    if let Some(c) = v.get("merge_commit").and_then(Value::as_str) {
        return c.get(..8).unwrap_or(c).to_owned();
    }
    if let Some(n) = v.get("note").and_then(Value::as_str) {
        return n.to_owned();
    }
    if let Some(lines) = v.get("lines").and_then(Value::as_array) {
        let lines: Vec<&str> = lines.iter().filter_map(Value::as_str).collect();
        return lines.join("; ");
    }
    String::new()
}

/// The Delivery tab's model.
pub(crate) fn delivery(d: &Detail) -> Delivery {
    let Some(run) = &d.delivery else {
        return Delivery {
            rows: d
                .workspaces
                .iter()
                .map(|w| DeliveryRow {
                    workspace: w.code.clone(),
                    branch: w.branch.clone(),
                    checks: "not_started".into(),
                    merge: "not_started".into(),
                    merge_note: String::new(),
                    deploy: "not_started".into(),
                    release: "not_started".into(),
                    cleanup: "not_started".into(),
                })
                .collect(),
            ..Delivery::default()
        };
    };
    let task_step = |kind: &str| {
        run.steps
            .iter()
            .find(|s| s.workspace.is_none() && s.step == kind)
            .map_or_else(|| "off".to_owned(), |s| s.status.clone())
    };
    let rows = run
        .steps
        .iter()
        .filter(|s| s.step == "merge")
        .filter_map(|s| {
            let code = s.workspace.clone()?;
            let detail = serde_json::from_str::<Value>(&s.detail_json).unwrap_or(Value::Null);
            let health = detail
                .get("health")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let branch = d
                .workspaces
                .iter()
                .find(|w| w.code == code)
                .map_or_else(String::new, |w| w.branch.clone());
            Some(DeliveryRow {
                branch: match &s.target_branch {
                    Some(t) => format!("{branch} → {t}"),
                    None => branch,
                },
                checks: if health.is_empty() {
                    "off".into()
                } else {
                    s.status.clone()
                },
                merge: s.status.clone(),
                merge_note: note_of(s),
                deploy: task_step("deploy"),
                release: task_step("release"),
                cleanup: task_step("cleanup"),
                workspace: code,
            })
        })
        .collect();
    let steps = run
        .steps
        .iter()
        .filter(|s| s.workspace.is_none())
        .map(|s| (step_label(&s.step), s.status.clone(), note_of(s)))
        .collect();
    Delivery {
        status: Some(run.status.clone()),
        when: run.started_at.map_or_else(
            || "not started yet".to_owned(),
            |at| format!("started {}", age(d.now, at)),
        ),
        rows,
        steps,
    }
}

// ---------- drawing ----------

fn pill_color(t: &Theme, status: &str) -> Rgba {
    match status {
        "not_started" | "skipped" | "cancelled" | "off" => t.c.gray,
        "pending" => t.c.fg3,
        "timed_out" => t.c.red,
        other => t.status_color(other),
    }
}

fn small(t: &Theme, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .text_size(px(11.5))
        .text_color(hsla(t.c.fg3))
        .child(text.into())
}

fn label(t: &Theme, text: &'static str) -> gpui::Div {
    div()
        .w(px(84.0))
        .flex_none()
        .text_size(px(11.5))
        .text_color(hsla(t.c.fg3))
        .child(text)
}

fn field(t: &Theme, name: &'static str, value: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .text_size(px(12.5))
        .child(label(t, name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(hsla(t.c.fg))
                .child(value),
        )
        .into_any_element()
}

fn bullets(t: &Theme, list: &[String], none: &'static str) -> AnyElement {
    if list.is_empty() {
        return div()
            .text_color(hsla(t.c.fg3))
            .child(none)
            .into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .children(
            list.iter()
                .map(|l| div().whitespace_normal().child(l.clone())),
        )
        .into_any_element()
}

/// A small status chip (dot and label), for table cells.
fn chip(t: &Theme, status: &str) -> AnyElement {
    let col = pill_color(t, status);
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .text_size(px(12.0))
        .text_color(hsla(if status == "not_started" {
            t.c.fg3
        } else {
            t.c.fg
        }))
        .child(div().size(px(7.0)).rounded_full().bg(hsla(col)))
        .child(match status {
            "not_started" => "—".to_owned(),
            other => status_label(other),
        })
        .into_any_element()
}

impl TakoApp {
    /// The tab bar.
    pub(crate) fn detail_tabs(&self, tab: Tab, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity().downgrade();
        let selected = Tab::ALL.iter().position(|x| *x == tab).unwrap_or(0);
        Segmented::new(
            &self.theme,
            "detail-tabs",
            Tab::ALL.iter().map(|x| x.label()),
            selected,
        )
        .on_select(move |i, _, cx| {
            let _gone = this.update(cx, |app, cx| app.detail_tab(Tab::ALL[i], cx));
        })
        .into_any_element()
    }

    /// Switches the tab.
    pub(crate) fn detail_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.tab = tab;
            d.picker = None;
        }
        cx.notify();
    }

    /// The Runs tab of the detail on show, once read.
    pub(crate) fn detail_runs(&self) -> Option<Runs> {
        let d = self.detail.as_ref()?;
        let Some(Ok(detail)) = self.store.detail.as_ref() else {
            return None;
        };
        Some(runs(detail, d.run, d.focus))
    }

    /// A key on the detail's Runs or Delivery tab; true when it was used.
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
            if let Some(by) = crate::keys::list_step(ks) {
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
        if let Some(by) = crate::keys::list_step(ks)
            && state.tab == Tab::Runs
        {
            self.detail_focus(by, cx);
            return true;
        }
        match (key, shift) {
            ("1", false) => self.detail_tab(Tab::Overview, cx),
            ("2", false) => self.detail_tab(Tab::Runs, cx),
            ("3", false) | ("d", false) => self.detail_tab(Tab::Delivery, cx),
            ("w", true) => self.rewrite_open(cx),
            _ if state.tab != Tab::Runs => return false,
            ("l" | "right", false) => self.detail_focus(1, cx),
            ("h" | "left", false) => self.detail_focus(-1, cx),
            ("[", false) => self.detail_run(-1, cx),
            ("]", false) => self.detail_run(1, cx),
            ("r", false) => self.stage_action("retry", cx),
            ("r", true) => self.set_picker(Some(0), cx),
            ("x", false) => self.stage_action("skip", cx),
            ("u", false) => self.stage_action("resume", cx),
            // A stage that doesn't wait for you leaves `a` to Attach.
            ("a", false) if self.stage_waits() => self.stage_decide(true, cx),
            ("x", true) => self.stage_decide(false, cx),
            _ => return false,
        }
        true
    }

    fn set_picker(&mut self, at: Option<usize>, cx: &mut Context<Self>) {
        let can = self
            .detail_runs()
            .and_then(|r| r.panel)
            .is_some_and(|p| p.can_retry);
        if let Some(d) = self.detail.as_mut() {
            d.picker = if can { at } else { None };
        }
        if at.is_some() && !can {
            self.toast("This run is over: nothing to reassign".into(), cx);
        }
        cx.notify();
    }

    /// Active agents as (code name, name).
    fn active_agents(&self) -> Vec<(String, String)> {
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

    fn detail_focus(&mut self, by: isize, cx: &mut Context<Self>) {
        let stops = self.detail_runs().map_or(0, |r| r.stops);
        if let Some(d) = self.detail.as_mut()
            && stops > 0
        {
            d.focus = crate::keys::wrap(d.focus, by, stops);
            d.reveal.follow(by);
        }
        cx.notify();
    }

    fn detail_run(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.detail_runs().map_or(0, |r| r.runs.len());
        if let Some(d) = self.detail.as_mut()
            && count > 0
        {
            d.run = d.run.saturating_add_signed(by).min(count - 1);
            d.focus = 0;
        }
        cx.notify();
    }

    /// Focuses stage `focus` (a click on its pill).
    pub(crate) fn detail_focus_at(&mut self, focus: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.detail.as_mut() {
            d.focus = focus;
        }
        cx.notify();
    }

    /// Retry, skip or resume the focused stage; retry asks first while an attempt is going.
    pub(crate) fn stage_action(&mut self, action: &str, cx: &mut Context<Self>) {
        let Some(p) = self.detail_runs().and_then(|r| r.panel) else {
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
        if p.going && action != "resume" {
            let name = p.title.split(" · ").next().unwrap_or(&p.key).to_owned();
            let (title, verb) = if action == "retry" {
                (format!("Retry {name}?"), "Retry")
            } else {
                (format!("Skip {name}?"), "Skip")
            };
            self.ask(
                Confirm {
                    title: title.into(),
                    body: format!(
                        "Attempt in {} is still going. It stops now and its unsaved work is lost.",
                        p.workspace
                    )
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
    fn stage_waits(&self) -> bool {
        self.detail_runs()
            .and_then(|r| r.panel)
            .is_some_and(|p| p.can_decide)
    }

    /// Approves (`a`) or rejects (`⇧X`, asked first) the focused stage when it waits for you.
    pub(crate) fn stage_decide(&mut self, approve: bool, cx: &mut Context<Self>) {
        let Some(p) = self.detail_runs().and_then(|r| r.panel) else {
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
        let name = p.title.split(" · ").next().unwrap_or(&p.key).to_owned();
        self.ask(
            Confirm {
                title: format!("Reject {name}?").into(),
                body: format!(
                    "{name} in {} fails: the workflow retries it, follows its fail path or blocks the task.",
                    p.workspace
                )
                .into(),
                label: "Reject".into(),
                danger: true,
                action: ConfirmAction::Stage(params),
            },
            cx,
        );
    }

    fn stage_reassign(&mut self, code: &str, name: &str, cx: &mut Context<Self>) {
        let Some(p) = self.detail_runs().and_then(|r| r.panel) else {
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
        let stage = p.title.split(" · ").next().unwrap_or(&p.key).to_owned();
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

    /// The Runs tab's body.
    pub(crate) fn runs_view(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = Arc::clone(&self.theme);
        let Some(m) = self.detail_runs() else {
            return Vec::new();
        };
        if m.runs.is_empty() {
            return vec![
                Card::new(&t)
                    .child(small(&t, "No runs yet. A run starts when the scheduler picks the task up from Ready."))
                    .into_any_element(),
            ];
        }
        let state_run = self.detail.as_ref().map_or(0, |d| d.run);
        let picked = state_run.min(m.runs.len() - 1);
        let selector = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .children(m.runs.iter().enumerate().map(|(i, (name, status))| {
                let on = i == picked;
                let col = pill_color(&t, status);
                div()
                    .id(("run", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(24.0))
                    .px(px(10.0))
                    .rounded(px(6.0))
                    .text_size(px(12.0))
                    .cursor_pointer()
                    .when(on, |d| {
                        d.bg(hsla(t.c.sel))
                            .text_color(hsla(t.c.fg))
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!on, |d| {
                        d.text_color(hsla(t.c.fg2)).hover(|s| s.bg(hsla(t.c.hover)))
                    })
                    .child(div().size(px(7.0)).rounded_full().bg(hsla(col)))
                    .child(name.clone())
                    .child(div().text_color(hsla(t.c.fg3)).child(status_label(status)))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        if let Some(d) = app.detail.as_mut() {
                            d.run = i;
                            d.focus = 0;
                        }
                        cx.notify();
                    }))
            }))
            .child(div().flex_1());
        let focus = self.detail.as_ref().map_or(0, |d| d.focus);
        let mut out = vec![selector.into_any_element()];
        for lane in &m.lanes {
            out.push(self.lane_view(&t, lane, focus, cx));
        }
        if let Some(p) = &m.panel {
            out.push(self.panel_view(&t, p, cx));
        }
        out
    }

    fn lane_view(
        &self,
        t: &Arc<Theme>,
        lane: &Lane,
        focus: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ws = self.ws_color_of(&lane.workspace).unwrap_or(t.c.fg2);
        let header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .h(px(18.0))
                    .px(px(6.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .bg(wash(ws, 0.15))
                    .font(t.fonts.mono.clone())
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(ws))
                    .child(lane.workspace.clone()),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.fg))
                    .child(lane.workflow.clone()),
            )
            .child(small(t, lane.resolved_from.clone()))
            .child(div().flex_1())
            .child(StatusBadge::new(t, lane.status.clone()))
            .child(
                div()
                    .w(px(80.0))
                    .h(px(4.0))
                    .rounded(px(2.0))
                    .bg(hsla(t.c.line))
                    .child(
                        div()
                            .h_full()
                            .rounded(px(2.0))
                            .w(px(80.0 * lane.progress.min(100) as f32 / 100.0))
                            .bg(hsla(t.c.accent)),
                    ),
            )
            .child(small(t, format!("{}%", lane.progress)));
        let mut strip = div().flex().flex_row().items_center().gap(px(6.0));
        for (ci, col) in lane.columns.iter().enumerate() {
            if ci > 0 {
                strip = strip.child(Icon::new(path::FORWARD, t.c.fg3).size(12.0));
            }
            let stack = div().flex().flex_col().gap(px(4.0)).children(
                col.iter()
                    .map(|p| self.pill_view(t, p, p.focus == focus, cx)),
            );
            strip = strip.child(stack);
        }
        let loops = lane.loops.iter().map(|l| {
            let max = l.max.map_or_else(String::new, |m| format!(" of {m}"));
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .text_size(px(11.5))
                .text_color(hsla(if l.taken > 0 { t.c.orange } else { t.c.fg3 }))
                .child(
                    Icon::new(
                        path::REFRESH,
                        if l.taken > 0 { t.c.orange } else { t.c.fg3 },
                    )
                    .size(12.0),
                )
                .child(format!("{} · looped {}{max}", l.text, l.taken))
        });
        Card::new(t)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(header)
                    .child(
                        div()
                            .id(SharedString::from(format!("lane-{}", lane.track)))
                            .overflow_x_scroll()
                            .child(strip),
                    )
                    .children(loops),
            )
            .into_any_element()
    }

    fn pill_view(
        &self,
        t: &Arc<Theme>,
        p: &Pill,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let col = pill_color(t, &p.status);
        let focus = p.focus;
        let mut tags = Vec::new();
        if p.attempts > 1 {
            tags.push(format!("×{}", p.attempts));
        }
        if p.optional {
            tags.push("optional".to_owned());
        }
        if p.manual {
            tags.push("manual".to_owned());
        }
        div()
            .id(("stage", focus))
            .children(self.detail.as_ref().and_then(|d| d.reveal.mark(focused)))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(7.0))
            .bg(wash(col, if focused { 0.22 } else { 0.10 }))
            .border_1()
            .border_color(hsla(if focused {
                t.c.accent
            } else if p.current {
                col
            } else {
                t.c.line
            }))
            .when(p.optional, |d| d.border_dashed())
            .cursor_pointer()
            .hover(|s| s.bg(wash(col, 0.18)))
            .child(div().size(px(7.0)).rounded_full().bg(hsla(col)))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(t.c.fg))
                    .child(p.name.clone()),
            )
            .when(!tags.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(t.c.fg3))
                        .child(tags.join(" · ")),
                )
            })
            .on_click(cx.listener(move |app, _, _, cx| app.detail_focus_at(focus, cx)))
            .into_any_element()
    }

    fn panel_view(&self, t: &Arc<Theme>, p: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let hint = |k: &'static str| -> SharedString { k.into() };
        let buttons = div()
            .flex()
            .flex_row()
            .gap(px(6.0))
            .child(
                Button::new(t, "stage-retry", "Retry")
                    .kind(ButtonKind::Secondary)
                    .icon(path::REFRESH)
                    .shortcut(hint("r"))
                    .disabled(!p.can_retry)
                    .on_click(cx.listener(|app, _, _, cx| app.stage_action("retry", cx))),
            )
            .child(
                Button::new(t, "stage-reassign", "Reassign")
                    .kind(ButtonKind::Secondary)
                    .icon(path::PERSON)
                    .shortcut(hint("⇧R"))
                    .disabled(!p.can_retry)
                    .on_click(cx.listener(|app, _, _, cx| app.set_picker(Some(0), cx))),
            )
            .when(p.can_skip, |d| {
                d.child(
                    Button::new(t, "stage-skip", "Skip")
                        .kind(ButtonKind::Secondary)
                        .shortcut(hint("x"))
                        .on_click(cx.listener(|app, _, _, cx| app.stage_action("skip", cx))),
                )
            })
            .when(p.can_decide, |d| {
                d.child(
                    Button::new(t, "stage-approve", "Approve")
                        .kind(ButtonKind::Primary)
                        .icon(path::CHECK)
                        .shortcut(hint("a"))
                        .on_click(cx.listener(|app, _, _, cx| app.stage_decide(true, cx))),
                )
                .child(
                    Button::new(t, "stage-reject", "Reject")
                        .kind(ButtonKind::Secondary)
                        .shortcut(hint("⇧X"))
                        .on_click(cx.listener(|app, _, _, cx| app.stage_decide(false, cx))),
                )
            })
            .when(p.can_resume, |d| {
                d.child(
                    Button::new(t, "stage-resume", "Resume")
                        .kind(ButtonKind::Primary)
                        .icon(path::PLAY)
                        .shortcut(hint("u"))
                        .on_click(cx.listener(|app, _, _, cx| app.stage_action("resume", cx))),
                )
            });
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg))
                    .child(p.title.clone()),
            )
            .child(
                StatusBadge::new(t, p.status.clone()).label(match p.status.as_str() {
                    "not_started" => "Not started".to_owned(),
                    s => status_label(s),
                }),
            )
            .child(div().flex_1())
            .child(buttons);
        let session = p
            .session
            .as_ref()
            .map_or_else(|| "none yet".to_owned(), |(_, handle)| handle.clone());
        let session_el = match &p.session {
            Some((id, handle)) => self.link(
                "stage-session",
                Ref::Session {
                    id: id.clone(),
                    handle: handle.clone(),
                },
            ),
            None => div().id("stage-session"),
        };
        let session_el = session_el
            .font(t.fonts.mono.clone())
            .text_size(px(12.0))
            .text_color(hsla(if p.session.is_some() {
                t.c.accent
            } else {
                t.c.fg3
            }))
            .child(session);
        let task = self.detail_model().and_then(Result::ok).map(|m| m.key);
        let agent = match &p.agent {
            Some(who) => self.agent_link(
                "stage-agent",
                who,
                task.as_deref(),
                div().child(who.clone()),
            ),
            None => div().child("not assigned yet").into_any_element(),
        };
        let history = p.history.iter().map(|a| {
            let row = match &a.session {
                Some((id, handle)) => self.link(
                    format!("attempt-{}", a.n),
                    Ref::Session {
                        id: id.clone(),
                        handle: handle.clone(),
                    },
                ),
                None => div().id(("attempt", a.n as usize)),
            };
            row.rounded_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .py(px(4.0))
                .border_t_1()
                .border_color(hsla(t.c.line))
                .text_size(px(12.0))
                .child(
                    div()
                        .w(px(64.0))
                        .flex_none()
                        .text_color(hsla(t.c.fg2))
                        .child(format!("Attempt {}", a.n)),
                )
                .child(chip(t, &a.status))
                .child(
                    div()
                        .w(px(70.0))
                        .flex_none()
                        .text_color(hsla(t.c.fg2))
                        .child(a.agent.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(hsla(t.c.fg2))
                        .child(a.note.clone()),
                )
                .child(small(t, a.when.clone()))
        });
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(7.0))
            .child(head)
            .child(field(t, "Agent", agent))
            .child(field(t, "Session", session_el))
            .child(field(t, "Times", p.times.clone()))
            .child(field(t, "Retries", p.retries.clone()))
            .child(field(t, "Inputs", bullets(t, &p.inputs, "none")))
            .child(field(t, "Outputs", bullets(t, &p.outputs, "none yet")))
            .child(field(t, "Artifacts", bullets(t, &p.artifacts, "none")));
        if let Some(e) = &p.error {
            body = body.child(field(
                t,
                "Error",
                div()
                    .text_color(hsla(t.c.red))
                    .whitespace_normal()
                    .child(e.clone()),
            ));
        }
        if let Some(h) = &p.handoff {
            body = body.child(field(
                t,
                "Handoff",
                div().whitespace_normal().child(h.clone()),
            ));
        }
        if !p.received.is_empty() {
            body = body.child(field(
                t,
                "Received",
                div().whitespace_normal().child(p.received.clone()),
            ));
        }
        body = body
            .child(div().pt(px(4.0)).child(small(t, "Attempts")))
            .child(div().flex().flex_col().children(history));
        if let Some(i) = self.detail.as_ref().and_then(|d| d.picker) {
            body = body.child(self.picker_view(t, i, cx));
        }
        Card::new(t).child(body).into_any_element()
    }

    fn picker_view(&self, t: &Arc<Theme>, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let agents = self.active_agents();
        div()
            .mt(px(6.0))
            .p(px(6.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(hsla(t.c.line2))
            .bg(hsla(t.c.raised))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                small(t, "Reassign to… (j k, Enter, Esc)")
                    .px(px(6.0))
                    .pb(px(2.0)),
            )
            .children(agents.into_iter().enumerate().map(|(i, (code, name))| {
                let on = i == at;
                let (c2, n2) = (code.clone(), name.clone());
                div()
                    .id(("reassign", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .h(px(26.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .when(on, |d| d.bg(hsla(t.c.sel)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(t.c.hover))))
                    .child(self.agent_avatar(&name, 18.0))
                    .child(div().text_color(hsla(t.c.fg)).child(name))
                    .child(small(t, code))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        app.set_picker(None, cx);
                        app.stage_reassign(&c2, &n2, cx);
                    }))
            }))
            .into_any_element()
    }

    /// The Delivery tab's body.
    pub(crate) fn delivery_view(&self) -> Vec<AnyElement> {
        let t = Arc::clone(&self.theme);
        let Some(Ok(detail)) = self.store.detail.as_ref() else {
            return Vec::new();
        };
        let m = delivery(detail);
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(Icon::new(path::MERGE, t.c.fg3).size(14.0))
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(t.c.fg))
                    .child("Delivery"),
            )
            .child(match &m.status {
                Some(s) => StatusBadge::new(&t, s.clone()).into_any_element(),
                None => small(&t, "begins when every workspace track is done").into_any_element(),
            })
            .child(div().flex_1())
            .child(small(&t, m.when.clone()));
        let cols = [
            "Workspace",
            "Checks",
            "Merge",
            "Deploy",
            "Release",
            "Cleanup",
        ];
        let widths = [170.0, 80.0, 0.0, 76.0, 76.0, 76.0];
        let cell = |w: f32, el: AnyElement| {
            let d = div().min_w_0().truncate();
            if w == 0.0 {
                d.flex_1().child(el)
            } else {
                d.w(px(w)).flex_none().child(el)
            }
        };
        let header = div().flex().flex_row().gap(px(8.0)).pb(px(6.0)).children(
            cols.iter()
                .zip(widths)
                .map(|(c, w)| cell(w, small(&t, *c).into_any_element())),
        );
        let rows = m.rows.iter().map(|r| {
            let ws = self.ws_color_of(&r.workspace).unwrap_or(t.c.fg2);
            let merge = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(chip(&t, &r.merge))
                .when(!r.merge_note.is_empty(), |d| {
                    d.child(
                        div()
                            .font(t.fonts.mono.clone())
                            .text_size(px(11.0))
                            .text_color(hsla(if r.merge == "failed" {
                                t.c.red
                            } else {
                                t.c.fg3
                            }))
                            .truncate()
                            .child(r.merge_note.clone()),
                    )
                })
                .into_any_element();
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(hsla(t.c.line))
                .child(cell(
                    170.0,
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(ws))
                                .child(r.workspace.clone()),
                        )
                        .child(
                            div()
                                .font(t.fonts.mono.clone())
                                .text_size(px(11.0))
                                .text_color(hsla(t.c.fg3))
                                .truncate()
                                .child(r.branch.clone()),
                        )
                        .into_any_element(),
                ))
                .child(cell(80.0, chip(&t, &r.checks)))
                .child(cell(0.0, merge))
                .child(cell(76.0, small(&t, r.deploy.clone()).into_any_element()))
                .child(cell(76.0, chip(&t, &r.release)))
                .child(cell(76.0, chip(&t, &r.cleanup)))
        });
        let table = Card::new(&t).child(
            div()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(head)
                .child(div().flex().flex_col().child(header).children(rows)),
        );
        let steps: Vec<AnyElement> = if m.steps.is_empty() {
            vec![small(&t, "No coordinated steps yet.").into_any_element()]
        } else {
            let mut v = Vec::new();
            for (i, (name, status, note)) in m.steps.iter().enumerate() {
                if i > 0 {
                    v.push(
                        Icon::new(path::FORWARD, t.c.fg3)
                            .size(12.0)
                            .into_any_element(),
                    );
                }
                let col = pill_color(&t, status);
                v.push(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(7.0))
                        .bg(wash(col, 0.10))
                        .border_1()
                        .border_color(hsla(t.c.line))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .child(div().size(px(7.0)).rounded_full().bg(hsla(col)))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(t.c.fg))
                                        .child(name.clone()),
                                ),
                        )
                        .child(small(
                            &t,
                            if note.is_empty() {
                                status_label(status)
                            } else {
                                note.clone()
                            },
                        ))
                        .into_any_element(),
                );
            }
            v
        };
        let coordinated = Card::new(&t).child(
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
                        .child(Icon::new(path::LINK, t.c.fg3).size(14.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(hsla(t.c.fg))
                                .child("Coordinated steps"),
                        )
                        .child(small(&t, "for every workspace together")),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .children(steps),
                ),
        );
        vec![table.into_any_element(), coordinated.into_any_element()]
    }
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_proto::detail::{
        DetailAttempt, DetailDelivery, DetailHandoff, DetailLoop, DetailRun, DetailStage,
        DetailTrack,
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

    /// A run that looped once: Build, Test failed, Fix, Test again (running); lint and docs
    /// run in parallel.
    pub(crate) fn looping() -> Detail {
        let mut d = crate::detail::model::tests::full();
        d.now = 600_000;
        d.runs = vec![
            DetailRun {
                id: "R2".into(),
                run_no: 2,
                status: "running".into(),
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
                    loops: vec![DetailLoop {
                        from: "fix".into(),
                        to: "test".into(),
                        on: "pass".into(),
                        max_attempts: Some(3),
                    }],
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

    #[test]
    fn a_looping_run_shows_attempts_and_handoffs() {
        let d = looping();
        let m = runs(&d, 0, 3);
        assert_eq!(m.runs[0], ("Run 2".into(), "running".into()));
        assert_eq!(m.stops, 5);
        let lane = &m.lanes[0];
        assert_eq!(lane.workflow, "TDD v3");
        let cols: Vec<Vec<&str>> = lane
            .columns
            .iter()
            .map(|c| c.iter().map(|p| p.key.as_str()).collect())
            .collect();
        assert_eq!(
            cols,
            [
                vec!["build"],
                vec!["lint", "docs"],
                vec!["test"],
                vec!["fix"]
            ]
        );
        let test = &lane.columns[2][0];
        assert_eq!(
            (test.attempts, test.status.as_str(), test.current),
            (2, "running", true)
        );
        assert_eq!(lane.loops[0].text, "Fix → Test");
        assert_eq!((lane.loops[0].taken, lane.loops[0].max), (1, Some(3)));

        let p = m.panel.unwrap();
        assert_eq!(p.key, "test");
        assert_eq!(p.session.as_ref().unwrap().1, "rex@SHOP-42.be");
        assert_eq!(
            p.handoff.as_deref(),
            Some("Nova → Rex: Fixed the token expiry; re-run the auth suite")
        );
        assert_eq!(
            p.history
                .iter()
                .map(|a| (a.n, a.status.as_str()))
                .collect::<Vec<_>>(),
            [(2, "running"), (1, "failed")]
        );
        assert!(p.going && p.can_retry && !p.can_resume && !p.can_skip);
        assert_eq!(p.artifacts, ["target/report.html"]);

        // The optional Fix can be skipped; an old run takes no actions.
        let fix = runs(&d, 0, 4).panel.unwrap();
        assert!(!fix.can_skip, "fix passed");
        let docs = runs(&d, 0, 2).panel.unwrap();
        assert!(!docs.can_skip, "already skipped");
        let old = runs(&d, 1, 0);
        assert!(old.lanes.is_empty() && old.panel.is_none());
    }

    #[test]
    fn delivery_has_a_row_per_workspace_and_the_coordinated_steps() {
        let mut d = looping();
        assert_eq!(delivery(&d).status, None, "not begun");
        d.delivery = Some(DetailDelivery {
            id: "D1".into(),
            status: "running".into(),
            started_at: Some(1_000),
            steps: vec![
                DetailDeliveryStep {
                    step: "changes_ready".into(),
                    status: "passed".into(),
                    detail_json: "{}".into(),
                    ..DetailDeliveryStep::default()
                },
                DetailDeliveryStep {
                    workspace: Some(d.workspaces[0].code.clone()),
                    step: "merge".into(),
                    position: 10,
                    status: "passed".into(),
                    detail_json: r#"{"health":"make smoke","merge_commit":"0123456789ab"}"#.into(),
                    target_branch: Some("main".into()),
                    ..DetailDeliveryStep::default()
                },
                DetailDeliveryStep {
                    step: "cleanup".into(),
                    position: 910,
                    status: "pending".into(),
                    detail_json: "{}".into(),
                    ..DetailDeliveryStep::default()
                },
            ],
            ..DetailDelivery::default()
        });
        let m = delivery(&d);
        assert_eq!(m.status.as_deref(), Some("running"));
        let r = &m.rows[0];
        assert!(r.branch.ends_with(" → main"), "{}", r.branch);
        assert_eq!((r.checks.as_str(), r.merge.as_str()), ("passed", "passed"));
        assert_eq!(r.merge_note, "01234567");
        assert_eq!((r.release.as_str(), r.cleanup.as_str()), ("off", "pending"));
        assert_eq!(
            m.steps.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
            ["Changes ready", "Cleanup"]
        );
    }

    /// 2 opens Runs, j moves the focus, r on a running attempt asks first and Enter sends the
    /// retry; Shift+R opens the agent picker; d opens Delivery.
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
            assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Runs);
        });
        cx.simulate_keystrokes("j j j");
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail_runs().unwrap().panel.unwrap().key, "test");
        });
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

        cx.simulate_keystrokes("d");
        cx.update(|window, cx| window.draw(cx).clear(cx));
        view.read_with(cx, |app, _| {
            assert_eq!(app.detail.as_ref().unwrap().tab, Tab::Delivery);
        });
    }
}
