//! Step 10.7: the delivery pipeline of a task, on two real repos (Backend, then
//! Frontend which depends on it). A failing second merge blocks the task and leaves both
//! worktrees (and both default branches) as they were; a clean delivery merges, tags, cleans up
//! and completes; the merge approval gate waits for you, and changes requested opens a new run.

use std::path::PathBuf;

use rusqlite::{Connection, params};
use tako_core::ids::{DeliveryRunId, SettingId, TaskWorkspaceId, WorkspaceId};
use tako_core::status::LifecycleState;
use tako_db::repo::task_flow;
use tako_git::worktree::{self, Layout, TaskRepo};
use tako_testkit::TempRepo;

use super::fx;
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::{checkup, control, pipeline};

struct Two {
    f: super::SessionFx,
    repos: [TempRepo; 2],
    tws: [TaskWorkspaceId; 2],
    layout: Layout,
    _home: tempfile::TempDir,
    worktrees: [PathBuf; 2],
    delivery: DeliveryRunId,
}

/// Sets a project setting on every project.
fn set(conn: &Connection, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO setting (id, scope, scope_id, key, value_json)
         SELECT ?1, 'project', id, ?2, ?3 FROM project WHERE true
         ON CONFLICT (scope, scope_id, key) DO UPDATE SET value_json = excluded.value_json",
        params![
            SettingId::from_parts(now(), random_u128()).to_string(),
            key,
            value
        ],
    )
    .unwrap();
}

fn ask_before_merge(t: &Two) {
    set(
        &t.f.db.lock().unwrap(),
        "automation.autonomy",
        r#""before_merge""#,
    );
}

/// Commits `file` = `text` on `branch` (made from main when missing), back on main after.
fn commit_on(repo: &TempRepo, branch: &str, file: &str, text: &str) {
    if repo
        .git(["rev-parse", "--verify", "--quiet", branch])
        .is_err()
    {
        repo.git(["branch", branch, "main"]).unwrap();
    }
    repo.git(["checkout", "--quiet", branch]).unwrap();
    repo.write_file(file, text).unwrap();
    repo.commit_all(&format!("{file} on {branch}")).unwrap();
    repo.git(["checkout", "--quiet", "main"]).unwrap();
}

/// A workflow task in progress with Backend and Frontend done, each with a commit on the task
/// branch and nova's own worktree, and a pending delivery.
fn setup() -> Two {
    let f = fx();
    let home = tempfile::tempdir().unwrap();
    let layout = Layout::new(home.path());
    let repos = [TempRepo::new().unwrap(), TempRepo::new().unwrap()];
    let conn = f.db.lock().unwrap();
    set(&conn, "verify.command", r#""git --version""#);
    set(&conn, "automation.autonomy", r#""when_stuck""#);
    let branch = "tako/shop-1";
    let mut tws = Vec::new();
    let mut worktrees = Vec::new();
    for (i, (name, short)) in [("Backend", "be"), ("Frontend", "fe")].iter().enumerate() {
        let repo = &repos[i];
        let base = repo.git(["rev-parse", "main"]).unwrap().trim().to_owned();
        commit_on(repo, branch, "feature.txt", &format!("{short} feature\n"));
        let ws = WorkspaceId::from_parts(now(), random_u128());
        conn.execute(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
             default_branch) VALUES (?1, ?2, ?3, ?4, '#123456', 'x', ?5, 'main')",
            params![
                ws.to_string(),
                f.project.to_string(),
                name,
                short,
                repo.path().display().to_string()
            ],
        )
        .unwrap();
        let tw = TaskWorkspaceId::from_parts(now(), random_u128());
        conn.execute(
            "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
             worktree_mode, status, depends_on_task_workspace_id) \
             VALUES (?1, ?2, ?3, ?4, ?5, 'shared', 'active', ?6)",
            params![
                tw.to_string(),
                f.task.to_string(),
                ws.to_string(),
                branch,
                base,
                tws.first().map(|t: &TaskWorkspaceId| t.to_string())
            ],
        )
        .unwrap();
        let checkout = worktree::prepare(
            &layout,
            TaskRepo {
                repo: repo.path(),
                workspace: short,
                key: "SHOP-1",
                task_branch: branch,
            },
        )
        .unwrap();
        tws.push(tw);
        worktrees.push(checkout.path);
    }
    conn.execute(
        "UPDATE task SET lifecycle_state = 'in_progress' WHERE id = ?1",
        [f.task.to_string()],
    )
    .unwrap();
    let delivery = DeliveryRunId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO delivery_run (id, task_id, pipeline_json) VALUES (?1, ?2, '{}')",
        params![delivery.to_string(), f.task.to_string()],
    )
    .unwrap();
    drop(conn);
    Two {
        f,
        repos,
        tws: [tws[0], tws[1]],
        layout,
        _home: home,
        worktrees: [worktrees[0].clone(), worktrees[1].clone()],
        delivery,
    }
}

