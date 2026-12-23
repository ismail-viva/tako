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
use crate::orchestrator::pipeline;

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
    set(&conn, "automation.auto_merge", "true");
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
    let tips = pipeline::tips(&t.f.db).unwrap();
    let mut conn = t.f.db.lock().unwrap();
    let tx = conn.transaction().unwrap();
    pipeline::begin(&tx, &tips, now()).unwrap();
    pipeline::gate(&tx, &tips, now()).unwrap();
    tx.commit().unwrap();
    for d in pipeline::due(&conn).unwrap() {
        let plan = pipeline::plan(&conn, d).unwrap();
        let done = pipeline::execute(&t.layout, &plan, &|_| {});
        let tx = conn.transaction().unwrap();
        pipeline::record(&tx, &plan, &done, now()).unwrap();
        tx.commit().unwrap();
    }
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
            "merge@be=pending",
            "merge@fe=failed",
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

#[test]
fn the_merge_approval_gate_waits_for_you() {
    let t = setup();
    set(&t.f.db.lock().unwrap(), "automation.auto_merge", "false");
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");
    assert_eq!(lifecycle(&t).0, LifecycleState::AwaitingApproval);
    assert!(steps(&t).contains(&"merge_approval=pending".to_owned()));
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
    set(&t.f.db.lock().unwrap(), "automation.auto_merge", "false");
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

/// A branch that is gone when you are asked, and back with something else after your yes.
#[test]
fn a_branch_nobody_could_read_is_never_merged_on_that_yes() {
    let t = setup();
    set(&t.f.db.lock().unwrap(), "automation.auto_merge", "false");
    let dir = t.worktrees[0].to_str().unwrap();
    t.repos[0]
        .git(["-C", dir, "checkout", "--quiet", "--detach"])
        .unwrap();
    t.repos[0]
        .git(["branch", "-m", "tako/shop-1", "away"])
        .unwrap();
    run(&t);
    assert_eq!(delivery_status(&t), "awaiting_approval");
    t.repos[0]
        .git(["branch", "-m", "away", "tako/shop-1"])
        .unwrap();
    approve(&t);
    run(&t);
    assert_eq!(questions(&t), ("pending".to_owned(), 2));
    assert!(!main_has(&t.repos[0], "feature.txt"));

    t.repos[0]
        .git(["branch", "-m", "tako/shop-1", "away"])
        .unwrap();
    approve(&t);
    run(&t);
    assert!(main_has(&t.repos[0], "feature.txt"), "the commit is known");
}

/// Between your yes and the merge there is no gap either: what is merged is the approved commit.
#[test]
fn only_the_approved_commit_is_merged() {
    let t = setup();
    set(&t.f.db.lock().unwrap(), "automation.auto_merge", "false");
    run(&t);
    approve(&t);
    let tips = pipeline::tips(&t.f.db).unwrap();
    let plan = {
        let mut conn = t.f.db.lock().unwrap();
        let tx = conn.transaction().unwrap();
        pipeline::gate(&tx, &tips, now()).unwrap();
        tx.commit().unwrap();
        let due = pipeline::due(&conn).unwrap();
        pipeline::plan(&conn, due[0]).unwrap()
    };
    commit_in_worktree(&t, "late.txt");
    let done = pipeline::execute(&t.layout, &plan, &|_| {});
    assert!(done.failure.is_none());
    assert!(main_has(&t.repos[0], "feature.txt"));
    assert!(!main_has(&t.repos[0], "late.txt"));
    let kept = t.repos[0].git(["show", "tako/shop-1:late.txt"]).unwrap();
    assert_eq!(
        kept.trim(),
        "late",
        "the branch stays, with the late commit"
    );
}

#[test]
fn changes_requested_at_the_gate_opens_a_new_run() {
    let t = setup();
    set(&t.f.db.lock().unwrap(), "automation.auto_merge", "false");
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
