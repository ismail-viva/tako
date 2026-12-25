//! The task detail screen's view model (step 7.4): takod's `task.detail` shaped the way the
//! design lays it out (a header, the main column's cards and the right column), ready to draw.
//! Pure, so every field's place is tested here.

use std::collections::BTreeMap;

use tako_proto::detail::{Detail, DetailAgent};

use super::graph::ago;
use crate::components::badge::status_label;
use crate::dashboard::model::{age, approval_label, describe};

/// One line of a list: the text, a dimmer note after it, a status pill and a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Line {
    /// The main text.
    pub(crate) text: String,
    /// What follows, dimmer (who, where, when).
    pub(crate) meta: String,
    /// A status for a pill, when the row has one.
    pub(crate) status: Option<String>,
    /// Longer text under the line (a description, a result, a note's body).
    pub(crate) body: Option<String>,
}

impl Line {
    fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            meta: String::new(),
            status: None,
            body: None,
        }
    }

    fn meta(mut self, parts: &[Option<String>]) -> Self {
        self.meta = join(parts);
        self
    }

    fn status(mut self, status: &str) -> Self {
        self.status = Some(status.to_owned());
        self
    }

    fn body(mut self, body: Option<&str>) -> Self {
        self.body = text(body);
        self
    }
}

/// One line of a checklist (an acceptance criterion or a definition-of-done item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tick {
    /// The line, without its bullet or box.
    pub(crate) text: String,
    /// Ticked (`- [x]`, `✓`).
    pub(crate) met: bool,
}

/// A checklist read from markdown-ish text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Checklist {
    /// Its lines.
    pub(crate) ticks: Vec<Tick>,
    /// Whether any line had a box (`[ ]`, `[x]`, `✓`, `○`), so ticks mean something.
    pub(crate) marked: bool,
}

impl Checklist {
    /// Reads one line per item, dropping bullets and numbers and reading boxes.
    fn parse(text: Option<&str>) -> Self {
        let mut list = Self::default();
        for raw in text.unwrap_or_default().lines() {
            let mut s = raw.trim();
            for bullet in ["- ", "* ", "+ ", "• "] {
                if let Some(rest) = s.strip_prefix(bullet) {
                    s = rest.trim_start();
                    break;
                }
            }
            if let Some((n, rest)) = s.split_once(['.', ')'])
                && !n.is_empty()
                && n.chars().all(|c| c.is_ascii_digit())
            {
                s = rest.trim_start();
            }
            let mut met = false;
            for (mark, ticked) in [
                ("[ ]", false),
                ("[x]", true),
                ("[X]", true),
                ("✓", true),
                ("○", false),
            ] {
                if let Some(rest) = s.strip_prefix(mark) {
                    list.marked = true;
                    met = ticked;
                    s = rest.trim_start();
                    break;
                }
            }
            if !s.is_empty() {
                list.ticks.push(Tick {
                    text: s.to_owned(),
                    met,
                });
            }
        }
        list
    }

    /// Ticks what the newest check that went through the criteria found met.
    fn checked(mut self, d: &Detail) -> Self {
        let found = d
            .checks
            .iter()
            .filter(|c| c.criteria_json.is_some())
            .max_by_key(|c| c.created_at)
            .map(|c| super::stage::criteria(c.criteria_json.as_deref()))
            .unwrap_or_default();
        let same = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .collect::<String>()
                .to_lowercase()
        };
        for tick in &mut self.ticks {
            let want = same(&tick.text);
            // A note may follow the criterion's words.
            if let Some((met, _)) = found
                .iter()
                .find(|(_, text)| !want.is_empty() && same(text).starts_with(&want))
            {
                tick.met = *met;
                self.marked = true;
            }
        }
        self
    }

    /// How many are ticked.
    pub(crate) fn met(&self) -> usize {
        self.ticks.iter().filter(|t| t.met).count()
    }

    /// The pill after the title: `2 of 3 met`, or the count when nothing is boxed.
    pub(crate) fn tally(&self) -> String {
        let n = self.ticks.len();
        if self.marked {
            format!("{} of {n} met", self.met())
        } else if n == 1 {
            "1 criterion".into()
        } else {
            format!("{n} criteria")
        }
    }

    /// Whether every line is ticked.
    pub(crate) fn all_met(&self) -> bool {
        self.marked && !self.ticks.is_empty() && self.met() == self.ticks.len()
    }
}

/// One work item, as a row of the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    /// `w1`, by plan order.
    pub(crate) n: String,
    /// implement, test, fix, review…
    pub(crate) kind: String,
    /// Its title.
    pub(crate) title: String,
    /// Attempt, start and finish, dimmer under the title.
    pub(crate) note: String,
    /// Its description and result.
    pub(crate) body: Option<String>,
    /// `After w1` (what it waits on).
    pub(crate) dep: String,
    /// The workspace's short code.
    pub(crate) workspace: Option<String>,
    /// Who works on it.
    pub(crate) agent: Option<String>,
    /// Its status.
    pub(crate) status: String,
}

/// One check run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Run {
    /// `Final verification`.
    pub(crate) kind: String,
    /// When it ran.
    pub(crate) age: String,
    /// Its summary.
    pub(crate) summary: String,
    /// More, when it has some.
    pub(crate) details: Option<String>,
    /// passed, failed…
    pub(crate) status: String,
}

/// The check runs of one iteration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Iteration {
    /// Its number.
    pub(crate) n: u32,
    /// Its overall status: failed, passed or pending.
    pub(crate) status: &'static str,
    /// The pill: `Passing`, `1 failed`, `Running`.
    pub(crate) label: String,
    /// Its runs, oldest first.
    pub(crate) runs: Vec<Run>,
}