/// Begins, applies the gate and delivers whatever is due, like one pass.
fn run(t: &Two) {
    let bus = crate::bus::new(1024);
    let daemon = crate::command::Actor::daemon();
    crate::command::run(&t.f.db, &bus, &daemon, |c| pipeline::begin(c, now())).unwrap();
    crate::command::run(&t.f.db, &bus, &daemon, |c| pipeline::gate(c, now())).unwrap();
    let due = pipeline::due(&t.f.db.lock().unwrap()).unwrap();
    for (_, d) in due {
        deliver(t, d);
    }
}

fn deliver(t: &Two, d: DeliveryRunId) {
    let bus = crate::bus::new(1024);
    let site = pipeline::Site {
        db: &t.f.db,
        events: &bus,
        layout: &t.layout,
        leaving: &|_| {},
        kill: &|_| {},
    };
    pipeline::deliver(&site, d).unwrap();
}

fn lifecycle(t: &Two) -> (LifecycleState, Option<LifecycleState>) {
    let conn = t.f.db.lock().unwrap();
    let flow = task_flow::flow(&conn, t.f.task).unwrap().unwrap();
    (flow.lifecycle_state, flow.blocked_from_state)
}

/// Each step as `step[@workspace]=status`, in pipeline order.
fn steps(t: &Two) -> Vec<String> {
    let conn = t.f.db.lock().unwrap();
    let mut stmt = conn
        .prepare(
            "SELECT s.step, w.short_code, s.status FROM delivery_step s
             LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
             LEFT JOIN workspace w ON w.id = tw.workspace_id
             WHERE s.delivery_run_id = ?1 ORDER BY s.position",
        )
        .unwrap();
    stmt.query_map([t.delivery.to_string()], |r| {
        let ws: Option<String> = r.get(1)?;
        Ok(format!(
            "{}{}={}",
            r.get::<_, String>(0)?,
            ws.map(|w| format!("@{w}")).unwrap_or_default(),
            r.get::<_, String>(2)?
        ))
    })
    .unwrap()
    .collect::<rusqlite::Result<_>>()
    .unwrap()
}

fn delivery_status(t: &Two) -> String {
    t.f.db
        .lock()
        .unwrap()
        .query_row(
            "SELECT status FROM delivery_run WHERE id = ?1",
            [t.delivery.to_string()],
            |r| r.get(0),
        )
        .unwrap()
}

fn main_has(repo: &TempRepo, file: &str) -> bool {
    repo.git(["cat-file", "-e", &format!("main:{file}")])
        .is_ok()
}

#[test]
fn a_failing_second_merge_blocks_and_leaves_both_worktrees_intact() {
    let t = setup();
    // Frontend's main changed the same file another way: its merge conflicts.
    t.repos[1].write_file("feature.txt", "other\n").unwrap();
    t.repos[1].commit_all("conflicting change").unwrap();
    let fe_main = t.repos[1].git(["rev-parse", "main"]).unwrap();
    let be_main = t.repos[0].git(["rev-parse", "main"]).unwrap();

    run(&t);

    assert_eq!(delivery_status(&t), "failed");
    assert_eq!(
        steps(&t),
        [
            "changes_ready=passed",
            "trial@be=passed",
            "trial@fe=failed",
            "merge@be=pending",
            "merge@fe=pending",
            "cleanup=pending",
            "complete=pending",
        ]
    );
    assert_eq!(
        lifecycle(&t),
        (LifecycleState::Blocked, Some(LifecycleState::InProgress))
    );
    for path in &t.worktrees {
        assert!(path.is_dir(), "{} kept", path.display());
    }
    assert_eq!(t.repos[0].git(["rev-parse", "main"]).unwrap(), be_main);
    assert_eq!(t.repos[1].git(["rev-parse", "main"]).unwrap(), fe_main);
    assert!(
        !main_has(&t.repos[0], "feature.txt"),
        "Backend didn't land alone"
    );
    // A failed delivery isn't retried by itself.
    run(&t);
    assert_eq!(delivery_status(&t), "failed");
}

