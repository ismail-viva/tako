//! `task.detail` (step 7.4): one task with everything the task tables hold about it, for the
//! app's task detail screen. Read only.

use std::path::Path;
use std::sync::Mutex;

use anyhow::{Result, anyhow};
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OptionalExtension as _, ToSql};
use serde::de::DeserializeOwned;
use serde_json::{Map, Number, Value};
use tako_proto::detail::{
    CommitDiff, CommitDiffParams, Detail, DetailItem, DetailWorkspace, TaskRef,
};

use super::dashboard::seq;
use super::runs::FileRow;
use crate::command;
use crate::lifecycle::now;

/// The newest timeline entries shown.
const TIMELINE: i64 = 100;

/// Rows of `sql` as `T`s, its column names as the fields.
pub(super) fn rows<T: DeserializeOwned>(
    c: &Connection,
    sql: &str,
    args: &[&dyn ToSql],
) -> Result<Vec<T>> {
    let mut stmt = c.prepare(sql)?;
    let names: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mut out = Vec::new();
    let mut found = stmt.query(args)?;
    while let Some(r) = found.next()? {
        let mut obj = Map::new();
        for (i, name) in names.iter().enumerate() {
            let v = match r.get_ref(i)? {
                ValueRef::Null | ValueRef::Blob(_) => Value::Null,
                ValueRef::Integer(n) => Value::from(n),
                ValueRef::Real(f) => Number::from_f64(f).map_or(Value::Null, Value::Number),
                ValueRef::Text(t) => Value::String(String::from_utf8_lossy(t).into_owned()),
            };
            obj.insert(name.clone(), v);
        }
        out.push(serde_json::from_value(Value::Object(obj))?);
    }
    Ok(out)
}

