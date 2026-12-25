//! The dashboard's reads: the counts the sidebar shows, and the lists the Dashboard screen
//! shows. Both run inside one transaction, so their numbers agree with each other.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{Connection, params};
use tako_proto::setup::{
    self as m, SUMMARY_ACTIVITY, Summary, SummaryActivity, SummaryApproval, SummarySession,
    SummarySlots, SummaryTask, SummaryTrack, SummaryType,
};

use crate::lifecycle::now;
use crate::orchestrator::queue::setting;

/// How long a done task stays on the dashboard.
const DONE_FOR_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The dashboard's counts.
pub(crate) fn counts(c: &Connection) -> Result<m::Counts> {
    let one = |sql: &str| -> Result<u64> {
        let n: i64 = c.query_row(sql, [], |r| r.get(0))?;
        Ok(u64::try_from(n).unwrap_or(0))
    };
    let mut tasks = std::collections::BTreeMap::new();
    let mut stmt =
        c.prepare("SELECT lifecycle_state, count(*) FROM task GROUP BY lifecycle_state")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    for row in rows {
        let (status, n) = row?;
        tasks.insert(status, u64::try_from(n).unwrap_or(0));
    }
    Ok(m::Counts {
        projects: one("SELECT count(*) FROM project WHERE archived_at IS NULL")?,
        agents: one("SELECT count(*) FROM agent WHERE status <> 'retired'")?,
        tasks,
        live_sessions: one("SELECT count(*) FROM agent_session WHERE closed_at IS NULL")?,
        pending_approvals: one("SELECT count(*) FROM approval a
             JOIN project p ON p.id = a.project_id
             WHERE a.status = 'pending' AND p.archived_at IS NULL")?,
        seq: seq(c)?,
    })
}

pub(crate) fn seq(c: &Connection) -> Result<i64> {
    Ok(
        c.query_row("SELECT ifnull(max(seq), 0) FROM activity_log", [], |r| {
            r.get(0)
        })?,
    )
}

fn u32_of(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(0)
}

/// The dashboard's lists.
pub(crate) fn summary(c: &Connection) -> Result<Summary> {
    summary_at(c, now().into())
}

/// [`summary`] with the clock given.
pub(crate) fn summary_at(c: &Connection, now: i64) -> Result<Summary> {
    Ok(Summary {
        seq: seq(c)?,
        now,
        tasks: tasks(c, now)?,
        approvals: approvals(c)?,
        sessions: sessions(c)?,
        activity: activity(c)?,
        slots: slots(c)?,
    })
}

fn tasks(c: &Connection, now: i64) -> Result<Vec<SummaryTask>> {
    task_rows(
        c,
        "t.lifecycle_state NOT IN ('done', 'archived')
           OR (t.lifecycle_state = 'done' AND t.completed_at >= ?1)",
        now.saturating_sub(DONE_FOR_MS),
    )
}

/// Every task the Tasks screen shows: all but those archived over a week ago.
pub(crate) fn board_tasks(c: &Connection) -> Result<Vec<SummaryTask>> {
    task_rows(
        c,
        "t.lifecycle_state <> 'archived' OR t.updated_at >= ?1",
        i64::from(now()).saturating_sub(DONE_FOR_MS),
    )
}

/// Task rows of projects that aren't archived, matching `filter` (which takes `?1` = `arg`),
/// in queue order. What other tables say about them is read a table at a time and joined here:
/// asked per task, it takes several times longer once there are thousands.
fn task_rows(c: &Connection, filter: &str, arg: i64) -> Result<Vec<SummaryTask>> {
    let sql = format!(
        "SELECT t.id, t.project_id, t.key, t.title, t.lifecycle_state, t.priority, t.iteration,
           t.queued_at, t.completed_at, t.updated_at, t.created_at,
           t.needs_answer, t.progress, t.labels_json,
           tt.code, tt.name, tt.icon, tt.color, ts.name, t.profile
         FROM task t JOIN project p ON p.id = t.project_id
           LEFT JOIN task_type tt ON tt.id = t.task_type_id
           LEFT JOIN task_source ts ON ts.id = t.source_id
         WHERE p.archived_at IS NULL AND ({filter})
         ORDER BY t.priority, ifnull(t.queued_at, t.created_at), t.rowid"
    );
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map([arg], |r| {
        Ok(SummaryTask {
            id: r.get(0)?,
            project_id: r.get(1)?,
            key: r.get(2)?,
            title: r.get(3)?,
            lifecycle: r.get(4)?,
            priority: r.get(5)?,
            iteration: r.get(6)?,
            workspaces: Vec::new(),
            agents: Vec::new(),
            items_done: 0,
            items_total: 0,
            pending: 0,
            queued_at: r.get(7)?,
            completed_at: r.get(8)?,
            updated_at: r.get(9)?,
            created_at: r.get(10)?,
            needs_answer: r.get(11)?,
            progress: r.get(12)?,
            labels: serde_json::from_str(r.get_ref(13)?.as_str()?).unwrap_or_default(),
            task_type: match r.get::<_, Option<String>>(14)? {
                Some(code) => Some(SummaryType {
                    code,
                    name: r.get(15)?,
                    icon: r.get(16)?,
                    color: r.get(17)?,
                }),
                None => None,
            },
            source: r.get(18)?,
            profile: r.get(19)?,
            ai: false,
            waiting: false,
            tracks: Vec::new(),
        })
    })?;
    let mut tasks: Vec<SummaryTask> = rows.collect::<rusqlite::Result<_>>()?;
    let at: HashMap<String, usize> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| (t.id.clone(), i))
        .collect();
    people_and_places(c, &at, &mut tasks)?;
    let mut mark = |sql: &str, f: &dyn Fn(&mut SummaryTask, &rusqlite::Row<'_>) -> Read| {
        each(c, sql, |r| match at.get(r.get_ref(0)?.as_str()?) {
            Some(i) => f(&mut tasks[*i], r),
            None => Ok(()),
        })
    };
    mark(
        "SELECT task_id, sum(status = 'done'), sum(status <> 'cancelled')
         FROM work_item GROUP BY task_id",
        &|t, r| {
            t.items_done = u32_of(r.get(1)?);
            t.items_total = u32_of(r.get(2)?);
            Ok(())
        },
    )?;
    mark(
        "SELECT task_id, count(*) FROM approval
         WHERE status = 'pending' AND task_id IS NOT NULL GROUP BY task_id",
        &|t, r| {
            t.pending = u32_of(r.get(1)?);
            Ok(())
        },
    )?;
    mark(
        "SELECT task_id FROM intake_decision WHERE decided_by = 'agent'",
        &|t, _| {
            t.ai = true;
            Ok(())
        },
    )?;
    mark(
        "SELECT dep.task_id FROM task_dependency dep JOIN task o ON o.id = dep.depends_on_task_id
         WHERE o.lifecycle_state NOT IN ('done', 'archived')",
        &|t, _| {
            t.waiting = true;
            Ok(())
        },
    )?;
    Ok(tasks)
}