#[test]
fn a_clean_delivery_merges_in_order_tags_cleans_up_and_completes() {
    let t = setup();
    set(
        &t.f.db.lock().unwrap(),
        "delivery.release_tag",
        r#""release-{key}""#,
    );
    run(&t);

    assert_eq!(delivery_status(&t), "done");
    assert_eq!(
        steps(&t),
        [
            "changes_ready=passed",
            "trial@be=passed",
            "trial@fe=passed",
            "merge@be=passed",
            "merge@fe=passed",
            "release=passed",
            "cleanup=passed",
            "complete=passed",
        ]
    );
    assert_eq!(lifecycle(&t).0, LifecycleState::Done);
    for repo in &t.repos {
        assert!(main_has(repo, "feature.txt"));
        assert!(repo.git(["rev-parse", "release-SHOP-1"]).is_ok());
    }
    for path in &t.worktrees {
        assert!(!path.exists(), "{} cleaned up", path.display());
    }
    let merged: i64 = t
        .f
        .db
        .lock()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM task_workspace WHERE status = 'merged' AND merged_at IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(merged, 2);
}

#[test]
fn a_deploy_step_runs_after_the_merge_and_a_failed_one_blocks() {
    let t = setup();
    {
        let conn = t.f.db.lock().unwrap();
        set(&conn, "delivery.deploy_command", r#""git tag deployed""#);
        set(&conn, "delivery.deploy_env", r#""staging""#);
    }
    run(&t);
    assert_eq!(delivery_status(&t), "done");
    assert_eq!(
        steps(&t),
        [
            "changes_ready=passed",
            "trial@be=passed",
            "trial@fe=passed",
            "merge@be=passed",
            "merge@fe=passed",
            "deploy=passed",
            "cleanup=passed",
            "complete=passed",
        ]
    );
    for repo in &t.repos {
        assert!(repo.git(["rev-parse", "deployed"]).is_ok());
    }

    let t = setup();
    set(
        &t.f.db.lock().unwrap(),
        "delivery.deploy_command",
        r#""git rev-parse --verify no-such-ref""#,
    );
    run(&t);
    assert_eq!(delivery_status(&t), "failed");
    assert!(steps(&t).contains(&"deploy=failed".to_owned()));
    assert_eq!(lifecycle(&t).0, LifecycleState::Blocked);
}

/// Asking for a say while the delivery is under way still gets you one.
#[test]
fn a_gate_turned_on_after_the_delivery_began_still_asks() {
    let t = setup();
    let bus = crate::bus::new(256);
    crate::command::run(&t.f.db, &bus, &crate::command::Actor::daemon(), |c| {
        pipeline::begin(c, now())
    })
    .unwrap();
    ask_before_merge(&t);
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");
    assert!(!main_has(&t.repos[0], "feature.txt"));
}

/// What a merge is checked with comes from your repository: a branch can't bring its own.
#[test]
fn a_branch_does_not_choose_its_own_check() {
    let t = setup();
    t.f.db
        .lock()
        .unwrap()
        .execute("DELETE FROM setting WHERE key = 'verify.command'", [])
        .unwrap();
    let work = &t.worktrees[0];
    std::fs::write(work.join("Makefile"), "test:\n\ttrue\n").unwrap();
    let at = work.display().to_string();
    t.repos[0].git(["-C", &at, "add", "-A"]).unwrap();
    t.repos[0]
        .git(["-C", &at, "commit", "-qm", "own check"])
        .unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "running", "it waits for your answer");
    assert!(!main_has(&t.repos[0], "Makefile"));
}

#[test]
fn the_merge_approval_gate_waits_for_you() {
    let t = setup();
    let planned = || {
        let c = t.f.db.lock().unwrap();
        pipeline::planned(&c, t.f.task).unwrap()
    };
    assert_eq!(planned(), ["trial", "merge"]);
    ask_before_merge(&t);
    assert_eq!(planned(), ["trial", "merge_approval", "merge"]);
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");
    assert_eq!(lifecycle(&t).0, LifecycleState::AwaitingApproval);
    assert!(steps(&t).contains(&"merge_approval=pending".to_owned()));
    let shown = crate::commands::dashboard::summary(&t.f.db.lock().unwrap())
        .unwrap()
        .tasks
        .remove(0);
    let strip = shown.delivery.unwrap();
    assert_eq!(strip.doing, "Waiting for your OK");
    let strip: Vec<_> = strip.steps.iter().map(|s| (&*s.name, &*s.state)).collect();
    assert_eq!(
        strip[..3],
        [
            ("Trial merge", "done"),
            ("Your OK", "waiting"),
            ("Merge", "todo")
        ]
    );
    assert_eq!(shown.asks.as_deref(), Some("merge"));
    assert!(!main_has(&t.repos[0], "feature.txt"));

    t.f.db
        .lock()
        .unwrap()
        .execute(
            "UPDATE approval SET status = 'approved', decided_at = 1 WHERE task_id = ?1",
            [t.f.task.to_string()],
        )
        .unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "done");
    assert!(steps(&t).contains(&"merge_approval=passed".to_owned()));
    assert_eq!(lifecycle(&t).0, LifecycleState::Done);
    let shown = crate::commands::dashboard::summary(&t.f.db.lock().unwrap())
        .unwrap()
        .tasks
        .remove(0);
    assert_eq!(shown.delivery.unwrap().status, "done", "it was merged");
}

