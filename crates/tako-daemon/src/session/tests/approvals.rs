//! Step 4.5: approvals end to end, with fake agents running the real `tako` CLI. Allowing a
//! permission types the answer into the waiting session and it carries on (denying it too);
//! a planner's clarification answer reaches it as a message, with your feedback saved as a
//! task note; a blocker's answer reaches the developer, who records checks and submits the
//! review summary (its session completes), on which you request changes; a submitted plan is
//! approved. Each decision goes through the approval table: a decided approval takes no more.

use serde_json::{Value, json};
use tako_core::status::{ApprovalStatus, ApprovalType};
use tako_db::repo::approval::Approval;

use super::identity::{Served, served};
use super::*;
use crate::approvals::user_call;

/// The opencode adapter's permission screen, as the fake agent shows it.
const PERMISSION: &str = "permission_prompt = \"Permission required\\n  {tool}: {detail}\\n\"\n";

const ASKS: &str = r#"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "go"
[[step]]
action = "permission"
tool = "bash"
detail = "cargo test"
[[step]]
action = "print"
text = "TOOL RAN"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "again"
[[step]]
action = "permission"
tool = "bash"
detail = "rm -rf target"
[[step]]
action = "print"
text = "AFTER DENY"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

const PLANNER: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "approval", "clarify", "Which format?", "--options", "CSV,JSON"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "approval", "clarify", "Which format, again?"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "approval", "plan", "Two items", "--options", "x"]
expect_code = 1
[[step]]
action = "print"
text = "ASKED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "wait_input"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "GOT ANSWER"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "submit"
[[step]]
action = "run"
argv = ["TAKO", "approval", "plan", "Two items", "--body-file", "PLAN"]
expect_code = 0
[[step]]
action = "wait_input"
"#;

const DEVELOPER: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "approval", "blocker", "The API key is missing"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "check", "pass", "--kind", "test", "--criteria-file", "CRITERIA", "all", "tests", "pass"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "check", "fail", "--kind", "final_verification", "no"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "check", "fail", "--kind", "review", "--criteria-file", "PLAN", "no"]
expect_code = 1
[[step]]
action = "print"
text = "BLOCKED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
[[step]]
action = "wait_input"
[[step]]
action = "print"
text = "UNBLOCKED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
expect = "submit"
[[step]]
action = "run"
argv = ["TAKO", "approval", "work", "Ready to merge", "--body-file", "PLAN"]
expect_code = 0
[[step]]
action = "wait_input"
"#;

fn decide(
    s: &Served,
    approval: &str,
    decision: &str,
    answer: Option<&str>,
    note: Option<&str>,
) -> Result<Value, tako_proto::rpc::ErrorObject> {
    user_call(
        &s.registry,
        "approval.decide",
        Some(json!({ "approval": approval, "decision": decision, "answer": answer, "note": note })),
    )
}

/// The pending approvals of `ty`.
fn pending(s: &Served, ty: ApprovalType) -> Vec<Value> {
    let rows = user_call(&s.registry, "approval.list", None).unwrap();
    rows.as_array()
        .unwrap()
        .iter()
        .filter(|r| r["approval_type"] == ty.to_string())
        .cloned()
        .collect()
}