type Read = rusqlite::Result<()>;

/// Runs `sql` and gives each row to `f`.
fn each(c: &Connection, sql: &str, mut f: impl FnMut(&rusqlite::Row<'_>) -> Read) -> Read {
    let mut stmt = c.prepare(sql)?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        f(r)?;
    }
    Ok(())
}

/// Each task's workspaces in the order they were added, its agents (leads first, then in the
/// order they were assigned) and the tracks of its newest run, in workspace order. `at` says
/// where a task is in `tasks`.
fn people_and_places(
    c: &Connection,
    at: &HashMap<String, usize>,
    tasks: &mut [SummaryTask],
) -> Read {
    let names = |sql: &str| -> rusqlite::Result<HashMap<String, String>> {
        let mut stmt = c.prepare(sql)?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect()
    };
    let codes = names("SELECT id, short_code FROM workspace")?;
    let agents = names("SELECT id, name FROM agent")?;

    // By task workspace: its task's place, and its own among the task's workspaces.
    let mut places: HashMap<String, (usize, usize)> = HashMap::new();
    each(
        c,
        "SELECT id, task_id, workspace_id FROM task_workspace ORDER BY rowid",
        |r| {
            if let Some(&i) = at.get(r.get_ref(1)?.as_str()?) {
                let list = &mut tasks[i].workspaces;
                places.insert(r.get(0)?, (i, list.len()));
                list.push(name(&codes, r.get_ref(2)?.as_str()?));
            }
            Ok(())
        },
    )?;

    let mut teams: Vec<Vec<(String, bool)>> = vec![Vec::new(); tasks.len()];
    each(
        c,
        "SELECT task_workspace_id, agent_id, is_lead FROM task_workspace_agent
         WHERE unassigned_at IS NULL ORDER BY rowid",
        |r| {
            if let Some(&(i, _)) = places.get(r.get_ref(0)?.as_str()?) {
                let (id, lead) = (r.get_ref(1)?.as_str()?, r.get::<_, bool>(2)?);
                match teams[i].iter_mut().find(|(a, _)| a == id) {
                    Some((_, leads)) => *leads |= lead,
                    None => teams[i].push((id.to_owned(), lead)),
                }
            }
            Ok(())
        },
    )?;
    for (t, mut team) in tasks.iter_mut().zip(teams) {
        // Stable, so the order of assignment holds among the leads and among the rest.
        team.sort_by_key(|(_, lead)| !lead);
        t.agents = team.iter().map(|(id, _)| name(&agents, id)).collect();
    }

    let mut newest: Vec<Option<(i64, String)>> = vec![None; tasks.len()];
    each(c, "SELECT task_id, run_no, id FROM execution_run", |r| {
        if let Some(&i) = at.get(r.get_ref(0)?.as_str()?) {
            let no: i64 = r.get(1)?;
            if newest[i].as_ref().is_none_or(|(n, _)| no > *n) {
                newest[i] = Some((no, r.get(2)?));
            }
        }
        Ok(())
    })?;
    let mut tracks: Vec<Vec<(usize, SummaryTrack)>> = vec![Vec::new(); tasks.len()];
    each(
        c,
        "SELECT run_id, task_workspace_id, ifnull(current_stage_key, ''), progress, status
         FROM workspace_execution",
        |r| {
            let Some(&(i, place)) = places.get(r.get_ref(1)?.as_str()?) else {
                return Ok(());
            };
            let run = r.get_ref(0)?.as_str()?;
            if newest[i].as_ref().is_some_and(|(_, id)| id == run) {
                let track = SummaryTrack {
                    workspace: tasks[i].workspaces[place].clone(),
                    stage: r.get(2)?,
                    progress: r.get(3)?,
                    status: r.get(4)?,
                };
                tracks[i].push((place, track));
            }
            Ok(())
        },
    )?;
    for (t, mut list) in tasks.iter_mut().zip(tracks) {
        list.sort_by_key(|(place, _)| *place);
        t.tracks = list.into_iter().map(|(_, track)| track).collect();
    }
    Ok(())
}