/// The newest merge question's status, and how many there are.
fn questions(t: &Two) -> (String, i64) {
    t.f.db
        .lock()
        .unwrap()
        .query_row(
            "SELECT status, (SELECT count(*) FROM approval) FROM approval
             ORDER BY rowid DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap()
}

fn approve(t: &Two) {
    t.f.db
        .lock()
        .unwrap()
        .execute(
            "UPDATE approval SET status = 'approved', decided_at = 1 WHERE status = 'pending'",
            [],
        )
        .unwrap();
}

/// A commit in the task's worktree, where the branch is checked out.
fn commit_in_worktree(t: &Two, file: &str) {
    std::fs::write(t.worktrees[0].join(file), "late\n").unwrap();
    let dir = t.worktrees[0].to_str().unwrap();
    t.repos[0].git(["-C", dir, "add", "-A"]).unwrap();
    t.repos[0]
        .git(["-C", dir, "commit", "--quiet", "-m", "late"])
        .unwrap();
}

#[test]
fn a_commit_after_the_merge_question_is_asked_about_again() {
    let t = setup();
    ask_before_merge(&t);
    run(&t);
    commit_in_worktree(&t, "late.txt");
    approve(&t);
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");
    assert_eq!(lifecycle(&t).0, LifecycleState::AwaitingApproval);
    assert_eq!(questions(&t), ("pending".to_owned(), 2));
    assert!(!main_has(&t.repos[0], "feature.txt"));

    approve(&t);
    run(&t);
    assert_eq!(delivery_status(&t), "done");
    assert!(main_has(&t.repos[0], "late.txt"));
    assert_eq!(questions(&t).1, 2);
}

/// A branch that is gone is never asked about: the task says what is wrong, and goes on once it
/// is back.
#[test]
fn a_branch_nobody_can_read_stops_the_delivery_and_a_retry_picks_it_up() {
    let t = setup();
    ask_before_merge(&t);
    // An agent worked there, so there is something to merge.
    {
        let mut new = super::new_session(&t.f);
        new.task_workspace_id = Some(t.tws[0]);
        let c = t.f.db.lock().unwrap();
        crate::session::lifecycle::create(&c, &new, now()).unwrap();
    }
    let dir = t.worktrees[0].to_str().unwrap();
    t.repos[0]
        .git(["-C", dir, "checkout", "--quiet", "--detach"])
        .unwrap();
    t.repos[0]
        .git(["branch", "-m", "tako/shop-1", "away"])
        .unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "failed");
    assert_eq!(lifecycle(&t).0, LifecycleState::Blocked);
    t.repos[0]
        .git(["branch", "-m", "away", "tako/shop-1"])
        .unwrap();
    retry(&t);
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");

    // Gone again after the question: the commit you approved is known, so it is merged.
    t.repos[0]
        .git(["branch", "-m", "tako/shop-1", "away"])
        .unwrap();
    approve(&t);
    run(&t);
    assert!(main_has(&t.repos[0], "feature.txt"));
}

fn retry(t: &Two) {
    let bus = crate::bus::new(64);
    crate::command::run(&t.f.db, &bus, &crate::command::tests::USER, |c| {
        control::retry(c, "SHOP-1", None, now())
    })
    .unwrap();
}

