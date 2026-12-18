//! Step 5.4, QA: every task is tested and reviewed before it reaches you.
//!
//! A task in `in_progress` moves to `testing` once no implement or fix item is open (in a work
//! mode whose order puts other kinds before implement, `tdd`, those items must be finished too).
//! `testing` passes when every required test, build or lint check has a passed run in the
//! current iteration since the task entered `testing`; then the task is `in_review`, where the
//! delivery reactor (5.5) waits for the review. Runs recorded before the stage started don't
//! count, so the failing tests of a test-first task don't fail it. Required checks come from the
//! work mode, else `automation.required_checks`.
//!
//! A failed run in `testing` or `in_review` creates a fix item, with the check's feedback and
//! `source_check_run_id`, for each agent that did implement or fix work (in the checker's
//! workspace when it has some), and a re-check item for every tester and reviewer, waiting on the
//! fixes. Closed assignments reopen, completed sessions start again and each session gets one
//! note. The iteration goes up and the task returns to `in_progress`. At
//! `automation.max_qa_iterations` the task is blocked instead, with a blocker approval for you.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_core::ids::{
    ApprovalId, AssignmentId, CheckRunId, ProjectId, SessionId, TaskId, TaskWorkspaceId,
    WorkItemDependencyId, WorkItemId,
};
use tako_core::machine::Guards;
use tako_core::machine::task::TaskEvent;
use tako_core::status::{
    ApprovalStatus, ApprovalType, AssignmentRole, CheckKind, CheckStatus, EntityType,
    MessageTarget, SessionStatus, TaskStatus, WorkItemKind, WorkItemStatus,
};
use tako_db::repo::approval::Approval;
use tako_db::repo::check_run::CheckRun;
use tako_db::repo::task::{Assignment, Task};
use tako_db::repo::work_item::WorkItem;
use tako_db::repo::work_mode::WorkMode;
use tako_db::repo::{self, Record};
use tracing::{info, warn};

use super::health::short;
use super::queue::setting;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::messaging::send::{self, Target};
use crate::session::actor::Registry;
use crate::session::recovery;

const DAEMON: Actor = Actor::daemon();

/// The work item order when a work mode has none.
const DEFAULT_ORDER: [WorkItemKind; 3] = [
    WorkItemKind::Implement,
    WorkItemKind::Test,
    WorkItemKind::Review,
];

/// Checks that belong to the testing stage.
const TESTING: [CheckKind; 3] = [CheckKind::Test, CheckKind::Build, CheckKind::Lint];

/// What a task's QA stage looks like now.
#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    /// The task's status.
    pub(crate) status: Option<TaskStatus>,
    /// Checks that must pass before approval.
    pub(crate) required: Vec<CheckKind>,
    /// The task has at least one work item.
    pub(crate) has_items: bool,
    /// An implement or fix item (or one ordered before implement) is still open.
    pub(crate) blocking_open: bool,
    /// Finished runs in the current iteration since the stage started, oldest first.
    pub(crate) runs: Vec<(CheckRunId, CheckKind, CheckStatus)>,
}

/// What to do with a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Nothing yet.
    Wait,
    /// Move to the next stage.
    Advance,
    /// This run failed: fix items, or blocked at the limit.
    Fail(CheckRunId),
}

/// Decides one task's next QA move (pure).
pub(crate) fn decide(f: &Facts) -> Verdict {
    let failed = |skip: &[CheckKind]| {
        f.runs
            .iter()
            .find(|(_, k, s)| *s == CheckStatus::Failed && !skip.contains(k))
            .map(|(id, _, _)| *id)
    };
    match f.status {
        Some(TaskStatus::InProgress) if f.has_items && !f.blocking_open => Verdict::Advance,
        Some(TaskStatus::Testing) => {
            if let Some(id) = failed(&[CheckKind::Review, CheckKind::FinalVerification]) {
                return Verdict::Fail(id);
            }
            let passed = |k: &CheckKind| {
                f.runs
                    .iter()
                    .any(|(_, rk, s)| rk == k && *s == CheckStatus::Passed)
            };
            if f.required
                .iter()
                .filter(|k| TESTING.contains(k))
                .all(passed)
            {
                Verdict::Advance
            } else {
                Verdict::Wait
            }
        }
        Some(TaskStatus::InReview) => {
            failed(&[CheckKind::FinalVerification]).map_or(Verdict::Wait, Verdict::Fail)
        }
        _ => Verdict::Wait,
    }
}

