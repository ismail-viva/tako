//! The task detail screen's view model (step 7.4): takod's `task.detail` as a header and
//! sections of lines, ready to draw. Pure, so every field's place is tested here.

use tako_proto::detail::Detail;

use crate::components::badge::status_label;
use crate::dashboard::model::{age, approval_label, describe};

/// One line of a section: the text, a dimmer note after it, and a status pill.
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
        self.meta = parts
            .iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" · ");
        self
    }

    fn status(mut self, status: &str) -> Self {
        self.status = Some(status.to_owned());
        self
    }

    fn body(mut self, body: Option<&str>) -> Self {
        self.body = body.filter(|b| !b.trim().is_empty()).map(str::to_owned);
        self
    }
}

/// A titled section of lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Section {
    /// Its heading.
    pub(crate) title: &'static str,
    /// Its lines, in order.
    pub(crate) lines: Vec<Line>,
    /// What shows when it has none.
    pub(crate) empty: &'static str,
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
    /// Its stage, as the pill says it, with the iteration once it's past the first.
    pub(crate) stage: String,
    /// P0 to P4.
    pub(crate) priority: u8,
    /// Label and value pairs under the title.
    pub(crate) facts: Vec<(&'static str, String)>,
    /// Everything else, in screen order.
    pub(crate) sections: Vec<Section>,
}

fn when(now: i64, at: Option<i64>) -> Option<String> {
    at.map(|at| format!("{} ago", age(now, at)))
}

fn due(now: i64, at: i64) -> String {
    if at > now {
        format!("in {}", age(at, now))
    } else {
        format!("{} ago", age(now, at))
    }
}

fn text_lines(parts: &[(&str, Option<&str>)]) -> Vec<Line> {
    parts
        .iter()
        .filter_map(|(label, v)| {
            let v = v.map(str::trim).filter(|v| !v.is_empty())?;
            Some(Line::new(*label).body(Some(v)))
        })
        .collect()
}

/// A note kind as the screen says it.
fn note_label(kind: &str, pinned: bool) -> String {
    let kind = match kind {
        "decision" => "Decision",
        "feedback" => "Feedback",
        _ => "Note",
    };
    if pinned {
        format!("Pinned {}", kind.to_lowercase())
    } else {
        kind.to_owned()
    }
}

