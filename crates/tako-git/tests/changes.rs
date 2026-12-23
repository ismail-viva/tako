//! What a stage changed: committed, uncommitted and untracked files against a commit, without
//! touching the worktree.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use tako_git::changes::{Kind, since};

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=T", "-c", "user.email=t@t"])
        .args(["-c", "core.autocrlf=false", "-C"])
        .arg(dir)
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn lists_committed_uncommitted_and_new_files() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    git(repo, &["config", "core.autocrlf", "false"]);
    std::fs::write(repo.join("keep.rs"), "a\n").unwrap();
    std::fs::write(repo.join("edit.rs"), "a\nb\n").unwrap();
    std::fs::write(repo.join("gone.rs"), "a\nb\nc\n").unwrap();
    std::fs::write(repo.join(".gitignore"), "target\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "start"]);
    let base = tako_git::branch::resolve(repo, "HEAD").unwrap();
    assert!(since(repo, &base).unwrap().is_empty());

    std::fs::write(repo.join("committed file.rs"), "x\ny\n").unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "one"]);
    std::fs::write(repo.join("edit.rs"), "a\nc\nd\n").unwrap();
    std::fs::remove_file(repo.join("gone.rs")).unwrap();
    std::fs::create_dir(repo.join("new")).unwrap();
    std::fs::write(repo.join("new/open.rs"), "1\n2").unwrap();
    std::fs::write(repo.join("logo.bin"), b"\0\x01").unwrap();
    std::fs::write(repo.join("target"), "ignored").unwrap();

    let found: Vec<_> = since(repo, &base)
        .unwrap()
        .into_iter()
        .map(|c| (c.path, c.kind, c.added, c.removed))
        .collect();
    let row = |p: &str, k, a, r| (p.to_owned(), k, a, r);
    assert_eq!(
        found,
        [
            row("committed file.rs", Kind::Added, Some(2), Some(0)),
            row("edit.rs", Kind::Modified, Some(2), Some(1)),
            row("gone.rs", Kind::Deleted, Some(0), Some(3)),
            row("logo.bin", Kind::Added, None, None),
            row("new/open.rs", Kind::Added, Some(2), Some(0)),
        ]
    );
    assert!(since(repo, "nope").is_err());
}

/// An agent can write the repo's config: git must not run the program it names for takod.
#[cfg(unix)]
#[test]
fn a_monitor_in_the_repos_config_is_not_run() {
    use std::os::unix::fs::PermissionsExt as _;
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("a.rs"), "a\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    let (ran, monitor) = (tmp.path().join("ran"), tmp.path().join("monitor.sh"));
    std::fs::write(&monitor, format!("#!/bin/sh\ntouch '{}'\n", ran.display())).unwrap();
    std::fs::set_permissions(&monitor, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(
        &repo,
        &["config", "core.fsmonitor", monitor.to_str().unwrap()],
    );
    since(&repo, "HEAD").unwrap();
    assert!(!ran.exists());
}