fn kinds<T: std::str::FromStr>(json: &str) -> Vec<T> {
    serde_json::from_str::<Vec<String>>(json)
        .unwrap_or_default()
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect()
}

/// The work mode's item order and the required checks for `task`.
pub(crate) fn mode(c: &Connection, task: &Task) -> Result<(Vec<WorkItemKind>, Vec<CheckKind>)> {
    let m = repo::get::<WorkMode>(c, task.work_mode_id)?
        .ok_or_else(|| anyhow!("no work mode {}", task.work_mode_id))?
        .data;
    let order = m
        .work_item_order_json
        .as_deref()
        .map(kinds)
        .filter(|o: &Vec<WorkItemKind>| !o.is_empty())
        .unwrap_or_else(|| DEFAULT_ORDER.to_vec());
    let required = match m.required_checks_json {
        Some(j) => kinds(&j),
        None => kinds(&setting(c, task.project_id, "automation.required_checks")?.to_string()),
    };
    Ok((order, required))
}

/// When the task last entered `status` (0 when never recorded).
pub(crate) fn since(c: &Connection, task: TaskId, status: TaskStatus) -> Result<i64> {
    Ok(c.prepare_cached(
        "SELECT ifnull(max(created_at), 0) FROM activity_log
         WHERE entity_type = 'task' AND entity_id = ?1 AND action = 'task.status_changed'
           AND json_extract(data_json, '$.to') = ?2",
    )?
    .query_row(params![task.to_string(), status.as_str()], |r| r.get(0))?)
}

/// Work modes already looked up in this pass, by work mode and project.
type Modes = HashMap<(String, String), (Vec<WorkItemKind>, Vec<CheckKind>)>;

fn facts(c: &Connection, task: &Record<Task>, modes: &mut Modes) -> Result<Facts> {
    let key = (
        task.data.work_mode_id.to_string(),
        task.data.project_id.to_string(),
    );
    let (order, required) = match modes.get(&key) {
        Some(m) => m.clone(),
        None => {
            let m = mode(c, &task.data)?;
            modes.insert(key, m.clone());
            m
        }
    };
    let mut blocking = vec![WorkItemKind::Implement, WorkItemKind::Fix];
    if let Some(at) = order.iter().position(|k| *k == WorkItemKind::Implement) {
        blocking.extend(order.iter().take(at).copied());
    }
    let list = blocking
        .iter()
        .map(|k| format!("'{}'", k.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let id = task.id.to_string();
    let has_items: bool = c
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM work_item WHERE task_id = ?1 AND status <> 'cancelled')",
        )?
        .query_row([&id], |r| r.get(0))?;
    let blocking_open: bool = c
        .prepare_cached(&format!(
            "SELECT EXISTS (SELECT 1 FROM work_item WHERE task_id = ?1 AND kind IN ({list})
               AND status IN ('todo', 'in_progress', 'blocked', 'failed'))"
        ))?
        .query_row([&id], |r| r.get(0))?;
    let from = since(c, task.id, task.data.status)?;
    let mut stmt = c.prepare_cached(
        "SELECT id, kind, status FROM check_run
         WHERE task_id = ?1 AND iteration = ?2 AND created_at >= ?3
           AND status IN ('passed', 'failed')
         ORDER BY created_at, rowid",
    )?;
    let runs = stmt
        .query_map(params![id, task.data.iteration, from], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(|(i, k, s)| Ok((i.parse()?, k.parse()?, s.parse()?)))
        .collect::<Result<_>>()?;
    Ok(Facts {
        status: Some(task.data.status),
        required,
        has_items,
        blocking_open,
        runs,
    })
}

/// One QA pass over every task in `in_progress`, `testing` or `in_review`.
pub(crate) fn pass(registry: &Arc<Registry>) {
    let restart = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let ids: Vec<String> = {
            let mut stmt = c.prepare(
                "SELECT id FROM task WHERE status IN ('in_progress', 'testing', 'in_review')
                 ORDER BY rowid",
            )?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let (mut restart, mut changes) = (Vec::new(), Vec::new());
        let mut modes = Modes::new();
        for id in ids {
            let id: TaskId = id.parse()?;
            let task = repo::get::<Task>(c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
            match decide(&facts(c, &task, &mut modes)?) {
                Verdict::Wait => {}
                Verdict::Advance => changes.extend(advance(c, &task)?),
                Verdict::Fail(run) => {
                    let (more_restart, more) = fail(c, task, run)?;
                    restart.extend(more_restart);
                    changes.extend(more);
                }
            }
        }
        Ok((restart, changes))
    });
    match restart {
        Ok(ids) => {
            for id in ids {
                if let Err(e) = recovery::resume(registry, id, true) {
                    warn!(session = %id, "qa: starting the session again failed: {e:#}");
                }
            }
        }
        Err(e) => warn!("qa: pass failed: {e:#}"),
    }
}

