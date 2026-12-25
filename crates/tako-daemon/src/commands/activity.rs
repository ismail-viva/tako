//! The Activity screen's read (step 7.9): `activity_log` newest first, with the task each entry
//! is about, the names and the details the screen shows, filtered by project, task, agent and
//! kind, and what agents did lately with their tools.

use anyhow::Result;
use rusqlite::{Connection, params};
use tako_proto::setup::{FEED_MAX, Feed, FeedEntry, FeedParams};

use super::activity_detail::{Lookup, tools};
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

/// The actions that are the workflow at work. They are logged on the task, which they move.
const WORKFLOW: &str = "(l.action LIKE 'stage.%' OR l.action LIKE 'run.%'
    OR l.action LIKE 'track.%' OR l.action LIKE 'delivery.%')";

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
               WHERE l.action NOT IN ('stage.files_changed', 'task.git_changed') AND (?1 IS NULL OR l.project_id = ?1)
                 AND (?3 IS NULL OR (l.actor_type = 'agent' AND l.actor_id = ?3))
                 AND CASE ifnull(?4, '')
                       WHEN '' THEN 1
                       WHEN 'workflow' THEN {WORKFLOW}
                       WHEN 'task' THEN l.entity_type = 'task' AND NOT {WORKFLOW}
                       ELSE l.entity_type = ?4
                     END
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
                ..FeedEntry::default()
            })
        },
    )?;
    let mut entries = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let more = entries.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    entries.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    let mut lookup = Lookup::new(c);
    for e in &mut entries {
        lookup.fill(e)?;
    }
    let wanted = p.tools && p.kind.as_deref().is_none_or(|k| k == "tool");
    let since = if more {
        entries.last().map_or(0, |e| e.created_at)
    } else {
        0
    };
    Ok(Feed {
        seq: seq(c)?,
        now: now().into(),
        tools: if wanted {
            tools(c, p, since)?
        } else {
            Vec::new()
        },
        entries,
        more,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use tako_proto::feed::{FeedDetail, TEXT_MAX, TOOLS_SPAN_MS};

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
        let adapter: String = c
            .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
               VALUES ('A1', 'Nova', 'nova', 'developer', 1, '{adapter}', 'shared'),
                      ('A2', 'Orion', 'orion', 'developer', 1, '{adapter}', 'shared');
             INSERT INTO project (id, name, key_prefix) VALUES ('P2', 'Other', 'OTH');
             INSERT INTO task (id, project_id, key, title, lifecycle_state, priority, branch_name)
               VALUES ('T2', '{p}', 'SHOP-2', 'Two', 'ready', 1, 'b2');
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

    fn agents(c: &Connection, project: &str, task: &str) {
        let adapter: String = c
            .query_row("SELECT id FROM cli_adapter LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, default_worktree_mode)
               VALUES ('A1', 'Nova', 'nova', 'developer', 1, '{adapter}', 'shared'),
                      ('A2', 'Orion', 'orion', 'reviewer', 1, '{adapter}', 'shared');
             INSERT INTO agent_session (id, project_id, agent_id, task_id, seq, handle, worktree_mode,
                                        worktree_path, branch, token_hash, status, last_output_at)
               VALUES ('S1', '{project}', 'A1', '{task}', 1, 'nova@SHOP-1.be', 'shared', '/w', 'b', 'h1', 'running', 20),
                      ('S2', '{project}', 'A2', '{task}', 2, 'orion@SHOP-1.be', 'shared', '/w', 'b', 'h2', 'idle', 10);"
        ))
        .unwrap();
    }

    fn log(c: &Connection, seq: i64, kind: &str, entity: &str, action: &str, data: Option<&str>) {
        c.execute(
            "INSERT INTO activity_log (id, seq, entity_type, entity_id, actor_type, action, data_json, created_at)
               VALUES ('L' || ?1, ?1, ?2, ?3, 'daemon', ?4, ?5, ?1 * 100)",
            params![seq, kind, entity, action, data],
        )
        .unwrap();
    }

    /// A message says who wrote it, what and where each copy got to; a check its output; an
    /// approval its options; and every entry its agent and its task's title.
    #[test]
    fn entries_say_what_they_are_about() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let (p, t) = (f.project.to_string(), f.task.to_string());
        agents(&c, &p, &t);
        let long = "é".repeat(TEXT_MAX + 5);
        c.execute_batch(&format!(
            "INSERT INTO message (id, project_id, task_id, from_session_id, to_kind, to_ref, body, created_at)
               VALUES ('M1', '{p}', '{t}', 'S2', 'agent', 'nova', 'Fix the retry', 100);
             INSERT INTO delivery (id, message_id, recipient_session_id, state, delivered_at, read_at)
               VALUES ('D1', 'M1', 'S1', 'read', 110, 120), ('D2', 'M1', NULL, 'queued', NULL, NULL);
             INSERT INTO check_run (id, task_id, kind, status, iteration, summary, details, session_id)
               VALUES ('C1', '{t}', 'test', 'failed', 1, '1 of 14 failed', '{long}', 'S1');
             INSERT INTO approval (id, project_id, task_id, type, title, options_json, session_id)
               VALUES ('Q1', '{p}', '{t}', 'clarification', 'UTC?', '[\"Yes\",\"No\"]', 'S1');"
        ))
        .unwrap();
        log(&c, 1, "message", "M1", "message.sent", None);
        log(&c, 2, "check_run", "C1", "check_run.failed", None);
        log(&c, 3, "approval", "Q1", "approval.created", None);
        log(&c, 4, "session", "S2", "session.created", None);
        let got = feed(&c, &FeedParams::default()).unwrap();
        let by = |s: i64| got.entries.iter().find(|e| e.seq == s).unwrap();
        for s in 1..=4 {
            assert!(by(s).title.is_some(), "entry {s} names its task");
        }
        let Some(FeedDetail::Message(m)) = &by(1).detail else {
            panic!("{:?}", by(1).detail)
        };
        assert_eq!(m.from.as_deref(), Some("Orion"));
        assert_eq!(
            (m.kind.as_str(), m.body.as_str()),
            ("message", "Fix the retry")
        );
        let copies: Vec<_> = m
            .copies
            .iter()
            .map(|x| (x.handle.as_deref(), x.state.as_str(), x.read_at))
            .collect();
        assert_eq!(
            copies,
            [
                (Some("nova@SHOP-1.be"), "read", Some(120)),
                (None, "queued", None)
            ]
        );
        let Some(FeedDetail::Check(k)) = &by(2).detail else {
            panic!("{:?}", by(2).detail)
        };
        assert_eq!(k.summary, "1 of 14 failed");
        let kept = k.details.as_deref().unwrap();
        assert_eq!(kept.chars().count(), TEXT_MAX + 1, "cut, with an ellipsis");
        assert!(kept.ends_with('…'));
        assert_eq!(by(2).agent.as_deref(), Some("Nova"));
        let Some(FeedDetail::Approval(a)) = &by(3).detail else {
            panic!("{:?}", by(3).detail)
        };
        assert_eq!(a.options, ["Yes", "No"]);
        assert_eq!(a.status, "pending");
        assert_eq!(by(4).agent.as_deref(), Some("Orion"));
        assert!(got.tools.is_empty(), "only when asked for");
    }

    /// A stage entry shows its workflow as it stood then, whoever logged it; Tasks leaves the
    /// workflow's entries to Workflow.
    #[test]
    fn a_stage_shows_its_place_in_the_workflow() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let (p, t) = (f.project.to_string(), f.task.to_string());
        agents(&c, &p, &t);
        let doc = tako_core::workflow::templates::by_code("generic")
            .unwrap()
            .doc();
        let json = doc.to_json().unwrap();
        c.execute_batch(&format!(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, default_branch)
               VALUES ('W9', '{p}', 'Backend', 'b9', '#112233', '', '/w9', 'main');
             INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode)
               VALUES ('TW', '{t}', 'W9', 'b', 'c0', 'shared');"
        ))
        .unwrap();
        let version: String = c
            .query_row("SELECT id FROM workflow_version LIMIT 1", [], |r| r.get(0))
            .unwrap();
        c.execute(
            "INSERT INTO workflow_version (id, definition_id, version, graph_json, status, published_at)
               SELECT 'V9', definition_id, 999, ?2, 'retired', 1 FROM workflow_version WHERE id = ?1",
            params![version, json],
        )
        .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO execution_run (id, task_id, run_no) VALUES ('R1', '{t}', 1);
             INSERT INTO workspace_execution (id, run_id, task_workspace_id, workflow_version_id, resolved_from)
               VALUES ('X1', 'R1', 'TW', 'V9', 'task');
             INSERT INTO stage_execution (id, workspace_execution_id, stage_key, attempt, agent_id, status, started_at, finished_at, error)
               VALUES ('E1', 'X1', 'analyze', 1, 'A1', 'passed', 90, 190, NULL),
                      ('E2', 'X1', 'build', 1, 'A2', 'timed_out', 200, 390, 'too slow');"
        ))
        .unwrap();
        log(
            &c,
            1,
            "task",
            &t,
            "stage.started",
            Some(r#"{"stage":"analyze","attempt":1,"track":"X1"}"#),
        );
        log(
            &c,
            2,
            "task",
            &t,
            "stage.started",
            Some(r#"{"stage":"build","attempt":1,"track":"X1"}"#),
        );
        log(
            &c,
            4,
            "task",
            &t,
            "stage.timed_out",
            Some(r#"{"stage":"build","attempt":1,"track":"running"}"#),
        );
        log(&c, 5, "task", &t, "task.priority_changed", None);
        log(
            &c,
            6,
            "task",
            &t,
            "stage.skipped",
            Some(r#"{"stage":"gone"}"#),
        );
        let got = feed(&c, &FeedParams::default()).unwrap();
        let stage = |s: i64| match &got.entries.iter().find(|e| e.seq == s).unwrap().detail {
            Some(FeedDetail::Stage(x)) => x.clone(),
            other => panic!("{other:?}"),
        };
        let statuses =
            |s: i64| -> Vec<String> { stage(s).steps.iter().map(|x| x.status.clone()).collect() };
        assert_eq!(
            statuses(1),
            ["running", "not_started", "not_started", "not_started"]
        );
        assert_eq!(
            statuses(2),
            ["passed", "running", "not_started", "not_started"]
        );
        assert_eq!(
            statuses(4),
            ["passed", "timed_out", "not_started", "not_started"]
        );
        assert_eq!(stage(4).name, "Build");
        assert_eq!(stage(4).error.as_deref(), Some("too slow"));
        assert!(!stage(4).workspace.is_empty());
        assert_eq!(got.entries[2].agent.as_deref(), Some("Orion"));
        assert_eq!(got.entries[0].detail, None, "a stage with no attempt");
        let of = |k: &str| {
            seqs(
                &c,
                &FeedParams {
                    kind: Some(k.into()),
                    ..FeedParams::default()
                },
            )
        };
        assert_eq!(of("task"), [5]);
        assert_eq!(of("workflow"), [6, 4, 2, 1]);
        assert_eq!(of("tool"), Vec::<i64>::new());
    }

    /// Tool calls come in rows of ten minutes per session, each with its answer; only the
    /// newest call of a running session is still running.
    #[test]
    fn tool_calls_come_by_session_and_time() {
        let f = fx();
        let c = f.db.lock().unwrap();
        let (p, t) = (f.project.to_string(), f.task.to_string());
        agents(&c, &p, &t);
        let entry = |s: &str, seq: i64, ts: i64, kind: &str, summary: &str| {
            c.execute(
                "INSERT INTO transcript_entry (id, session_id, seq, ts, kind, summary, tool_name)
                   VALUES (?1 || ?2, ?1, ?2, ?3, ?4, ?5, iif(?4 = 'tool_call', 'Bash', NULL))",
                params![s, seq, ts, kind, summary],
            )
            .unwrap();
        };
        let span = TOOLS_SPAN_MS;
        entry("S1", 1, span + 1, "tool_call", "Bash: ls");
        entry("S1", 2, span + 2, "tool_call", "Bash: cat a");
        entry("S1", 3, span + 501, "tool_result", "a b c");
        entry("S1", 4, span + 700, "tool_result", "Error: no such file");
        entry("S1", 5, 3 * span + 5, "tool_call", "Bash: cargo test");
        entry("S2", 1, 2 * span, "tool_call", "Bash: git diff");
        let all = FeedParams {
            tools: true,
            ..FeedParams::default()
        };
        let got = feed(&c, &all).unwrap().tools;
        let rows: Vec<_> = got
            .iter()
            .map(|r| (r.agent.as_str(), r.slot, r.running, r.calls.len()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Nova", 3, true, 1),
                ("Orion", 2, false, 1),
                ("Nova", 1, false, 2)
            ],
            "Orion's session is idle, so nothing of it runs"
        );
        let calls: Vec<_> = got[2].calls.iter().map(|x| (x.ok, x.took_ms)).collect();
        assert_eq!(calls, [(Some(true), Some(500)), (Some(false), Some(698))]);
        assert_eq!(got[0].task_key.as_deref(), Some("SHOP-1"));

        let one = FeedParams {
            agent_id: Some("A2".into()),
            ..all.clone()
        };
        assert_eq!(feed(&c, &one).unwrap().tools.len(), 1);
        let kind = |k: &str| FeedParams {
            kind: Some(k.into()),
            ..all.clone()
        };
        assert_eq!(feed(&c, &kind("tool")).unwrap().tools.len(), 3);
        assert!(feed(&c, &kind("task")).unwrap().tools.is_empty());
        // No further back than the entries read.
        for seq in 1..=2 {
            log(&c, seq, "task", &t, "task.noted", None);
        }
        c.execute("UPDATE activity_log SET created_at = ?1", [2 * span])
            .unwrap();
        let page = FeedParams {
            limit: Some(1),
            ..all
        };
        let short = feed(&c, &page).unwrap();
        assert!(short.more);
        assert_eq!(short.tools.len(), 2);
    }
}
