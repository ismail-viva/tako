//! The Dashboard's view model: what each card, group and side-panel list shows, built from
//! takod's [`Summary`] for one project. Pure, so every number is tested without a window.

use tako_proto::setup::{Summary, SummaryTask};

use crate::components::badge::status_label;

/// A card's number colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Tone {
    /// Waits on you.
    Orange,
    /// Work going on.
    Blue,
    /// Plain.
    #[default]
    Plain,
}

/// One of the four cards on top.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Stat {
    /// `Needs you`.
    pub(crate) label: &'static str,
    /// The big number.
    pub(crate) value: usize,
    /// The line under it.
    pub(crate) sub: String,
    /// The number's colour.
    pub(crate) tone: Tone,
}

/// A task group's kind, in the order the groups show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GroupKind {
    /// Waits on you: a question, a plan, a review, a blocker.
    NeedsYou,
    /// Agents are at work.
    InProgress,
    /// Waiting for a slot or for intake.
    Queued,
    /// Finished in the last 7 days.
    Done,
}

impl GroupKind {
    /// Its heading.
    #[must_use]
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::NeedsYou => "Needs you",
            Self::InProgress => "In progress",
            Self::Queued => "Queued",
            Self::Done => "Done this week",
        }
    }
}

/// A task row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskRow {
    /// Its id.
    pub(crate) id: String,
    /// `SHOP-42`.
    pub(crate) key: String,
    /// Title.
    pub(crate) title: String,
    /// Status (for the dot and pill colour).
    pub(crate) status: String,
    /// The pill's words.
    pub(crate) status_label: String,
    /// The stage in words: `2 of 3 work items done`.
    pub(crate) meta: String,
    /// Workspace short codes.
    pub(crate) workspaces: Vec<String>,
    /// Agent names, lead first.
    pub(crate) agents: Vec<String>,
    /// How long since it last changed: `now`, `4m`, `2h`, `3d`.
    pub(crate) age: String,
}

/// A group of task rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    /// Which.
    pub(crate) kind: GroupKind,
    /// Its rows.
    pub(crate) rows: Vec<TaskRow>,
}

/// An approval card in the side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NeedRow {
    /// The approval's id.
    pub(crate) id: String,
    /// The approval type as stored (`plan`, `work`, `permission`...), for its buttons.
    pub(crate) approval_type: String,
    /// The approval's status colour key (for the pill colour).
    pub(crate) kind: String,
    /// The pill's words: `Stage`, `Merge`, `Question`.
    pub(crate) kind_label: &'static str,
    /// The task's key, or empty.
    pub(crate) task: String,
    /// What it asks.
    pub(crate) title: String,
    /// Who asked, or empty.
    pub(crate) from: String,
    /// How long ago.
    pub(crate) age: String,
}

/// A live session in the side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SessionRow {
    /// `nova@SHOP-42.be`.
    pub(crate) handle: String,
    /// The agent's name.
    pub(crate) agent: String,
    /// The task it works on.
    pub(crate) note: String,
    /// Status.
    pub(crate) status: String,
}

/// An activity line in the side panel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ActivityRow {
    /// Its place in the activity log.
    pub(crate) seq: i64,
    /// The task it is about, by key.
    pub(crate) task: Option<String>,
    /// `You`, `Tako` or the agent's name.
    pub(crate) who: String,
    /// What happened.
    pub(crate) text: String,
    /// How long ago.
    pub(crate) age: String,
}

/// Everything the Dashboard shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Model {
    /// Needs you, Active tasks, Open sessions, Queued.
    pub(crate) stats: [Stat; 4],
    /// The task groups that have rows.
    pub(crate) groups: Vec<Group>,
    /// Approvals waiting for you.
    pub(crate) needs: Vec<NeedRow>,
    /// Open sessions.
    pub(crate) sessions: Vec<SessionRow>,
    /// Recent activity.
    pub(crate) activity: Vec<ActivityRow>,
}

impl Model {
    /// Every task row, in the order they show (for j and k).
    pub(crate) fn rows(&self) -> impl Iterator<Item = &TaskRow> {
        self.groups.iter().flat_map(|g| g.rows.iter())
    }

    /// How many task rows show.
    #[must_use]
    pub(crate) fn row_count(&self) -> usize {
        self.groups.iter().map(|g| g.rows.len()).sum()
    }
}

/// Lifecycle states of active tasks: past the queue and not yet finished.
const ACTIVE: &[&str] = &["in_progress", "awaiting_approval", "blocked"];

