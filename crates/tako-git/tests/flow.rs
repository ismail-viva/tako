//! A task across two repos: branches and worktrees in all three modes, merges of own branches,
//! a conflict that is reported and not resolved, commit detection and cleanup.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use tako_core::status::WorktreeMode;
use tako_git::branch;
use tako_git::merge::{MergeOutcome, merge_own};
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

    // own: one worktree and branch per agent, from the task branch.
    let nova = worktree::prepare(&layout, be_t, WorktreeMode::Own, "nova").unwrap();
    let kai = worktree::prepare(&layout, be_t, WorktreeMode::Own, "kai").unwrap();
    let zed = worktree::prepare(&layout, be_t, WorktreeMode::Own, "zed").unwrap();
    assert_eq!(nova.path, layout.own_path("SHOP-1", "be", "nova"));
    assert_eq!(nova.branch, "tako/SHOP-1-fix-login--nova");
    assert!(
        !nova.path.join("later").exists(),
        "starts at the base commit"
    );
    assert_ne!(nova.path, kai.path);
    // Asking again finds the same checkout.
    assert_eq!(
        worktree::prepare(&layout, be_t, WorktreeMode::Own, "nova").unwrap(),
        nova
    );

    // shared and shared_aware: one checkout of the task branch.
    let ada = worktree::prepare(&layout, web_t, WorktreeMode::Shared, "ada").unwrap();
    let bo = worktree::prepare(&layout, web_t, WorktreeMode::SharedAware, "bo").unwrap();
    assert_eq!(ada.path, layout.shared_path("SHOP-1", "web"));
    assert_eq!(ada.path, bo.path);
    assert_eq!(ada.branch, tb);
    let cy = worktree::prepare(&layout, web_t, WorktreeMode::Own, "cy").unwrap();

    // Commit detection.
    let mut watch = CommitWatch::from(be_base.clone());
    commit(&nova.path, "README", "one\nnova\n", "nova edits");
    commit(&kai.path, "kai.txt", "k", "kai adds");
    commit(&zed.path, "README", "one\nzed\n", "zed edits");
    let seen = watch.poll(&nova.path).unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].subject, "nova edits");
    assert_eq!(seen[0].files, ["README"]);
    assert!(watch.poll(&nova.path).unwrap().is_empty());

    // Merges into a task branch that no worktree has checked out.
    assert!(matches!(
        merge_own(&layout, be_t, &nova.branch).unwrap(),
        MergeOutcome::Merged { .. }
    ));
    assert!(matches!(
        merge_own(&layout, be_t, &kai.branch).unwrap(),
        MergeOutcome::Merged { .. }
    ));
    assert_eq!(
        merge_own(&layout, be_t, &kai.branch).unwrap(),
        MergeOutcome::UpToDate
    );
    let before = git(&be, &["rev-parse", &tb]);
    assert_eq!(
        merge_own(&layout, be_t, &zed.branch).unwrap(),
        MergeOutcome::Conflict {
            files: vec!["README".to_owned()]
        }
    );
    assert_eq!(
        git(&be, &["rev-parse", &tb]),
        before,
        "a conflict changes nothing"
    );
    let task_files = git(&be, &["ls-tree", "--name-only", &tb]);
    assert!(task_files.contains("kai.txt"));
    assert!(!layout.task_dir("SHOP-1").join(".merge-be").exists());

    // Merges in the shared worktree where the task branch is checked out.
    commit(&ada.path, "web.txt", "w", "ada adds");
    commit(&cy.path, "cy.txt", "c", "cy adds");
    let MergeOutcome::Merged { commit: merged } = merge_own(&layout, web_t, &cy.branch).unwrap()
    else {
        panic!("cy's branch merges");
    };
    assert_eq!(git(&ada.path, &["rev-parse", "HEAD"]), merged);
    assert!(ada.path.join("cy.txt").exists());
    let mut shared = CommitWatch::from(web_base);
    let mut subjects: Vec<_> = shared
        .poll(&ada.path)
        .unwrap()
        .into_iter()
        .map(|c| c.subject)
        .collect();
    // Side branches merged together have no set order between them.
    subjects.sort();
    assert_eq!(subjects, ["ada adds", "cy adds"]);

    // Cleanup on archive: zed's unmerged branch stays, a dirty worktree stays.
    std::fs::write(ada.path.join("wip"), "w").unwrap();
    let be_done = worktree::cleanup(&layout, be_t).unwrap();
    assert_eq!(be_done.removed.len(), 3);
    assert_eq!(be_done.kept_branches, std::slice::from_ref(&zed.branch));
    assert!(!branch::exists(&be, &nova.branch).unwrap());
    assert!(branch::exists(&be, &tb).unwrap(), "the task branch stays");
    let web_done = worktree::cleanup(&layout, web_t).unwrap();
    assert_eq!(web_done.removed.len(), 1);
    assert_eq!(web_done.dirty.len(), 1);
    assert!(!branch::exists(&web, &cy.branch).unwrap());
    std::fs::remove_file(ada.path.join("wip")).unwrap();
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
        worktree::prepare(&layout, t, WorktreeMode::Shared, "a"),
        Err(tako_git::GitError::PathInUse(_))
    ));
    assert!(matches!(
        branch::create(&be, "bad..name", &base),
        Err(tako_git::GitError::BadName(_))
    ));
}
