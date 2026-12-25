//! What a task is doing right now, in words: the stages of its tracks and its delivery as a
//! strip, who is at it since when, the agent's latest step, and why it waits. The Dashboard's Now
//! list, the board's cards and the task page all read this one answer.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_core::ids::WorkspaceExecutionId;
use tako_core::status::{StageStatus, TrackStatus};
use tako_proto::detail::{DetailAttempt, DetailStep};
use tako_proto::setup::{SummaryDelivery, SummaryStage, SummaryTask, SummaryTrack};

use crate::orchestrator::executor;

/// The longest line about an agent's latest step.
const DOING_MAX: usize = 120;

fn cut(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let mut out: String = line.chars().take(DOING_MAX).collect();
    if out.chars().count() < line.chars().count() {
        out.push('…');
    }
    out
}

/// A tool call in words: `Editing src/export.rs`, `Running cargo test`.
fn tool_words(tool: &str, file: Option<&str>, summary: &str) -> String {
    tool_step(tool, file, summary).1
}

/// A tool call as a kind of step and its words.
fn tool_step(tool: &str, file: Option<&str>, summary: &str) -> (&'static str, String) {
    let name = tool.rsplit("__").next().unwrap_or(tool).to_lowercase();
    // The adapters put the call's main argument after the tool's name.
    let what = summary
        .strip_prefix(tool)
        .unwrap_or(summary)
        .trim_start_matches([':', ' ', '(']);
    let target = file.filter(|f| !f.is_empty()).unwrap_or(what);
    let (kind, verb) = match name.as_str() {
        "edit" | "multiedit" | "write" | "write_file" | "replace" | "apply_patch"
        | "notebookedit" => ("edit", "Editing"),
        "read" | "read_file" | "view" | "notebookread" => ("read", "Reading"),
        "bash" | "shell" | "exec_command" | "run_shell_command" | "local_shell" => {
            ("run", "Running")
        }
        "grep" | "glob" | "search" | "search_file_content" | "ls" | "list_directory" => {
            ("search", "Searching")
        }
        "webfetch" | "websearch" | "web_fetch" | "google_web_search" => ("search", "Looking up"),
        "todowrite" | "update_plan" | "taskcreate" | "taskupdate" => {
            return ("plan", "Planning its next steps".to_owned());
        }
        "task" | "agent" => return ("tool", "Working with a helper".to_owned()),
        _ => ("tool", "Using"),
    };
    if verb == "Using" || target.is_empty() {
        return (kind, cut(&format!("{verb} {tool}")));
    }
    (kind, cut(&format!("{verb} {target}")))
}

/// How many steps of an attempt the task page gets.
const STEPS: i64 = 12;

/// Fills in the latest steps of each stage's newest attempt, for the task page.
///
/// # Errors
///
/// A database error.
pub(super) fn steps_of(c: &Connection, attempts: &mut [DetailAttempt]) -> Result<()> {
    let mut stmt = c.prepare_cached(
        "SELECT ts, tool_name, file_path, summary FROM transcript_entry
         WHERE session_id = ?1 AND kind IN ('tool_call', 'assistant_text')
           AND ts BETWEEN ?2 AND ?3 ORDER BY seq DESC LIMIT ?4",
    )?;
    let mut seen: Vec<String> = Vec::new();
    for a in attempts.iter_mut().rev() {
        if seen.contains(&a.stage_key) {
            continue;
        }
        seen.push(a.stage_key.clone());
        let (Some(session), Some(from)) = (&a.session_id, a.started_at) else {
            continue;
        };
        let rows = stmt.query_map(
            params![session, from, a.finished_at.unwrap_or(i64::MAX), STEPS],
            |r| {
                let (tool, file): (Option<String>, Option<String>) = (r.get(1)?, r.get(2)?);
                let summary: String = r.get(3)?;
                let (kind, text) = match &tool {
                    Some(tool) => tool_step(tool, file.as_deref(), &summary),
                    None => ("say", cut(&summary)),
                };
                Ok(DetailStep {
                    at: r.get(0)?,
                    kind: kind.to_owned(),
                    text,
                })
            },
        )?;
        a.steps = rows.collect::<rusqlite::Result<_>>()?;
        a.steps.retain(|s| !s.text.is_empty());
    }
    Ok(())
}