fn group_of(t: &SummaryTask) -> Option<GroupKind> {
    if t.pending > 0 || t.needs_answer {
        return Some(GroupKind::NeedsYou);
    }
    match t.lifecycle.as_str() {
        "awaiting_approval" | "blocked" => Some(GroupKind::NeedsYou),
        "in_progress" => Some(GroupKind::InProgress),
        "inbox" | "backlog" | "ready" => Some(GroupKind::Queued),
        "done" => Some(GroupKind::Done),
        _ => None,
    }
}

/// How long ago `at` was, from `now`, both Unix ms.
#[must_use]
pub(crate) fn age(now: i64, at: i64) -> String {
    let s = (now - at).max(0) / 1000;
    match s {
        0..60 => "now".into(),
        60..3_600 => format!("{}m", s / 60),
        3_600..86_400 => format!("{}h", s / 3_600),
        _ => format!("{}d", s / 86_400),
    }
}

/// An approval type as the pills and counts say it.
#[must_use]
pub(crate) fn approval_label(kind: &str) -> &'static str {
    match kind {
        "work" => "Stage",
        "plan" => "Plan",
        "clarification" => "Question",
        "blocker" => "Blocker",
        "permission" => "Permission",
        "merge" => "Merge",
        "failure" => "Failure",
        "delivered" => "Delivered",
        _ => "Approval",
    }
}

/// A pill colour for an approval type.
pub(crate) fn approval_status(kind: &str) -> &'static str {
    match kind {
        "blocker" | "failure" => "blocked",
        "plan" => "planned",
        "delivered" => "done",
        _ => "awaiting_approval",
    }
}

