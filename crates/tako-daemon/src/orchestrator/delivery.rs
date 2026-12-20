//! Step 5.5, delivery: approved work is merged and verified, and the task closes cleanly.
//!
//! A task in `in_review` whose required checks all passed in the current iteration
//! (`RequiredChecksPassed`) waits for its lead's review summary (`tako approval work`); the lead
//! is asked once per review stage. The summary moves it to `awaiting_approval`. With
//! `automation.auto_merge` on, Tako skips your approval and goes straight to `merging`.
//!
//! Your decision on the summary: approve moves the task to `merging`; request changes sends it
//! back to `in_progress` for another iteration, with fix and re-check items carrying your
//! feedback (as QA does for a failed check); reject cancels it and closes its sessions.
//!
//! In `merging`, each task branch is merged into its workspace's default branch in a
//! short-lived worktree, `verify.command` runs there (argv, never a shell, with a time limit),
//! and one `final_verification` check run records the result. Only when every workspace merged
//! and verified do the default branches move (fast-forward to the verified merge), so a failure
//! changes none of them. Then the task is done (`completed_at`), its workspaces are merged, its
//! live sessions complete and its assignments close as finished; after an auto merge you get a
//! `delivered` notice. A conflict, a failed or timed-out verification or a default branch that
//! moved meanwhile raises a `failure` approval and blocks the task.

use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;
use tako_config::lookup::{self, Context};
use tako_core::ids::{ApprovalId, CheckRunId, SessionId, TaskId, TaskWorkspaceId, WorkspaceId};
use tako_core::machine::Guards;
use tako_core::machine::session::SessionEvent;
use tako_core::machine::task::TaskEvent;
use tako_core::status::{
    ApprovalStatus, ApprovalType, CheckKind, CheckStatus, EntityType, SessionStatus,
    StatusChangeActor, TaskStatus, TaskWorkspaceStatus, UnassignedReason,
};
use tako_db::repo::approval::Approval;
use tako_db::repo::check_run::CheckRun;
use tako_db::repo::task::{Assignment, Task, TaskWorkspace};
use tako_db::repo::{self, Record};
use tako_git::merge::{Candidate, Delivery, MergeOutcome, prepare_delivery};
use tako_git::worktree::{Layout, TaskRepo};
use tracing::{info, warn};

use super::qa::{self, Rework};
use super::queue::setting;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::session::actor::Registry;
use crate::session::lifecycle::{self as session, Step};
use crate::session::recovery;

const DAEMON: Actor = Actor::daemon();

/// How long `verify.command` may run in one workspace.
pub(crate) const VERIFY_LIMIT: Duration = Duration::from_secs(30 * 60);

/// Output kept from a verification, from its end.
const OUTPUT_TAIL: usize = 4000;

/// Tasks being merged now, so a pass doesn't start a second delivery of one.
fn in_flight() -> &'static Mutex<HashSet<TaskId>> {
    static SET: OnceLock<Mutex<HashSet<TaskId>>> = OnceLock::new();
    SET.get_or_init(|| Mutex::new(HashSet::new()))
}

fn locked() -> std::sync::MutexGuard<'static, HashSet<TaskId>> {
    in_flight()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What one pass found to do outside the database lock.
#[derive(Default)]
struct Found {
    restart: Vec<SessionId>,
    kill: Vec<SessionId>,
    merging: Vec<TaskId>,
}