/// What `session` did last: its own status line, or its newest step, whichever is newer.
fn doing(c: &Connection, session: &str) -> Result<String> {
    let note: Option<(i64, String)> = c
        .prepare_cached(
            "SELECT created_at, data_json ->> '$.note' FROM activity_log
             WHERE entity_type = 'session' AND entity_id = ?1 AND action = 'session.status_note'
             ORDER BY seq DESC LIMIT 1",
        )?
        .query_row([session], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            ))
        })
        .optional()?;
    let mut newest: Option<(i64, i64, String)> = None;
    for kind in ["tool_call", "assistant_text"] {
        type Row = (i64, i64, Option<String>, Option<String>, String);
        let row: Option<Row> = c
            .prepare_cached(
                "SELECT seq, ts, tool_name, file_path, summary FROM transcript_entry
                 WHERE session_id = ?1 AND kind = ?2 ORDER BY seq DESC LIMIT 1",
            )?
            .query_row([session, kind], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .optional()?;
        if let Some((seq, ts, tool, file, summary)) = row
            && newest.as_ref().is_none_or(|(s, ..)| seq > *s)
        {
            let words = match tool {
                Some(tool) => tool_words(&tool, file.as_deref(), &summary),
                None => cut(&summary),
            };
            newest = Some((seq, ts, words));
        }
    }
    Ok(match (note, newest) {
        (Some((at, note)), Some((_, ts, words))) => {
            if at >= ts {
                note
            } else {
                words
            }
        }
        (Some((_, note)), None) => note,
        (None, Some((_, _, words))) => words,
        (None, None) => String::new(),
    })
}

/// Fills in what the track `id` stands at: every stage of its graph, and who is at it.
///
/// # Errors
///
/// A database error.
pub(super) fn track(c: &Connection, id: &str, out: &mut SummaryTrack) -> Result<()> {
    let track: WorkspaceExecutionId = id.parse()?;
    // A workflow that can't be read shows no strip; the scheduler says why on the task.
    let Ok((row, graph)) = executor::track_graph(c, track) else {
        return Ok(());
    };
    let back = executor::reopened(c, track)?;
    let place = |key: &str| graph.stages.iter().position(|s| s.key == key);
    let attempts = executor::latest(c, track)?;
    let blocked = row.data.status == TrackStatus::Blocked;
    let current = row.data.current_stage_key.as_deref();
    for s in &graph.stages {
        let newest = attempts.iter().find(|a| {
            a.data.stage_key == s.key
                && back.as_ref().is_none_or(|b| {
                    a.data.started_at.unwrap_or(a.created_at) >= b.at
                        || place(&s.key) < place(&b.stage)
                })
        });
        let state = match newest.map(|a| a.data.status) {
            Some(StageStatus::Passed) => "done",
            Some(StageStatus::Running) => "running",
            Some(StageStatus::Waiting) => "waiting",
            Some(StageStatus::Skipped) => "skipped",
            Some(StageStatus::Failed | StageStatus::TimedOut) if blocked => "failed",
            _ if row.data.status == TrackStatus::Waiting && current == Some(s.key.as_str()) => {
                "waiting"
            }
            _ if blocked && current == Some(s.key.as_str()) => "failed",
            _ => "todo",
        };
        out.stages.push(SummaryStage {
            key: s.key.clone(),
            name: s.name.clone(),
            state: state.to_owned(),
        });
    }
    if let Some(a) = attempts.iter().find(|a| {
        matches!(
            a.data.status,
            StageStatus::Running | StageStatus::Waiting | StageStatus::Pending
        )
    }) {
        out.since = a.data.started_at.map(tako_core::UnixMs::as_millis);
        if let Some(agent) = a.data.agent_id {
            out.agent = c.query_row(
                "SELECT name FROM agent WHERE id = ?1",
                [agent.to_string()],
                |r| r.get(0),
            )?;
        }
        if let Some(session) = a.data.session_id {
            out.session = Some(session.to_string());
            out.doing = doing(c, &session.to_string())?;
        }
    }
    Ok(())
}

