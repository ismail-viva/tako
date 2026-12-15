//! Step 5.3: execution health end to end, on the queue's set-up (planner nova, developers kai
//! and lee, workspace `be`, one work item). A crashing kai is started again, retried fresh, then
//! its work goes to lee; a stalled kai climbs the same ladder on a fake clock. Removing an agent
//! closes its session and frees its items; a finished dependency sends a queued note; a
//! completed session with nothing left closes its assignment.

use rusqlite::OptionalExtension as _;
use tako_core::ids::{SessionId, SettingId, WorkItemDependencyId};
use tako_core::status::TaskStatus;
use tako_git::worktree::Layout;
use tako_testkit::TempRepo;

use super::identity::{Served, served};
use super::*;
use crate::orchestrator::health;

/// Takes the launch instructions, then crashes; started again with nothing typed, it crashes
/// when its wait runs out.
const CRASHER: &str = r#"
[[step]]
action = "print"
text = "KAI READY"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
timeout_ms = 1500
[[step]]
action = "crash"
message = "boom"
"#;

/// Takes its launch instructions, then works on without a sign of progress.
const STALLER: &str = r#"
[[step]]
action = "print"
text = "KAI READY"
[[step]]
action = "idle"
[[step]]
action = "sleep"
ms = 600000
"#;

const MIN: i64 = 60_000;

impl Served {
    fn project_setting(&self, key: &str, value: &str) {
        command::lock(&self.live.db)
            .execute(
                "INSERT INTO setting (id, scope, scope_id, key, value_json)
                 VALUES (?1, 'project', ?2, ?3, ?4)",
                rusqlite::params![
                    SettingId::from_parts(now(), random_u128()).to_string(),
                    self.live.f.project.to_string(),
                    key,
                    value
                ],
            )
            .unwrap();
    }