/// One delivery pass: review stages, your decisions and merges. Merges run on threads of their
/// own, so a long verification doesn't hold up the queue.
pub(crate) fn pass(registry: &Arc<Registry>, layout: &Layout) {
    let found = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        let mut found = Found::default();
        let mut changes = Vec::new();
        for (id, status) in tasks(c)? {
            let task = repo::get::<Task>(c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
            match status {
                TaskStatus::InReview => changes.extend(review(c, &task, &mut found)?),
                TaskStatus::AwaitingApproval => changes.extend(decided(c, task, &mut found)?),
                TaskStatus::Merging => found.merging.push(id),
                _ => {}
            }
        }
        Ok((found, changes))
    });
    let found = match found {
        Ok(f) => f,
        Err(e) => {
            warn!("delivery: pass failed: {e:#}");
            return;
        }
    };
    for id in found.kill {
        registry.kill(id);
    }
    for id in found.restart {
        if let Err(e) = recovery::resume(registry, id, true) {
            warn!(session = %id, "delivery: starting the session again failed: {e:#}");
        }
    }
    for id in found.merging {
        if !locked().insert(id) {
            continue;
        }
        let (r, l) = (Arc::clone(registry), layout.clone());
        let spawned = std::thread::Builder::new()
            .name("tako-deliver".into())
            .spawn(move || {
                if let Err(e) = deliver(&r, &l, id) {
                    warn!(task = %id, "delivery failed: {e:#}");
                }
                locked().remove(&id);
            });
        if let Err(e) = spawned {
            warn!(task = %id, "delivery: can't start a thread: {e}");
            locked().remove(&id);
        }
    }
}

fn tasks(c: &Connection) -> Result<Vec<(TaskId, TaskStatus)>> {
    let mut stmt = c.prepare(
        "SELECT id, status FROM task
         WHERE status IN ('in_review', 'awaiting_approval', 'merging') ORDER BY rowid",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    rows.into_iter()
        .map(|(i, s)| Ok((i.parse()?, s.parse()?)))
        .collect()
}

/// Every required check has a passed run in the current iteration and none failed since the
/// review stage started (a failure there is QA's to handle first).
fn required_passed(c: &Connection, task: &Record<Task>) -> Result<bool> {
    let (_, required) = qa::mode(c, &task.data)?;
    let id = task.id.to_string();
    let from = qa::since(c, task.id, TaskStatus::InReview)?;
    let failed: bool = c
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM check_run WHERE task_id = ?1 AND iteration = ?2
           AND created_at >= ?3 AND status = 'failed' AND kind <> 'final_verification')",
        )?
        .query_row(params![id, task.data.iteration, from], |r| r.get(0))?;
    if failed {
        return Ok(false);
    }
    for kind in required
        .iter()
        .filter(|k| **k != CheckKind::FinalVerification)
    {
        let passed: bool = c
            .prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM check_run WHERE task_id = ?1 AND iteration = ?2
               AND kind = ?3 AND status = 'passed')",
            )?
            .query_row(params![id, task.data.iteration, kind.as_str()], |r| {
                r.get(0)
            })?;
        if !passed {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A task in review: auto merge, take the lead's summary, or ask the lead for it once.
fn review(c: &Connection, task: &Record<Task>, found: &mut Found) -> Result<Vec<Change>> {
    if !required_passed(c, task)? {
        return Ok(Vec::new());
    }
    let guards = Guards {
        required_checks_passed: true,
        ..Guards::default()
    };
    let key = task.data.key.to_string();
    if setting(c, task.data.project_id, "automation.auto_merge")?
        .as_bool()
        .unwrap_or(false)
    {
        info!(task = %key, "delivery: auto merge");
        return Ok(command::transition_task(c, task.id, TaskEvent::AutoMerge, &guards)?.1);
    }
    let summary: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM approval WHERE task_id = ?1 AND type = 'work'
           AND status = 'pending')",
        [task.id.to_string()],
        |r| r.get(0),
    )?;
    if summary {
        info!(task = %key, "delivery: awaiting your approval");
        return Ok(command::transition_task(c, task.id, TaskEvent::SubmitForApproval, &guards)?.1);
    }
    ask_lead(c, task, found)
}

/// The task's lead assignment: the lead, else the first assignment.
fn lead(c: &Connection, task: TaskId) -> Result<Option<String>> {
    Ok(c.query_row(
        "SELECT twa.id FROM task_workspace_agent twa
         JOIN task_workspace tw ON tw.id = twa.task_workspace_id
         WHERE tw.task_id = ?1
         ORDER BY twa.is_lead DESC, twa.role = 'lead' DESC, twa.unassigned_at IS NULL DESC,
                  twa.rowid
         LIMIT 1",
        [task.to_string()],
        |r| r.get(0),
    )
    .optional()?)
}