/// A workspace of the task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workspace {
    /// `Backend`.
    pub(crate) name: String,
    /// `be`.
    pub(crate) code: String,
    /// Its status.
    pub(crate) status: String,
    /// The shared worktree, when it has one.
    pub(crate) path: Option<String>,
    /// Branch, base, mode and merge, dimmer.
    pub(crate) meta: String,
}

/// A row of Agents and sessions: a session (by handle) or an assigned agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Person {
    /// Who, for the avatar (a name or a handle).
    pub(crate) who: String,
    /// The handle, or `Nova (nova)`.
    pub(crate) label: String,
    /// The session's id, for a session's row.
    pub(crate) session: Option<String>,
    /// Whether `label` is a session handle (drawn in its workspace's colour).
    pub(crate) is_handle: bool,
    /// Role, workspace, worktree and times, dimmer.
    pub(crate) note: String,
    /// The session's status.
    pub(crate) status: Option<String>,
}

/// A task this one depends on or blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dep {
    /// `Depends on` or `Blocks`.
    pub(crate) rel: &'static str,
    /// `SHOP-41`.
    pub(crate) key: String,
    /// Its title.
    pub(crate) title: String,
    /// Its status.
    pub(crate) status: String,
}

/// A note on the task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Note {
    /// Who wrote it.
    pub(crate) who: String,
    /// `Decision`, `Feedback` or `Note`.
    pub(crate) kind: String,
    /// Pinned notes go into every recap.
    pub(crate) pinned: bool,
    /// `3h ago`.
    pub(crate) age: String,
    /// Its text.
    pub(crate) body: String,
}

/// What an entry of the activity is about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Everything.
    #[default]
    All,
    /// Stages, sessions, deliveries and work items.
    Work,
    /// Check runs.
    Checks,
    /// What you or an agent decided or asked.
    Decisions,
}

impl Kind {
    /// The filter's order.
    pub(crate) const ALL: [Self; 4] = [Self::All, Self::Work, Self::Checks, Self::Decisions];

    /// Its label.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Work => "Work",
            Self::Checks => "Checks",
            Self::Decisions => "Decisions",
        }
    }

    /// What `action` is about.
    fn of(action: &str) -> Self {
        match action.split('.').next().unwrap_or_default() {
            "check_run" => Self::Checks,
            "approval" | "decision" | "note" | "task_note" => Self::Decisions,
            _ => Self::Work,
        }
    }
}

/// A timeline entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Event {
    /// What it is about.
    pub(crate) kind: Kind,
    /// Its colour and icon: a status.
    pub(crate) status: &'static str,
    /// Who did it.
    pub(crate) who: String,
    /// What happened.
    pub(crate) text: String,
    /// `3h ago`.
    pub(crate) age: String,
    /// The raw action (`work_item.done`), in mono.
    pub(crate) action: String,
}

impl Event {
    fn new(who: String, text: String, age: String, action: String) -> Self {
        let end = action.rsplit('.').next().unwrap_or_default();
        let status = match end {
            "passed" | "done" | "approved" | "merged" | "completed" => "passed",
            "failed" | "timed_out" | "denied" | "rejected" | "crashed" => "failed",
            "blocked" => "blocked",
            "started" | "start" | "resumed" | "retried" => "running",
            "requested" | "created" if action.starts_with("approval") => "waiting",
            _ if action.starts_with("decision") => "decision",
            _ => "",
        };
        Self {
            kind: Kind::of(&action),
            status,
            who,
            text,
            age,
            action,
        }
    }
}

/// Where something that waits for you is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Goto {
    /// A stage: its run (0 the newest) and its node.
    Run(usize, usize),
    /// A delivery step.
    Delivery(usize),
    /// Needs you.
    Needs,
}

/// The one thing that waits for you, as the header's banner says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Need {
    /// `waiting` or `failed`, for its colour.
    pub(crate) status: &'static str,
    /// `Approve design waits for you.`
    pub(crate) title: String,
    /// What it holds up, or why it stopped.
    pub(crate) text: String,
    /// The button.
    pub(crate) label: &'static str,
    /// What the button shows.
    pub(crate) to: Goto,
}

/// What waits for you on `d`: a stage, the merge, a failed delivery, a block, then any other
/// approval.
pub(crate) fn need(d: &Detail) -> Option<Need> {
    let run = d.runs.first().filter(|r| r.status == "running");
    if let Some(r) = run {
        let (g, stops) = super::graph::run(d, r);
        if let Some(at) = g.nodes.iter().position(|n| n.status == "waiting") {
            let place = super::graph::workspace_name(d, &r.tracks[stops[at].0].workspace);
            return Some(Need {
                status: "waiting",
                title: format!("{} waits for you.", g.nodes[at].name),
                text: format!("{place} can't go on until you decide."),
                label: "Decide",
                to: Goto::Run(0, at),
            });
        }
    }
    if let Some(run) = &d.delivery {
        let g = super::graph::delivery(d);
        let find = |status: &str| g.nodes.iter().position(|n| n.status == status);
        if let Some(at) = find("waiting") {
            return Some(Need {
                status: "waiting",
                title: "The merge waits for you.".into(),
                text: "Every track is done.".into(),
                label: "Review",
                to: Goto::Delivery(at),
            });
        }
        if run.status == "failed"
            && d.task.status == "blocked"
            && let Some(at) = find("failed")
        {
            return Some(Need {
                status: "failed",
                title: format!("{} stopped.", g.nodes[at].name),
                text: text(d.task.blocked_reason.as_deref()).unwrap_or_default(),
                label: "Show",
                to: Goto::Delivery(at),
            });
        }
    }
    let asked = d.approvals.iter().rfind(|a| a.status == "pending");
    if let Some(why) = text(d.task.blocked_reason.as_deref()) {
        // The stage it is blocked on, when a track is.
        let stage = run.and_then(|r| {
            let (_, stops) = super::graph::run(d, r);
            stops.iter().position(|(t, s)| {
                let t = &r.tracks[*t];
                t.status == "blocked" && t.current_stage_key.as_ref() == Some(&t.stages[*s].key)
            })
        });
        return Some(Need {
            status: "failed",
            title: "Blocked.".into(),
            text: why,
            label: "Show",
            to: match (stage, asked) {
                (Some(at), _) => Goto::Run(0, at),
                (None, _) => Goto::Needs,
            },
        });
    }
    asked.map(|a| Need {
        status: "waiting",
        title: format!("{}: {}", approval_label(&a.kind), a.title),
        text: String::new(),
        label: "Review",
        to: Goto::Needs,
    })
}

