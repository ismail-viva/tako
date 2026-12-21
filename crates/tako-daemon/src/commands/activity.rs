//! The Activity screen's read (step 7.9): `activity_log` newest first, with the task each entry
//! is about and the names the screen shows, filtered by project, task, agent and kind.

use anyhow::Result;
use rusqlite::{Connection, params};
use tako_proto::setup::{FEED_MAX, Feed, FeedEntry, FeedParams};

use super::dashboard::seq;
use crate::lifecycle::now;

/// The task an entry is about, by its entity.
const TASK_OF: &str = "CASE l.entity_type
    WHEN 'task' THEN l.entity_id
    WHEN 'session' THEN (SELECT task_id FROM agent_session WHERE id = l.entity_id)
    WHEN 'approval' THEN (SELECT task_id FROM approval WHERE id = l.entity_id)
    WHEN 'work_item' THEN (SELECT task_id FROM work_item WHERE id = l.entity_id)
    WHEN 'check_run' THEN (SELECT task_id FROM check_run WHERE id = l.entity_id)
    WHEN 'message' THEN (SELECT task_id FROM message WHERE id = l.entity_id)
  END";

/// The feed: matching entries newest first, at most `limit` (one more is read to tell
/// whether older ones are left).
pub(crate) fn feed(c: &Connection, p: &FeedParams) -> Result<Feed> {
    let limit = p.limit.unwrap_or(FEED_MAX).clamp(1, FEED_MAX);
    let sql = format!(
        "SELECT seq, project_id, actor_type, actor_id,
           CASE WHEN actor_type = 'agent' THEN (SELECT name FROM agent WHERE id = actor_id) END,
           action, entity_type, entity_id, task_id,
           (SELECT key FROM task WHERE id = task_id),
           CASE WHEN entity_type = 'session'
             THEN (SELECT handle FROM agent_session WHERE id = entity_id) END,
           data_json, created_at
         FROM (SELECT l.*, {TASK_OF} AS task_id FROM activity_log l
               WHERE (?1 IS NULL OR l.project_id = ?1)
                 AND (?3 IS NULL OR (l.actor_type = 'agent' AND l.actor_id = ?3))
                 AND (?4 IS NULL OR l.entity_type = ?4)
                 AND (?5 IS NULL OR l.seq < ?5))
         WHERE ?2 IS NULL OR task_id = ?2
         ORDER BY seq DESC
         LIMIT ?6"
    );
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(
        params![
            p.project_id,
            p.task_id,
            p.agent_id,
            p.kind,
            p.before,
            i64::from(limit) + 1
        ],
        |r| {
            Ok(FeedEntry {
                seq: r.get(0)?,
                project_id: r.get(1)?,
                actor_type: r.get(2)?,
                actor_id: r.get(3)?,
                actor: r.get(4)?,
                action: r.get(5)?,
                entity_type: r.get(6)?,
                entity_id: r.get(7)?,
                task_id: r.get(8)?,
                task_key: r.get(9)?,
                session: r.get(10)?,
                data_json: r.get(11)?,
                created_at: r.get(12)?,
            })
        },
    )?;
    let mut entries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let more = entries.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    entries.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(Feed {
        seq: seq(c)?,
        now: now().into(),
        entries,
        more,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::command::tests::fx;

    fn seqs(c: &Connection, p: &FeedParams) -> Vec<i64> {
        feed(c, p).unwrap().entries.iter().map(|e| e.seq).collect()
    }

    /// Two projects' entries: about a task, its session, approval, work item and check run,
    /// another task, an agent and a setting, made by Nova, Orion, you and takod.
    #[test]
    fn filters_by_project_task_agent_and_kind_and_pages() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let (p, t) = (f.project.to_string(), f.task.to_string());
        let mode: String = c
            .query_row("SELECT id FROM work_mode LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let adapter: String = c
            .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
               VALUES ('A1', 'Nova', 'nova', 'developer', 1, '{adapter}', 'shared'),
                      ('A2', 'Orion', 'orion', 'developer', 1, '{adapter}', 'shared');
             INSERT INTO project (id, name, key_prefix) VALUES ('P2', 'Other', 'OTH');
             INSERT INTO task (id, project_id, key, title, status, priority, work_mode_id, branch_name)
               VALUES ('T2', '{p}', 'SHOP-2', 'Two', 'todo', 1, '{mode}', 'b2');
             INSERT INTO agent_session (id, project_id, agent_id, task_id, seq, handle, worktree_mode,
                                        worktree_path, branch, token_hash, status)
               VALUES ('S1', '{p}', 'A1', '{t}', 1, 'nova@SHOP-1.be', 'shared', '/w', 'b', 'h', 'running');
             INSERT INTO approval (id, project_id, task_id, type, title)
               VALUES ('AP', '{p}', '{t}', 'plan', 'Plan');
             INSERT INTO work_item (id, task_id, kind, title, status)
               VALUES ('I1', '{t}', 'implement', 'a', 'todo');
             INSERT INTO check_run (id, task_id, kind, status, iteration, summary)
               VALUES ('C1', '{t}', 'test', 'passed', 1, 'ok');"
        ))
        .unwrap();
        let rows = [
            ("{p}", "task", "{t}", "user", "NULL"),
            ("{p}", "session", "S1", "daemon", "NULL"),
            ("{p}", "approval", "AP", "agent", "'A1'"),
            ("{p}", "work_item", "I1", "agent", "'A1'"),
            ("{p}", "check_run", "C1", "agent", "'A2'"),
            ("{p}", "task", "T2", "agent", "'A2'"),
            ("P2", "project", "P2", "user", "NULL"),
            ("", "agent", "A1", "user", "NULL"),
        ];
        for (i, (project, kind, entity, actor, actor_id)) in rows.iter().enumerate() {
            let project = if project.is_empty() {
                "NULL".to_owned()
            } else {
                format!("'{}'", project.replace("{p}", &p))
            };
            let entity = entity.replace("{t}", &t);
            let seq = i + 1;
            c.execute(
                &format!(
                    "INSERT INTO activity_log (id, seq, project_id, entity_type, entity_id, actor_type, actor_id, action, created_at)
                       VALUES ('L{seq}', {seq}, {project}, ?1, ?2, ?3, {actor_id}, ?4, {seq})"
                ),
                params![kind, entity, actor, format!("{kind}.changed")],
            )
            .unwrap();
        }
        let all = FeedParams::default();
        assert_eq!(seqs(&c, &all), [8, 7, 6, 5, 4, 3, 2, 1], "newest first");
        let whole = feed(&c, &all).unwrap();
        assert!(!whole.more);
        assert_eq!(whole.seq, 8);
        // Names: the task of each entity, the agent, the session's handle.
        let by = |s: i64| whole.entries.iter().find(|e| e.seq == s).unwrap().clone();
        for s in 1..=5 {
            assert_eq!(by(s).task_key.as_deref(), Some("SHOP-1"), "entry {s}");
            assert_eq!(by(s).task_id.as_deref(), Some(t.as_str()));
        }
        assert_eq!(by(6).task_key.as_deref(), Some("SHOP-2"));
        assert_eq!(by(7).task_key, None);
        assert_eq!(by(2).session.as_deref(), Some("nova@SHOP-1.be"));
        assert_eq!(by(3).actor.as_deref(), Some("Nova"));
        assert_eq!(by(1).actor, None);

        let project = FeedParams {
            project_id: Some(p.clone()),
            ..FeedParams::default()
        };
        assert_eq!(seqs(&c, &project), [6, 5, 4, 3, 2, 1]);
        let task = FeedParams {
            task_id: Some(t.clone()),
            ..FeedParams::default()
        };
        assert_eq!(seqs(&c, &task), [5, 4, 3, 2, 1], "the task and its parts");
        let nova = FeedParams {
            agent_id: Some("A1".into()),
            ..FeedParams::default()
        };
        assert_eq!(
            seqs(&c, &nova),
            [4, 3],
            "what Nova did, not entries about Nova"
        );
        let kind = FeedParams {
            kind: Some("task".into()),
            ..FeedParams::default()
        };
        assert_eq!(seqs(&c, &kind), [6, 1]);
        let both = FeedParams {
            task_id: Some(t.clone()),
            agent_id: Some("A2".into()),
            ..FeedParams::default()
        };
        assert_eq!(seqs(&c, &both), [5], "every filter must match");

        // Pages: two at a time, then the rest.
        let page = FeedParams {
            limit: Some(2),
            ..FeedParams::default()
        };
        let first = feed(&c, &page).unwrap();
        assert!(first.more);
        let next = FeedParams {
            before: Some(first.entries[1].seq),
            limit: Some(10),
            ..FeedParams::default()
        };
        assert_eq!(seqs(&c, &next), [6, 5, 4, 3, 2, 1]);
        assert!(!feed(&c, &next).unwrap().more);
    }
}