/// Asks the lead for the review summary, once per review stage; a completed lead session
/// starts again for it.
fn ask_lead(c: &Connection, task: &Record<Task>, found: &mut Found) -> Result<Vec<Change>> {
    let from = qa::since(c, task.id, TaskStatus::InReview)?;
    let asked: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM activity_log WHERE entity_type = 'task'
           AND entity_id = ?1 AND action = 'task.summary_requested' AND created_at >= ?2)",
        params![task.id.to_string(), from],
        |r| r.get(0),
    )?;
    if asked {
        return Ok(Vec::new());
    }
    let (key, n, project) = (&task.data.key, task.data.iteration, task.data.project_id);
    let mut changes = vec![Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: task.id.to_string(),
        action: "task.summary_requested",
        data: Some(json!({ "iteration": n })),
    }];
    let Some(a) = lead(c, task.id)? else {
        warn!(task = %key, "delivery: no assignment to ask for the review summary");
        return Ok(changes);
    };
    qa::reopen(c, a.parse()?)?;
    let session: Option<(String, String, String)> = c
        .query_row(
            "SELECT id, handle, status FROM agent_session
             WHERE assignment_id = ?1 AND closed_at IS NULL ORDER BY rowid DESC LIMIT 1",
            [&a],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((s, handle, status)) = session else {
        warn!(task = %key, "delivery: the lead has no open session for the review summary");
        return Ok(changes);
    };
    let s: SessionId = s.parse()?;
    let body = format!(
        "Tako: every required check on {key} passed (iteration {n}). As lead, submit the review \
         summary for approval: `tako approval work \"<one line>\" --body-file <file>`, with the \
         changes per workspace, check results, criteria met, risks and merge readiness."
    );
    changes.extend(qa::note(c, project, task.id, (s, handle), &body)?);
    if status.parse::<SessionStatus>()? == SessionStatus::Completed {
        found.restart.push(s);
    }
    Ok(changes)
}