/// The model of `d`, ages counted from `now` (Unix ms).
#[must_use]
pub(crate) fn build(d: &Detail) -> Model {
    let t = &d.task;
    let now = d.now;
    let mut stage = status_label(&t.status);
    if t.iteration > 1 {
        stage = format!("{stage}, iteration {}", t.iteration);
    }
    let plan = match t.plan_approval {
        Some(true) => "Required",
        Some(false) => "Not required",
        None => "Project default",
    };
    let mut facts = vec![
        ("Project", t.project.clone()),
        ("Mode", t.mode.clone()),
        ("Lead", t.lead.clone().unwrap_or_else(|| "None yet".into())),
        ("Iteration", t.iteration.to_string()),
        ("Plan approval", plan.into()),
    ];
    let optional = [
        ("Blocked", t.blocked_reason.clone()),
        ("Parent", t.parent.clone()),
        ("Created by", t.created_by.clone()),
        ("Queued", when(now, t.queued_at)),
        ("Due", t.due_at.map(|at| due(now, at))),
        ("Started", when(now, t.started_at)),
        ("Completed", when(now, t.completed_at)),
        ("Created", when(now, Some(t.created_at))),
        ("Updated", when(now, Some(t.updated_at))),
    ];
    facts.extend(optional.into_iter().filter_map(|(l, v)| v.map(|v| (l, v))));

    let goal = text_lines(&[
        ("Goal", t.goal.as_deref()),
        ("Description", t.description.as_deref()),
    ]);
    let scope = text_lines(&[("Scope", t.scope.as_deref()), ("Risks", t.risks.as_deref())]);
    let criteria = text_lines(&[
        ("Acceptance criteria", t.acceptance_criteria.as_deref()),
        ("Definition of done", t.definition_of_done.as_deref()),
    ]);
    let links = d
        .depends_on
        .iter()
        .map(|l| (l, "Depends on"))
        .chain(d.blocks.iter().map(|l| (l, "Blocks")))
        .map(|(l, how)| {
            Line::new(format!("{} {}", l.key, l.title))
                .meta(&[Some(how.into())])
                .status(&l.status)
        })
        .collect();
    let items = d
        .items
        .iter()
        .map(|i| {
            let attempt = (i.attempt > 1).then(|| format!("attempt {}", i.attempt));
            let after =
                (!i.depends_on.is_empty()).then(|| format!("after {}", i.depends_on.join(", ")));
            let body = match (&i.description, &i.result) {
                (Some(d), Some(r)) => Some(format!("{d}\nResult: {r}")),
                (Some(d), None) => Some(d.clone()),
                (None, Some(r)) => Some(format!("Result: {r}")),
                (None, None) => None,
            };
            Line::new(&i.title)
                .meta(&[
                    Some(i.kind.clone()),
                    i.agent.clone(),
                    i.workspace.clone(),
                    attempt,
                    after,
                    i.started_at
                        .map(|at| format!("started {} ago", age(now, at))),
                    i.finished_at
                        .map(|at| format!("finished {} ago", age(now, at))),
                ])
                .status(&i.status)
                .body(body.as_deref())
        })
        .collect();
    let agents = d
        .agents
        .iter()
        .map(|a| {
            let off = a
                .unassigned_reason
                .as_ref()
                .map(|r| format!("removed: {r}"));
            Line::new(format!("{} ({})", a.agent, a.code_name)).meta(&[
                Some(a.role.clone()),
                a.is_lead.then(|| "lead".into()),
                Some(a.workspace.clone()),
                a.worktree_mode.as_ref().map(|m| format!("{m} worktree")),
                off,
            ])
        })
        .collect();
    let sessions = d
        .sessions
        .iter()
        .map(|s| {
            Line::new(&s.handle)
                .meta(&[
                    Some(s.agent.clone()),
                    Some(s.worktree_path.clone()),
                    Some(s.branch.clone()),
                    s.started_at
                        .map(|at| format!("started {} ago", age(now, at))),
                    s.last_output_at
                        .map(|at| format!("output {} ago", age(now, at))),
                ])
                .status(&s.status)
        })
        .collect();
    let notes = d
        .notes
        .iter()
        .map(|n| {
            Line::new(note_label(&n.kind, n.pinned))
                .meta(&[
                    n.author.clone().or_else(|| Some("You".into())),
                    when(now, Some(n.created_at)),
                ])
                .body(Some(&n.body))
        })
        .collect();
    let checks = d
        .checks
        .iter()
        .map(|c| {
            Line::new(format!("{}: {}", c.kind.replace('_', " "), c.summary))
                .meta(&[
                    Some(format!("iteration {}", c.iteration)),
                    when(now, Some(c.created_at)),
                ])
                .status(&c.status)
                .body(c.details.as_deref())
        })
        .collect();
    let approvals = d
        .approvals
        .iter()
        .map(|a| {
            let decided = a
                .decided_at
                .map(|at| format!("decided {} ago", age(now, at)));
            let mut body: Vec<String> = Vec::new();
            body.extend(a.body.clone());
            body.extend(a.answer.as_ref().map(|x| format!("Answer: {x}")));
            body.extend(a.decision_note.as_ref().map(|x| format!("Note: {x}")));
            Line::new(format!("{}: {}", approval_label(&a.kind), a.title))
                .meta(&[when(now, Some(a.created_at)), decided])
                .status(&a.status)
                .body(Some(&body.join("\n")))
        })
        .collect();
    let mut branch = vec![Line::new(&t.branch_name).meta(&[Some("task branch".into())])];
    branch.extend(d.workspaces.iter().map(|w| {
        let merged = w.merged_at.map(|at| format!("merged {} ago", age(now, at)));
        Line::new(format!("{} ({})", w.name, w.code))
            .meta(&[
                Some(w.branch.clone()),
                Some(format!("from {}", short(&w.base_commit))),
                Some(format!("{} worktree", w.worktree_mode)),
                w.shared_worktree_path.clone(),
                merged,
                w.merge_commit
                    .as_deref()
                    .map(|c| format!("merge {}", short(c))),
            ])
            .status(&w.status)
    }));
    let timeline = d
        .timeline
        .iter()
        .map(|e| {
            let who = e
                .actor
                .clone()
                .unwrap_or_else(|| match e.actor_type.as_str() {
                    "user" => "You".into(),
                    "daemon" => "Tako".into(),
                    other => other.to_owned(),
                });
            Line::new(describe(&e.action, None, e.data_json.as_deref()))
                .meta(&[Some(who), when(now, Some(e.created_at))])
        })
        .collect();

    Model {
        key: t.key.clone(),
        title: t.title.clone(),
        status: t.status.clone(),
        stage,
        priority: u8::try_from(t.priority).unwrap_or(4),
        facts,
        sections: vec![
            section("Goal", goal, "No goal written yet."),
            section("Scope", scope, "No scope written yet."),
            section("Criteria", criteria, "No acceptance criteria yet."),
            section("Dependencies", links, "No task dependencies."),
            section(
                "Work items",
                items,
                "No work items yet: the plan adds them.",
            ),
            section("Agents", agents, "No agents assigned yet."),
            section("Sessions", sessions, "No sessions yet."),
            section("Notes", notes, "No notes yet."),
            section("Checks", checks, "No check runs yet."),
            section("Approvals", approvals, "No approvals asked."),
            section("Branch and worktrees", branch, ""),
            section("Timeline", timeline, "Nothing has happened yet."),
        ],
    }
}