/// Live (or completed) sessions of the task's assignments with `role`: handle and id.
fn sessions_with_role(
    c: &Connection,
    task: TaskId,
    role: AssignmentRole,
) -> Result<Vec<(SessionId, String)>> {
    let mut stmt = c.prepare(
        "SELECT s.id, s.handle FROM agent_session s
         JOIN task_workspace_agent twa ON twa.id = s.assignment_id
         WHERE s.task_id = ?1 AND twa.role = ?2 AND twa.unassigned_at IS NULL
           AND s.closed_at IS NULL
           AND s.status IN ('starting', 'running', 'idle', 'waiting_approval')
         ORDER BY s.rowid",
    )?;
    let rows = stmt
        .query_map(params![task.to_string(), role.as_str()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter().map(|(s, h)| Ok((s.parse()?, h))).collect()
}

pub(crate) fn note(
    c: &Connection,
    project: ProjectId,
    task: TaskId,
    session: (SessionId, String),
    body: &str,
) -> Result<Vec<Change>> {
    let target = Target {
        kind: MessageTarget::Agent,
        to_ref: Some(session.1.split('@').next().unwrap_or_default().to_owned()),
        sessions: vec![session],
    };
    Ok(send::post(c, project, Some(task), None, &target, body, false, None)?.1)
}

/// Moves the task to its next stage and tells that stage's checkers.
fn advance(c: &Connection, task: &Record<Task>) -> Result<Vec<Change>> {
    let (event, role, what) = match task.data.status {
        TaskStatus::InProgress => (TaskEvent::ImplementDone, AssignmentRole::Tester, "testing"),
        TaskStatus::Testing => (
            TaskEvent::TestsPassed,
            AssignmentRole::Reviewer,
            "in review",
        ),
        other => return Err(anyhow!("qa: nothing follows {other}")),
    };
    let (_, mut changes) = command::transition_task(c, task.id, event, &Guards::default())?;
    info!(task = %task.data.key, to = what, "qa: task moved");
    let (key, n) = (&task.data.key, task.data.iteration);
    let body = if role == AssignmentRole::Tester {
        format!(
            "Tako: {key} is in testing (iteration {n}). Run the tests and record the result \
             with `tako check pass test` or `tako check fail test`."
        )
    } else {
        format!(
            "Tako: {key} passed testing and is in review (iteration {n}). Review it and record \
             the result with `tako check pass review` or `tako check fail review`."
        )
    };
    for s in sessions_with_role(c, task.id, role)? {
        changes.extend(note(c, task.data.project_id, task.id, s, &body)?);
    }
    Ok(changes)
}

/// An assignment that gets new items, with its task workspace.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Holder {
    assignment: AssignmentId,
    tw: TaskWorkspaceId,
}

/// Assignments of `task` that hold items of `kinds`, oldest first.
fn holders(c: &Connection, task: TaskId, kinds: &[WorkItemKind]) -> Result<Vec<Holder>> {
    let list = kinds
        .iter()
        .map(|k| format!("'{}'", k.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let mut stmt = c.prepare(&format!(
        "SELECT twa.id, twa.task_workspace_id FROM work_item w
         JOIN task_workspace_agent twa ON twa.id = w.assignment_id
         WHERE w.task_id = ?1 AND w.kind IN ({list}) AND w.status <> 'cancelled'
         GROUP BY twa.id ORDER BY min(w.rowid)"
    ))?;
    let rows = stmt
        .query_map([task.to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(a, tw)| {
            Ok(Holder {
                assignment: a.parse()?,
                tw: tw.parse()?,
            })
        })
        .collect()
}

pub(crate) fn truncate(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// A new item: kind, title, description and the failed check it came from.
struct Spec {
    kind: WorkItemKind,
    title: String,
    description: String,
    source: Option<CheckRunId>,
}

/// Adds a todo item for `to`, waiting on `after`.
fn add_item(
    c: &Connection,
    task: &Record<Task>,
    to: Holder,
    spec: Spec,
    after: &[WorkItemId],
) -> Result<(WorkItemId, Vec<Change>)> {
    let Spec {
        kind,
        title,
        description,
        source,
    } = spec;
    let id = WorkItemId::from_parts(now(), random_u128());
    repo::insert(
        c,
        id,
        &WorkItem {
            task_id: task.id,
            task_workspace_id: Some(to.tw),
            assignment_id: Some(to.assignment),
            kind,
            title,
            description: Some(description),
            status: WorkItemStatus::Todo,
            attempt: 1,
            source_check_run_id: source,
            created_by_agent_id: None,
            result: None,
            started_at: None,
            finished_at: None,
        },
    )?;
    for dep in after {
        repo::work_item::add_dependency(
            c,
            WorkItemDependencyId::from_parts(now(), random_u128()),
            id,
            *dep,
        )?;
    }
    let change = Change {
        project_id: Some(task.data.project_id),
        entity_type: EntityType::WorkItem,
        entity_id: id.to_string(),
        action: "work_item.created",
        data: Some(json!({
            "work": short(c, id)?, "kind": kind.to_string(), "task": task.data.key.to_string(),
            "source_check_run": source.map(|s| s.to_string()),
        })),
    };
    Ok((id, vec![change]))
}

/// Reopens a closed assignment.
pub(crate) fn reopen(c: &Connection, a: AssignmentId) -> Result<()> {
    let mut row = repo::get::<Assignment>(c, a)?.ok_or_else(|| anyhow!("no assignment {a}"))?;
    if row.data.unassigned_at.is_some() {
        row.data.unassigned_at = None;
        row.data.unassigned_reason = None;
        repo::update(c, a, &row.data)?;
    }
    Ok(())
}

/// A failed check: fix and re-check items and back to `in_progress`, or blocked at the limit.
/// Returns completed sessions to start again.
fn fail(
    c: &Connection,
    mut task: Record<Task>,
    run_id: CheckRunId,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let run = repo::get::<CheckRun>(c, run_id)?
        .ok_or_else(|| anyhow!("no check run {run_id}"))?
        .data;
    let max = setting(c, task.data.project_id, "automation.max_qa_iterations")?
        .as_u64()
        .unwrap_or(5);
    let (key, n, project) = (
        task.data.key.to_string(),
        task.data.iteration,
        task.data.project_id,
    );
    let feedback = match run.details.as_deref() {
        Some(d) => format!("{}\n\n{d}", run.summary),
        None => run.summary.clone(),
    };
    if u64::from(n) >= max {
        task.data.blocked_reason = Some(format!(
            "The {} check failed in iteration {n}, the last of max_qa_iterations ({max})",
            run.kind
        ));
        repo::update(c, task.id, &task.data)?;
        let guards = Guards {
            iteration_at_limit: true,
            ..Guards::default()
        };
        let (_, mut changes) =
            command::transition_task(c, task.id, TaskEvent::CheckFailed, &guards)?;
        let approval = ApprovalId::from_parts(now(), random_u128());
        repo::insert(
            c,
            approval,
            &Approval {
                project_id: project,
                task_id: Some(task.id),
                requested_by_agent_id: None,
                approval_type: ApprovalType::Blocker,
                title: format!("{key} still fails its {} check after {n} tries", run.kind),
                body: Some(format!(
                    "The {} check failed in iteration {n} of {max}: {feedback}",
                    run.kind
                )),
                options_json: None,
                status: ApprovalStatus::Pending,
                answer: None,
                decision_note: None,
                notified_at: None,
                decided_at: None,
                session_id: None,
            },
        )?;
        changes.push(Change {
            project_id: Some(project),
            entity_type: EntityType::Approval,
            entity_id: approval.to_string(),
            action: "approval.created",
            data: Some(
                json!({ "type": ApprovalType::Blocker.to_string(), "check": run_id.to_string() }),
            ),
        });
        info!(task = %key, iteration = n, "qa: blocked at max_qa_iterations");
        return Ok((Vec::new(), changes));
    }

    let task_id = task.id;
    let why = Rework {
        source: Some(run_id),
        checker: run.session_id,
        review: run.kind == CheckKind::Review,
        summary: run.summary.clone(),
        fix_title: format!("Fix: {}", truncate(&run.summary, 80)),
        fix_why: format!("The {} check failed in iteration {n}. {feedback}", run.kind),
        note_why: format!("the {} check on {key} failed in iteration {n}", run.kind),
        feedback,
    };
    let (restart, mut changes) = rework(c, task, why, TaskEvent::CheckFailed)?;
    changes.push(Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task_id.to_string(),
        action: "task.qa_failed",
        data: Some(json!({
            "check": run_id.to_string(), "kind": run.kind.to_string(), "iteration": n,
            "next": n + 1,
        })),
    });
    info!(task = %key, iteration = n + 1, "qa: check failed, fix items made");
    Ok((restart, changes))
}

/// Why a task goes back to `in_progress` for another iteration.
pub(crate) struct Rework {
    /// The failed check run, if one.
    pub(crate) source: Option<CheckRunId>,
    /// The session that ran the check, if one.
    pub(crate) checker: Option<SessionId>,
    /// The failure came from review (re-review items go to reviewers, not testers).
    pub(crate) review: bool,
    /// One line for notes.
    pub(crate) summary: String,
    /// The feedback in full.
    pub(crate) feedback: String,
    /// Title of the fix items.
    pub(crate) fix_title: String,
    /// The fix items' description.
    pub(crate) fix_why: String,
    /// The start of each session's note, after "Tako: ".
    pub(crate) note_why: String,
}

/// Fix items for the implementers, re-check items for testers and reviewers waiting on them,
/// one note per session, the iteration up and the task moved by `event` (to `in_progress`).
/// Returns completed sessions to start again.
pub(crate) fn rework(
    c: &Connection,
    mut task: Record<Task>,
    why: Rework,
    event: TaskEvent,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let (n, project) = (task.data.iteration, task.data.project_id);
    let feedback = &why.feedback;
    let mut changes = Vec::new();
    // The checker's workspace and assignment, when it ran in a session of this task.
    let checker: Option<(TaskWorkspaceId, Option<AssignmentId>)> = match why.checker {
        Some(s) => c
            .query_row(
                "SELECT task_workspace_id, assignment_id FROM agent_session
                 WHERE id = ?1 AND task_id = ?2 AND task_workspace_id IS NOT NULL",
                params![s.to_string(), task.id.to_string()],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .map(|(tw, a)| Ok::<_, anyhow::Error>((tw.parse()?, a.map(|a| a.parse()).transpose()?)))
            .transpose()?,
        None => None,
    };
    let mut fixers = holders(c, task.id, &[WorkItemKind::Implement, WorkItemKind::Fix])?;
    if let Some((tw, _)) = checker
        && fixers.iter().any(|f| f.tw == tw)
    {
        fixers.retain(|f| f.tw == tw);
    }
    let mut testers = holders(c, task.id, &[WorkItemKind::Test])?;
    let mut reviewers = holders(c, task.id, &[WorkItemKind::Review])?;
    if let Some((tw, Some(a))) = checker {
        let t = Holder { assignment: a, tw };
        let list = if why.review {
            &mut reviewers
        } else {
            &mut testers
        };
        if !list.contains(&t) {
            list.push(t);
        }
    }
    reviewers.retain(|r| !testers.contains(r));

    let next = n + 1;
    let mut new: Vec<(Holder, WorkItemId)> = Vec::new();
    let mut fixes = Vec::new();
    for f in &fixers {
        let (id, more) = add_item(
            c,
            &task,
            *f,
            Spec {
                kind: WorkItemKind::Fix,
                title: why.fix_title.clone(),
                description: why.fix_why.clone(),
                source: why.source,
            },
            &[],
        )?;
        changes.extend(more);
        fixes.push(id);
        new.push((*f, id));
    }
    let mut rechecks = Vec::new();
    for t in &testers {
        let (id, more) = add_item(
            c,
            &task,
            *t,
            Spec {
                kind: WorkItemKind::Test,
                title: format!("Test the fixes (iteration {next})"),
                description: format!(
                    "Run the tests again once the fixes are done. Iteration {n} failed: {feedback}"
                ),
                source: None,
            },
            &fixes,
        )?;
        changes.extend(more);
        rechecks.push(id);
        new.push((*t, id));
    }
    let waits: Vec<WorkItemId> = fixes.iter().chain(&rechecks).copied().collect();
    for r in &reviewers {
        let (id, more) = add_item(
            c,
            &task,
            *r,
            Spec {
                kind: WorkItemKind::Review,
                title: format!("Review the fixes (iteration {next})"),
                description: format!(
                    "Review again once the fixes are done. Iteration {n} failed: {feedback}"
                ),
                source: None,
            },
            &waits,
        )?;
        changes.extend(more);
        new.push((*r, id));
    }

    // Each assignment: reopen it, note its session, start a completed one again.
    let mut restart = Vec::new();
    let assignments: BTreeSet<AssignmentId> = new.iter().map(|(t, _)| t.assignment).collect();
    for a in assignments {
        reopen(c, a)?;
        let mut lines = Vec::new();
        for (_, id) in new.iter().filter(|(t, _)| t.assignment == a) {
            let item = repo::get::<WorkItem>(c, *id)?.ok_or_else(|| anyhow!("no item {id}"))?;
            lines.push(format!("{} \"{}\"", short(c, *id)?, item.data.title));
        }
        let session: Option<(String, String, String)> = c
            .query_row(
                "SELECT id, handle, status FROM agent_session
                 WHERE assignment_id = ?1 AND closed_at IS NULL ORDER BY rowid DESC LIMIT 1",
                [a.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((s, handle, status)) = session {
            let s: SessionId = s.parse()?;
            let body = format!(
                "Tako: {}: {}. New for you: {}. \
                 Start each with `tako work start` when it is unblocked.",
                why.note_why,
                truncate(&why.summary, 200),
                lines.join(", ")
            );
            changes.extend(note(c, project, task.id, (s, handle), &body)?);
            if status.parse::<SessionStatus>()? == SessionStatus::Completed {
                restart.push(s);
            }
        }
    }

    task.data.iteration = next;
    task.data.blocked_reason = None;
    repo::update(c, task.id, &task.data)?;
    let (_, more) = command::transition_task(c, task.id, event, &Guards::default())?;
    changes.extend(more);
    Ok((restart, changes))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    // A fixed time, so the same n always gives the same id (now() can tick between calls).
    fn id(n: u128) -> CheckRunId {
        CheckRunId::from_parts(tako_core::time::UnixMs::from_millis(1_700_000_000_000), n)
    }

    fn facts(status: TaskStatus) -> Facts {
        Facts {
            status: Some(status),
            required: vec![CheckKind::Test, CheckKind::Review],
            has_items: true,
            ..Facts::default()
        }
    }

    #[test]
    fn in_progress_moves_once_blocking_items_are_done() {
        let mut f = facts(TaskStatus::InProgress);
        f.blocking_open = true;
        assert_eq!(decide(&f), Verdict::Wait);
        f.blocking_open = false;
        assert_eq!(decide(&f), Verdict::Advance);
        f.has_items = false;
        assert_eq!(decide(&f), Verdict::Wait, "no plan, no QA");
    }

    #[test]
    fn testing_needs_every_required_testing_check() {
        let mut f = facts(TaskStatus::Testing);
        assert_eq!(decide(&f), Verdict::Wait);
        f.runs.push((id(1), CheckKind::Review, CheckStatus::Passed));
        assert_eq!(decide(&f), Verdict::Wait, "review is not a testing check");
        f.runs.push((id(2), CheckKind::Test, CheckStatus::Passed));
        assert_eq!(decide(&f), Verdict::Advance);
        f.required.push(CheckKind::Lint);
        assert_eq!(decide(&f), Verdict::Wait);
        f.required = vec![CheckKind::Review];
        f.runs.clear();
        assert_eq!(
            decide(&f),
            Verdict::Advance,
            "hotfix-less review mode skips tests"
        );
    }

    #[test]
    fn failures_fail_the_stage() {
        let mut f = facts(TaskStatus::Testing);
        f.runs.push((id(1), CheckKind::Test, CheckStatus::Passed));
        f.runs.push((id(2), CheckKind::Lint, CheckStatus::Failed));
        assert_eq!(decide(&f), Verdict::Fail(id(2)));
        let mut r = facts(TaskStatus::InReview);
        assert_eq!(
            decide(&r),
            Verdict::Wait,
            "delivery decides what follows review"
        );
        r.runs.push((id(3), CheckKind::Review, CheckStatus::Failed));
        assert_eq!(decide(&r), Verdict::Fail(id(3)));
        let mut t = facts(TaskStatus::Testing);
        t.runs.push((id(4), CheckKind::Review, CheckStatus::Failed));
        assert_eq!(
            decide(&t),
            Verdict::Wait,
            "a review failure waits for review"
        );
    }

    #[test]
    fn other_statuses_wait() {
        for s in [
            TaskStatus::Planned,
            TaskStatus::Blocked,
            TaskStatus::AwaitingApproval,
        ] {
            assert_eq!(decide(&facts(s)), Verdict::Wait);
        }
    }
}
