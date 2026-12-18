//! Step 5.4: QA end to end, on the queue's set-up (planner nova, developer kai, workspace `be`,
//! one implement item). A task passes testing and reaches review; a failing test check gives kai
//! a fix item and a second iteration that passes; at `max_qa_iterations` the task is blocked
//! with a blocker approval.

use tako_core::ids::{CheckRunId, SettingId};
use tako_core::status::{CheckKind, CheckStatus, TaskStatus};
use tako_db::repo::check_run::CheckRun;
use tako_db::repo::task::Task;
use tako_testkit::TempRepo;

use super::identity::{Served, served};
use super::queue::DEVELOPER;
use super::*;
use crate::orchestrator::qa;

impl Served {
    pub(super) fn qa_setting(&self, key: &str, value: &str) {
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

    pub(super) fn qa_rows(&self, sql: &str, key: &str) -> Vec<String> {
        let conn = command::lock(&self.live.db);
        let mut stmt = conn.prepare(sql).unwrap();
        stmt.query_map([key], |r| r.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    /// Each work item of `key`: kind, status and holder.
    fn qa_items(&self, key: &str) -> Vec<String> {
        self.qa_rows(
            "SELECT w.kind || ' ' || w.status || ' ' || ifnull(a.code_name, '-')
             FROM work_item w JOIN task t ON t.id = w.task_id
             LEFT JOIN task_workspace_agent twa ON twa.id = w.assignment_id
             LEFT JOIN agent a ON a.id = twa.agent_id WHERE t.key = ?1 ORDER BY w.rowid",
            key,
        )
    }

    /// Marks every open implement or fix item of `key` done.
    pub(super) fn finish_work(&self, key: &str) {
        command::lock(&self.live.db)
            .execute(
                "UPDATE work_item SET status = 'done' WHERE kind IN ('implement', 'fix')
                   AND status <> 'done' AND task_id = (SELECT id FROM task WHERE key = ?1)",
                [key],
            )
            .unwrap();
    }

    /// Records a check run on `key` in its current iteration, as a tester would.
    pub(super) fn record(&self, key: &str, kind: CheckKind, passed: bool) -> CheckRunId {
        let conn = command::lock(&self.live.db);
        let id: String = conn
            .query_row("SELECT id FROM task WHERE key = ?1", [key], |r| r.get(0))
            .unwrap();
        let task = repo::get::<Task>(&conn, id.parse().unwrap())
            .unwrap()
            .unwrap();
        let run = CheckRunId::from_parts(now(), random_u128());
        repo::insert(
            &conn,
            run,
            &CheckRun {
                task_id: task.id,
                iteration: task.data.iteration,
                work_item_id: None,
                kind,
                status: if passed {
                    CheckStatus::Passed
                } else {
                    CheckStatus::Failed
                },
                summary: if passed {
                    "all green".into()
                } else {
                    "the empty report has no header row".into()
                },
                details: None,
                criteria_json: None,
                session_id: None,
            },
        )
        .unwrap();
        run
    }

    fn iteration(&self, key: &str) -> String {
        self.qa_rows(
            "SELECT CAST(iteration AS TEXT) FROM task WHERE key = ?1",
            key,
        )
        .remove(0)
    }

    /// A queued task in the standard mode, started with kai on its one implement item.
    pub(super) async fn started(&self, repo: &TempRepo, title: &str) -> String {
        let key = self.queued(title, 1, 100);
        self.queue_with(repo, false, DEVELOPER);
        self.wait_status(&key, TaskStatus::InProgress).await;
        // The sessions open just after the task moves; wait for kai's, which hears the notes.
        let deadline = Instant::now() + scaled(WAIT) * 4;
        while self
            .qa_rows(
                "SELECT s.id FROM agent_session s JOIN task t ON t.id = s.task_id
                 WHERE t.key = ?1 AND s.assignment_id IS NOT NULL",
                &key,
            )
            .is_empty()
        {
            assert!(Instant::now() < deadline, "no session for {key}");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        key
    }
}

#[tokio::test]
async fn a_task_passes_testing_and_reaches_review() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let key = s.started(&repo, "Pass").await;

    // A failing test recorded before the work is done (test first) doesn't count.
    s.record(&key, CheckKind::Test, false);
    qa::pass(&s.registry);
    assert_eq!(
        s.status_of(&key),
        TaskStatus::InProgress,
        "kai is still on it"
    );
    // Past the clock's tick (about 16 ms on Windows), so testing starts after that run.
    tokio::time::sleep(Duration::from_millis(40)).await;

    s.finish_work(&key);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::Testing);
    qa::pass(&s.registry);
    assert_eq!(
        s.status_of(&key),
        TaskStatus::Testing,
        "waits for a test run"
    );

    s.record(&key, CheckKind::Test, true);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::InReview);
    s.record(&key, CheckKind::Review, true);
    qa::pass(&s.registry);
    assert_eq!(
        s.status_of(&key),
        TaskStatus::InReview,
        "delivery takes it from here"
    );
    assert_eq!(s.iteration(&key), "1");
    assert_eq!(s.qa_items(&key), ["implement done kai"]);
}

#[tokio::test]
async fn a_failing_check_makes_a_fix_item_and_the_second_iteration_passes() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let key = s.started(&repo, "Fix").await;
    s.finish_work(&key);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::Testing);

    let failed = s.record(&key, CheckKind::Test, false);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::InProgress);
    assert_eq!(s.iteration(&key), "2");
    assert_eq!(s.qa_items(&key), ["implement done kai", "fix todo kai"]);
    assert_eq!(
        s.qa_rows(
            "SELECT w.source_check_run_id || ' ' || w.description FROM work_item w
             JOIN task t ON t.id = w.task_id WHERE t.key = ?1 AND w.kind = 'fix'",
            &key
        ),
        [format!(
            "{failed} The test check failed in iteration 1. the empty report has no header row"
        )]
    );
    // kai's session hears about it.
    let notes = s.qa_rows(
        "SELECT m.body FROM message m JOIN task t ON t.id = m.task_id
         WHERE t.key = ?1 AND m.body LIKE 'Tako: the test check%'",
        &key,
    );
    assert_eq!(notes.len(), 1, "{notes:?}");

    // The fix goes in; iteration 2 passes its tests.
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::InProgress, "the fix is open");
    s.finish_work(&key);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::Testing);
    s.record(&key, CheckKind::Test, true);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::InReview);
    assert_eq!(
        s.qa_rows(
            "SELECT c.iteration || ' ' || c.status FROM check_run c JOIN task t
             ON t.id = c.task_id WHERE t.key = ?1 ORDER BY c.rowid",
            &key
        ),
        ["1 failed", "2 passed"]
    );
}