/// The question says what trying the merge found, and the app reads the same as numbers.
#[test]
fn the_merge_question_says_what_was_tried() {
    let t = setup();
    ask_before_merge(&t);
    run(&t);
    let c = t.f.db.lock().unwrap();
    let rows = crate::approvals::list(&c, false).unwrap();
    let body = rows[0].body.as_deref().unwrap();
    assert!(
        body.contains("merges cleanly into main") && body.contains("`git --version` passed"),
        "{body}"
    );
    assert!(body.contains("1 commit, 1 file, +1 -0"), "{body}");
    let m = &rows[0].merges;
    assert_eq!(m.len(), 2);
    assert_eq!(
        (m[0].workspace.as_str(), m[0].into.as_str()),
        ("Backend", "main")
    );
    assert_eq!((m[0].commits, m[0].files, m[0].added), (1, 1, 1));
    assert_eq!(m[0].check.as_deref(), Some("git --version"));
}

/// The target branch moved after your yes: the merge is made on it and checked again.
#[test]
fn a_target_branch_that_moved_is_checked_again() {
    let t = setup();
    ask_before_merge(&t);
    run(&t);
    approve(&t);
    t.repos[0].write_file("other.txt", "meanwhile\n").unwrap();
    t.repos[0].commit_all("meanwhile").unwrap();
    // The check would fail now, so it does run again.
    set(
        &t.f.db.lock().unwrap(),
        "verify.command",
        r#""git rev-parse --verify no-such-ref""#,
    );
    run(&t);
    assert_eq!(delivery_status(&t), "failed");
    assert!(!main_has(&t.repos[0], "feature.txt"));
    set(
        &t.f.db.lock().unwrap(),
        "verify.command",
        r#""git --version""#,
    );
    retry(&t);
    run(&t);
    assert_eq!(delivery_status(&t), "done", "your yes still stands");
    assert!(main_has(&t.repos[0], "feature.txt") && main_has(&t.repos[0], "other.txt"));
}

/// A deploy Tako was stopped in the middle of isn't repeated: you say whether it is.
#[test]
fn a_deploy_that_was_cut_off_waits_for_you() {
    let t = setup();
    set(
        &t.f.db.lock().unwrap(),
        "delivery.deploy_command",
        r#""git tag deployed""#,
    );
    // Backend is deployed, Frontend was under way when the daemon went.
    {
        let bus = crate::bus::new(64);
        let daemon = crate::command::Actor::daemon();
        crate::command::run(&t.f.db, &bus, &daemon, |c| pipeline::begin(c, now())).unwrap();
        let c = t.f.db.lock().unwrap();
        c.execute(
            "UPDATE delivery_step SET status = 'passed' WHERE step IN ('trial', 'merge')",
            [],
        )
        .unwrap();
        c.execute(
            "UPDATE delivery_step SET status = 'running', detail_json = ?1 WHERE step = 'deploy'",
            [serde_json::json!({
                "done": { t.tws[0].to_string(): "be: deployed" },
                "running": t.tws[1].to_string(),
            })
            .to_string()],
        )
        .unwrap();
    }
    run(&t);
    assert_eq!(delivery_status(&t), "failed");
    assert!(t.repos[1].git(["rev-parse", "deployed"]).is_err());
    let why: String =
        t.f.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT reason FROM task_transition WHERE to_state = 'blocked'",
                [],
                |r| r.get(0),
            )
            .unwrap();
    assert!(
        why.contains("Frontend") && why.contains("may or may not"),
        "{why}"
    );
    retry(&t);
    run(&t);
    assert_eq!(delivery_status(&t), "done");
    assert!(t.repos[1].git(["rev-parse", "deployed"]).is_ok());
    assert!(
        t.repos[0].git(["rev-parse", "deployed"]).is_err(),
        "Backend was deployed already"
    );
}

/// A merge that landed right before the daemon went is seen, not made twice.
#[test]
fn a_merge_that_landed_before_a_restart_counts() {
    let t = setup();
    run_until_merged(&t);
    let landed = t.repos[0].git(["rev-parse", "main"]).unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "done");
    assert_eq!(t.repos[0].git(["rev-parse", "main"]).unwrap(), landed);
    let commit: String =
        t.f.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT merge_commit FROM task_workspace WHERE id = ?1",
                [t.tws[0].to_string()],
                |r| r.get(0),
            )
            .unwrap();
    assert_eq!(commit, landed.trim());
}