async fn wait_pending(s: &Served, ty: ApprovalType) -> String {
    let deadline = Instant::now() + scaled(WAIT) * 3;
    loop {
        if let Some(row) = pending(s, ty).first() {
            assert_eq!(row["status"], "pending");
            return row["id"].as_str().unwrap().to_owned();
        }
        assert!(Instant::now() < deadline, "no pending {ty} approval");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_completed(s: &Served, id: SessionId) {
    let deadline = Instant::now() + scaled(WAIT) * 3;
    while s.registry.status(id).unwrap() != SessionStatus::Completed {
        assert!(Instant::now() < deadline, "the session never completed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn status_of(s: &Served, id: &str) -> ApprovalStatus {
    let conn = command::lock(&s.live.db);
    repo::get::<Approval>(&conn, id.parse().unwrap())
        .unwrap()
        .unwrap()
        .data
        .status
}

fn feedback_notes(s: &Served) -> Vec<String> {
    let conn = command::lock(&s.live.db);
    let mut stmt = conn
        .prepare("SELECT body FROM task_note WHERE kind = 'feedback' ORDER BY created_at, id")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[tokio::test]
async fn allowing_a_permission_lets_the_agent_continue() {
    let s = served();
    let mut new = new_session(&s.live.f);
    (new.cols, new.rows) = (120, 40);
    let id = s
        .registry
        .start(new, s.launch_with(PERMISSION, ASKS, true))
        .unwrap();
    s.live.wait_status(id, SessionStatus::Idle).await;
    s.registry.input(id, "go\r", false).unwrap();
    s.live.wait_status(id, SessionStatus::WaitingApproval).await;
    let asked = wait_pending(&s, ApprovalType::Permission).await;
    // A permission is allowed or denied, not answered.
    assert!(decide(&s, &asked, "answer", Some("yes"), None).is_err());
    let row = decide(&s, &asked, "approve", None, None).unwrap();
    assert_eq!(row["status"], "approved");
    assert_eq!(s.registry.status(id).unwrap(), SessionStatus::Running);
    s.screen_has(id, &["Allowed.", "TOOL RAN"]).await;
    s.live.wait_status(id, SessionStatus::Idle).await;
    // Decided once: it takes no second decision.
    assert!(decide(&s, &asked, "reject", None, None).is_err());

    s.registry.input(id, "again\r", false).unwrap();
    s.live.wait_status(id, SessionStatus::WaitingApproval).await;
    let second = wait_pending(&s, ApprovalType::Permission).await;
    decide(&s, &second, "reject", None, None).unwrap();
    s.screen_has(id, &["Denied.", "AFTER DENY"]).await;
    s.live.wait_status(id, SessionStatus::Idle).await;
    assert_eq!(status_of(&s, &second), ApprovalStatus::Rejected);
    assert!(pending(&s, ApprovalType::Permission).is_empty());
}

#[tokio::test]
async fn a_clarification_answer_reaches_the_planner() {
    let s = served();
    let plan = s.live.dir.path().join("plan.md");
    write_file(&plan, "1. Export endpoint\n2. Export button\n").unwrap();
    let script = PLANNER.replace("PLAN", &plan.display().to_string().replace('\\', "\\\\"));
    let mut new = new_session(&s.live.f);
    new.handle = "nova@SHOP".into();
    (new.cols, new.rows) = (120, 40);
    let id = s.registry.start(new, s.launch(&script, true)).unwrap();
    s.screen_has(id, &["ASKED"]).await;
    let asked = wait_pending(&s, ApprovalType::Clarification).await;
    let rows = pending(&s, ApprovalType::Clarification);
    assert_eq!(rows[0]["options"], json!(["CSV", "JSON"]));
    assert_eq!(rows[0]["session"], "nova@SHOP");
    // Approving isn't a clarification's decision, and an answer needs text.
    assert!(decide(&s, &asked, "approve", None, None).is_err());
    assert!(decide(&s, &asked, "answer", Some("  "), None).is_err());
    decide(&s, &asked, "answer", Some("CSV"), Some("keep it small")).unwrap();
    s.screen_has(
        id,
        &["was answered: CSV", "Feedback: keep it small", "GOT ANSWER"],
    )
    .await;
    assert_eq!(feedback_notes(&s), ["keep it small"]);
    s.registry.input(id, "submit\r", false).unwrap();

    // The plan completes the planner's session; you approve it.
    wait_completed(&s, id).await;
    let plan_id = wait_pending(&s, ApprovalType::Plan).await;
    let row = decide(&s, &plan_id, "approve", None, None).unwrap();
    assert_eq!(row["status"], "approved");
    assert!(row["body"].as_str().unwrap().contains("Export button"));
}

#[tokio::test]
async fn a_blocker_answer_checks_and_a_review_summary() {
    let s = served();
    let dir = s.live.dir.path();
    let (criteria, plan) = (dir.join("criteria.json"), dir.join("review.md"));
    write_file(
        &criteria,
        r#"[{"criterion": "a CSV downloads", "met": true}]"#,
    )
    .unwrap();
    write_file(&plan, "Export works.\n").unwrap();
    let path = |p: &std::path::Path| p.display().to_string().replace('\\', "\\\\");
    let script = DEVELOPER
        .replace("CRITERIA", &path(&criteria))
        .replace("PLAN", &path(&plan));
    let mut new = new_session(&s.live.f);
    (new.cols, new.rows) = (120, 40);
    let id = s.registry.start(new, s.launch(&script, true)).unwrap();
    s.screen_has(id, &["BLOCKED"]).await;
    let blocker = wait_pending(&s, ApprovalType::Blocker).await;
    decide(&s, &blocker, "answer", Some("It is in the vault now"), None).unwrap();
    s.screen_has(id, &["was answered: It is in the vault now", "UNBLOCKED"])
        .await;
    s.registry.input(id, "submit\r", false).unwrap();

    wait_completed(&s, id).await;
    let work = wait_pending(&s, ApprovalType::Work).await;
    // Requesting changes needs your feedback.
    assert!(decide(&s, &work, "request_changes", None, None).is_err());
    let row = decide(
        &s,
        &work,
        "request_changes",
        None,
        Some("Handle empty reports"),
    )
    .unwrap();
    assert_eq!(row["status"], "changes_requested");
    assert_eq!(row["task"], "SHOP-1");
    assert_eq!(feedback_notes(&s), ["Handle empty reports"]);

    let conn = command::lock(&s.live.db);
    let check: (String, String, u32, String) = conn
        .query_row(
            "SELECT kind, status, iteration, criteria_json FROM check_run",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(
        (check.0.as_str(), check.1.as_str(), check.2),
        ("test", "passed", 1)
    );
    assert!(check.3.contains("a CSV downloads"));
    let decided: i64 = conn
        .query_row(
            "SELECT count(*) FROM activity_log WHERE action = 'approval.decided'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(decided, 2);
}