#[tokio::test]
async fn the_iteration_limit_blocks_the_task_with_a_blocker_approval() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    s.qa_setting("automation.max_qa_iterations", "2");
    let key = s.started(&repo, "Limit").await;

    s.finish_work(&key);
    qa::pass(&s.registry);
    s.record(&key, CheckKind::Test, false);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::InProgress);
    s.finish_work(&key);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::Testing);
    s.record(&key, CheckKind::Test, true);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::InReview);

    // Review fails in iteration 2, the last one.
    s.record(&key, CheckKind::Review, false);
    qa::pass(&s.registry);
    assert_eq!(s.status_of(&key), TaskStatus::Blocked);
    assert_eq!(s.iteration(&key), "2");
    assert_eq!(
        s.qa_rows("SELECT blocked_reason FROM task WHERE key = ?1", &key),
        ["The review check failed in iteration 2, the last of max_qa_iterations (2)"]
    );
    assert_eq!(
        s.qa_rows(
            "SELECT a.type || ' ' || a.status || ' ' || a.title FROM approval a
             JOIN task t ON t.id = a.task_id WHERE t.key = ?1",
            &key
        ),
        [format!(
            "blocker pending {key} still fails its review check after 2 tries"
        )]
    );
    assert_eq!(
        s.qa_items(&key),
        ["implement done kai", "fix done kai"],
        "no fix item past the limit"
    );
}