fn name(names: &HashMap<String, String>, id: &str) -> String {
    names.get(id).cloned().unwrap_or_default()
}

fn approvals(c: &Connection) -> Result<Vec<SummaryApproval>> {
    let mut stmt = c.prepare(
        "SELECT ap.id, ap.project_id, ap.type, ap.title, t.key, a.name, ap.created_at
         FROM approval ap
           LEFT JOIN task t ON t.id = ap.task_id
           LEFT JOIN agent a ON a.id = ap.requested_by_agent_id
         WHERE ap.status = 'pending'
         ORDER BY ap.created_at DESC, ap.rowid DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(SummaryApproval {
            id: r.get(0)?,
            project_id: r.get(1)?,
            approval_type: r.get(2)?,
            title: r.get(3)?,
            task_key: r.get(4)?,
            from: r.get(5)?,
            created_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn sessions(c: &Connection) -> Result<Vec<SummarySession>> {
    let mut stmt = c.prepare(
        "SELECT s.id, s.project_id, s.handle, s.status, a.name, t.title, s.updated_at
         FROM agent_session s
           JOIN agent a ON a.id = s.agent_id
           LEFT JOIN task t ON t.id = s.task_id
         WHERE s.closed_at IS NULL
         ORDER BY s.created_at DESC, s.rowid DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(SummarySession {
            id: r.get(0)?,
            project_id: r.get(1)?,
            handle: r.get(2)?,
            status: r.get(3)?,
            agent: r.get(4)?,
            task_title: r.get(5)?,
            updated_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn activity(c: &Connection) -> Result<Vec<SummaryActivity>> {
    let mut stmt = c.prepare(
        "SELECT l.seq, l.project_id, l.actor_type,
           CASE WHEN l.actor_type = 'agent' THEN (SELECT name FROM agent WHERE id = l.actor_id) END,
           l.action, l.entity_type,
           CASE l.entity_type
             WHEN 'task' THEN (SELECT key FROM task WHERE id = l.entity_id)
             WHEN 'session' THEN (SELECT t.key FROM agent_session s
                                          JOIN task t ON t.id = s.task_id WHERE s.id = l.entity_id)
             WHEN 'approval' THEN (SELECT t.key FROM approval ap
                                     JOIN task t ON t.id = ap.task_id WHERE ap.id = l.entity_id)
             WHEN 'work_item' THEN (SELECT t.key FROM work_item wi
                                      JOIN task t ON t.id = wi.task_id WHERE wi.id = l.entity_id)
           END,
           l.data_json, l.created_at
         FROM activity_log l
         ORDER BY l.seq DESC
         LIMIT ?1",
    )?;
    let limit = i64::try_from(SUMMARY_ACTIVITY).unwrap_or(12);
    let rows = stmt.query_map(params![limit], |r| {
        Ok(SummaryActivity {
            seq: r.get(0)?,
            project_id: r.get(1)?,
            actor_type: r.get(2)?,
            actor: r.get(3)?,
            action: r.get(4)?,
            entity_type: r.get(5)?,
            task_key: r.get(6)?,
            data_json: r.get(7)?,
            created_at: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn slots(c: &Connection) -> Result<Vec<SummarySlots>> {
    let ids: Vec<String> = c
        .prepare("SELECT id FROM project WHERE archived_at IS NULL ORDER BY rowid")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    ids.into_iter()
        .map(|id| {
            let project = id.parse()?;
            let max = setting(c, project, "automation.max_parallel_tasks")?
                .as_i64()
                .unwrap_or(0);
            Ok(SummarySlots {
                project_id: id,
                used: crate::orchestrator::scheduler::running_tasks(c, project)?,
                max: u32_of(max),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::command::tests::fx;

    /// One project with a running task (two workspaces, two agents, 1 of 3 items done, a
    /// pending plan approval and a live session), a queued task, a done task from yesterday and
    /// one from last month, and a cancelled one.
    #[test]
    fn summary_lists_what_the_dashboard_shows() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let (p, t) = (f.project.to_string(), f.task.to_string());
        let now = 40 * 24 * 3_600_000_i64;
        let day = 24 * 3_600_000_i64;
        let adapter: String = c
            .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "UPDATE task SET lifecycle_state = 'in_progress', queued_at = 5 WHERE id = '{t}';
             INSERT INTO execution_run (id, task_id, run_no, status) VALUES ('R1', '{t}', 1, 'running');
             INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
               VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAA', 'Nova', 'nova', 'developer', 1, '{adapter}', 'shared'),
                      ('A2', 'Orion', 'orion', 'developer', 1, '{adapter}', 'shared');
             INSERT INTO workspace (id, project_id, name, short_code, color, description, path, default_branch)
               VALUES ('W1', '{p}', 'Backend', 'be', '#3366ff', '', '/be', 'main'),
                      ('W2', '{p}', 'Frontend', 'fe', '#33aa66', '', '/fe', 'main');
             INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode)
               VALUES ('TW1', '{t}', 'W1', 'b', 'c', 'shared'), ('TW2', '{t}', 'W2', 'b', 'c', 'shared');
             INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
               VALUES ('X1', 'TW2', 'A2', 'developer', 0), ('X2', 'TW1', '01ARZ3NDEKTSV4RRFFQ69G5FAA', 'developer', 1),
                      ('X3', 'TW2', '01ARZ3NDEKTSV4RRFFQ69G5FAA', 'developer', 0);
             INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, unassigned_at, unassigned_reason)
               VALUES ('X4', 'TW1', 'A2', 'tester', 9, 'removed');
             INSERT INTO work_item (id, task_id, kind, title, status)
               VALUES ('I1', '{t}', 'implement', 'a', 'done'), ('I2', '{t}', 'implement', 'b', 'todo'),
                      ('I3', '{t}', 'implement', 'c', 'in_progress'), ('I4', '{t}', 'implement', 'd', 'cancelled');
             INSERT INTO approval (id, project_id, task_id, requested_by_agent_id, type, title, created_at)
               VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAP', '{p}', '{t}', '01ARZ3NDEKTSV4RRFFQ69G5FAA', 'plan', 'Approve the plan', 7);
             INSERT INTO approval (id, project_id, type, title, status)
               VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAQ', '{p}', 'permission', 'Old', 'approved');
             INSERT INTO agent_session (id, project_id, agent_id, task_id, seq, handle, worktree_mode,
                                        worktree_path, branch, token_hash, status)
               VALUES ('S1', '{p}', '01ARZ3NDEKTSV4RRFFQ69G5FAA', '{t}', 1, 'nova@SHOP-1.be', 'shared', '/w', 'b', 'h', 'running');
             INSERT INTO agent_session (id, project_id, agent_id, seq, handle, worktree_mode,
                                        worktree_path, branch, token_hash, status, closed_at)
               VALUES ('S2', '{p}', 'A2', 2, 'orion@SHOP-1.fe', 'shared', '/w', 'b', 'h2', 'closed', 3);
             INSERT INTO task (id, project_id, key, title, lifecycle_state, priority, branch_name, queued_at, completed_at)
               VALUES ('T2', '{p}', 'SHOP-2', 'Queued', 'ready', 1, 'b2', 9, NULL),
                      ('T3', '{p}', 'SHOP-3', 'Done lately', 'done', 2, 'b3', 1, {recent}),
                      ('T4', '{p}', 'SHOP-4', 'Done long ago', 'done', 2, 'b4', 1, 1),
                      ('T5', '{p}', 'SHOP-5', 'Cancelled', 'archived', 2, 'b5', 1, NULL);",
            recent = now - day,
        ))
        .unwrap();
        let s = summary_at(&c, now).unwrap();

        let keys: Vec<_> = s.tasks.iter().map(|t| t.key.as_str()).collect();
        assert_eq!(
            keys,
            ["SHOP-2", "SHOP-3", "SHOP-1"],
            "priority, then queue order"
        );
        let run = &s.tasks[2];
        assert_eq!(run.lifecycle, "in_progress");
        assert_eq!(run.workspaces, ["be", "fe"]);
        assert_eq!(
            run.agents,
            ["Nova", "Orion"],
            "lead first, unassigned left out"
        );
        assert_eq!((run.items_done, run.items_total), (1, 3));
        assert_eq!(run.pending, 1);

        assert_eq!(s.approvals.len(), 1);
        assert_eq!(s.approvals[0].approval_type, "plan");
        assert_eq!(s.approvals[0].task_key.as_deref(), Some("SHOP-1"));
        assert_eq!(s.approvals[0].from.as_deref(), Some("Nova"));

        assert_eq!(s.sessions.len(), 1);
        assert_eq!(s.sessions[0].handle, "nova@SHOP-1.be");
        assert_eq!(s.sessions[0].task_title.as_deref(), Some("Export CSV"));

        assert_eq!(s.slots.len(), 1);
        assert_eq!((s.slots[0].used, s.slots[0].max), (1, 2));

        // The counts read the same tables.
        let n = counts(&c).unwrap();
        assert_eq!(n.live_sessions, 1);
        assert_eq!(n.pending_approvals, 1);
        // An archived project's approvals neither count nor show until it comes back.
        let listed = || crate::approvals::list(&c, false).unwrap().len();
        assert_eq!(listed(), 1);
        c.execute("UPDATE project SET archived_at = 1", []).unwrap();
        assert_eq!((counts(&c).unwrap().pending_approvals, listed()), (0, 0));
        assert_eq!(crate::approvals::list(&c, true).unwrap().len(), 2);
        c.execute("UPDATE project SET archived_at = NULL", [])
            .unwrap();
        assert_eq!(n.seq, s.seq);
    }

    #[test]
    fn activity_names_the_actor_and_the_task() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let t = f.task.to_string();
        let adapter: String = c
            .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
               VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAA', 'Nova', 'nova', 'developer', 1, '{adapter}', 'shared');"
        ))
        .unwrap();
        for seq in 1..=20_i64 {
            let (actor, id) = if seq % 2 == 0 {
                ("agent", "'01ARZ3NDEKTSV4RRFFQ69G5FAA'")
            } else {
                ("user", "NULL")
            };
            c.execute_batch(&format!(
                "INSERT INTO activity_log (id, seq, entity_type, entity_id, actor_type, actor_id, action)
                   VALUES ('L{seq}', {seq}, 'task', '{t}', '{actor}', {id}, 'task.status_changed');"
            ))
            .unwrap();
        }
        let s = summary_at(&c, 0).unwrap();
        assert_eq!(s.activity.len(), SUMMARY_ACTIVITY);
        assert_eq!(s.activity[0].seq, 20);
        assert_eq!(s.activity[0].actor.as_deref(), Some("Nova"));
        assert_eq!(s.activity[1].actor, None);
        assert_eq!(s.activity[0].task_key.as_deref(), Some("SHOP-1"));
        assert_eq!(s.seq, 20);
    }
}