fn meta(t: &SummaryTask, next: Option<&str>) -> String {
    if t.needs_answer {
        return t.agents.first().map_or_else(
            || "A question for you".into(),
            |a| format!("{a} has a question"),
        );
    }
    match t.lifecycle.as_str() {
        "awaiting_approval" => "Ready for your review".into(),
        "blocked" => "Blocked".into(),
        _ if t.pending > 0 => "Waiting for you".into(),
        "in_progress" if t.progress > 0 => format!("{}% done", t.progress.min(100)),
        "in_progress" => "Agents are working".into(),
        "ready" if next == Some(t.id.as_str()) => "Starts next in the queue".into(),
        "ready" => "Queued".into(),
        "inbox" => "Waiting for intake".into(),
        "backlog" => "Waiting for you to approve it".into(),
        "done" => "Finished".into(),
        other => status_label(other),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What an activity entry says happened.
#[must_use]
pub(crate) fn describe(action: &str, task: Option<&str>, data: Option<&str>) -> String {
    let data: serde_json::Value = data
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or_default();
    let to = data
        .get("to")
        .and_then(serde_json::Value::as_str)
        .map(status_label);
    let on = task.map(|k| format!(" {k}")).unwrap_or_default();
    match (action, to) {
        ("task.status_changed", Some(to)) => format!("moved{on} to {to}"),
        ("session.status_changed", Some(to)) => {
            format!("session{} is {}", on, to.to_lowercase())
        }
        ("task.created", _) => format!("created{on}"),
        ("approval.created", _) => format!(
            "asked you about{}",
            if on.is_empty() {
                " something".into()
            } else {
                on
            }
        ),
        ("approval.decided" | "approval.answered", _) => format!(
            "answered an approval{}",
            if on.is_empty() {
                String::new()
            } else {
                format!(" on{on}")
            }
        ),
        ("work_item.created", _) => format!("added a work item to{on}"),
        ("message.sent", _) => "sent a message".into(),
        // A message's way into an agent's terminal, in words that need no glossary.
        ("message.pasting", _) => "is typing a message to an agent".into(),
        ("message.delivered", _) => "delivered a message".into(),
        ("message.read", _) => "marked a message read".into(),
        ("message.failed", _) => "couldn't deliver a message".into(),
        ("message.retry", _) => "is sending a message again".into(),
        ("message.escalated", _) => "passed a message on to you".into(),
        _ => {
            let words = action.replace(['.', '_'], " ");
            if on.is_empty() {
                words
            } else {
                format!("{words} ·{on}")
            }
        }
    }
}

/// Builds the model for `project` (every project when `None`). With `active_only`, the
/// Queued and Done groups are left out.
#[must_use]
pub(crate) fn build(s: &Summary, project: Option<&str>, active_only: bool) -> Model {
    let mine = |p: &str| project.is_none_or(|want| want == p);
    let tasks: Vec<&SummaryTask> = s.tasks.iter().filter(|t| mine(&t.project_id)).collect();
    let next = tasks
        .iter()
        .find(|t| t.lifecycle == "ready")
        .map(|t| t.id.as_str());
    let mut groups: Vec<Group> = [
        GroupKind::NeedsYou,
        GroupKind::InProgress,
        GroupKind::Queued,
        GroupKind::Done,
    ]
    .into_iter()
    .filter(|k| !active_only || matches!(k, GroupKind::NeedsYou | GroupKind::InProgress))
    .map(|kind| Group {
        kind,
        rows: Vec::new(),
    })
    .collect();
    for t in &tasks {
        let Some(kind) = group_of(t) else { continue };
        let Some(g) = groups.iter_mut().find(|g| g.kind == kind) else {
            continue;
        };
        g.rows.push(TaskRow {
            id: t.id.clone(),
            key: t.key.clone(),
            title: t.title.clone(),
            status: t.lifecycle.clone(),
            status_label: status_label(&t.lifecycle),
            meta: meta(t, next),
            workspaces: t.workspaces.clone(),
            agents: t.agents.clone(),
            age: age(s.now, t.completed_at.unwrap_or(t.updated_at)),
        });
    }
    // Done tasks newest first; the others keep takod's queue order.
    if let Some(done) = groups.iter_mut().find(|g| g.kind == GroupKind::Done) {
        let finished = |id: &str| {
            tasks
                .iter()
                .find(|t| t.id == id)
                .and_then(|t| t.completed_at)
                .unwrap_or(0)
        };
        done.rows
            .sort_by_key(|r| std::cmp::Reverse(finished(&r.id)));
    }
    groups.retain(|g| !g.rows.is_empty());

    let approvals: Vec<_> = s.approvals.iter().filter(|a| mine(&a.project_id)).collect();
    let mut kinds: Vec<(&'static str, usize)> = Vec::new();
    for a in &approvals {
        let label = approval_label(&a.approval_type);
        match kinds.iter_mut().find(|(l, _)| *l == label) {
            Some((_, n)) => *n += 1,
            None => kinds.push((label, 1)),
        }
    }
    let needs_sub = if kinds.is_empty() {
        "Nothing waiting".into()
    } else {
        kinds
            .iter()
            .map(|(l, n)| format!("{n} {}", l.to_lowercase()))
            .collect::<Vec<_>>()
            .join(" · ")
    };

    let active: Vec<_> = tasks
        .iter()
        .filter(|t| t.needs_answer || ACTIVE.contains(&t.lifecycle.as_str()))
        .collect();
    let waiting = active
        .iter()
        .filter(|t| group_of(t) == Some(GroupKind::NeedsYou))
        .count();
    let active_sub = format!(
        "{} in progress · {waiting} waiting on you",
        active.len() - waiting
    );

    let sessions: Vec<_> = s.sessions.iter().filter(|x| mine(&x.project_id)).collect();
    let mut by: Vec<String> = Vec::new();
    for (status, word) in [
        ("running", "running"),
        ("waiting_approval", "waiting"),
        ("idle", "idle"),
        ("starting", "starting"),
        ("interrupted", "interrupted"),
        ("stopped", "stopped"),
        ("completed", "completed"),
        ("failed", "failed"),
    ] {
        let n = sessions.iter().filter(|x| x.status == status).count();
        if n > 0 {
            by.push(format!("{n} {word}"));
        }
    }
    let sessions_sub = if by.is_empty() {
        "No agent is working".into()
    } else {
        by.join(" · ")
    };

    let queued = tasks
        .iter()
        .filter(|t| group_of(t) == Some(GroupKind::Queued))
        .count();
    let (used, max) = s
        .slots
        .iter()
        .filter(|x| mine(&x.project_id))
        .fold((0, 0), |(u, m), x| (u + x.used, m + x.max));
    let mut queued_sub = format!("{used} of {} in use", plural(max as usize, "slot", "slots"));
    if let Some(key) = next
        .and_then(|id| tasks.iter().find(|t| t.id == id))
        .map(|t| &t.key)
    {
        queued_sub.push_str(&format!(" · {key} starts next"));
    }

    let stats = [
        Stat {
            label: "Needs you",
            value: approvals.len(),
            sub: needs_sub,
            tone: Tone::Orange,
        },
        Stat {
            label: "Active tasks",
            value: active.len(),
            sub: active_sub,
            tone: Tone::Blue,
        },
        Stat {
            label: "Open sessions",
            value: sessions.len(),
            sub: sessions_sub,
            tone: Tone::Plain,
        },
        Stat {
            label: "Queued",
            value: queued,
            sub: queued_sub,
            tone: Tone::Plain,
        },
    ];

    let needs = approvals
        .iter()
        .map(|a| NeedRow {
            id: a.id.clone(),
            approval_type: a.approval_type.clone(),
            kind: approval_status(&a.approval_type).into(),
            kind_label: approval_label(&a.approval_type),
            task: a.task_key.clone().unwrap_or_default(),
            title: a.title.clone(),
            from: a.from.clone().unwrap_or_default(),
            age: age(s.now, a.created_at),
        })
        .collect();
    let session_rows = sessions
        .iter()
        .map(|x| SessionRow {
            handle: x.handle.clone(),
            agent: x.agent.clone(),
            note: x
                .task_title
                .clone()
                .unwrap_or_else(|| "Not on a task".into()),
            status: x.status.clone(),
        })
        .collect();
    let activity = s
        .activity
        .iter()
        .filter(|a| a.project_id.as_deref().is_none_or(mine))
        .map(|a| ActivityRow {
            seq: a.seq,
            task: a.task_key.clone(),
            who: match (a.actor_type.as_str(), &a.actor) {
                ("agent", Some(name)) => name.clone(),
                ("agent", None) => "An agent".into(),
                ("daemon", _) => "Tako".into(),
                _ => "You".into(),
            },
            text: describe(&a.action, a.task_key.as_deref(), a.data_json.as_deref()),
            age: age(s.now, a.created_at),
        })
        .collect();
    Model {
        stats,
        groups,
        needs,
        sessions: session_rows,
        activity,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use tako_proto::setup::{
        SummaryActivity, SummaryApproval, SummarySession, SummarySlots, SummaryTask,
    };

    use super::*;

    const MIN: i64 = 60_000;

    fn task(key: &str, lifecycle: &str, pending: u32) -> SummaryTask {
        SummaryTask {
            id: format!("t-{key}"),
            project_id: "p1".into(),
            key: key.into(),
            title: format!("{key} title"),
            lifecycle: lifecycle.into(),
            iteration: 1,
            pending,
            updated_at: 100 * MIN - 5 * MIN,
            ..SummaryTask::default()
        }
    }

    /// Two projects: Shop with a task in each group, Blog with one queued task.
    pub(crate) fn summary() -> Summary {
        let mut queued = task("SHOP-4", "ready", 0);
        queued.queued_at = Some(1);
        let mut later = task("SHOP-5", "ready", 0);
        later.queued_at = Some(2);
        let mut done = task("SHOP-6", "done", 0);
        done.completed_at = Some(100 * MIN - 3 * 60 * MIN);
        let mut older = task("SHOP-7", "done", 0);
        older.completed_at = Some(100 * MIN - 2 * 86_400_000);
        let mut working = task("SHOP-2", "in_progress", 0);
        working.workspaces = vec!["be".into(), "fe".into()];
        working.agents = vec!["Nova".into(), "Orion".into()];
        working.progress = 33;
        let mut asks = task("SHOP-3", "backlog", 0);
        asks.needs_answer = true;
        let mut blog = task("BLOG-1", "backlog", 0);
        blog.project_id = "p2".into();
        Summary {
            seq: 9,
            now: 100 * MIN,
            tasks: vec![
                task("SHOP-1", "awaiting_approval", 1),
                working,
                asks,
                queued,
                later,
                older,
                done,
                blog,
            ],
            approvals: vec![SummaryApproval {
                id: "a1".into(),
                project_id: "p1".into(),
                approval_type: "plan".into(),
                title: "Plan for SHOP-1".into(),
                task_key: Some("SHOP-1".into()),
                from: Some("Nova".into()),
                created_at: 100 * MIN - 2 * MIN,
            }],
            sessions: vec![
                SummarySession {
                    id: "s1".into(),
                    project_id: "p1".into(),
                    handle: "nova@SHOP-2.be".into(),
                    status: "running".into(),
                    agent: "Nova".into(),
                    task_title: Some("SHOP-2 title".into()),
                    updated_at: 0,
                },
                SummarySession {
                    id: "s2".into(),
                    project_id: "p1".into(),
                    handle: "orion".into(),
                    status: "idle".into(),
                    agent: "Orion".into(),
                    task_title: None,
                    updated_at: 0,
                },
            ],
            activity: vec![
                SummaryActivity {
                    seq: 2,
                    project_id: Some("p1".into()),
                    actor_type: "agent".into(),
                    actor: Some("Nova".into()),
                    action: "task.status_changed".into(),
                    entity_type: "task".into(),
                    task_key: Some("SHOP-2".into()),
                    data_json: Some(r#"{"from":"planned","to":"in_progress"}"#.into()),
                    created_at: 100 * MIN - 90 * MIN,
                },
                SummaryActivity {
                    seq: 1,
                    project_id: Some("p2".into()),
                    actor_type: "user".into(),
                    action: "task.created".into(),
                    entity_type: "task".into(),
                    task_key: Some("BLOG-1".into()),
                    created_at: 0,
                    ..SummaryActivity::default()
                },
            ],
            slots: vec![
                SummarySlots {
                    project_id: "p1".into(),
                    used: 3,
                    max: 2,
                },
                SummarySlots {
                    project_id: "p2".into(),
                    used: 0,
                    max: 1,
                },
            ],
        }
    }

    fn keys(m: &Model) -> Vec<(GroupKind, Vec<&str>)> {
        m.groups
            .iter()
            .map(|g| (g.kind, g.rows.iter().map(|r| r.key.as_str()).collect()))
            .collect()
    }

    #[test]
    fn tasks_group_by_what_they_wait_on() {
        let m = build(&summary(), Some("p1"), false);
        assert_eq!(
            keys(&m),
            [
                (GroupKind::NeedsYou, vec!["SHOP-1", "SHOP-3"]),
                (GroupKind::InProgress, vec!["SHOP-2"]),
                (GroupKind::Queued, vec!["SHOP-4", "SHOP-5"]),
                (GroupKind::Done, vec!["SHOP-6", "SHOP-7"]),
            ]
        );
        assert_eq!(m.row_count(), 7);
        let row = |k: &str| m.rows().find(|r| r.key == k).unwrap();
        assert_eq!(row("SHOP-1").meta, "Ready for your review");
        assert_eq!(row("SHOP-2").meta, "33% done");
        assert_eq!(row("SHOP-2").agents, ["Nova", "Orion"]);
        assert_eq!(row("SHOP-3").meta, "A question for you");
        assert_eq!(row("SHOP-4").meta, "Starts next in the queue");
        assert_eq!(row("SHOP-5").meta, "Queued");
        assert_eq!(row("SHOP-6").age, "3h");
        assert_eq!(row("SHOP-7").age, "2d");
        assert_eq!(row("SHOP-2").age, "5m");

        let active = build(&summary(), Some("p1"), true);
        assert_eq!(active.row_count(), 3, "queued and done are left out");
    }

    #[test]
    fn the_cards_count_one_project() {
        let m = build(&summary(), Some("p1"), false);
        let [needs, active, sessions, queued] = &m.stats;
        assert_eq!((needs.value, needs.sub.as_str()), (1, "1 plan"));
        assert_eq!(
            (active.value, active.sub.as_str()),
            (3, "1 in progress · 2 waiting on you")
        );
        assert_eq!(
            (sessions.value, sessions.sub.as_str()),
            (2, "1 running · 1 idle")
        );
        assert_eq!(
            (queued.value, queued.sub.as_str()),
            (2, "3 of 2 slots in use · SHOP-4 starts next")
        );

        let blog = build(&summary(), Some("p2"), false);
        assert_eq!(blog.stats[0].sub, "Nothing waiting");
        assert_eq!(blog.stats[2].sub, "No agent is working");
        assert_eq!(blog.stats[3].sub, "0 of 1 slot in use", "not queued yet");
        assert_eq!(blog.activity.len(), 1);
        assert!(blog.needs.is_empty());
    }

    #[test]
    fn the_side_panel_lists_needs_sessions_and_activity() {
        let m = build(&summary(), Some("p1"), false);
        assert_eq!(m.needs.len(), 1);
        let n = &m.needs[0];
        assert_eq!(
            (
                n.kind_label,
                n.task.as_str(),
                n.from.as_str(),
                n.age.as_str()
            ),
            ("Plan", "SHOP-1", "Nova", "2m")
        );
        assert_eq!((n.id.as_str(), n.approval_type.as_str()), ("a1", "plan"));
        assert_eq!(m.sessions[1].note, "Not on a task");
        assert_eq!(m.activity.len(), 1, "Blog's entry is left out");
        assert_eq!(m.activity[0].who, "Nova");
        assert_eq!(m.activity[0].text, "moved SHOP-2 to In progress");
        assert_eq!(m.activity[0].age, "1h");
    }

    #[test]
    fn activity_reads_as_a_sentence() {
        assert_eq!(
            describe("task.created", Some("SHOP-1"), None),
            "created SHOP-1"
        );
        assert_eq!(
            describe("approval.created", None, None),
            "asked you about something"
        );
        assert_eq!(
            describe("worktree.removed", Some("SHOP-1"), Some("{")),
            "worktree removed · SHOP-1"
        );
        assert_eq!(
            describe("message.pasting", None, None),
            "is typing a message to an agent"
        );
        assert_eq!(age(10_000, 20_000), "now");
    }
}