/// Everything about the task named by id or key.
///
/// # Errors
///
/// When there is no such task, or a read fails.
pub(crate) fn detail(c: &Connection, p: &TaskRef) -> Result<Detail> {
    let id: String = c
        .query_row(
            "SELECT id FROM task WHERE id = ?1 OR key = ?1",
            [&p.task],
            |r| r.get(0),
        )
        .map_err(|_| anyhow!("no task {}", p.task))?;
    let id = &id as &dyn ToSql;
    let task: tako_proto::detail::DetailTask = rows(
        c,
        "SELECT t.id, t.project_id, pr.name AS project, t.key, t.title, t.description, t.goal,
           t.scope, t.acceptance_criteria, t.definition_of_done, t.risks, t.lifecycle_state AS status,
           t.blocked_reason, t.priority, t.profile,
           (SELECT name FROM agent WHERE id = t.lead_agent_id) AS lead, t.branch_name,
           t.iteration, (SELECT key FROM task WHERE id = t.parent_task_id) AS parent,
           (SELECT name FROM agent WHERE id = t.created_by_agent_id) AS created_by,
           ty.name AS task_type, ty.icon AS type_icon, ty.color AS type_color,
           t.queued_at, t.due_at, t.started_at, t.completed_at, t.created_at,
           t.updated_at
         FROM task t JOIN project pr ON pr.id = t.project_id
         LEFT JOIN task_type ty ON ty.id = t.task_type_id
         WHERE t.id = ?1",
        &[id],
    )?
    .into_iter()
    .next()
    .ok_or_else(|| anyhow!("no task {}", p.task))?;
    let depends_on = rows(
        c,
        "SELECT o.key, o.title, o.lifecycle_state AS status FROM task_dependency d
         JOIN task o ON o.id = d.depends_on_task_id WHERE d.task_id = ?1 ORDER BY o.rowid",
        &[id],
    )?;
    let blocks = rows(
        c,
        "SELECT o.key, o.title, o.lifecycle_state AS status FROM task_dependency d
         JOIN task o ON o.id = d.task_id WHERE d.depends_on_task_id = ?1 ORDER BY o.rowid",
        &[id],
    )?;
    let mut workspaces: Vec<DetailWorkspace> = rows(
        c,
        "SELECT tw.id, w.short_code AS code, w.name, tw.branch, tw.base_commit, tw.worktree_mode,
           tw.shared_worktree_path, tw.status, tw.merged_at, tw.merge_commit,
           tw.base_branch, tw.base_subject, tw.base_author, tw.base_committed_at, tw.base_moved
         FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         WHERE tw.task_id = ?1 ORDER BY tw.rowid",
        &[id],
    )?;
    for w in &mut workspaces {
        commits(c, w)?;
    }
    let agents = rows(
        c,
        "SELECT a.id, ag.name AS agent, ag.code_name, a.role, a.is_lead,
           w.short_code AS workspace, a.worktree_mode, a.unassigned_reason
         FROM task_workspace_agent a JOIN task_workspace tw ON tw.id = a.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id JOIN agent ag ON ag.id = a.agent_id
         WHERE tw.task_id = ?1
         ORDER BY a.unassigned_at IS NOT NULL, a.is_lead DESC, a.rowid",
        &[id],
    )?;
    let sessions = rows(
        c,
        "SELECT s.id, s.handle, ag.name AS agent, s.status, s.worktree_path, s.branch,
           s.last_output_at, s.started_at
         FROM agent_session s JOIN agent ag ON ag.id = s.agent_id
         WHERE s.task_id = ?1 ORDER BY s.closed_at IS NOT NULL, s.rowid DESC",
        &[id],
    )?;
    let mut items: Vec<DetailItem> = rows(
        c,
        "SELECT wi.id, wi.kind, wi.title, wi.description, wi.status, wi.attempt,
           (SELECT w.short_code FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
             WHERE tw.id = wi.task_workspace_id) AS workspace,
           (SELECT ag.name FROM task_workspace_agent a JOIN agent ag ON ag.id = a.agent_id
             WHERE a.id = wi.assignment_id) AS agent,
           wi.result, wi.started_at, wi.finished_at
         FROM work_item wi WHERE wi.task_id = ?1 ORDER BY wi.rowid",
        &[id],
    )?;
    let mut stmt = c.prepare(
        "SELECT d.work_item_id, o.title FROM work_item_dependency d
         JOIN work_item o ON o.id = d.depends_on_work_item_id
         JOIN work_item w ON w.id = d.work_item_id WHERE w.task_id = ?1 ORDER BY o.rowid",
    )?;
    let deps = stmt
        .query_map([id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (item, title) in deps {
        if let Some(i) = items.iter_mut().find(|i| i.id == item) {
            i.depends_on.push(title);
        }
    }
    let notes = rows(
        c,
        "SELECT n.id, n.kind, (SELECT name FROM agent WHERE id = n.author_agent_id) AS author,
           n.body, n.pinned, n.created_at
         FROM task_note n WHERE n.task_id = ?1
         ORDER BY n.pinned DESC, n.created_at DESC, n.rowid DESC",
        &[id],
    )?;
    let checks = rows(
        c,
        "SELECT id, iteration, kind, status, summary, details, criteria_json,
           stage_execution_id AS stage, created_at FROM check_run
         WHERE task_id = ?1 ORDER BY iteration DESC, created_at, rowid",
        &[id],
    )?;
    let approvals = rows(
        c,
        "SELECT id, type, title, body, options_json, status, answer, decision_note,
           stage_execution_id AS stage, created_at, decided_at
         FROM approval WHERE task_id = ?1 ORDER BY created_at DESC, rowid DESC",
        &[id],
    )?;
    let timeline = rows(
        c,
        "SELECT l.seq, l.project_id, l.actor_type,
           CASE WHEN l.actor_type = 'agent' THEN (SELECT name FROM agent WHERE id = l.actor_id)
           END AS actor,
           l.action, l.entity_type, (SELECT key FROM task WHERE id = ?1) AS task_key,
           l.data_json, l.created_at
         FROM activity_log l
         WHERE l.action NOT IN ('stage.files_changed', 'task.git_changed') AND ((l.entity_type = 'task' AND l.entity_id = ?1)
            OR l.entity_id IN (
              SELECT id FROM work_item WHERE task_id = ?1
              UNION ALL SELECT id FROM approval WHERE task_id = ?1
              UNION ALL SELECT id FROM agent_session WHERE task_id = ?1
              UNION ALL SELECT id FROM check_run WHERE task_id = ?1
              UNION ALL SELECT id FROM task_note WHERE task_id = ?1))
         ORDER BY l.seq DESC LIMIT ?2",
        &[id, &TIMELINE],
    )?;
    let flow = super::runs::read(c, &task.id)?;
    let mut task = task;
    task.profile_effective = crate::orchestrator::queue::profile_of(c, &task.id)?
        .as_str()
        .to_owned();
    Ok(Detail {
        seq: seq(c)?,
        now: now().into(),
        task,
        depends_on,
        blocks,
        workspaces,
        agents,
        sessions,
        items,
        notes,
        checks,
        approvals,
        timeline,
        runs: flow.runs,
        delivery: flow.delivery,
        transitions: flow.transitions,
        decisions: flow.decisions,
    })
}

/// Reads the commits of a task workspace, newest first, and what isn't committed yet.
fn commits(c: &Connection, w: &mut DetailWorkspace) -> Result<()> {
    let id = &w.id as &dyn ToSql;
    w.commits = rows(
        c,
        "SELECT id, sha, parents, subject, body, author, committed_at,
           stage_execution_id AS stage, dropped_at
         FROM task_commit WHERE task_workspace_id = ?1 ORDER BY rowid DESC",
        &[id],
    )?;
    for f in rows::<FileRow>(
        c,
        "SELECT f.task_commit_id AS owner, f.path, f.kind, f.added, f.removed
         FROM commit_file f JOIN task_commit k ON k.id = f.task_commit_id
         WHERE k.task_workspace_id = ?1 ORDER BY f.path",
        &[id],
    )? {
        if let Some(k) = w.commits.iter_mut().find(|k| k.id == f.owner) {
            k.files.push(f.file);
        }
    }
    w.uncommitted = rows(
        c,
        "SELECT path, kind, added, removed FROM uncommitted_file
         WHERE task_workspace_id = ?1 ORDER BY path",
        &[id],
    )?;
    // An amend or a rebase makes the same commit again: by its message, else on the same parent.
    let live: Vec<(String, String, String)> = w
        .commits
        .iter()
        .filter(|k| k.dropped_at.is_none())
        .map(|k| (k.sha.clone(), k.subject.clone(), k.parents.clone()))
        .collect();
    for k in w.commits.iter_mut().filter(|k| k.dropped_at.is_some()) {
        k.replaced_by = live
            .iter()
            .find(|l| l.1 == k.subject)
            .or_else(|| live.iter().find(|l| l.2 == k.parents))
            .map(|l| l.0.clone());
    }
    Ok(())
}

/// The longest diff sent, in bytes.
const DIFF: usize = 200 * 1024;

/// What a file of a task's commit changed, or what isn't committed yet in it. Only commits and
/// files the task lists are read.
pub(crate) fn commit_diff(db: &Mutex<Connection>, p: &CommitDiffParams) -> Result<CommitDiff> {
    let dir: Option<Option<String>> = {
        let c = command::lock(db);
        match &p.sha {
            Some(sha) => c.query_row(
                "SELECT w.path FROM task_commit k
                 JOIN commit_file f ON f.task_commit_id = k.id
                 JOIN task_workspace tw ON tw.id = k.task_workspace_id
                 JOIN workspace w ON w.id = tw.workspace_id
                 WHERE tw.id = ?1 AND k.sha = ?2 AND f.path = ?3",
                [&p.workspace, sha, &p.path],
                |r| r.get(0),
            ),
            None => c.query_row(
                "SELECT (SELECT worktree_path FROM agent_session
                         WHERE task_workspace_id = f.task_workspace_id
                         ORDER BY closed_at IS NOT NULL, rowid DESC LIMIT 1)
                 FROM uncommitted_file f WHERE f.task_workspace_id = ?1 AND f.path = ?2",
                [&p.workspace, &p.path],
                |r| r.get(0),
            ),
        }
        .optional()?
    };
    let dir = dir
        .flatten()
        .ok_or_else(|| anyhow!("{} isn't a changed file there any more", p.path))?;
    let mut diff = match &p.sha {
        Some(sha) => tako_git::commits::diff(Path::new(&dir), sha, &p.path)?,
        None => tako_git::changes::uncommitted(Path::new(&dir), &p.path)?,
    };
    let cut = diff.len() > DIFF;
    if cut {
        let mut end = DIFF;
        while !diff.is_char_boundary(end) {
            end -= 1;
        }
        diff.truncate(end);
    }
    Ok(CommitDiff { diff, cut })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::command::tests::fx;

    /// A task with every kind of row the detail shows, read by key and by id.
    #[test]
    fn detail_shows_every_task_table() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let (p, t) = (f.project.to_string(), f.task.to_string());
        let adapter: String = c
            .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "UPDATE task SET lifecycle_state = 'in_progress', goal = 'Ship it', scope = 'Only be',
               acceptance_criteria = 'Tests pass' WHERE id = '{t}';
             INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
               VALUES ('A1', 'Nova', 'nova', 'developer', 1, '{adapter}', 'shared');
             UPDATE task SET lead_agent_id = 'A1' WHERE id = '{t}';
             INSERT INTO workspace (id, project_id, name, short_code, color, description, path, default_branch)
               VALUES ('W1', '{p}', 'Backend', 'be', '#3366ff', '', '/be', 'main');
             INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode)
               VALUES ('TW1', '{t}', 'W1', 'tako/shop-1', 'c0', 'shared');
             INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
               VALUES ('X1', 'TW1', 'A1', 'developer', 1);
             INSERT INTO work_item (id, task_id, task_workspace_id, assignment_id, kind, title, status)
               VALUES ('I1', '{t}', 'TW1', 'X1', 'implement', 'API', 'done'),
                      ('I2', '{t}', 'TW1', 'X1', 'implement', 'UI', 'todo');
             INSERT INTO work_item_dependency (id, work_item_id, depends_on_work_item_id)
               VALUES ('D1', 'I2', 'I1');
             INSERT INTO task (id, project_id, key, title, lifecycle_state, priority, branch_name)
               VALUES ('T2', '{p}', 'SHOP-2', 'Before', 'done', 2, 'b2'),
                      ('T3', '{p}', 'SHOP-3', 'After', 'ready', 2, 'b3');
             INSERT INTO task_dependency (id, task_id, depends_on_task_id)
               VALUES ('TD1', '{t}', 'T2'), ('TD2', 'T3', '{t}');
             INSERT INTO task_note (id, task_id, kind, author_agent_id, body, pinned, created_at)
               VALUES ('N1', '{t}', 'decision', 'A1', 'Use REST', 0, 5),
                      ('N2', '{t}', 'note', NULL, 'Read me first', 1, 1);
             INSERT INTO check_run (id, task_id, iteration, kind, status, summary)
               VALUES ('C1', '{t}', 1, 'test', 'failed', '2 failed'),
                      ('C2', '{t}', 2, 'test', 'passed', 'all green');
             INSERT INTO approval (id, project_id, task_id, requested_by_agent_id, type, title, created_at)
               VALUES ('P1', '{p}', '{t}', 'A1', 'plan', 'Approve the plan', 7);
             INSERT INTO agent_session (id, project_id, agent_id, task_id, seq, handle, worktree_mode,
                                        worktree_path, branch, token_hash, status)
               VALUES ('S1', '{p}', 'A1', '{t}', 1, 'nova@SHOP-1.be', 'shared', '/w', 'b', 'h', 'running');
             INSERT INTO activity_log (id, seq, project_id, entity_type, entity_id, actor_type, actor_id, action)
               VALUES ('L1', 900, '{p}', 'work_item', 'I1', 'agent', 'A1', 'work_item.done'),
                      ('L2', 901, '{p}', 'task', 'T2', 'user', NULL, 'task.created');"
        ))
        .unwrap();

        let d = detail(
            &c,
            &TaskRef {
                task: "SHOP-1".into(),
            },
        )
        .unwrap();
        assert_eq!(d.task.key, "SHOP-1");
        assert_eq!(d.task.goal.as_deref(), Some("Ship it"));
        assert_eq!(d.task.lead.as_deref(), Some("Nova"));
        assert_eq!(d.depends_on[0].key, "SHOP-2");
        assert_eq!(d.blocks[0].key, "SHOP-3");
        assert_eq!(d.workspaces[0].code, "be");
        assert!(d.agents[0].is_lead);
        assert_eq!(d.sessions[0].handle, "nova@SHOP-1.be");
        assert_eq!(d.items[1].depends_on, ["API"]);
        assert_eq!(d.items[0].agent.as_deref(), Some("Nova"));
        assert_eq!(
            d.notes.iter().map(|n| n.body.as_str()).collect::<Vec<_>>(),
            ["Read me first", "Use REST"],
            "pinned first"
        );
        assert_eq!(d.checks[0].iteration, 2, "newest iteration first");
        assert_eq!(d.approvals[0].kind, "plan");
        let actions: Vec<_> = d.timeline.iter().map(|e| e.action.as_str()).collect();
        assert!(actions.contains(&"work_item.done"));
        assert!(!actions.contains(&"task.created"), "another task's entry");
        assert_eq!(detail(&c, &TaskRef { task: t }).unwrap().task.key, "SHOP-1");
        assert!(
            detail(
                &c,
                &TaskRef {
                    task: "NOPE-9".into()
                }
            )
            .is_err()
        );
    }
}
