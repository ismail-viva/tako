//! The commits of a work branch: its own ones only, with their messages and files, also after an
//! amend, a merge of the base branch and a move of that branch.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::Command;

use tako_git::changes::Kind;
use tako_git::commits;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args(["-c", "user.name=Nova", "-c", "user.email=t@t"])
        .args(["-c", "core.autocrlf=false", "-C"])
        .arg(dir)
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

fn commit(repo: &Path, file: &str, text: &str, message: &str) {
    std::fs::write(repo.join(file), text).unwrap();
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", message]);
}

#[test]
fn a_work_branch_lists_its_own_commits() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path();
    git(repo, &["init", "-q", "-b", "main"]);
    git(repo, &["config", "core.autocrlf", "false"]);
    commit(repo, "a.rs", "1\n", "start");
    let base = tako_git::branch::resolve(repo, "main").unwrap();
    git(repo, &["checkout", "-q", "-b", "work"]);
    let list = |without| commits::since(repo, &base, "work", without).unwrap();
    assert!(list(Some("main")).is_empty());
    let start = commits::one(repo, &base).unwrap();
    assert_eq!(
        (start.subject.as_str(), start.author.as_str()),
        ("start", "Nova")
    );
    assert!(start.parents.is_empty());

    commit(repo, "a.rs", "1\n2\n", "One\n\nWhy it is so\n- a point");
    commit(repo, "b.rs", "x\n", "Two");
    let got = list(Some("main"));
    let names: Vec<_> = got.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(names, ["Two", "One"]);
    assert_eq!(got[1].body, "Why it is so\n- a point");
    assert_eq!(got[1].parents, std::slice::from_ref(&base));
    assert_eq!(got[0].parents, std::slice::from_ref(&got[1].sha));
    let files = commits::files(repo, &got[1].sha).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(
        (files[0].path.as_str(), files[0].kind),
        ("a.rs", Kind::Modified)
    );
    assert_eq!((files[0].added, files[0].removed), (Some(1), Some(0)));
    let text = commits::diff(repo, &got[1].sha, "a.rs").unwrap();
    assert!(text.contains("\n 1\n+2\n"), "{text}");
    assert!(commits::diff(repo, &got[1].sha, "b.rs").unwrap().is_empty());
    std::fs::write(repo.join("a.rs"), "1\n").unwrap();
    std::fs::write(repo.join("new.rs"), "x\ny").unwrap();
    let now = |path| tako_git::changes::uncommitted(repo, path).unwrap();
    assert!(now("a.rs").contains("\n-2\n"));
    assert_eq!(now("new.rs"), "@@ -0,0 +1,2 @@\n+x\n+y\n");
    assert!(
        now("b.rs").ends_with("+x\n"),
        "nothing changed: its lines as they are"
    );
    git(repo, &["checkout", "-q", "a.rs"]);
    std::fs::remove_file(repo.join("new.rs")).unwrap();
    // The first commit of a repo adds everything it holds.
    assert_eq!(commits::files(repo, &base).unwrap()[0].kind, Kind::Added);

    // An amended commit is another one.
    git(repo, &["commit", "-q", "--amend", "-m", "Two, better"]);
    let now = commits::reachable(repo, &base, "work").unwrap();
    assert!(!now.contains(&got[0].sha) && now.contains(&got[1].sha));

    // main moves on, and the work takes it in: its commits aren't the work's.
    git(repo, &["checkout", "-q", "main"]);
    commit(repo, "c.rs", "c\n", "Someone else's");
    assert_eq!(
        commits::moved(repo, &base, "main", Some("work")).unwrap(),
        1
    );
    git(repo, &["checkout", "-q", "work"]);
    git(repo, &["merge", "-q", "--no-edit", "main"]);
    assert_eq!(
        commits::moved(repo, &base, "main", Some("work")).unwrap(),
        0
    );
    let got = list(Some("main"));
    assert_eq!(got.len(), 3, "the merge, and not what it brought");
    assert_eq!(got[0].parents.len(), 2);
    let files = commits::files(repo, &got[0].sha).unwrap();
    assert_eq!(files.len(), 1, "a merge against its first parent");
    assert_eq!(files[0].path, "c.rs");
    // A base branch that is gone leaves nothing out.
    assert_eq!(list(Some("gone")).len(), 4);

    assert!(commits::since(repo, &base, "no-such-branch", None).is_err());
    assert!(commits::one(repo, "--output=x").is_err());
}
