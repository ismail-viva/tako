//! The task page's graphs: a run's tracks and a delivery's steps as one [`Graph`] each, with
//! what each node stands for. Pure, so it is tested without a window.

use tako_proto::detail::{
    Detail, DetailAttempt, DetailDelivery, DetailDeliveryStep, DetailRun, DetailTrack,
};

use crate::components::badge::status_label;
use crate::flow::layout::{Lane, Link, Unit};
use crate::flow::{Graph, Head, Node, Path};

/// `end` in a workflow: no stage.
const END: &str = "end";

/// How long from `from` to `to`, short: `20s`, `4m`, `1h 24m`.
pub(super) fn took(from: i64, to: i64) -> String {
    let s = (to - from).max(0) / 1000;
    match s {
        0..60 => format!("{s}s"),
        60..3_600 => format!("{}m", s / 60),
        3_600..86_400 if s % 3_600 >= 60 => format!("{}h {}m", s / 3_600, s % 3_600 / 60),
        3_600..86_400 => format!("{}h", s / 3_600),
        _ => format!("{}d", s / 86_400),
    }
}

/// When `at` was: `just now`, `4m ago`.
pub(super) fn ago(now: i64, at: i64) -> String {
    if now - at < 60_000 {
        "just now".into()
    } else {
        format!("{} ago", took(at, now))
    }
}

/// The workspace's name, by its short code.
pub(super) fn workspace_name(d: &Detail, code: &str) -> String {
    d.workspaces
        .iter()
        .find(|w| w.code == code)
        .map_or_else(|| code.to_owned(), |w| w.name.clone())
}

/// Who runs the next attempt of a stage with `role` in `workspace`.
pub(super) fn assigned(d: &Detail, workspace: &str, role: Option<&str>) -> Option<String> {
    let here = || {
        d.agents
            .iter()
            .filter(|a| a.workspace == workspace && a.unassigned_reason.is_none())
    };
    here()
        .find(|a| role.is_some_and(|r| r == a.role))
        .or_else(|| here().find(|a| a.is_lead))
        .map(|a| a.agent.clone())
}

