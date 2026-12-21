//! The Tasks screen (step 7.3): its read, and the two changes it makes. The queue is a
//! project's Ready tasks, in order of priority (0 first), then queue time (`queued_at`, else
//! when it was made), as the scheduler opens their runs (orchestrator/scheduler.rs). Moving a
//! task in it changes only `priority` and `queued_at`, so the scheduler picks the new order
//! with no other change.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::ProjectId;
use tako_core::status::EntityType;
use tako_proto::setup::{Board, TaskPriorityParams, TaskQueueMoveParams};

use super::dashboard::{board_tasks, seq};
use crate::command::Change;
use crate::lifecycle::now;

/// The highest priority number (the lowest priority).
const LOWEST: u32 = 4;

/// The Tasks screen's tasks.
pub(crate) fn board(c: &Connection) -> Result<Board> {
    Ok(Board {
        seq: seq(c)?,
        now: now().into(),
        tasks: board_tasks(c)?,
    })
}

/// A task as these commands need it.
#[derive(Debug, Clone)]
struct Row {
    id: String,
    key: String,
    project_id: String,
    lifecycle: String,
    priority: u32,
    queued_at: Option<i64>,
}

fn find(c: &Connection, id: &str) -> Result<Row> {
    c.query_row(
        "SELECT id, key, project_id, lifecycle_state, priority, queued_at FROM task
         WHERE id = ?1 OR key = ?1",
        [id],
        |r| {
            Ok(Row {
                id: r.get(0)?,
                key: r.get(1)?,
                project_id: r.get(2)?,
                lifecycle: r.get(3)?,
                priority: r.get(4)?,
                queued_at: r.get(5)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| anyhow!("no task {id}"))
}

fn project(row: &Row) -> Option<ProjectId> {
    row.project_id.parse().ok()
}

fn answer(row: &Row) -> Value {
    json!({
        "id": row.id,
        "key": row.key,
        "priority": row.priority,
        "queued_at": row.queued_at,
    })
}

/// Sets a task's priority.
pub(crate) fn set_priority(c: &Connection, p: &TaskPriorityParams) -> Result<(Value, Vec<Change>)> {
    if p.priority > LOWEST {
        bail!("priority runs from 0 (urgent) to {LOWEST}");
    }
    let mut row = find(c, &p.id)?;
    if matches!(row.lifecycle.as_str(), "done" | "archived") {
        bail!("{} is {}, so its priority stays", row.key, row.lifecycle);
    }
    if row.priority == p.priority {
        return Ok((answer(&row), vec![]));
    }
    let from = row.priority;
    c.execute(
        "UPDATE task SET priority = ?2 WHERE id = ?1",
        params![row.id, p.priority],
    )?;
    row.priority = p.priority;
    let change = Change {
        project_id: project(&row),
        entity_type: EntityType::Task,
        entity_id: row.id.clone(),
        action: "task.priority_changed",
        data: Some(json!({"key": row.key, "from": from, "to": p.priority})),
    };
    Ok((answer(&row), vec![change]))
}

/// A queued task: id, priority, queue time.
type Slot = (String, u32, i64);

/// The project's queue, in the scheduler's order.
pub(crate) fn queue(c: &Connection, project_id: &str) -> Result<Vec<Slot>> {
    let mut stmt = c.prepare(
        "SELECT id, priority, ifnull(queued_at, created_at) FROM task
         WHERE project_id = ?1 AND lifecycle_state = 'ready'
         ORDER BY priority, ifnull(queued_at, created_at), rowid",
    )?;
    let rows = stmt.query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The queue with `moved` taken out and put back at `at`, taking a neighbour's priority, and
/// queue times raised where needed so that (priority, queued_at) strictly increases down the
/// list. Pure, so the order rules are tested on their own. Returns the new list.
pub(crate) fn reorder(mut list: Vec<Slot>, moved: &str, before: Option<&str>) -> Result<Vec<Slot>> {
    let from = list
        .iter()
        .position(|s| s.0 == moved)
        .ok_or_else(|| anyhow!("the task isn't in the queue"))?;
    let mut slot = list.remove(from);
    let at = match before {
        Some(b) => list
            .iter()
            .position(|s| s.0 == b)
            .ok_or_else(|| anyhow!("{b} isn't in the same queue"))?,
        None => list.len(),
    };
    // It takes the priority of the task it now sits before, or the one above when last.
    if let Some(n) = list
        .get(at)
        .or_else(|| at.checked_sub(1).and_then(|i| list.get(i)))
    {
        slot.1 = n.1;
    }
    let above = at
        .checked_sub(1)
        .and_then(|i| list.get(i))
        .filter(|s| s.1 == slot.1);
    let below = list.get(at).filter(|s| s.1 == slot.1);
    slot.2 = match (above, below) {
        (Some(a), _) => a.2.saturating_add(1),
        (None, Some(b)) => b.2.saturating_sub(1),
        (None, None) => slot.2,
    };
    list.insert(at, slot);
    for i in 1..list.len() {
        let (prev_p, prev_q) = (list[i - 1].1, list[i - 1].2);
        let cur = &mut list[i];
        if cur.1 == prev_p && cur.2 <= prev_q {
            cur.2 = prev_q.saturating_add(1);
        }
    }
    Ok(list)
}

/// Moves a queued task before another queued task of its project, or last.
pub(crate) fn queue_move(c: &Connection, p: &TaskQueueMoveParams) -> Result<(Value, Vec<Change>)> {
    let row = find(c, &p.id)?;
    if row.lifecycle != "ready" {
        bail!(
            "{} isn't in the queue ({})",
            row.key,
            row.lifecycle.replace('_', " ")
        );
    }
    let before = match &p.before {
        Some(b) => {
            let b = find(c, b)?;
            if b.id == row.id {
                return Ok((answer(&row), vec![]));
            }
            if b.project_id != row.project_id || b.lifecycle != "ready" {
                bail!("{} isn't in {}'s queue", b.key, row.key);
            }
            Some(b.id)
        }
        None => None,
    };
    let old = queue(c, &row.project_id)?;
    let new = reorder(old.clone(), &row.id, before.as_deref())?;
    let position = |l: &[Slot]| l.iter().position(|s| s.0 == row.id).unwrap_or(0);
    let (from, to) = (position(&old), position(&new));
    let mut stmt = c.prepare("UPDATE task SET priority = ?2, queued_at = ?3 WHERE id = ?1")?;
    for s in &new {
        let was = old.iter().find(|o| o.0 == s.0);
        if was.is_none_or(|o| o.1 != s.1 || o.2 != s.2) {
            stmt.execute(params![s.0, s.1, s.2])?;
        }
    }
    let after = find(c, &row.id)?;
    let changes = if from == to && after.priority == row.priority {
        vec![]
    } else {
        vec![Change {
            project_id: project(&row),
            entity_type: EntityType::Task,
            entity_id: row.id.clone(),
            action: "task.queue_moved",
            data: Some(json!({
                "key": row.key,
                "from": {"position": from + 1, "priority": row.priority},
                "to": {"position": to + 1, "priority": after.priority},
            })),
        }]
    };
    Ok((answer(&after), changes))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn s(id: &str, p: u32, q: i64) -> Slot {
        (id.to_owned(), p, q)
    }

    fn ids(l: &[Slot]) -> Vec<&str> {
        l.iter().map(|s| s.0.as_str()).collect()
    }

    /// The order always holds: (priority, queued_at) strictly increases.
    fn ordered(l: &[Slot]) -> bool {
        l.windows(2).all(|w| (w[0].1, w[0].2) < (w[1].1, w[1].2))
    }

    #[test]
    fn a_move_takes_the_neighbours_priority_and_keeps_the_order() {
        let q = vec![s("a", 1, 10), s("b", 2, 10), s("c", 2, 11), s("d", 3, 5)];
        // c before b: same priority, queue times shift.
        let n = reorder(q.clone(), "c", Some("b")).unwrap();
        assert_eq!(ids(&n), ["a", "c", "b", "d"]);
        assert!(ordered(&n));
        // d before a: it becomes urgent like a.
        let n = reorder(q.clone(), "d", Some("a")).unwrap();
        assert_eq!(ids(&n), ["d", "a", "b", "c"]);
        assert_eq!(n[0].1, 1);
        assert!(ordered(&n));
        // a last: it takes d's priority.
        let n = reorder(q.clone(), "a", None).unwrap();
        assert_eq!(ids(&n), ["b", "c", "d", "a"]);
        assert_eq!(n[3].1, 3);
        assert!(ordered(&n));
        // Between two tasks one ms apart, the later ones move down.
        let q = vec![s("a", 2, 10), s("b", 2, 11), s("c", 2, 12)];
        let n = reorder(q, "c", Some("b")).unwrap();
        assert_eq!(ids(&n), ["a", "c", "b"]);
        assert!(ordered(&n));
        assert_eq!(n[0], s("a", 2, 10), "rows above the move don't change");
    }

    /// Three queued tasks and the fixture's backlog task; moves change what the queue reactor
    /// picks first.
    #[test]
    fn moves_and_priority_change_the_real_queue() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let p = f.project.to_string();
        let mode: String = c
            .query_row("SELECT id FROM work_mode LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO task (id, project_id, key, title, status, priority, work_mode_id, branch_name, created_at)
               VALUES ('01HZZZZZZZZZZZZZZZZZZZZZ02', '{p}', 'SHOP-2', 'a', 'backlog', 2, '{mode}', 'b2', 100),
                      ('01HZZZZZZZZZZZZZZZZZZZZZ03', '{p}', 'SHOP-3', 'b', 'backlog', 2, '{mode}', 'b3', 101),
                      ('01HZZZZZZZZZZZZZZZZZZZZZ04', '{p}', 'SHOP-4', 'c', 'backlog', 3, '{mode}', 'b4', 50);
             UPDATE task SET engine = 'workflow', lifecycle_state = 'ready' WHERE key <> 'SHOP-1';"
        ))
        .unwrap();
        let first = |c: &Connection| queue(c, &p).unwrap()[0].0.clone();
        let keys = |c: &Connection| -> Vec<String> {
            board(c)
                .unwrap()
                .tasks
                .into_iter()
                .filter(|t| t.lifecycle == "ready")
                .map(|t| t.key)
                .collect()
        };
        assert_eq!(first(&c), "01HZZZZZZZZZZZZZZZZZZZZZ02");
        // SHOP-4 dragged to the top of the queue: it takes SHOP-2's priority and goes first.
        let (v, ch) = queue_move(
            &c,
            &TaskQueueMoveParams {
                id: "SHOP-4".into(),
                before: Some("SHOP-2".into()),
            },
        )
        .unwrap();
        assert_eq!(v["priority"], 2);
        assert_eq!(ch.len(), 1);
        assert_eq!(ch[0].action, "task.queue_moved");
        assert_eq!(first(&c), "01HZZZZZZZZZZZZZZZZZZZZZ04");
        assert_eq!(keys(&c), ["SHOP-4", "SHOP-2", "SHOP-3"]);
        // SHOP-4 last again.
        queue_move(
            &c,
            &TaskQueueMoveParams {
                id: "01HZZZZZZZZZZZZZZZZZZZZZ04".into(),
                before: None,
            },
        )
        .unwrap();
        assert_eq!(keys(&c), ["SHOP-2", "SHOP-3", "SHOP-4"]);
        // A priority change reorders too.
        let (_, ch) = set_priority(
            &c,
            &TaskPriorityParams {
                id: "SHOP-3".into(),
                priority: 0,
            },
        )
        .unwrap();
        assert_eq!(ch[0].action, "task.priority_changed");
        assert_eq!(first(&c), "01HZZZZZZZZZZZZZZZZZZZZZ03");
        // The same priority again changes nothing.
        let (_, ch) = set_priority(
            &c,
            &TaskPriorityParams {
                id: "SHOP-3".into(),
                priority: 0,
            },
        )
        .unwrap();
        assert!(ch.is_empty());
        // Refusals: out of range, a task not in the queue, a target in no queue.
        assert!(
            set_priority(
                &c,
                &TaskPriorityParams {
                    id: "SHOP-3".into(),
                    priority: 5
                }
            )
            .is_err()
        );
        assert!(
            queue_move(
                &c,
                &TaskQueueMoveParams {
                    id: "SHOP-1".into(),
                    before: None
                }
            )
            .is_err()
        );
        assert!(
            queue_move(
                &c,
                &TaskQueueMoveParams {
                    id: "SHOP-2".into(),
                    before: Some("SHOP-1".into())
                }
            )
            .is_err()
        );
        assert!(
            set_priority(
                &c,
                &TaskPriorityParams {
                    id: "NOPE-9".into(),
                    priority: 1
                }
            )
            .is_err()
        );
    }

    #[test]
    fn unknown_tasks_are_refused() {
        let q = vec![s("a", 1, 10)];
        assert!(reorder(q.clone(), "x", None).is_err());
        assert!(reorder(q, "a", Some("x")).is_err());
    }

    #[test]
    fn the_board_carries_type_lifecycle_tracks_and_flags() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let p = f.project.to_string();
        let t = f.task.to_string();
        let version: String = c
            .query_row("SELECT id FROM workflow_version LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let mode: String = c
            .query_row("SELECT id FROM work_mode LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, default_branch)
               VALUES ('W1', '{p}', 'Backend', 'BE', '#336699', 'APIs', '/tmp/be', 'main'),
                      ('W2', '{p}', 'Frontend', 'FE', '#993366', 'UI', '/tmp/fe', 'main');
             INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode)
               VALUES ('TW1', '{t}', 'W1', 'b', 'c', 'shared'), ('TW2', '{t}', 'W2', 'b', 'c', 'shared');
             INSERT INTO task (id, project_id, key, title, status, priority, work_mode_id, branch_name)
               VALUES ('01HZZZZZZZZZZZZZZZZZZZZZ09', '{p}', 'SHOP-2', 'other', 'backlog', 2, '{mode}', 'b9');
             UPDATE task SET status = 'todo' WHERE key = 'SHOP-2';
             INSERT INTO task_dependency (id, task_id, depends_on_task_id)
               VALUES ('D1', '{t}', '01HZZZZZZZZZZZZZZZZZZZZZ09');
             UPDATE task SET engine = 'workflow', lifecycle_state = 'in_progress', progress = 40,
               labels_json = '[\"auth\"]',
               task_type_id = (SELECT id FROM task_type WHERE code = 'feature' AND project_id IS NULL)
               WHERE id = '{t}';
             INSERT INTO intake_decision (id, task_id, field, value_json, decided_by)
               VALUES ('I1', '{t}', 'type', '\"feature\"', 'agent');
             INSERT INTO execution_run (id, task_id, run_no, status) VALUES ('R1', '{t}', 1, 'failed');
             INSERT INTO execution_run (id, task_id, run_no) VALUES ('R2', '{t}', 2);
             INSERT INTO workspace_execution (id, run_id, task_workspace_id, workflow_version_id, resolved_from, status, progress, current_stage_key)
               VALUES ('E0', 'R1', 'TW1', '{version}', 'global', 'failed', 10, 'build'),
                      ('E1', 'R2', 'TW1', '{version}', 'global', 'running', 60, 'test'),
                      ('E2', 'R2', 'TW2', '{version}', 'global', 'pending', 0, NULL);"
        ))
        .unwrap();
        let b = board(&c).unwrap();
        let task = b.tasks.iter().find(|x| x.id == t).unwrap();
        assert_eq!(task.lifecycle, "in_progress");
        assert_eq!(task.engine, "workflow");
        assert_eq!(task.progress, 40);
        assert_eq!(task.labels, ["auth"]);
        assert_eq!(task.task_type.as_ref().unwrap().code, "feature");
        assert!(task.ai);
        assert!(task.waiting);
        let tracks: Vec<_> = task
            .tracks
            .iter()
            .map(|x| {
                (
                    x.workspace.as_str(),
                    x.stage.as_str(),
                    x.progress,
                    x.status.as_str(),
                )
            })
            .collect();
        assert_eq!(
            tracks,
            [("BE", "test", 60, "running"), ("FE", "", 0, "pending")]
        );
        let other = b.tasks.iter().find(|x| x.key == "SHOP-2").unwrap();
        assert_eq!(other.lifecycle, "ready");
        assert!(other.tracks.is_empty() && !other.ai && !other.waiting);
        // An archived task leaves the board a week later.
        c.execute_batch(
            "UPDATE task SET status = 'archived' WHERE key = 'SHOP-2';
             UPDATE task SET updated_at = 1 WHERE key = 'SHOP-2';",
        )
        .unwrap();
        let b = board(&c).unwrap();
        assert!(b.tasks.iter().all(|x| x.key != "SHOP-2"));
    }
}
