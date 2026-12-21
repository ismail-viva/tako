//! A task across two repos: the task branch and its worktree per workspace, commit detection
//! and cleanup.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use tako_git::branch;
use tako_git::watch::CommitWatch;
use tako_git::worktree::{self, Layout, TaskRepo};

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

fn repo(dir: &Path) -> String {
    std::fs::create_dir_all(dir).unwrap();
    git(dir, &["init", "-q", "-b", "main"]);
    commit(dir, "README", "one\ntwo\n", "start");
    git(dir, &["rev-parse", "HEAD"])
}

#[test]
fn a_task_across_two_repos() {
    let tmp = tempfile::tempdir().unwrap();
    let be = tmp.path().join("be");
    let web = tmp.path().join("web");
    let be_base = repo(&be);
    let web_base = repo(&web);
    // The default branch moves on after the task's base commit.
    commit(&be, "later", "x", "later");
    let layout = Layout::new(tmp.path().join("wt"));
    let tb = branch::task_branch("SHOP-1", "Fix login").unwrap();
    assert_eq!(branch::create(&be, &tb, &be_base).unwrap(), be_base);
    assert_eq!(branch::create(&web, &tb, &web_base).unwrap(), web_base);
    // Again is fine.
    branch::create(&be, &tb, &be_base).unwrap();
    let be_t = TaskRepo {
        repo: &be,
        workspace: "be",
        key: "SHOP-1",
        task_branch: &tb,
    };
    let web_t = TaskRepo {
        repo: &web,
        workspace: "web",
        key: "SHOP-1",
        task_branch: &tb,
    };

    // One checkout of the task branch per workspace, shared by the track's agents.
    let be_wt = worktree::prepare(&layout, be_t).unwrap();
    let web_wt = worktree::prepare(&layout, web_t).unwrap();
    assert_eq!(be_wt.path, layout.shared_path("SHOP-1", "be"));
    assert_eq!(be_wt.branch, tb);
    assert!(
        !be_wt.path.join("later").exists(),
        "starts at the base commit"
    );
    assert_ne!(be_wt.path, web_wt.path);
    // Asking again finds the same checkout.
    assert_eq!(worktree::prepare(&layout, be_t).unwrap(), be_wt);

    // Commit detection.
    let mut watch = CommitWatch::from(be_base.clone());
    commit(&be_wt.path, "README", "one\nnova\n", "nova edits");
    let seen = watch.poll(&be_wt.path).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].subject, "nova edits");
    assert_eq!(seen[0].files, ["README"]);
    assert!(watch.poll(&be_wt.path).unwrap().is_empty());
    commit(&be_wt.path, "kai.txt", "k", "kai adds");
    let task_files = git(&be, &["ls-tree", "--name-only", &tb]);
    assert!(
        task_files.contains("kai.txt"),
        "commits land on the task branch"
    );

    // Cleanup after delivery: a dirty worktree stays, the task branch stays.
    std::fs::write(web_wt.path.join("wip"), "w").unwrap();
    let be_done = worktree::cleanup(&layout, be_t).unwrap();
    assert_eq!(be_done.removed.len(), 1);
    assert!(branch::exists(&be, &tb).unwrap(), "the task branch stays");
    let web_done = worktree::cleanup(&layout, web_t).unwrap();
    assert_eq!((web_done.removed.len(), web_done.dirty.len()), (0, 1));
    std::fs::remove_file(web_wt.path.join("wip")).unwrap();
    let web_done = worktree::cleanup(&layout, web_t).unwrap();
    assert_eq!(web_done.removed.len(), 1);
    assert!(!layout.task_dir("SHOP-1").exists());
    assert_eq!(worktree::list(&be).unwrap().len(), 1);
}

#[test]
fn refuses_a_taken_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let be = tmp.path().join("be");
    let base = repo(&be);
    let layout = Layout::new(tmp.path().join("wt"));
    let tb = branch::task_branch("SHOP-2", "x").unwrap();
    branch::create(&be, &tb, &base).unwrap();
    std::fs::create_dir_all(layout.shared_path("SHOP-2", "be")).unwrap();
    let t = TaskRepo {
        repo: &be,
        workspace: "be",
        key: "SHOP-2",
        task_branch: &tb,
    };
    assert!(matches!(
        worktree::prepare(&layout, t),
        Err(tako_git::GitError::PathInUse(_))
    ));
    assert!(matches!(
        branch::create(&be, "bad..name", &base),
        Err(tako_git::GitError::BadName(_))
    ));
}