/// How far one workspace's track is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Progress {
    /// The workspace's short code.
    pub(crate) code: String,
    /// The stage it is on, or how it ended.
    pub(crate) stage: String,
    /// The track's status.
    pub(crate) status: String,
    /// Every stage's status, in order.
    pub(crate) stages: Vec<String>,
    /// The node its stage is in the Run tab.
    pub(crate) at: usize,
}

fn progress(d: &Detail) -> Vec<Progress> {
    let Some(r) = d.runs.first() else {
        return Vec::new();
    };
    let (g, stops) = super::graph::run(d, r);
    r.tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let nodes: Vec<usize> = (0..stops.len()).filter(|n| stops[*n].0 == i).collect();
            let on = nodes.iter().copied().find(|n| {
                let s = &t.stages[stops[*n].1];
                t.current_stage_key.is_some()
                    && (t.current_stage_key.as_ref() == Some(&s.key)
                        || t.current_stage_key == s.group)
            });
            let waits = on.is_some_and(|n| g.nodes[n].status == "waiting");
            Progress {
                code: t.workspace.clone(),
                stage: on.map_or_else(
                    || format!("{}% done", t.progress),
                    |n| g.nodes[n].name.clone(),
                ),
                status: if waits {
                    "waiting".into()
                } else {
                    t.status.clone()
                },
                stages: nodes.iter().map(|n| g.nodes[*n].status.clone()).collect(),
                at: on.or_else(|| nodes.last().copied()).unwrap_or(0),
            }
        })
        .collect()
}

/// The screen's model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Model {
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Its title.
    pub(crate) title: String,
    /// Its status, for the pill.
    pub(crate) status: String,
    /// Its stage, as the pill says it.
    pub(crate) stage: String,
    /// Its iteration.
    pub(crate) iteration: u32,
    /// P0 to P4.
    pub(crate) priority: u8,
    /// The profile its next run starts on (`economy`, `balanced`, `performance`).
    pub(crate) profile: String,
    /// That profile is set on the task itself (else it is the project's).
    pub(crate) profile_own: bool,
    /// Its type (`Feature`) and the type's `#RRGGBB`.
    pub(crate) kind: Option<(String, String)>,
    /// What waits for you.
    pub(crate) need: Option<Need>,
    /// How far each workspace is.
    pub(crate) progress: Vec<Progress>,
    /// The lead agent, if any.
    pub(crate) lead: Option<String>,
    /// The task branch.
    pub(crate) branch: String,
    /// The meta line after lead and branch: `Started 5h ago`, `Created by Atlas`.
    pub(crate) meta: Vec<String>,
    /// Why it's blocked, as a banner.
    pub(crate) blocked: Option<String>,
    /// The rest, as label and value pairs in the right column's Details.
    pub(crate) facts: Vec<(&'static str, String)>,
    /// Its goal.
    pub(crate) goal: Option<String>,
    /// Its description, under the goal.
    pub(crate) description: Option<String>,
    /// Its scope.
    pub(crate) scope: Option<String>,
    /// Its acceptance criteria.
    pub(crate) criteria: Checklist,
    /// Its definition of done.
    pub(crate) done: Checklist,
    /// Its risks.
    pub(crate) risks: Option<String>,
    /// Its work items, in plan order.
    pub(crate) items: Vec<Item>,
    /// Its check runs by iteration, newest first.
    pub(crate) iterations: Vec<Iteration>,
    /// Its approvals.
    pub(crate) approvals: Vec<Line>,
    /// Its workspaces.
    pub(crate) workspaces: Vec<Workspace>,
    /// Its sessions, then its agents.
    pub(crate) people: Vec<Person>,
    /// What it depends on and blocks.
    pub(crate) deps: Vec<Dep>,
    /// Its notes.
    pub(crate) notes: Vec<Note>,
    /// What happened, newest first as takod sends it.
    pub(crate) timeline: Vec<Event>,
}

impl Model {
    /// The Work items title's count: `5 · 3 done`.
    pub(crate) fn items_tally(&self) -> String {
        let done = self.items.iter().filter(|i| i.status == "done").count();
        match (self.items.len(), done) {
            (0, _) => String::new(),
            (n, d) if d == n => format!("{n} · all done"),
            (n, d) => format!("{n} · {d} done"),
        }
    }
}

