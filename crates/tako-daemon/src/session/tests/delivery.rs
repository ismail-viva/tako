//! Step 5.5: delivery end to end, on the queue's set-up (planner nova, developer and lead kai,
//! workspace `be`, a real repo on `main`). A reviewed task asks its lead for the summary, waits
//! for your approval, then merges, verifies and is done; request changes sends it back with
//! your feedback; reject cancels it; auto_merge delivers without you and leaves a notice; a
//! failed verification blocks it with a failure approval and leaves `main` as it was.

use std::process::Command;

use serde_json::json;
use tako_core::ids::ApprovalId;
use tako_core::status::{CheckKind, TaskStatus};
use tako_git::worktree::Layout;
use tako_proto::approval::Decide;
use tako_proto::methods::Method as _;
use tako_testkit::TempRepo;

use super::identity::{Served, served};
use super::*;
use crate::orchestrator::{delivery, qa};

impl Served {
    fn dl_one(&self, sql: &str, key: &str) -> String {
        self.qa_rows(sql, key).remove(0)
    }

    /// Commits `csv.txt` on the task branch of `key` (in kai's worktree).
    fn dl_commit(&self, key: &str) {
        let (_, path, branch) = self.work_sessions(key).remove(0);
        std::fs::write(std::path::Path::new(&path).join("csv.txt"), "a,b\n").unwrap();
        for args in [
            vec!["add", "csv.txt"],
            vec!["commit", "-q", "-m", "csv export"],
        ] {
            let out = Command::new("git")
                .args(["-c", "user.name=T", "-c", "user.email=t@t", "-C", &path])
                .args(&args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        let task_branch = self.dl_one(
            "SELECT tw.branch FROM task_workspace tw JOIN task t ON t.id = tw.task_id
             WHERE t.key = ?1",
            key,
        );
        if branch != task_branch {
            let out = Command::new("git")
                .arg("-C")
                .arg(&path)
                .args(["update-ref", &format!("refs/heads/{task_branch}"), "HEAD"])
                .output()
                .unwrap();
            assert!(out.status.success());
        }
    }

    /// A task whose work, tests and review all passed: in review, waiting for its summary.
    async fn reviewed(&self, repo: &TempRepo, title: &str) -> String {
        let key = self.started(repo, title).await;
        self.dl_commit(&key);
        self.finish_work(&key);
        qa::pass(&self.registry);
        self.record(&key, CheckKind::Test, true);
        qa::pass(&self.registry);
        self.record(&key, CheckKind::Review, true);
        qa::pass(&self.registry);
        assert_eq!(self.status_of(&key), TaskStatus::InReview);
        key
    }

    fn pass(&self) {
        delivery::pass(
            &self.registry,
            &Layout::new(self.live.dir.path().join("wt")),
        );
    }

    /// The lead submits the review summary (as `tako approval work` records it).
    fn summary(&self, key: &str) -> String {
        let id = ApprovalId::from_parts(now(), random_u128()).to_string();
        command::lock(&self.live.db)
            .execute(
                "INSERT INTO approval (id, project_id, task_id, type, title, body, status)
                 SELECT ?1, project_id, id, 'work', 'CSV export ready', 'be: endpoint', 'pending'
                 FROM task WHERE key = ?2",
                rusqlite::params![id, key],
            )
            .unwrap();
        id
    }

    fn decide(&self, approval: &str, decision: &str, note: Option<&str>) {
        crate::approvals::user_call(
            &self.registry,
            Decide::NAME,
            Some(json!({ "approval": approval, "decision": decision, "note": note })),
        )
        .unwrap();
    }

    fn approvals(&self, key: &str) -> Vec<String> {
        self.qa_rows(
            "SELECT a.type || ' ' || a.status FROM approval a JOIN task t ON t.id = a.task_id
             WHERE t.key = ?1 ORDER BY a.rowid",
            key,
        )
    }

    fn final_runs(&self, key: &str) -> Vec<String> {
        self.qa_rows(
            "SELECT c.status || ' ' || c.summary FROM check_run c JOIN task t ON t.id = c.task_id
             WHERE t.key = ?1 AND c.kind = 'final_verification' ORDER BY c.rowid",
            key,
        )
    }

    /// Sessions of `key` that are neither completed nor closed.
    fn live_sessions(&self, key: &str) -> Vec<String> {
        self.qa_rows(
            "SELECT s.handle || ' ' || s.status FROM agent_session s JOIN task t
             ON t.id = s.task_id WHERE t.key = ?1 AND s.assignment_id IS NOT NULL
               AND s.status <> 'completed' AND s.closed_at IS NULL",
            key,
        )
    }

    fn verify_with(&self, command: &str) {
        self.qa_setting("verify.command", &json!(command).to_string());
    }
}

fn on_main(repo: &TempRepo, file: &str) -> bool {
    repo.git(["cat-file", "-e", &format!("main:{file}")])
        .is_ok()
}

#[tokio::test]
async fn approve_merges_verifies_and_completes() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    s.verify_with("git status --short");
    let key = s.reviewed(&repo, "Approve").await;

    // The lead is asked once for the summary.
    s.pass();
    s.pass();
    assert_eq!(s.status_of(&key), TaskStatus::InReview);
    let asked = s.qa_rows(
        "SELECT m.body FROM message m JOIN task t ON t.id = m.task_id
         WHERE t.key = ?1 AND m.body LIKE 'Tako: every required check%'",
        &key,
    );
    assert_eq!(asked.len(), 1, "{asked:?}");

    let summary = s.summary(&key);
    s.pass();
    assert_eq!(s.status_of(&key), TaskStatus::AwaitingApproval);
    s.pass();
    assert_eq!(
        s.status_of(&key),
        TaskStatus::AwaitingApproval,
        "waits for you"
    );

    s.decide(&summary, "approve", None);
    s.pass();
    s.wait_status(&key, TaskStatus::Done).await;
    assert!(
        on_main(&repo, "csv.txt"),
        "the task branch merged into main"
    );
    assert_eq!(
        s.final_runs(&key),
        ["passed every workspace merged and verified"]
    );
    assert_eq!(
        s.dl_one(
            "SELECT tw.status || ' ' || (tw.merge_commit IS NOT NULL) || ' '
                    || (t.completed_at IS NOT NULL)
             FROM task_workspace tw JOIN task t ON t.id = tw.task_id WHERE t.key = ?1",
            &key
        ),
        "merged 1 1"
    );
    assert!(
        s.live_sessions(&key).is_empty(),
        "{:?}",
        s.live_sessions(&key)
    );
    assert_eq!(
        s.dl_one(
            "SELECT CAST(count(*) AS TEXT) FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id JOIN task t
             ON t.id = tw.task_id WHERE t.key = ?1 AND twa.unassigned_at IS NULL",
            &key
        ),
        "0"
    );
    assert_eq!(
        s.approvals(&key),
        ["work approved"],
        "no notice without auto_merge"
    );
}

#[tokio::test]
async fn request_changes_goes_back_with_your_feedback() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let key = s.reviewed(&repo, "Changes").await;
    s.pass();
    let summary = s.summary(&key);
    s.pass();
    assert_eq!(s.status_of(&key), TaskStatus::AwaitingApproval);