/// The task's newest delivery as a strip, while it isn't over.
fn delivery(c: &Connection, task: &str) -> Result<Option<SummaryDelivery>> {
    let run: Option<(String, String, Option<i64>)> = c
        .prepare_cached(
            "SELECT id, status, started_at FROM delivery_run WHERE task_id = ?1
             ORDER BY rowid DESC LIMIT 1",
        )?
        .query_row([task], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((id, status, since)) = run else {
        return Ok(None);
    };
    // One that was sent back is history: the stages show where the work is.
    let working: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM execution_run WHERE task_id = ?1 AND status = 'running')",
        [task],
        |r| r.get(0),
    )?;
    if status == "cancelled" || working {
        return Ok(None);
    }
    let mut out = SummaryDelivery {
        status,
        since,
        steps: Vec::new(),
        doing: String::new(),
    };
    let rows: Vec<(String, String, Option<String>)> = c
        .prepare_cached(
            "SELECT s.step, s.status, w.name FROM delivery_step s
             LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
             LEFT JOIN workspace w ON w.id = tw.workspace_id
             WHERE s.delivery_run_id = ?1 ORDER BY s.position",
        )?
        .query_map([&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (step, state, place) in rows {
        let (name, words) = match step.as_str() {
            "trial" => ("Trial merge", "Trying the merge"),
            "merge_approval" => ("Your OK", "Waiting for your OK"),
            "merge" => ("Merge", "Merging"),
            "deploy" => ("Deploy", "Deploying"),
            "release" => ("Release", "Tagging the release"),
            _ => continue,
        };
        if state == "running" {
            out.doing = place.map_or_else(|| words.to_owned(), |p| format!("{words} in {p}"));
        }
        let state = match (state.as_str(), step.as_str()) {
            ("passed" | "skipped", _) => "done",
            ("pending", "merge_approval") if out.status == "awaiting_approval" => {
                words.clone_into(&mut out.doing);
                "waiting"
            }
            ("running", _) => "running",
            ("failed", _) => "failed",
            _ => "todo",
        };
        // Several workspaces make one step: the worst of them counts.
        let rank = |s: &str| {
            ["done", "todo", "waiting", "running", "failed"]
                .iter()
                .position(|x| *x == s)
        };
        match out.steps.iter_mut().find(|s| s.key == step) {
            Some(s) if rank(state) > rank(&s.state) => state.clone_into(&mut s.state),
            Some(_) => {}
            None => out.steps.push(SummaryStage {
                key: step,
                name: name.to_owned(),
                state: state.to_owned(),
            }),
        }
    }
    Ok(Some(out))
}

/// Says why each task stands where it does: what it asks you, what it waits for.
fn reasons(c: &Connection, at: &HashMap<String, usize>, tasks: &mut [SummaryTask]) -> Result<()> {
    let mut stmt = c.prepare(
        "SELECT dep.task_id, group_concat(o.key, ', ') FROM task_dependency dep
         JOIN task o ON o.id = dep.depends_on_task_id
         WHERE o.lifecycle_state NOT IN ('done', 'archived') GROUP BY dep.task_id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(i) = at.get(r.get_ref(0)?.as_str()?) {
            tasks[*i].why = Some(format!("Waits for {}", r.get::<_, String>(1)?));
        }
    }
    // Oldest last, so the oldest question is the one shown.
    let mut stmt = c.prepare(
        "SELECT task_id, type, title FROM approval
         WHERE status = 'pending' AND task_id IS NOT NULL ORDER BY rowid DESC",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(i) = at.get(r.get_ref(0)?.as_str()?) {
            let t = &mut tasks[*i];
            t.asks = Some(r.get(1)?);
            t.why = Some(r.get(2)?);
        }
    }
    let mut stmt = c.prepare(
        "SELECT s.task_id, a.name FROM agent_session s JOIN agent a ON a.id = s.agent_id
         JOIN task t ON t.id = s.task_id AND t.lifecycle_state IN ('inbox', 'backlog')
         WHERE s.task_workspace_id IS NULL AND s.assignment_id IS NULL
           AND s.status IN ('starting', 'running')",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(i) = at.get(r.get_ref(0)?.as_str()?) {
            let t = &mut tasks[*i];
            if t.why.is_none() {
                t.why = Some(format!("{} is writing it", r.get::<_, String>(1)?));
            }
        }
    }
    Ok(())
}