fn join(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .filter(|p| !p.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join(" · ")
}

fn text(v: Option<&str>) -> Option<String> {
    v.map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

fn when(now: i64, at: Option<i64>) -> Option<String> {
    at.map(|at| ago(now, at))
}

fn due(now: i64, at: i64) -> String {
    if at > now {
        format!("in {}", age(at, now))
    } else {
        format!("{} ago", age(now, at))
    }
}

/// A note kind as the screen says it.
fn note_label(kind: &str) -> &'static str {
    match kind {
        "decision" => "Decision",
        "feedback" => "Feedback",
        _ => "Note",
    }
}

/// `final_verification` as `Final verification`.
fn check_kind(kind: &str) -> String {
    let words = kind.replace('_', " ");
    let mut c = words.chars();
    c.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + c.as_str()
    })
}

/// The model of `d`, ages counted from `now` (Unix ms).
#[must_use]
pub(crate) fn build(d: &Detail) -> Model {
    let t = &d.task;
    let now = d.now;
    let meta = [
        when(now, t.started_at).map(|a| format!("Started {a}")),
        t.created_by.as_ref().map(|c| format!("Created by {c}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    Model {
        key: t.key.clone(),
        title: t.title.clone(),
        status: t.status.clone(),
        stage: status_label(&t.status),
        iteration: t.iteration,
        priority: u8::try_from(t.priority).unwrap_or(4),
        profile: t.profile_effective.clone(),
        profile_own: t.profile.is_some(),
        kind: t
            .task_type
            .clone()
            .map(|name| (name, t.type_color.clone().unwrap_or_default())),
        need: need(d),
        progress: progress(d),
        lead: t.lead.clone(),
        branch: t.branch_name.clone(),
        meta,
        blocked: text(t.blocked_reason.as_deref()),
        facts: facts(d),
        goal: text(t.goal.as_deref()),
        description: text(t.description.as_deref()),
        scope: text(t.scope.as_deref()),
        criteria: Checklist::parse(t.acceptance_criteria.as_deref()).checked(d),
        done: Checklist::parse(t.definition_of_done.as_deref()),
        risks: text(t.risks.as_deref()),
        items: items(d),
        iterations: iterations(d),
        approvals: approvals(d),
        workspaces: workspaces(d),
        people: people(d),
        deps: d
            .depends_on
            .iter()
            .map(|l| (l, "Depends on"))
            .chain(d.blocks.iter().map(|l| (l, "Blocks")))
            .map(|(l, rel)| Dep {
                rel,
                key: l.key.clone(),
                title: l.title.clone(),
                status: l.status.clone(),
            })
            .collect(),
        notes: d
            .notes
            .iter()
            .map(|n| Note {
                who: n.author.clone().unwrap_or_else(|| "You".into()),
                kind: note_label(&n.kind).into(),
                pinned: n.pinned,
                age: ago(now, n.created_at),
                body: n.body.clone(),
            })
            .collect(),
        timeline: timeline(d),
    }
}

/// The facts the header doesn't show, for the right column.
fn facts(d: &Detail) -> Vec<(&'static str, String)> {
    let t = &d.task;
    let now = d.now;
    [
        ("Project", Some(t.project.clone()).filter(|p| !p.is_empty())),
        ("Parent", t.parent.clone()),
        ("Queued", when(now, t.queued_at)),
        ("Due", t.due_at.map(|at| due(now, at))),
        ("Completed", when(now, t.completed_at)),
        ("Created", when(now, Some(t.created_at))),
        ("Updated", when(now, Some(t.updated_at))),
    ]
    .into_iter()
    .filter_map(|(l, v)| v.map(|v| (l, v)))
    .collect()
}

fn items(d: &Detail) -> Vec<Item> {
    let now = d.now;
    d.items
        .iter()
        .enumerate()
        .map(|(n, i)| {
            let body = match (text(i.description.as_deref()), text(i.result.as_deref())) {
                (Some(d), Some(r)) => Some(format!("{d}\nResult: {r}")),
                (Some(d), None) => Some(d),
                (None, Some(r)) => Some(format!("Result: {r}")),
                (None, None) => None,
            };
            Item {
                n: format!("w{}", n + 1),
                kind: i.kind.clone(),
                title: i.title.clone(),
                note: join(&[
                    (i.attempt > 1).then(|| format!("attempt {}", i.attempt)),
                    i.started_at.map(|at| format!("started {}", ago(now, at))),
                    i.finished_at.map(|at| format!("finished {}", ago(now, at))),
                ]),
                body,
                dep: if i.depends_on.is_empty() {
                    String::new()
                } else {
                    format!("After {}", i.depends_on.join(", "))
                },
                workspace: i.workspace.clone(),
                agent: i.agent.clone(),
                status: i.status.clone(),
            }
        })
        .collect()
}

fn iterations(d: &Detail) -> Vec<Iteration> {
    let mut by: BTreeMap<u32, Vec<Run>> = BTreeMap::new();
    for c in &d.checks {
        by.entry(c.iteration).or_default().push(Run {
            kind: check_kind(&c.kind),
            age: ago(d.now, c.created_at),
            summary: c.summary.clone(),
            details: text(c.details.as_deref()),
            status: c.status.clone(),
        });
    }
    by.into_iter()
        .rev()
        .map(|(n, runs)| {
            let failed = runs
                .iter()
                .filter(|r| matches!(r.status.as_str(), "failed" | "error"))
                .count();
            let (status, label) = if failed > 0 {
                ("failed", format!("{failed} failed"))
            } else if runs.iter().all(|r| r.status == "passed") {
                ("passed", "Passing".into())
            } else {
                ("running", "Running".into())
            };
            Iteration {
                n,
                status,
                label,
                runs,
            }
        })
        .collect()
}

fn approvals(d: &Detail) -> Vec<Line> {
    d.approvals
        .iter()
        .map(|a| {
            let decided = a.decided_at.map(|at| format!("decided {}", ago(d.now, at)));
            let mut body: Vec<String> = Vec::new();
            body.extend(a.body.clone());
            body.extend(a.answer.as_ref().map(|x| format!("Answer: {x}")));
            body.extend(a.decision_note.as_ref().map(|x| format!("Note: {x}")));
            Line::new(format!("{}: {}", approval_label(&a.kind), a.title))
                .meta(&[when(d.now, Some(a.created_at)), decided])
                .status(&a.status)
                .body(Some(&body.join("\n")))
        })
        .collect()
}

fn workspaces(d: &Detail) -> Vec<Workspace> {
    d.workspaces
        .iter()
        .map(|w| Workspace {
            name: w.name.clone(),
            code: w.code.clone(),
            status: w.status.clone(),
            path: w.shared_worktree_path.clone(),
            meta: join(&[
                Some(w.branch.clone()),
                Some(format!("from {}", short(&w.base_commit))),
                Some(format!("{} worktree", w.worktree_mode)),
                w.merged_at.map(|at| format!("merged {}", ago(d.now, at))),
                w.merge_commit
                    .as_deref()
                    .map(|c| format!("merge {}", short(c))),
            ]),
        })
        .collect()
}

fn people(d: &Detail) -> Vec<Person> {
    let now = d.now;
    let sessions = d.sessions.iter().map(|s| Person {
        who: s.handle.clone(),
        label: s.handle.clone(),
        session: Some(s.id.clone()),
        is_handle: true,
        note: join(&[
            Some(s.agent.clone()),
            Some(s.worktree_path.clone()),
            Some(s.branch.clone()),
            s.started_at.map(|at| format!("started {}", ago(now, at))),
            s.last_output_at
                .map(|at| format!("output {}", ago(now, at))),
        ]),
        status: Some(s.status.clone()),
    });
    // An agent with the same job in more than one workspace takes one row.
    let mut jobs: Vec<(&DetailAgent, Vec<&str>)> = Vec::new();
    for a in &d.agents {
        let same = |b: &DetailAgent| {
            (
                &b.agent,
                &b.role,
                b.is_lead,
                &b.worktree_mode,
                &b.unassigned_reason,
            ) == (
                &a.agent,
                &a.role,
                a.is_lead,
                &a.worktree_mode,
                &a.unassigned_reason,
            )
        };
        match jobs.iter_mut().find(|(b, _)| same(b)) {
            Some((_, places)) => places.push(&a.workspace),
            None => jobs.push((a, vec![&a.workspace])),
        }
    }
    let agents = jobs.into_iter().map(|(a, places)| Person {
        who: a.agent.clone(),
        label: format!("{} ({})", a.agent, a.code_name),
        session: None,
        is_handle: false,
        note: join(&[
            Some(a.role.clone()),
            (a.is_lead && a.role != "lead").then(|| "lead".into()),
            Some(places.join(", ")),
            a.worktree_mode.as_ref().map(|m| format!("{m} worktree")),
            a.unassigned_reason
                .as_ref()
                .map(|r| format!("removed: {r}")),
        ]),
        status: None,
    });
    sessions.chain(agents).collect()
}

/// The activity log with the lifecycle moves and setup decisions (who decided: intake or you)
/// mixed in, newest first.
fn timeline(d: &Detail) -> Vec<Event> {
    let moves = d.transitions.iter().map(|tr| {
        let who = tr
            .actor
            .clone()
            .unwrap_or_else(|| match tr.actor_kind.as_str() {
                "human" => "You".into(),
                "rule" => "A rule".into(),
                "scheduler" => "Tako".into(),
                other => other.to_owned(),
            });
        let to = status_label(&tr.to_state);
        let text = match (&tr.from_state, &tr.reason) {
            (Some(f), Some(r)) => format!("moved it {} → {to}: {r}", status_label(f)),
            (Some(f), None) => format!("moved it {} → {to}", status_label(f)),
            (None, _) => format!("started it in {to}"),
        };
        (
            tr.created_at,
            Event::new(
                who,
                text,
                age(d.now, tr.created_at),
                format!("lifecycle.{}", tr.event),
            ),
        )
    });
    let decisions = d.decisions.iter().map(|x| {
        let who = match x.decided_by.as_str() {
            "agent" => "Intake (AI)".to_owned(),
            "human" => "You".to_owned(),
            other => status_label(other),
        };
        let value = serde_json::from_str::<serde_json::Value>(&x.value_json)
            .ok()
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .unwrap_or_default();
        let field = x.field.replace('_', " ");
        let place = x
            .workspace
            .as_ref()
            .map_or_else(String::new, |w| format!(" in {w}"));
        let mut text = if x.overrides {
            format!("overrode {field}{place}: {value}")
        } else {
            format!("chose {field}{place}: {value}")
        };
        if let Some(c) = x.confidence {
            text.push_str(&format!(" ({c}% sure)"));
        }
        (
            x.created_at,
            Event::new(
                who,
                text,
                age(d.now, x.created_at),
                format!("decision.{}", x.decided_by),
            ),
        )
    });
    let log = d.timeline.iter().map(|e| {
        (
            e.created_at,
            Event::new(
                e.actor
                    .clone()
                    .unwrap_or_else(|| match e.actor_type.as_str() {
                        "user" => "You".into(),
                        "daemon" => "Tako".into(),
                        other => other.to_owned(),
                    }),
                said(d, e),
                age(d.now, e.created_at),
                e.action.clone(),
            ),
        )
    });
    let mut all: Vec<(i64, Event)> = log.chain(moves).chain(decisions).collect();
    all.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    all.into_iter().map(|(_, e)| e).collect()
}

/// A log entry in words: a stage and a check by name, anything else as everywhere.
fn said(d: &Detail, e: &tako_proto::setup::SummaryActivity) -> String {
    let data: serde_json::Value = e
        .data_json
        .as_deref()
        .and_then(|j| serde_json::from_str(j).ok())
        .unwrap_or_default();
    let get = |k: &str| data.get(k).and_then(serde_json::Value::as_str);
    if let (Some(what), Some(key)) = (e.action.strip_prefix("stage."), get("stage")) {
        let track = d
            .runs
            .iter()
            .flat_map(|r| &r.tracks)
            .find(|t| Some(t.id.as_str()) == get("track"));
        let name = d
            .runs
            .iter()
            .flat_map(|r| &r.tracks)
            .filter(|t| track.is_none_or(|x| x.id == t.id))
            .flat_map(|t| &t.stages)
            .find(|s| s.key == key)
            .map_or_else(|| status_label(key), |s| s.name.clone());
        let place = track.map_or_else(String::new, |t| {
            format!(" in {}", super::graph::workspace_name(d, &t.workspace))
        });
        let verb = match what {
            "passed" => "finished",
            "failed" => "failed",
            "timed_out" => "ran out of time on",
            "started" => "started",
            "skipped" => "skipped",
            "retried" => "retried",
            "reassigned" => "handed on",
            other => return format!("{name}{place}: {}", other.replace('_', " ")),
        };
        return format!("{verb} **{name}**{place}");
    }
    if let (Some(what), Some(kind)) = (e.action.strip_prefix("check_run."), get("kind")) {
        return format!("checked **{}**: {what}", check_kind(kind));
    }
    if let ("task.committed", Some(subject), Some(place)) =
        (e.action.as_str(), get("subject"), get("workspace"))
    {
        return format!("committed **{subject}** in {place}");
    }
    describe(&e.action, None, e.data_json.as_deref())
}

/// The first 8 characters of a commit.
fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_proto::detail::{
        DetailApproval, DetailCheck, DetailItem, DetailLink, DetailNote, DetailRun, DetailSession,
        DetailStage, DetailTask, DetailTrack, DetailWorkspace,
    };
    use tako_proto::setup::SummaryActivity;

    use super::*;

    const H: i64 = 3_600_000;

    /// A task with one of everything, every optional field set.
    pub(crate) fn full() -> Detail {
        Detail {
            seq: 9,
            now: 100 * H,
            task: DetailTask {
                id: "T1".into(),
                project_id: "P1".into(),
                project: "Shop".into(),
                key: "SHOP-42".into(),
                title: "Checkout flow".into(),
                description: Some("Customers pay in one step".into()),
                goal: Some("Fewer abandoned carts".into()),
                scope: Some("Only the web checkout".into()),
                acceptance_criteria: Some("Pays with a saved card".into()),
                definition_of_done: Some("Deployed behind a flag".into()),
                risks: Some("Payment provider limits".into()),
                status: "in_progress".into(),
                blocked_reason: Some("Waiting on keys".into()),
                priority: 1,
                profile: None,
                profile_effective: "balanced".into(),
                lead: Some("Nova".into()),
                branch_name: "tako/shop-42".into(),
                iteration: 2,
                task_type: Some("Feature".into()),
                type_icon: Some("star".into()),
                type_color: Some("#3366FF".into()),
                parent: Some("SHOP-40".into()),
                created_by: Some("Atlas".into()),
                queued_at: Some(90 * H),
                due_at: Some(130 * H),
                started_at: Some(95 * H),
                completed_at: Some(99 * H),
                created_at: 80 * H,
                updated_at: 99 * H,
            },
            depends_on: vec![DetailLink {
                key: "SHOP-41".into(),
                title: "Saved cards".into(),
                status: "done".into(),
            }],
            blocks: vec![DetailLink {
                key: "SHOP-43".into(),
                title: "Receipts".into(),
                status: "ready".into(),
            }],
            workspaces: vec![DetailWorkspace {
                id: "TW1".into(),
                code: "be".into(),
                name: "Backend".into(),
                branch: "tako/shop-42-be".into(),
                base_commit: "abcdef1234567".into(),
                worktree_mode: "shared".into(),
                shared_worktree_path: Some("/wt/shop-42".into()),
                status: "merged".into(),
                merged_at: Some(98 * H),
                merge_commit: Some("9876543210".into()),
                ..DetailWorkspace::default()
            }],
            agents: vec![DetailAgent {
                id: "X1".into(),
                agent: "Nova".into(),
                code_name: "nova".into(),
                role: "developer".into(),
                is_lead: true,
                workspace: "be".into(),
                worktree_mode: Some("own".into()),
                unassigned_reason: Some("swapped".into()),
            }],
            sessions: vec![DetailSession {
                id: "S1".into(),
                handle: "nova@SHOP-42.be".into(),
                agent: "Nova".into(),
                status: "idle".into(),
                worktree_path: "/wt/nova".into(),
                branch: "tako/shop-42-nova".into(),
                last_output_at: Some(99 * H),
                started_at: Some(96 * H),
            }],
            items: vec![DetailItem {
                id: "I1".into(),
                kind: "implement".into(),
                title: "Pay endpoint".into(),
                description: Some("POST /pay".into()),
                status: "done".into(),
                attempt: 3,
                workspace: Some("be".into()),
                agent: Some("Nova".into()),
                result: Some("Merged".into()),
                depends_on: vec!["Card model".into()],
                started_at: Some(96 * H),
                finished_at: Some(97 * H),
            }],
            notes: vec![DetailNote {
                id: "N1".into(),
                kind: "decision".into(),
                author: Some("Orion".into()),
                body: "Use the hosted form".into(),
                pinned: true,
                created_at: 97 * H,
            }],
            checks: vec![DetailCheck {
                id: "C1".into(),
                iteration: 2,
                kind: "final_verification".into(),
                status: "failed".into(),
                summary: "2 failed".into(),
                details: Some("pay_test timed out".into()),
                criteria_json: None,
                stage: None,
                created_at: 98 * H,
            }],
            approvals: vec![DetailApproval {
                id: "A1".into(),
                kind: "plan".into(),
                title: "Approve the plan".into(),
                body: Some("Three items".into()),
                options_json: None,
                stage: None,
                status: "approved".into(),
                answer: Some("Yes".into()),
                decision_note: Some("Keep it small".into()),
                created_at: 94 * H,
                decided_at: Some(95 * H),
            }],
            runs: vec![DetailRun {
                run_no: 1,
                status: "failed".into(),
                tracks: vec![DetailTrack {
                    id: "WE0".into(),
                    workspace: "be".into(),
                    stages: vec![DetailStage {
                        key: "build".into(),
                        name: "Build".into(),
                        ..DetailStage::default()
                    }],
                    ..DetailTrack::default()
                }],
                ..DetailRun::default()
            }],
            timeline: vec![
                SummaryActivity {
                    actor: Some("Nova".into()),
                    actor_type: "agent".into(),
                    action: "task.committed".into(),
                    data_json: Some(
                        r#"{"workspace":"Backend","sha":"4f1c","subject":"Add a"}"#.into(),
                    ),
                    ..SummaryActivity::default()
                },
                SummaryActivity {
                    actor: Some("Nova".into()),
                    actor_type: "agent".into(),
                    action: "stage.passed".into(),
                    data_json: Some(r#"{"stage":"build","track":"WE0"}"#.into()),
                    ..SummaryActivity::default()
                },
                SummaryActivity {
                    seq: 9,
                    actor_type: "agent".into(),
                    actor: Some("Nova".into()),
                    action: "work_item.done".into(),
                    entity_type: "work_item".into(),
                    created_at: 97 * H,
                    ..SummaryActivity::default()
                },
            ],
            transitions: vec![tako_proto::detail::DetailTransition {
                from_state: Some("ready".into()),
                to_state: "in_progress".into(),
                event: "start".into(),
                actor_kind: "scheduler".into(),
                reason: Some("first track started".into()),
                created_at: 98 * H,
                ..tako_proto::detail::DetailTransition::default()
            }],
            decisions: vec![tako_proto::detail::DetailDecision {
                field: "workflow".into(),
                workspace: Some("be".into()),
                value_json: "\"TDD\"".into(),
                decided_by: "human".into(),
                overrides: true,
                created_at: 96 * H,
                ..tako_proto::detail::DetailDecision::default()
            }],
            ..Detail::default()
        }
    }

    fn everything(m: &Model) -> String {
        let mut all = format!(
            "{:?} {} {} {} {} Iteration {} P{} {} {}\n",
            m.kind,
            m.key,
            m.title,
            m.status,
            m.stage,
            m.iteration,
            m.priority,
            m.lead.clone().unwrap_or_default(),
            m.branch
        );
        all += &format!("{:?} {:?}\n", m.meta, m.blocked);
        for (l, v) in &m.facts {
            all += &format!("{l}: {v}\n");
        }
        all += &format!(
            "{:?} {:?} {:?} {:?} {:?} {:?}\n",
            m.goal, m.description, m.scope, m.criteria, m.done, m.risks
        );
        all += &format!(
            "{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n{:?}\n",
            m.items, m.iterations, m.approvals, m.workspaces, m.people, m.deps, m.notes, m.timeline
        );
        all
    }

    /// Every field of the task tables shows somewhere on the screen.
    #[test]
    fn every_field_is_visible() {
        let d = full();
        let m = build(&d);
        let all = everything(&m);
        for want in [
            // task
            "SHOP-42",
            "Feature",
            "Checkout flow",
            "Customers pay in one step",
            "Fewer abandoned carts",
            "Only the web checkout",
            "Pays with a saved card",
            "Deployed behind a flag",
            "Payment provider limits",
            "in_progress",
            "In progress",
            "Iteration 2",
            "P1",
            "Nova",
            "tako/shop-42",
            "Waiting on keys",
            "Project: Shop",
            "Parent: SHOP-40",
            "Created by Atlas",
            "Queued: 10h ago",
            "Due: in 1d",
            "Started 5h ago",
            "Completed: 1h ago",
            "Created: 20h ago",
            "Updated: 1h ago",
            // dependencies
            "SHOP-41",
            "Saved cards",
            "Depends on",
            "SHOP-43",
            "Receipts",
            "Blocks",
            // workspaces
            "Backend",
            "\"be\"",
            "tako/shop-42-be",
            "from abcdef12",
            "shared worktree",
            "/wt/shop-42",
            "merged",
            "merged 2h ago",
            "merge 98765432",
            // agents
            "Nova (nova)",
            "developer",
            "lead",
            "own worktree",
            "removed: swapped",
            // sessions
            "nova@SHOP-42.be",
            "idle",
            "/wt/nova",
            "tako/shop-42-nova",
            "started 4h ago",
            "output 1h ago",
            // items
            "w1",
            "Pay endpoint",
            "implement",
            "attempt 3",
            "After Card model",
            "POST /pay",
            "Result: Merged",
            "finished 3h ago",
            // notes
            "Decision",
            "pinned: true",
            "Orion",
            "Use the hosted form",
            // checks
            "Final verification",
            "2 failed",
            "n: 2",
            "1 failed",
            "pay_test timed out",
            // approvals
            "Plan: Approve the plan",
            "approved",
            "Three items",
            "Answer: Yes",
            "Note: Keep it small",
            "decided 5h ago",
            "finished **Build** in Backend",
            "committed **Add a** in Backend",
            // timeline, with lifecycle moves and decisions mixed in
            "moved it Ready → In progress: first track started",
            "overrode workflow in be: TDD",
            "work_item.done",
        ] {
            assert!(all.contains(want), "{want:?} is missing from:\n{all}");
        }
        assert_eq!(m.priority, 1);
        // No profile of its own: it runs on the project's.
        assert_eq!((m.profile.as_str(), m.profile_own), ("balanced", false));
        assert_eq!(m.items_tally(), "1 · all done");
    }

    /// A new task has nothing in its lists, and only the facts it has.
    #[test]
    fn an_empty_task_says_what_is_missing() {
        let mut d = full();
        d.task = DetailTask {
            key: "SHOP-1".into(),
            status: "backlog".into(),
            iteration: 1,
            ..DetailTask::default()
        };
        d.depends_on.clear();
        d.blocks.clear();
        d.workspaces.clear();
        d.agents.clear();
        d.sessions.clear();
        d.items.clear();
        d.notes.clear();
        d.checks.clear();
        d.approvals.clear();
        d.runs.clear();
        d.timeline.clear();
        d.transitions.clear();
        d.decisions.clear();
        let m = build(&d);
        assert_eq!(m.stage, "Backlog");
        assert_eq!(m.lead, None);
        assert!(m.meta.is_empty());
        assert!(!m.facts.iter().any(|(l, _)| *l == "Due"));
        assert!(m.goal.is_none() && m.scope.is_none() && m.risks.is_none());
        assert!(m.criteria.ticks.is_empty() && m.done.ticks.is_empty());
        assert!(m.items.is_empty() && m.iterations.is_empty() && m.people.is_empty());
        assert!(m.deps.is_empty() && m.notes.is_empty() && m.timeline.is_empty());
        assert_eq!(m.items_tally(), "");
    }

    /// Criteria read bullets, numbers and boxes; the pill counts what's ticked.
    #[test]
    fn criteria_count_what_is_met() {
        let c = Checklist::parse(Some(
            "- [x] Pays with a saved card\n- [ ] Shows a receipt.\n\n1. [X] Works offline\n✓ Logs it\n○ Mails it",
        ));
        let texts: Vec<_> = c.ticks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Pays with a saved card",
                "Shows a receipt.",
                "Works offline",
                "Logs it",
                "Mails it"
            ]
        );
        assert_eq!(c.tally(), "3 of 5 met");
        assert!(!c.all_met());

        let plain = Checklist::parse(Some("Pays with a saved card\n- Shows a receipt"));
        assert!(!plain.marked);
        assert_eq!(plain.tally(), "2 criteria");
        assert_eq!(Checklist::parse(Some("One thing")).tally(), "1 criterion");
        assert!(Checklist::parse(Some("- [x] a\n- [x] b")).all_met());
    }

    /// A check that went through the criteria ticks them, whatever note it adds.
    #[test]
    fn a_check_ticks_the_criteria_it_found_met() {
        let mut d = full();
        d.task.acceptance_criteria = Some("- Pays with a saved card.\n- Shows a receipt".into());
        assert!(!build(&d).criteria.marked);
        d.checks[0].criteria_json = Some(
            r#"[{"criterion":"pays with a saved card","met":true,"note":"seen"},
                {"criterion":"Shows a receipt","met":false}]"#
                .into(),
        );
        let c = build(&d).criteria;
        assert_eq!(c.tally(), "1 of 2 met");
        assert!(c.ticks[0].met && !c.ticks[1].met);
    }

    /// Check runs group by iteration, newest first, with a pill for each.
    #[test]
    fn checks_group_by_iteration() {
        let mut d = full();
        let run = |iteration, kind: &str, status: &str| DetailCheck {
            id: "C".into(),
            iteration,
            kind: kind.into(),
            status: status.into(),
            summary: String::new(),
            details: None,
            created_at: 98 * H,
            ..DetailCheck::default()
        };
        d.checks = vec![
            run(1, "test", "failed"),
            run(1, "build", "passed"),
            run(2, "test", "passed"),
            run(2, "review", "passed"),
            run(3, "test", "running"),
        ];
        let its = build(&d).iterations;
        let got: Vec<_> = its
            .iter()
            .map(|i| (i.n, i.status, i.label.as_str(), i.runs.len()))
            .collect();
        assert_eq!(
            got,
            [
                (3, "running", "Running", 1),
                (2, "passed", "Passing", 2),
                (1, "failed", "1 failed", 2)
            ]
        );
        assert_eq!(its[1].runs[1].kind, "Review");
    }
}
