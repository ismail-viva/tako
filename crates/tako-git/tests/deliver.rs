//! Delivery (step 5.5): a task branch merges into a copy of the default branch, which moves
//! only when the candidate lands; a conflict changes nothing; a moved branch refuses to land.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use tako_git::branch;
use tako_git::merge::{Delivery, prepare_delivery};
use tako_git::worktree::{Layout, TaskRepo};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=T", "-c", "user.email=t@t", "-C"])
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn commit(dir: &Path, file: &str, text: &str, msg: &str) {
    std::fs::write(dir.join(file), text).unwrap();
    git(dir, &["add", "--", file]);
    git(dir, &["commit", "-q", "-m", msg]);
}

/// A repo on `main` with a task branch that adds `feature`, and `main` moved on since.
fn setup(dir: &Path, task_branch: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    git(dir, &["config", "user.name", "T"]);
    git(dir, &["config", "user.email", "t@t"]);
    commit(dir, "README", "one\n", "start");
    git(dir, &["branch", task_branch]);
    git(dir, &["checkout", "-q", task_branch]);
    commit(dir, "feature", "csv\n", "feature");
    git(dir, &["checkout", "-q", "main"]);
    commit(dir, "other", "x\n", "other");
}

#[test]
fn a_candidate_lands_only_when_asked() {
    let tmp = tempfile::tempdir().unwrap();
    let be = tmp.path().join("be");
    let tb = branch::task_branch("SHOP-1", "Export").unwrap();
    setup(&be, &tb);
    let layout = Layout::new(tmp.path().join("wt"));
    let task = TaskRepo {
        repo: &be,
        workspace: "be",
        key: "SHOP-1",
        task_branch: &tb,
    };
    let before = git(&be, &["rev-parse", "main"]);
    let Delivery::Ready(c) = prepare_delivery(&layout, task, "main", None).unwrap() else {
        panic!("conflict")
    };
    assert_eq!(c.base, before);
    assert_ne!(c.commit, before);
    assert!(c.dir.join("feature").exists(), "the merge is checked out");
    assert_eq!(
        git(&be, &["rev-parse", "main"]),
        before,
        "main hasn't moved"
    );

    // main is checked out in the main checkout, so its files follow.
    c.land(&be).unwrap();
    c.discard(&be).unwrap();
    assert!(!c.dir.exists());
    assert_eq!(git(&be, &["rev-parse", "main"]), c.commit);
    assert!(be.join("feature").exists());

    // Again: already merged, nothing to land.
    let Delivery::Ready(again) = prepare_delivery(&layout, task, "main", None).unwrap() else {
        panic!("conflict")
    };
    assert_eq!(again.commit, again.base);
    again.land(&be).unwrap();
    again.discard(&be).unwrap();
}

#[test]
fn a_branch_not_checked_out_moves_by_ref_and_refuses_when_moved() {
    let tmp = tempfile::tempdir().unwrap();
    let be = tmp.path().join("be");
    let tb = branch::task_branch("SHOP-2", "Export").unwrap();
    setup(&be, &tb);
    git(&be, &["checkout", "-q", "--detach"]);
    let layout = Layout::new(tmp.path().join("wt"));
    let task = TaskRepo {
        repo: &be,
        workspace: "be",
        key: "SHOP-2",
        task_branch: &tb,
    };
    let Delivery::Ready(c) = prepare_delivery(&layout, task, "main", None).unwrap() else {
        panic!("conflict")
    };
    // Someone moves main meanwhile: landing refuses.
    git(&be, &["branch", "-f", "main", &format!("{}~1", c.base)]);
    assert!(c.land(&be).is_err());
    git(&be, &["branch", "-f", "main", &c.base]);
    c.land(&be).unwrap();
    assert_eq!(git(&be, &["rev-parse", "main"]), c.commit);
    c.discard(&be).unwrap();
}

#[test]
fn a_conflict_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let be = tmp.path().join("be");
    let tb = branch::task_branch("SHOP-3", "Export").unwrap();
    setup(&be, &tb);
    commit(&be, "feature", "json\n", "clash");
    let layout = Layout::new(tmp.path().join("wt"));
    let task = TaskRepo {
        repo: &be,
        workspace: "be",
        key: "SHOP-3",
        task_branch: &tb,
    };
    let before = git(&be, &["rev-parse", "main"]);
    let got = prepare_delivery(&layout, task, "main", None).unwrap();
    assert_eq!(
        got,
        Delivery::Conflict {
            files: vec!["feature".into()]
        }
    );
    assert_eq!(git(&be, &["rev-parse", "main"]), before);
    assert!(!layout.task_dir("SHOP-3").join(".deliver-be").exists());
}