fn section(title: &'static str, lines: Vec<Line>, empty: &'static str) -> Section {
    Section {
        title,
        lines,
        empty,
    }
}

/// The first 8 characters of a commit.
fn short(commit: &str) -> &str {
    commit.get(..8).unwrap_or(commit)
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used)]

    use tako_proto::detail::{
        DetailAgent, DetailApproval, DetailCheck, DetailItem, DetailLink, DetailNote,
        DetailSession, DetailTask, DetailWorkspace,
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
                status: "testing".into(),
                blocked_reason: Some("Waiting on keys".into()),
                priority: 1,
                mode: "Team".into(),
                lead: Some("Nova".into()),
                branch_name: "tako/shop-42".into(),
                iteration: 2,
                parent: Some("SHOP-40".into()),
                created_by: Some("Atlas".into()),
                plan_approval: Some(true),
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
                status: "todo".into(),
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
                created_at: 98 * H,
            }],
            approvals: vec![DetailApproval {
                id: "A1".into(),
                kind: "plan".into(),
                title: "Approve the plan".into(),
                body: Some("Three items".into()),
                status: "approved".into(),
                answer: Some("Yes".into()),
                decision_note: Some("Keep it small".into()),
                created_at: 94 * H,
                decided_at: Some(95 * H),
            }],
            timeline: vec![SummaryActivity {
                seq: 9,
                actor_type: "agent".into(),
                actor: Some("Nova".into()),
                action: "work_item.done".into(),
                entity_type: "work_item".into(),
                created_at: 97 * H,
                ..SummaryActivity::default()
            }],
        }
    }

    fn everything(m: &Model) -> String {
        let mut all = format!("{} {} {} {}\n", m.key, m.title, m.status, m.stage);
        for (l, v) in &m.facts {
            all += &format!("{l}: {v}\n");
        }
        for s in &m.sections {
            all += s.title;
            for l in &s.lines {
                all += &format!(
                    "\n{} | {} | {} | {}",
                    l.text,
                    l.meta,
                    l.status.clone().unwrap_or_default(),
                    l.body.clone().unwrap_or_default()
                );
            }
            all += "\n";
        }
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
            "Checkout flow",
            "Customers pay in one step",
            "Fewer abandoned carts",
            "Only the web checkout",
            "Pays with a saved card",
            "Deployed behind a flag",
            "Payment provider limits",
            "testing",
            "Testing, iteration 2",
            "Waiting on keys",
            "Project: Shop",
            "Mode: Team",
            "Lead: Nova",
            "tako/shop-42",
            "Iteration: 2",
            "Parent: SHOP-40",
            "Created by: Atlas",
            "Plan approval: Required",
            "Queued: 10h ago",
            "Due: in 1d",
            "Started: 5h ago",
            "Completed: 1h ago",
            "Created: 20h ago",
            "Updated: 1h ago",
            // dependencies
            "SHOP-41 Saved cards",
            "Depends on",
            "SHOP-43 Receipts",
            "Blocks",
            // workspaces
            "Backend (be)",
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
            "Pay endpoint",
            "implement",
            "attempt 3",
            "after Card model",
            "POST /pay",
            "Result: Merged",
            "finished 3h ago",
            // notes
            "Pinned decision",
            "Orion",
            "Use the hosted form",
            // checks
            "final verification: 2 failed",
            "iteration 2",
            "failed",
            "pay_test timed out",
            // approvals
            "Plan: Approve the plan",
            "approved",
            "Three items",
            "Answer: Yes",
            "Note: Keep it small",
            "decided 5h ago",
            // timeline
            "Nova",
        ] {
            assert!(all.contains(want), "{want:?} is missing from:\n{all}");
        }
        let titles: Vec<_> = m.sections.iter().map(|s| s.title).collect();
        assert_eq!(
            titles,
            [
                "Goal",
                "Scope",
                "Criteria",
                "Dependencies",
                "Work items",
                "Agents",
                "Sessions",
                "Notes",
                "Checks",
                "Approvals",
                "Branch and worktrees",
                "Timeline"
            ]
        );
        assert_eq!(m.priority, 1);
    }

    /// A new task shows each section's empty text, and only the facts it has.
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
        d.timeline.clear();
        let m = build(&d);
        assert_eq!(m.stage, "Backlog");
        assert!(m.facts.iter().any(|(l, v)| *l == "Lead" && v == "None yet"));
        assert!(
            m.facts
                .iter()
                .any(|(l, v)| *l == "Plan approval" && v == "Project default")
        );
        assert!(!m.facts.iter().any(|(l, _)| *l == "Due"));
        let empty = m.sections.iter().filter(|s| s.lines.is_empty()).count();
        assert_eq!(empty, 11, "all but the branch section are empty");
    }
}