/// Tells the finished tasks whose work was merged from those that had nothing to merge: they
/// get their delivery, without its steps.
fn merged(c: &Connection, at: &HashMap<String, usize>, tasks: &mut [SummaryTask]) -> Result<()> {
    let mut stmt = c.prepare(
        "SELECT DISTINCT d.task_id, d.started_at FROM delivery_run d
         JOIN delivery_step s ON s.delivery_run_id = d.id
         WHERE d.status = 'done' AND s.step = 'merge' AND s.status = 'passed'",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        if let Some(i) = at.get(r.get_ref(0)?.as_str()?)
            && tasks[*i].lifecycle == "done"
        {
            tasks[*i].delivery = Some(SummaryDelivery {
                status: "done".to_owned(),
                since: r.get(1)?,
                steps: Vec::new(),
                doing: String::new(),
            });
        }
    }
    Ok(())
}

/// Fills in the live parts of `tasks`; `at` says where each is. Only tasks under way are read
/// closely, so thousands of finished ones cost nothing.
///
/// # Errors
///
/// A database error.
pub(super) fn fill(
    c: &Connection,
    at: &HashMap<String, usize>,
    tasks: &mut [SummaryTask],
    runs: &HashMap<String, Vec<String>>,
) -> Result<()> {
    reasons(c, at, tasks)?;
    merged(c, at, tasks)?;
    for t in tasks {
        if !matches!(
            t.lifecycle.as_str(),
            "in_progress" | "awaiting_approval" | "blocked"
        ) {
            continue;
        }
        for (track_id, out) in runs.get(&t.id).into_iter().flatten().zip(&mut t.tracks) {
            track(c, track_id, out)?;
        }
        t.delivery = delivery(c, &t.id)?;
        if t.lifecycle == "blocked" && t.why.is_none() {
            t.why = blocked_reason(c, &t.id)?;
        }
    }
    Ok(())
}

/// Why a blocked task was blocked.
///
/// # Errors
///
/// A database error.
pub(super) fn blocked_reason(c: &Connection, task: &str) -> Result<Option<String>> {
    Ok(c.prepare_cached(
        "SELECT x.reason FROM task_transition x JOIN task t ON t.id = x.task_id
         WHERE x.task_id = ?1 AND x.to_state = 'blocked' AND t.lifecycle_state = 'blocked'
         ORDER BY x.created_at DESC, x.rowid DESC LIMIT 1",
    )?
    .query_row(params![task], |r| r.get(0))
    .optional()?
    .flatten())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_call_reads_as_words() {
        for (tool, file, summary, words) in [
            (
                "Edit",
                Some("src/export.rs"),
                "Edit src/export.rs",
                "Editing src/export.rs",
            ),
            (
                "Bash",
                None,
                "Bash: cargo test -p x",
                "Running cargo test -p x",
            ),
            ("Bash", Some(""), "Bash: make", "Running make"),
            ("Read", Some("a.md"), "", "Reading a.md"),
            (
                "mcp__docs__search",
                None,
                "mcp__docs__search: csv",
                "Searching csv",
            ),
            ("TodoWrite", None, "", "Planning its next steps"),
            ("Deploy", None, "Deploy: x", "Using Deploy"),
        ] {
            assert_eq!(tool_words(tool, file, summary), words);
        }
        assert!(cut(&"x".repeat(200)).ends_with('…'));
        assert_eq!(cut("\n  first \nsecond"), "first");
    }
}