    fn query<T: rusqlite::types::FromSql>(&self, sql: &str, key: &str) -> Vec<T> {
        let conn = command::lock(&self.live.db);
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([key], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// The session with `handle` that is not closed: id and status.
    fn session(&self, handle: &str) -> Option<(SessionId, String)> {
        let conn = command::lock(&self.live.db);
        conn.query_row(
            "SELECT id, status FROM agent_session WHERE handle = ?1 AND closed_at IS NULL",
            [handle],
            |r| Ok((r.get::<_, String>(0)?.parse().unwrap(), r.get(1)?)),
        )
        .optional()
        .unwrap()
    }

    /// Health actions taken on sessions with `handle`, oldest first.
    fn health(&self, handle: &str) -> Vec<String> {
        self.query(
            "SELECT l.action FROM activity_log l JOIN agent_session s ON s.id = l.entity_id
             WHERE s.handle = ?1 AND l.action LIKE 'health.%' ORDER BY l.seq",
            handle,
        )
    }

    /// Open assignments on `key`: agent, lead, and why closed ones closed.
    fn assignments(&self, key: &str) -> Vec<String> {
        self.query(
            "SELECT a.code_name || ' ' || twa.is_lead || ' ' || ifnull(twa.unassigned_reason, 'open')
             FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id
             JOIN task t ON t.id = tw.task_id JOIN agent a ON a.id = twa.agent_id
             WHERE t.key = ?1 ORDER BY twa.rowid",
            key,
        )
    }

    /// Each work item of `key`: status, attempt and holder.
    fn items(&self, key: &str) -> Vec<String> {
        self.query(
            "SELECT w.status || ' ' || w.attempt || ' ' || ifnull(a.code_name, '-')
             FROM work_item w JOIN task t ON t.id = w.task_id
             LEFT JOIN task_workspace_agent twa ON twa.id = w.assignment_id
             LEFT JOIN agent a ON a.id = twa.agent_id WHERE t.key = ?1 ORDER BY w.rowid",
            key,
        )
    }

    async fn until(&self, what: &str, mut ok: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + scaled(WAIT) * 4;
        while !ok(self) {
            assert!(
                Instant::now() < deadline,
                "waited for {what}; {}",
                self.dump()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// How many times sessions with `handle` took the `event` move.
    fn moves(&self, handle: &str, event: &str) -> i64 {
        let conn = command::lock(&self.live.db);
        conn.query_row(
            "SELECT count(*) FROM activity_log l JOIN agent_session s ON s.id = l.entity_id
             WHERE s.handle = ?1 AND l.action = 'session.status_changed'
               AND json_extract(l.data_json, '$.event') = ?2",
            [handle, event],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn layout(&self) -> Layout {
        Layout::new(self.live.dir.path().join("wt"))
    }

    fn pass_at(&self, now: UnixMs) {
        health::pass(&self.registry, &self.layout(), now);
    }
}

#[tokio::test]
async fn a_crashing_agent_is_resumed_retried_then_its_work_goes_to_another() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    s.project_setting("automation.max_retries", "1");
    let key = s.queued("Crash", 1, 100);
    s.queue_with(&repo, false, CRASHER);
    s.wait_status(&key, TaskStatus::InProgress).await;

    let (kai, lee) = (format!("kai@{key}.be"), format!("lee@{key}.be"));
    // Crash, resume; crash, retry (max_retries 1); crash, reassign.
    s.until("lee to take over", |s| s.session(&lee).is_some())
        .await;
    assert_eq!(
        s.health(&kai),
        ["health.resumed", "health.retried", "health.reassigned"]
    );
    assert_eq!(s.session(&kai), None, "kai's session is closed");
    assert_eq!(s.assignments(&key), ["kai 1 reassigned", "lee 1 open"]);
    assert_eq!(s.items(&key), ["todo 1 lee"]);
    assert_eq!(
        s.query::<String>(
            "SELECT a.code_name FROM task t JOIN agent a ON a.id = t.lead_agent_id
             WHERE t.key = ?1",
            &key
        ),
        ["lee"]
    );

    // The lead (here, you) removes lee: its session closes and its item has no holder.
    command::lock(&s.live.db)
        .execute(
            "UPDATE task_workspace_agent SET unassigned_at = 1, unassigned_reason = 'removed'
             WHERE agent_id = (SELECT id FROM agent WHERE code_name = 'lee')",
            [],
        )
        .unwrap();
    s.pass_at(now());
    s.until("lee's session to close", |s| s.session(&lee).is_none())
        .await;
    assert_eq!(s.items(&key), ["todo 1 -"]);
}

#[tokio::test]
async fn a_stalled_agent_climbs_the_ladder_on_a_fake_clock() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    s.project_setting("automation.max_retries", "1");
    let key = s.queued("Stall", 1, 100);
    s.queue_with(&repo, false, STALLER);
    s.wait_status(&key, TaskStatus::InProgress).await;
    let (kai, lee) = (format!("kai@{key}.be"), format!("lee@{key}.be"));
    s.until("kai to get its instructions", |s| {
        s.moves(&kai, "input") == 1
    })
    .await;
    let start = now().as_millis();
    let at = |min: i64| UnixMs::from_millis(start + min * MIN);

    // Before stall_minutes (20): nothing.
    s.pass_at(at(19));
    assert!(s.health(&kai).is_empty());

    // Stalled: resume (interrupt and a nudge, typed once it is idle).
    s.pass_at(at(21));
    assert_eq!(s.health(&kai), ["health.resumed"]);
    let (first, _) = s.session(&kai).unwrap();

    // Still no progress: retry, a fresh start of the same session; the item it was on goes back
    // to todo with attempt 2.
    command::lock(&s.live.db)
        .execute(
            "UPDATE work_item SET status = 'in_progress'
             WHERE task_id = (SELECT id FROM task WHERE key = ?1)",
            [&key],
        )
        .unwrap();
    s.pass_at(at(45));
    assert_eq!(s.health(&kai), ["health.resumed", "health.retried"]);
    assert_eq!(s.items(&key), ["todo 2 kai"]);
    s.until("kai to start again", |s| s.moves(&kai, "launched") == 2)
        .await;
    assert_eq!(s.session(&kai).map(|(id, _)| id), Some(first));

    // Retries used up: reassign to lee.
    s.pass_at(at(70));
    s.until("lee to take over", |s| s.session(&lee).is_some())
        .await;
    assert_eq!(
        s.health(&kai),
        ["health.resumed", "health.retried", "health.reassigned"]
    );
    assert_eq!(s.assignments(&key), ["kai 1 reassigned", "lee 1 open"]);
    assert_eq!(s.items(&key), ["todo 2 lee"]);

    // A second item waits on the first; finishing the first sends lee one queued note.
    {
        let conn = command::lock(&s.live.db);
        let (first_item, assignment, tw, task): (String, String, String, String) = conn
            .query_row(
                "SELECT w.id, w.assignment_id, w.task_workspace_id, w.task_id FROM work_item w
                 JOIN task t ON t.id = w.task_id WHERE t.key = ?1",
                [&key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        let second = tako_core::ids::WorkItemId::from_parts(now(), random_u128()).to_string();
        conn.execute(
            "INSERT INTO work_item (id, task_id, task_workspace_id, assignment_id, kind, title)
             VALUES (?1, ?2, ?3, ?4, 'implement', 'Wire the endpoint')",
            rusqlite::params![second, task, tw, assignment],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO work_item_dependency (id, work_item_id, depends_on_work_item_id)
             VALUES (?1, ?2, ?3)",
            rusqlite::params![
                WorkItemDependencyId::from_parts(now(), random_u128()).to_string(),
                second,
                first_item
            ],
        )
        .unwrap();
        conn.execute(
            "UPDATE work_item SET status = 'done' WHERE id = ?1",
            [&first_item],
        )
        .unwrap();
    }
    s.pass_at(now());
    s.pass_at(now());
    let notes: Vec<String> = s.query(
        "SELECT m.body FROM message m JOIN delivery d ON d.message_id = m.id
         JOIN agent_session s ON s.id = d.recipient_session_id WHERE s.handle = ?1",
        &lee,
    );
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].contains("is unblocked"), "{notes:?}");

    // lee finishes (`tako done`) with nothing left: its assignment closes as finished.
    {
        let conn = command::lock(&s.live.db);
        conn.execute(
            "UPDATE work_item SET status = 'done'
             WHERE task_id = (SELECT id FROM task WHERE key = ?1)",
            [&key],
        )
        .unwrap();
        conn.execute(
            "UPDATE agent_session SET status = 'completed' WHERE handle = ?1",
            [&lee],
        )
        .unwrap();
    }
    s.pass_at(now());
    assert_eq!(s.assignments(&key), ["kai 1 reassigned", "lee 1 finished"]);
}