/// Backend's merge moved main, and nothing after that was written down.
fn run_until_merged(t: &Two) {
    ask_before_merge(t);
    run(t);
    approve(t);
    let bus = crate::bus::new(64);
    let daemon = crate::command::Actor::daemon();
    crate::command::run(&t.f.db, &bus, &daemon, |c| pipeline::gate(c, now())).unwrap();
    t.repos[0]
        .git(["merge", "--quiet", "--no-ff", "-m", "landed", "tako/shop-1"])
        .unwrap();
    let commit = t.repos[0].git(["rev-parse", "main"]).unwrap();
    t.f.db
        .lock()
        .unwrap()
        .execute(
            "UPDATE delivery_step SET status = 'running', detail_json = ?2
             WHERE step = 'merge' AND task_workspace_id = ?1",
            params![
                t.tws[0].to_string(),
                serde_json::json!({ "landing": commit.trim() }).to_string()
            ],
        )
        .unwrap();
}

/// Between your yes and the merge there is no gap either: what is merged is what was tried, and
/// a later commit is tried and asked about first.
#[test]
fn only_what_was_tried_is_merged() {
    let t = setup();
    run(&t);
    assert_eq!(delivery_status(&t), "done");

    let t = setup();
    ask_before_merge(&t);
    run(&t);
    approve(&t);
    {
        let bus = crate::bus::new(64);
        let daemon = crate::command::Actor::daemon();
        crate::command::run(&t.f.db, &bus, &daemon, |c| pipeline::gate(c, now())).unwrap();
    }
    commit_in_worktree(&t, "late.txt");
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");
    assert!(!main_has(&t.repos[0], "feature.txt"));
}

/// Rejecting a merge cancels the task and keeps its branch.
#[test]
fn a_rejected_merge_cancels_the_task_and_keeps_its_work() {
    let t = setup();
    ask_before_merge(&t);
    run(&t);
    t.f.db
        .lock()
        .unwrap()
        .execute(
            "UPDATE approval SET status = 'rejected', decided_at = 1",
            [],
        )
        .unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "cancelled");
    assert_eq!(lifecycle(&t).0, LifecycleState::Archived);
    assert!(t.repos[0].git(["rev-parse", "tako/shop-1"]).is_ok());
    assert!(t.worktrees[0].is_dir());
}