    s.decide(&summary, "request_changes", Some("Add a header row"));
    s.pass();
    assert_eq!(s.status_of(&key), TaskStatus::InProgress);
    assert_eq!(
        s.dl_one(
            "SELECT CAST(iteration AS TEXT) FROM task WHERE key = ?1",
            &key
        ),
        "2"
    );
    assert_eq!(
        s.qa_rows(
            "SELECT w.kind || ' ' || w.status || ' ' || w.description FROM work_item w
             JOIN task t ON t.id = w.task_id WHERE t.key = ?1 AND w.kind = 'fix'",
            &key
        ),
        ["fix todo You requested changes in iteration 1: Add a header row"]
    );
    assert!(!on_main(&repo, "csv.txt"), "nothing merged");
}

#[tokio::test]
async fn reject_cancels_and_closes_sessions() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    let key = s.reviewed(&repo, "Reject").await;
    s.pass();
    let summary = s.summary(&key);
    s.pass();
    s.decide(&summary, "reject", None);
    s.pass();
    assert_eq!(s.status_of(&key), TaskStatus::Cancelled);
    assert!(
        s.live_sessions(&key).is_empty(),
        "{:?}",
        s.live_sessions(&key)
    );
    assert!(!on_main(&repo, "csv.txt"));
    assert!(s.final_runs(&key).is_empty());
}

#[tokio::test]
async fn auto_merge_delivers_without_you_and_leaves_a_notice() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    s.verify_with("git status --short");
    s.qa_setting("automation.auto_merge", "true");
    let key = s.reviewed(&repo, "Auto").await;
    s.pass();
    s.wait_status(&key, TaskStatus::Done).await;
    assert!(on_main(&repo, "csv.txt"));
    assert_eq!(s.approvals(&key), ["delivered pending"]);
}

#[tokio::test]
async fn a_failed_verification_blocks_and_leaves_main_alone() {
    let s = served();
    let repo = TempRepo::new().unwrap();
    s.verify_with("git no-such-command");
    s.qa_setting("automation.auto_merge", "true");
    let key = s.reviewed(&repo, "Verify").await;
    let before = repo.git(["rev-parse", "main"]).unwrap();
    s.pass();
    s.wait_status(&key, TaskStatus::Blocked).await;
    assert_eq!(repo.git(["rev-parse", "main"]).unwrap(), before);
    assert_eq!(s.approvals(&key), ["failure pending"]);
    let runs = s.final_runs(&key);
    assert_eq!(runs.len(), 1);
    assert!(
        runs[0].starts_with("failed final verification failed in be"),
        "{runs:?}"
    );
    assert!(
        s.dl_one("SELECT blocked_reason FROM task WHERE key = ?1", &key)
            .starts_with("final verification failed in be")
    );
    let layout = Layout::new(s.live.dir.path().join("wt"));
    assert!(
        !layout.task_dir(&key).join(".deliver-be").exists(),
        "the candidate worktree is gone"
    );
}