/// How often attempts of `stages` ended the way `on` says, as the daemon counts a loop's limit.
fn taken(t: &DetailTrack, stages: &[&str], on: &str) -> u32 {
    let n = t
        .attempts
        .iter()
        .filter(|a| stages.contains(&a.stage_key.as_str()))
        .filter(|a| match on.strip_prefix("result ") {
            Some(name) => a.result.as_deref() == Some(name),
            None if on == "pass" => a.status == "passed" && a.result.is_none(),
            None => matches!(a.status.as_str(), "failed" | "timed_out"),
        })
        .count();
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn stage_sub(
    now: i64,
    last: Option<&DetailAttempt>,
    n: usize,
    next: Option<&str>,
    manual: bool,
) -> String {
    let Some(a) = last else {
        return match (manual, next) {
            (true, _) => "Your decision".into(),
            (false, Some(who)) => format!("Next: {who}"),
            (false, None) => "Not started".into(),
        };
    };
    match a.status.as_str() {
        "waiting" => return "Waits for you".into(),
        "skipped" | "cancelled" | "pending" => return status_label(&a.status),
        _ => {}
    }
    let time = a
        .started_at
        .map(|s| took(s, a.finished_at.unwrap_or(now)))
        .unwrap_or_default();
    let who = match (&a.agent, manual) {
        (Some(who), _) => who.clone(),
        (None, true) => "You".into(),
        (None, false) => "Tako".into(),
    };
    [
        who,
        time,
        if n > 1 {
            format!("×{n}")
        } else {
            String::new()
        },
    ]
    .into_iter()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

/// What a node of a run stands for: its track and its stage.
pub(crate) type Stop = (usize, usize);

/// A run's tracks, one lane each.
pub(crate) fn run(d: &Detail, r: &DetailRun) -> (Graph, Vec<Stop>) {
    let mut g = Graph::default();
    let mut stops = Vec::new();
    for (ti, t) in r.tracks.iter().enumerate() {
        g.heads.push(Head {
            code: Some(t.workspace.clone()),
            name: workspace_name(d, &t.workspace),
            note: if r.profile.is_empty() {
                format!("{} v{}", t.workflow, t.version)
            } else {
                format!(
                    "{} v{} · {}",
                    t.workflow,
                    t.version,
                    status_label(&r.profile)
                )
            },
            status: t.status.clone(),
        });
        let mut lane = Lane::default();
        // Each stage is a unit: a group's stages are done in turn by one agent, joined by
        // "same agent" paths. A key (a stage's or a group's) with the unit a path to it
        // reaches, the unit a path from it leaves, and its stages' keys.
        let mut keys: Vec<(&str, usize, usize, Vec<&str>)> = Vec::new();
        for (si, s) in t.stages.iter().enumerate() {
            let node = g.nodes.len();
            stops.push((ti, si));
            let all: Vec<&DetailAttempt> =
                t.attempts.iter().filter(|a| a.stage_key == s.key).collect();
            let last = all.last().copied();
            let status = last.map_or("not_started", |a| a.status.as_str());
            let next = assigned(d, &t.workspace, s.role.as_deref());
            g.nodes.push(Node {
                name: s.name.clone(),
                status: status.to_owned(),
                sub: stage_sub(d.now, last, all.len(), next.as_deref(), s.manual),
                face: last
                    .filter(|a| !matches!(a.status.as_str(), "skipped" | "cancelled"))
                    .and_then(|a| a.agent.clone()),
            });
            let unit = lane.units.len();
            lane.units.push(Unit {
                nodes: vec![node],
                group: false,
            });
            keys.push((&s.key, unit, unit, vec![&s.key]));
            if let Some(group) = s.group.as_deref() {
                match keys.iter_mut().find(|(k, ..)| *k == group) {
                    Some(g) => {
                        g.2 = unit;
                        g.3.push(&s.key);
                    }
                    None => keys.push((group, unit, unit, vec![&s.key])),
                }
            }
        }
        let mut paths = Vec::new();
        let at = |key: &str| keys.iter().find(|(k, ..)| *k == key);
        for e in t.edges.iter().filter(|e| e.to != END) {
            let (Some(source), Some(target)) = (at(&e.from), at(&e.to)) else {
                continue;
            };
            let (from, to) = (source.2, target.1);
            lane.links.push(Link {
                from,
                to,
                pass: e.on == "pass",
            });
            paths.push(Path {
                on: e.on.strip_prefix("result ").unwrap_or(&e.on).to_owned(),
                back: to <= from,
                taken: taken(t, &source.3, &e.on),
                max: e.max_attempts,
                kind: super::super::flow::Kind::of(&e.kind),
            });
        }
        g.lanes.push(lane);
        g.paths.push(paths);
    }
    (g, stops)
}

/// A delivery step's name, with its workspace where the task has several.
pub(super) fn step_name(d: &Detail, s: &DetailDeliveryStep) -> String {
    let name = match s.step.as_str() {
        "changes_ready" => "Changes ready".to_owned(),
        "trial" => "Trial merge".to_owned(),
        "merge_approval" => "Your OK".to_owned(),
        "cleanup" => "Clean up".to_owned(),
        "complete" => "Done".to_owned(),
        step => status_label(step),
    };
    match s.workspace.as_deref() {
        Some(code) if d.workspaces.len() > 1 => format!("{name}, {}", workspace_name(d, code)),
        _ => name,
    }
}

/// The steps that say how far a delivery is; the others are Tako's own bookkeeping.
pub(super) fn telling_step(step: &str) -> bool {
    matches!(
        step,
        "trial" | "merge_approval" | "merge" | "deploy" | "release"
    )
}

/// The newest delivery, or the one to come with nothing done yet: a delivery whose work was sent
/// back is history once the stages run again.
pub(crate) fn delivery_of(d: &Detail) -> Option<DetailDelivery> {
    let working = d.runs.first().is_some_and(|r| r.status == "running");
    let over = |x: &DetailDelivery| working || x.status == "cancelled";
    if let Some(x) = d.delivery.as_ref().filter(|x| !over(x)) {
        return Some(x.clone());
    }
    if d.planned.is_empty() {
        return None;
    }
    let mut steps = Vec::new();
    for step in &d.planned {
        let one = |workspace: Option<String>, target_branch| DetailDeliveryStep {
            step: step.clone(),
            workspace,
            status: "pending".into(),
            detail_json: "{}".into(),
            target_branch,
            ..DetailDeliveryStep::default()
        };
        if matches!(step.as_str(), "trial" | "merge") && !d.workspaces.is_empty() {
            for w in &d.workspaces {
                steps.push(one(Some(w.code.clone()), w.base_branch.clone()));
            }
        } else {
            steps.push(one(None, None));
        }
    }
    Some(DetailDelivery {
        status: "pending".into(),
        steps,
        ..DetailDelivery::default()
    })
}

/// `a` with `b`'s lanes under its own.
pub(super) fn joined(mut a: Graph, b: Graph) -> Graph {
    let by = a.nodes.len();
    a.lanes.extend(b.lanes.into_iter().map(|mut lane| {
        for n in lane.units.iter_mut().flat_map(|u| &mut u.nodes) {
            *n += by;
        }
        lane
    }));
    a.nodes.extend(b.nodes);
    a.heads.extend(b.heads);
    a.paths.extend(b.paths);
    a
}

/// A delivery step's status as the graph shows it: the merge approval waits for you.
pub(super) fn step_status(run: &DetailDelivery, s: &DetailDeliveryStep) -> String {
    let waits = s.step == "merge_approval"
        && !matches!(s.status.as_str(), "passed" | "failed" | "skipped")
        && run.status == "awaiting_approval";
    match s.status.as_str() {
        _ if waits => "waiting".into(),
        "pending" => "not_started".into(),
        other => other.to_owned(),
    }
}

/// A delivery's steps, one after the other, the workspaces' merges side by side.
pub(crate) fn delivery(d: &Detail, run: &DetailDelivery) -> Graph {
    let mut g = Graph::default();
    let mut lane = Lane::default();
    let mut last: Option<&str> = None;
    for s in &run.steps {
        let status = step_status(run, s);
        let sub = match status.as_str() {
            "waiting" => "Waits for you".into(),
            "not_started" if s.step == "merge_approval" => "Your decision".into(),
            "not_started" => match (&s.target_branch, s.step.as_str()) {
                (Some(branch), "merge") => format!("into {branch}"),
                (Some(branch), "trial") => format!("on {branch}"),
                _ => "Tako".into(),
            },
            "passed" if s.step == "merge_approval" => "You approved".into(),
            other => match (s.started_at, s.finished_at) {
                (Some(a), Some(b)) => format!("{} · {}", status_label(other), took(a, b)),
                (Some(a), None) => format!("{} · {}", status_label(other), took(a, d.now)),
                _ => status_label(other),
            },
        };
        let node = g.nodes.len();
        g.nodes.push(Node {
            name: step_name(d, s),
            status,
            sub,
            face: None,
        });
        if last == Some(s.step.as_str())
            && let Some(u) = lane.units.last_mut()
        {
            u.nodes.push(node);
            u.group = true;
        } else {
            lane.units.push(Unit {
                nodes: vec![node],
                group: false,
            });
        }
        last = Some(&s.step);
    }
    let mut paths = Vec::new();
    for to in 1..lane.units.len() {
        lane.links.push(Link {
            from: to - 1,
            to,
            pass: true,
        });
        paths.push(Path {
            on: "pass".into(),
            ..Path::default()
        });
    }
    let mut targets: Vec<&str> = run
        .steps
        .iter()
        .filter_map(|s| s.target_branch.as_deref())
        .collect();
    targets.sort_unstable();
    targets.dedup();
    g.heads.push(Head {
        code: None,
        name: "Delivery".into(),
        note: if targets.is_empty() {
            String::new()
        } else {
            format!("into {}", targets.join(", "))
        },
        status: run.status.clone(),
    });
    g.lanes.push(lane);
    g.paths.push(paths);
    g
}