/// Nothing says how merges are checked: you are asked once, and your answer goes on.
#[test]
fn a_workspace_with_no_check_command_asks_for_one() {
    let t = setup();
    set(&t.f.db.lock().unwrap(), "verify.command", r#""""#);
    run(&t);
    assert_eq!(delivery_status(&t), "running");
    let asked = || -> Vec<String> {
        let c = t.f.db.lock().unwrap();
        crate::approvals::list(&c, false)
            .unwrap()
            .into_iter()
            .map(|r| r.title)
            .collect()
    };
    assert_eq!(asked(), ["Which command checks Backend before a merge?"]);
    assert!(pipeline::due(&t.f.db.lock().unwrap()).unwrap().is_empty());
    let answer = |what: &str| {
        let bus = crate::bus::new(64);
        crate::command::run(&t.f.db, &bus, &crate::command::tests::USER, |c| {
            let id: String = c.query_row(
                "SELECT id FROM approval WHERE status = 'pending'",
                [],
                |r| r.get(0),
            )?;
            c.execute(
                "UPDATE approval SET status = 'answered', answer = ?2, decided_at = 1 WHERE id = ?1",
                params![id, what],
            )?;
            Ok(((), checkup::answered(c, id.parse()?, what)?))
        })
        .unwrap();
    };
    answer("git --version");
    run(&t);
    assert_eq!(asked(), ["Which command checks Frontend before a merge?"]);
    answer("Nothing to run");
    run(&t);
    assert_eq!(delivery_status(&t), "done");
}

#[test]
fn changes_requested_at_the_gate_opens_a_new_run() {
    let t = setup();
    ask_before_merge(&t);
    {
        // The tracks need a workflow to resolve for the new run.
        let conn = t.f.db.lock().unwrap();
        let def: String = conn
            .query_row(
                "SELECT id FROM workflow_definition WHERE current_version_id IS NOT NULL LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        conn.execute("UPDATE task_workspace SET workflow_override_id = ?1", [def])
            .unwrap();
    }
    run(&t);
    t.f.db
        .lock()
        .unwrap()
        .execute(
            "UPDATE approval SET status = 'changes_requested', decided_at = 1 WHERE task_id = ?1",
            [t.f.task.to_string()],
        )
        .unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "cancelled");
    assert_eq!(lifecycle(&t).0, LifecycleState::InProgress);
    let (runs, tracks): (i64, i64) =
        t.f.db
            .lock()
            .unwrap()
            .query_row(
                "SELECT (SELECT count(*) FROM execution_run WHERE reason = 'changes requested'),
                    (SELECT count(*) FROM workspace_execution)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
    assert_eq!((runs, tracks), (1, 2));
    let _ = t.tws;
}

/// Your shells: one per workspace, in the task's worktree there, over the session methods.
#[tokio::test]
async fn a_task_has_a_shell_per_workspace() {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};
    use tako_proto::methods::SubscriptionId;
    use tako_testkit::scaled;

    use crate::session::actor::Registry;
    use crate::session::attach;

    let mut t = setup();
    for (tw, path) in t.tws.iter().zip(&t.worktrees) {
        t.f.db
            .lock()
            .unwrap()
            .execute(
                "UPDATE task_workspace SET shared_worktree_path = ?2 WHERE id = ?1",
                params![tw.to_string(), path.display().to_string()],
            )
            .unwrap();
    }
    let empty = Mutex::new(Connection::open_in_memory().unwrap());
    let db = std::mem::replace(&mut t.f.inner.db, empty);
    let registry = Arc::new(Registry::new(
        Arc::new(db),
        crate::bus::new(crate::bus::CAPACITY),
        Duration::from_secs(3600),
    ));
    let call = |method: &str, params: Value| {
        attach::call(&registry, method, Some(params), SubscriptionId(3))
    };
    let list = || {
        let l = call("shell.list", json!({ "task": "SHOP-1" })).unwrap();
        serde_json::from_value::<Vec<tako_proto::session::ShellInfo>>(l.value).unwrap()
    };
    let shells = list();
    let ids: Vec<_> = shells.iter().map(|s| s.session.as_str()).collect();
    assert_eq!(ids, ["shell:SHOP-1:be", "shell:SHOP-1:fe"]);
    assert_eq!(shells[0].handle, "terminal@SHOP-1.be");
    assert!(shells.iter().all(|s| s.worktree && !s.running));
    assert_eq!(shells[1].path, t.worktrees[1].display().to_string());

    // Nothing runs until you attach, and only a workspace of the task has one.
    let be = json!({ "session": "shell:SHOP-1:be" });
    assert!(call("session.screen", be.clone()).is_err());
    assert!(call("session.attach", json!({ "session": "shell:SHOP-1:zz" })).is_err());

    let on = call("session.attach", be.clone()).unwrap();
    assert_eq!(on.value["status"], "running");
    let (out, mut notes) = tokio::sync::mpsc::channel(256);
    let _stream = tokio::spawn(attach::forward(
        on.updates.unwrap(),
        SubscriptionId(3),
        out,
        on.shell,
    ));
    assert!(list()[0].running);
    // The same shell for whoever attaches next.
    let screen = |c: &dyn Fn(&str, Value) -> anyhow::Result<attach::Answer>| {
        c("session.screen", json!({ "session": "shell:SHOP-1:be" }))
            .map(|a| a.value.to_string())
            .unwrap_or_default()
    };
    let until = Instant::now() + scaled(Duration::from_secs(30));
    call(
        "session.input",
        json!({ "session": "shell:SHOP-1:be", "text": "echo got-$((40+2))-x; ls\r" }),
    )
    .unwrap();
    loop {
        let text = screen(&call);
        if text.contains("got-42-x") && text.contains("feature.txt") {
            break;
        }
        assert!(Instant::now() < until, "{text}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    call(
        "session.input",
        json!({ "session": "shell:SHOP-1:be", "text": "exit\r" }),
    )
    .unwrap();
    loop {
        let note = tokio::time::timeout(scaled(Duration::from_secs(20)), notes.recv())
            .await
            .unwrap()
            .expect("the end is said before the stream closes");
        if String::from_utf8(note).unwrap().contains("\"ended\":true") {
            break;
        }
    }
    assert!(!list()[0].running);

    // A folder about to be removed takes its shell along.
    call("session.attach", be).unwrap();
    registry
        .shells()
        .stop_in(|cwd| cwd.starts_with(t.layout.task_dir("SHOP-1")));
    assert!(!list()[0].running);
}