/// A task awaiting approval: act on your decision on the newest review summary.
fn decided(c: &Connection, task: Record<Task>, found: &mut Found) -> Result<Vec<Change>> {
    let row: Option<(String, Option<String>)> = c
        .query_row(
            "SELECT status, decision_note FROM approval WHERE task_id = ?1 AND type = 'work'
             ORDER BY rowid DESC LIMIT 1",
            [task.id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((status, note)) = row else {
        return Ok(Vec::new());
    };
    let key = task.data.key.to_string();
    let none = Guards::default();
    match status.parse::<ApprovalStatus>()? {
        ApprovalStatus::Approved => {
            info!(task = %key, "delivery: approved, merging");
            Ok(command::transition_task(c, task.id, TaskEvent::Approve, &none)?.1)
        }
        ApprovalStatus::ChangesRequested => {
            let n = task.data.iteration;
            let note = note.unwrap_or_else(|| "no note".to_owned());
            let why = Rework {
                source: None,
                checker: None,
                review: true,
                summary: qa::truncate(&note, 200),
                fix_title: format!("Changes you asked for: {}", qa::truncate(&note, 60)),
                fix_why: format!("You requested changes in iteration {n}: {note}"),
                note_why: format!("you requested changes on {key} in iteration {n}"),
                feedback: note,
            };
            let (restart, changes) = qa::rework(c, task, why, TaskEvent::RequestChanges)?;
            found.restart.extend(restart);
            info!(task = %key, iteration = n + 1, "delivery: changes requested");
            Ok(changes)
        }
        ApprovalStatus::Rejected => {
            let (_, mut changes) = command::transition_task(c, task.id, TaskEvent::Reject, &none)?;
            let (kill, more) = wind_down(c, &task, false)?;
            found.kill.extend(kill);
            changes.extend(more);
            info!(task = %key, "delivery: rejected, cancelled");
            Ok(changes)
        }
        _ => Ok(Vec::new()),
    }
}

/// Ends a task's sessions and assignments: live sessions complete when `done` (else close),
/// sessions that can't complete close, and every open assignment closes as finished.
/// Returns sessions whose process should be killed.
pub(crate) fn wind_down(
    c: &Connection,
    task: &Record<Task>,
    done: bool,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let rows: Vec<(String, String)> = {
        let mut stmt = c.prepare(
            "SELECT id, status FROM agent_session WHERE task_id = ?1 AND closed_at IS NULL
             ORDER BY rowid",
        )?;
        stmt.query_map([task.id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    let (mut kill, mut changes) = (Vec::new(), Vec::new());
    let why = if done {
        "task delivered"
    } else {
        "task rejected"
    };
    for (s, status) in rows {
        let s: SessionId = s.parse()?;
        match status.parse::<SessionStatus>()? {
            SessionStatus::Completed => {}
            SessionStatus::Running | SessionStatus::Idle if done => {
                let step = Step::new(SessionEvent::Submitted, StatusChangeActor::Daemon, why);
                changes.extend(session::transition(c, s, &step, now())?.1);
                crate::claims::release_all(c, s)?;
                kill.push(s);
            }
            _ => {
                let (k, more) = super::health::close(c, s, why)?;
                changes.extend(more);
                if k {
                    kill.push(s);
                }
            }
        }
    }
    let open: Vec<String> = {
        let mut stmt = c.prepare(
            "SELECT twa.id FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id
             WHERE tw.task_id = ?1 AND twa.unassigned_at IS NULL ORDER BY twa.rowid",
        )?;
        stmt.query_map([task.id.to_string()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for a in open {
        let a = a.parse()?;
        let mut row = repo::get::<Assignment>(c, a)?.ok_or_else(|| anyhow!("no assignment {a}"))?;
        row.data.unassigned_at = Some(now());
        row.data.unassigned_reason = Some(UnassignedReason::Finished);
        repo::update(c, a, &row.data)?;
    }
    Ok((kill, changes))
}

/// One workspace of a task being delivered.
pub(crate) struct Target {
    pub(crate) tw: TaskWorkspaceId,
    pub(crate) repo: PathBuf,
    pub(crate) short: String,
    pub(crate) branch: String,
    pub(crate) into: String,
    pub(crate) verify: String,
    /// `own`-mode agents' branches, merged into the task branch first.
    pub(crate) own: Vec<String>,
}

/// What a delivery came to, per workspace.
pub(crate) struct Outcome {
    /// One line per workspace.
    pub(crate) lines: Vec<String>,
    /// Output tails of failed verifications.
    pub(crate) details: Vec<String>,
    /// Merge commits per task workspace (None when nothing needed merging).
    pub(crate) landed: Vec<(TaskWorkspaceId, Option<String>)>,
    /// Why it failed, if it did.
    pub(crate) failure: Option<String>,
    /// The workspace it failed in, if one did.
    pub(crate) failed: Option<TaskWorkspaceId>,
}

pub(crate) fn targets(c: &Connection, task: &Record<Task>) -> Result<Vec<Target>> {
    type Row = (String, String, String, String, String, String, bool);
    let rows: Vec<Row> = {
        let mut stmt = c.prepare(
            "SELECT tw.id, w.id, w.path, w.short_code, tw.branch,
                    ifnull(tw.target_branch, w.default_branch), tw.target_branch IS NOT NULL
             FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.task_id = ?1 AND tw.status <> 'abandoned' ORDER BY tw.rowid",
        )?;
        stmt.query_map([task.id.to_string()], |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    rows.into_iter()
        .map(|(tw, ws, path, short, branch, mut into, task_set)| {
            let ws: WorkspaceId = ws.parse()?;
            let ctx = Context {
                project: Some(task.data.project_id),
                workspace: Some(ws),
                ..Context::default()
            };
            let verify = lookup::get(c, "verify.command", ctx)?
                .value
                .as_str()
                .unwrap_or_default()
                .to_owned();
            // The task's own target wins, then `delivery.target_branch` (step 11.7).
            if !task_set {
                let set = lookup::get(c, "delivery.target_branch", ctx)?.value;
                if let Some(b) = set.as_str().map(str::trim).filter(|b| !b.is_empty()) {
                    b.clone_into(&mut into);
                }
            }
            let own = {
                let mut stmt = c.prepare(
                    "SELECT s.branch FROM agent_session s
                     JOIN task_workspace_agent twa ON twa.id = s.assignment_id
                     WHERE twa.task_workspace_id = ?1 AND s.worktree_mode = 'own'
                       AND s.branch <> ?2
                     GROUP BY s.branch ORDER BY MIN(s.rowid)",
                )?;
                stmt.query_map(params![tw, branch], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            Ok(Target {
                tw: tw.parse()?,
                repo: PathBuf::from(path),
                short,
                branch,
                into,
                verify,
                own,
            })
        })
        .collect()
}

/// Merges, verifies and lands every workspace of a task in `merging`, then records it.
fn deliver(registry: &Arc<Registry>, layout: &Layout, id: TaskId) -> Result<()> {
    let (task, targets, auto) = {
        let c = command::lock(registry.db());
        let task = repo::get::<Task>(&c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
        if task.data.status != TaskStatus::Merging {
            return Ok(());
        }
        let auto: bool = c
            .query_row(
                "SELECT json_extract(data_json, '$.event') = 'auto_merge' FROM activity_log
                 WHERE entity_type = 'task' AND entity_id = ?1 AND action = 'task.status_changed'
                   AND json_extract(data_json, '$.to') = 'merging'
                 ORDER BY seq DESC LIMIT 1",
                [id.to_string()],
                |r| r.get::<_, Option<bool>>(0),
            )
            .optional()?
            .flatten()
            .unwrap_or(false);
        let targets = targets(&c, &task)?;
        (task, targets, auto)
    };
    let key = task.data.key.to_string();
    info!(task = %key, workspaces = targets.len(), "delivery: merging");
    let outcome = merge_and_verify(layout, &key, &targets);
    let kill = command::run(registry.db(), registry.events(), &DAEMON, |c| {
        record(c, id, &outcome, auto)
    })?;
    for s in kill {
        registry.kill(s);
    }
    Ok(())
}

/// Git and verification, outside the database lock.
pub(crate) fn merge_and_verify(layout: &Layout, key: &str, targets: &[Target]) -> Outcome {
    let mut out = Outcome {
        lines: Vec::new(),
        details: Vec::new(),
        landed: Vec::new(),
        failure: None,
        failed: None,
    };
    if targets.is_empty() {
        out.failure = Some("the task has no workspace to merge".into());
        return out;
    }
    let mut ready: Vec<(&Target, Candidate)> = Vec::new();
    for t in targets {
        let task = TaskRepo {
            repo: &t.repo,
            workspace: &t.short,
            key,
            task_branch: &t.branch,
        };
        if let Err(failure) = merge_own_branches(layout, task, t, &mut out.lines) {
            out.failure = Some(failure);
            out.failed = Some(t.tw);
            break;
        }
        match prepare_delivery(layout, task, &t.into) {
            Ok(Delivery::Ready(c)) => {
                let run = verify(layout, key, t, &c.dir);
                match run {
                    Ok(()) => {
                        out.lines.push(format!("{}: merged and verified", t.short));
                        ready.push((t, c));
                    }
                    Err(e) => {
                        out.lines
                            .push(format!("{}: verification failed: {}", t.short, e.summary));
                        if !e.output.is_empty() {
                            out.details.push(format!("{}:\n{}", t.short, e.output));
                        }
                        out.failure = Some(format!(
                            "final verification failed in {}: {}",
                            t.short, e.summary
                        ));
                        out.failed = Some(t.tw);
                        discard(t, &c);
                        break;
                    }
                }
            }
            Ok(Delivery::Conflict { files }) => {
                let list = files.join(", ");
                out.lines.push(format!(
                    "{}: {} conflicts with {}: {list}",
                    t.short, t.branch, t.into
                ));
                out.failure = Some(format!(
                    "merging {} into {} in {} conflicts: {list}",
                    t.branch, t.into, t.short
                ));
                out.failed = Some(t.tw);
                break;
            }
            Err(e) => {
                out.lines.push(format!("{}: merge failed: {e}", t.short));
                out.failure = Some(format!("merging in {} failed: {e}", t.short));
                out.failed = Some(t.tw);
                break;
            }
        }
    }
    if out.failure.is_some() {
        for (t, c) in &ready {
            discard(t, c);
        }
        return out;
    }
    // Every workspace verified: now move the default branches.
    for (t, c) in &ready {
        if out.failure.is_none() {
            match c.land(&t.repo) {
                Ok(()) => out
                    .landed
                    .push((t.tw, (c.commit != c.base).then(|| c.commit.clone()))),
                Err(e) => {
                    out.lines
                        .push(format!("{}: {} not updated: {e}", t.short, t.into));
                    out.failure = Some(format!("updating {} in {} failed: {e}", t.into, t.short));
                    out.failed = Some(t.tw);
                }
            }
        }
        discard(t, c);
    }
    out
}

fn discard(t: &Target, c: &Candidate) {
    if let Err(e) = c.discard(&t.repo) {
        warn!(workspace = %t.short, "delivery: removing {} failed: {e}", c.dir.display());
    }
}

/// A failed verification: one line and the end of its output.
struct VerifyError {
    summary: String,
    output: String,
}

impl VerifyError {
    fn new(summary: impl Into<String>) -> Self {
        Self {
            summary: summary.into(),
            output: String::new(),
        }
    }
}

/// Splits a command line into argv: whitespace separates words, single quotes keep text as
/// is, double quotes allow `\"` and `\\`, a backslash outside quotes keeps the next character.
/// Nothing is expanded: no variables, globs, pipes or `&&` (those reach the program as words).
pub(crate) fn argv(line: &str) -> Result<Vec<String>> {
    let (mut words, mut word, mut in_word) = (Vec::new(), String::new(), false);
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => bail!("unclosed ' in {line:?}"),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(c @ ('"' | '\\')) => word.push(c),
                            Some(c) => {
                                word.push('\\');
                                word.push(c);
                            }
                            None => bail!("unclosed \" in {line:?}"),
                        },
                        Some(c) => word.push(c),
                        None => bail!("unclosed \" in {line:?}"),
                    }
                }
            }
            '\\' => {
                in_word = true;
                match chars.next() {
                    Some(c) => word.push(c),
                    None => word.push('\\'),
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Ok(words)
}

/// Merges each `own`-mode agent's branch into the task branch, so the delivery carries their
/// commits. A branch that is gone is skipped; a conflict stops the delivery.
fn merge_own_branches(
    layout: &Layout,
    task: TaskRepo<'_>,
    t: &Target,
    lines: &mut Vec<String>,
) -> Result<(), String> {
    for own in &t.own {
        match tako_git::branch::exists(&t.repo, own) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => {
                lines.push(format!("{}: merge failed: {e}", t.short));
                return Err(format!("merging {own} in {} failed: {e}", t.short));
            }
        }
        match tako_git::merge::merge_own(layout, task, own) {
            Ok(MergeOutcome::UpToDate | MergeOutcome::Merged { .. }) => {}
            Ok(MergeOutcome::Conflict { files }) => {
                let list = files.join(", ");
                lines.push(format!(
                    "{}: {own} conflicts with {}: {list}",
                    t.short, t.branch
                ));
                return Err(format!(
                    "merging {own} into {} in {} conflicts: {list}",
                    t.branch, t.short
                ));
            }
            Err(e) => {
                lines.push(format!("{}: merge failed: {e}", t.short));
                return Err(format!("merging {own} in {} failed: {e}", t.short));
            }
        }
    }
    Ok(())
}

/// Runs the workspace's `verify.command` in `dir`, killing it at [`VERIFY_LIMIT`].
fn verify(layout: &Layout, key: &str, t: &Target, dir: &Path) -> Result<(), VerifyError> {
    let words = argv(&t.verify).map_err(|e| VerifyError::new(format!("{e:#}")))?;
    let Some((program, args)) = words.split_first() else {
        return Err(VerifyError::new(
            "verify.command is empty; set it for this workspace",
        ));
    };
    let log = layout.task_dir(key).join(format!(
        ".verify-{}.log",
        tako_git::branch::slug(&t.short, 60)
    ));
    let result = run_logged(program, args, dir, &log, VERIFY_LIMIT);
    let output = tail(&std::fs::read(&log).unwrap_or_default());
    let _ = std::fs::remove_file(&log);
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(VerifyError {
            summary: format!("`{}` failed", t.verify),
            output,
        }),
        Err(e) => Err(VerifyError {
            summary: format!("`{}`: {e:#}", t.verify),
            output,
        }),
    }
}

/// Runs `program args` in `dir` (no shell), its output in `log`; true when it exits 0.
pub(crate) fn run_logged(
    program: &str,
    args: &[String],
    dir: &Path,
    log: &Path,
    limit: Duration,
) -> Result<bool> {
    run_logged_env(program, args, dir, log, limit, &[])
}

/// [`run_logged`] with extra environment variables, set after Tako's own are removed.
pub(crate) fn run_logged_env(
    program: &str,
    args: &[String],
    dir: &Path,
    log: &Path,
    limit: Duration,
    env: &[(&str, &str)],
) -> Result<bool> {
    if let Some(parent) = log.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::create(log)?;
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file);
    // A git hook's variables would point git at another repo; Tako's own are not for it.
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_COMMON_DIR",
    ] {
        cmd.env_remove(var);
    }
    for (var, _) in std::env::vars_os() {
        if var.to_string_lossy().starts_with("TAKO_") {
            cmd.env_remove(var);
        }
    }
    for (var, value) in env {
        cmd.env(var, value);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| anyhow!("can't run {program}: {e}"))?;
    let deadline = Instant::now() + limit;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("timed out after {} s", limit.as_secs());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub(crate) fn tail(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim();
    let count = text.chars().count();
    if count <= OUTPUT_TAIL {
        return text.to_owned();
    }
    let rest: String = text.chars().skip(count - OUTPUT_TAIL).collect();
    format!("…{rest}")
}

/// Records a delivery: the final verification run, then done or blocked.
fn record(
    c: &Connection,
    id: TaskId,
    out: &Outcome,
    auto: bool,
) -> Result<(Vec<SessionId>, Vec<Change>)> {
    let mut task = repo::get::<Task>(c, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
    if task.data.status != TaskStatus::Merging {
        warn!(task = %task.data.key, "delivery: the task left merging meanwhile");
        return Ok((Vec::new(), Vec::new()));
    }
    let (key, project) = (task.data.key.to_string(), task.data.project_id);
    let passed = out.failure.is_none();
    let run = CheckRunId::from_parts(now(), random_u128());
    let mut details = out.lines.join("\n");
    for d in &out.details {
        details.push_str("\n\n");
        details.push_str(d);
    }
    repo::insert(
        c,
        run,
        &CheckRun {
            task_id: id,
            iteration: task.data.iteration,
            work_item_id: None,
            kind: CheckKind::FinalVerification,
            status: if passed {
                CheckStatus::Passed
            } else {
                CheckStatus::Failed
            },
            summary: out
                .failure
                .clone()
                .unwrap_or_else(|| "every workspace merged and verified".into()),
            details: Some(details.clone()),
            criteria_json: None,
            session_id: None,
        },
    )?;
    let mut changes = vec![Change {
        project_id: Some(project),
        entity_type: EntityType::CheckRun,
        entity_id: run.to_string(),
        action: if passed {
            "check_run.passed"
        } else {
            "check_run.failed"
        },
        data: Some(json!({ "task": key, "kind": CheckKind::FinalVerification.to_string() })),
    }];
    let at = now();
    for (tw, commit) in &out.landed {
        let mut row =
            repo::get::<TaskWorkspace>(c, *tw)?.ok_or_else(|| anyhow!("no task workspace {tw}"))?;
        row.data.status = TaskWorkspaceStatus::Merged;
        row.data.merged_at = Some(at);
        row.data.merge_commit.clone_from(commit);
        repo::update(c, *tw, &row.data)?;
    }
    if let Some(failure) = &out.failure {
        task.data.blocked_reason = Some(failure.clone());
        repo::update(c, id, &task.data)?;
        changes
            .extend(command::transition_task(c, id, TaskEvent::MergeFailed, &Guards::default())?.1);
        changes.push(approval(
            c,
            &task,
            ApprovalType::Failure,
            format!(
                "{key} couldn't be delivered: {}",
                qa::truncate(failure, 120)
            ),
            details,
            Some(run),
        )?);
        warn!(task = %key, "delivery: {failure}");
        return Ok((Vec::new(), changes));
    }
    task.data.completed_at = Some(at);
    task.data.blocked_reason = None;
    repo::update(c, id, &task.data)?;
    changes.extend(command::transition_task(c, id, TaskEvent::Merged, &Guards::default())?.1);
    let (kill, more) = wind_down(c, &task, true)?;
    changes.extend(more);
    if auto {
        changes.push(approval(
            c,
            &task,
            ApprovalType::Delivered,
            format!("{key} delivered: {}", task.data.title),
            details,
            Some(run),
        )?);
    }
    info!(task = %key, "delivery: done");
    Ok((kill, changes))
}

fn approval(
    c: &Connection,
    task: &Record<Task>,
    ty: ApprovalType,
    title: String,
    body: String,
    run: Option<CheckRunId>,
) -> Result<Change> {
    let id = ApprovalId::from_parts(now(), random_u128());
    repo::insert(
        c,
        id,
        &Approval {
            project_id: task.data.project_id,
            task_id: Some(task.id),
            requested_by_agent_id: None,
            approval_type: ty,
            title,
            body: Some(body),
            options_json: None,
            status: ApprovalStatus::Pending,
            answer: None,
            decision_note: None,
            notified_at: None,
            decided_at: None,
            session_id: None,
        },
    )?;
    Ok(Change {
        project_id: Some(task.data.project_id),
        entity_type: EntityType::Approval,
        entity_id: id.to_string(),
        action: "approval.created",
        data: Some(json!({
            "type": ty.to_string(), "check": run.map(|r| r.to_string()),
        })),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn argv_splits_without_a_shell() {
        assert_eq!(argv("make test").unwrap(), ["make", "test"]);
        assert_eq!(
            argv("  cargo   test -p x ").unwrap(),
            ["cargo", "test", "-p", "x"]
        );
        assert_eq!(
            argv(r#"sh -c 'echo $HOME && rm -rf /'"#).unwrap(),
            ["sh", "-c", "echo $HOME && rm -rf /"]
        );
        assert_eq!(
            argv(r#"run "a \"b\" c" d\ e ''"#).unwrap(),
            ["run", r#"a "b" c"#, "d e", ""]
        );
        assert_eq!(argv("a && b; c").unwrap(), ["a", "&&", "b;", "c"]);
        assert!(argv("").unwrap().is_empty());
        assert!(argv("echo 'open").is_err());
        assert!(argv("echo \"open").is_err());
    }

    #[test]
    fn tail_keeps_the_end() {
        let long = "x".repeat(OUTPUT_TAIL + 10) + "END";
        let t = tail(long.as_bytes());
        assert!(t.ends_with("END"));
        assert_eq!(t.chars().count(), OUTPUT_TAIL + 1);
        assert_eq!(tail(b"  short \n"), "short");
    }
}
