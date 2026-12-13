//! Temporary git repositories.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Result, TempDir, TestkitError, io_error, temp_dir, write_file};

/// A git repository in a temporary directory, removed on drop.
///
/// It starts on branch `main` with one commit holding `README.md`. Git runs
/// with the user's global and system config ignored, so tests behave the
/// same on every machine.
#[derive(Debug)]
pub struct TempRepo {
    dir: TempDir,
}

impl TempRepo {
    /// Creates the repository and its first commit. Needs git 2.28 or later.
    pub fn new() -> Result<Self> {
        let repo = Self { dir: temp_dir()? };
        repo.git(["init", "--quiet", "--initial-branch=main"])?;
        for (key, value) in [
            ("user.name", "Tako Test"),
            ("user.email", "test@tako.invalid"),
            ("commit.gpgsign", "false"),
            ("core.autocrlf", "false"),
        ] {
            repo.git(["config", key, value])?;
        }
        repo.write_file("README.md", "# test repo\n")?;
        repo.commit_all("initial commit")?;
        Ok(repo)
    }

    /// The repository's root directory.
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Runs git in the repository with argv (never a shell) and returns its
    /// stdout with the trailing newline removed.
    pub fn git<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let args: Vec<_> = args.into_iter().collect();
        let shown = args
            .iter()
            .map(|arg| arg.as_ref().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ");
        let mut cmd = Command::new("git");
        // Inherited from a git hook, these would make git act on the real repo.
        for var in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
            "GIT_OBJECT_DIRECTORY",
        ] {
            cmd.env_remove(var);
        }
        let output = cmd
            .args(&args)
            .current_dir(self.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "GIT_CONFIG_GLOBAL",
                self.path().join(".git-no-global-config"),
            )
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .map_err(io_error(format!("running `git {shown}`")))?;
        if !output.status.success() {
            return Err(TestkitError::Git {
                args: shown,
                status: output.status.to_string(),
                stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(stdout.trim_end_matches(['\r', '\n']).to_owned())
    }

    /// Writes a file at `relative` inside the repository, creating parent
    /// directories, and returns its full path.
    pub fn write_file(
        &self,
        relative: impl AsRef<Path>,
        contents: impl AsRef<[u8]>,
    ) -> Result<PathBuf> {
        let path = self.path().join(relative);
        write_file(&path, contents)?;
        Ok(path)
    }

    /// Stages every change and commits it; returns the new HEAD's full hash.
    pub fn commit_all(&self, message: &str) -> Result<String> {
        self.git(["add", "--all"])?;
        self.git(["commit", "--quiet", "--allow-empty", "-m", message])?;
        self.head()
    }

    /// The full hash of HEAD.
    pub fn head(&self) -> Result<String> {
        self.git(["rev-parse", "HEAD"])
    }

    /// The current branch name.
    pub fn branch(&self) -> Result<String> {
        self.git(["rev-parse", "--abbrev-ref", "HEAD"])
    }
}

#[cfg(test)]
mod tests {
    use super::TempRepo;
    use crate::TestkitError;

    #[test]
    fn a_new_repo_is_on_main_with_one_commit() {
        let repo = TempRepo::new().unwrap();
        assert_eq!(repo.branch().unwrap(), "main");
        assert_eq!(repo.git(["rev-list", "--count", "HEAD"]).unwrap(), "1");
        assert_eq!(repo.git(["status", "--porcelain"]).unwrap(), "");
        assert!(repo.path().join("README.md").is_file());
    }

    #[test]
    fn commits_record_written_files() {
        let repo = TempRepo::new().unwrap();
        let first = repo.head().unwrap();
        repo.write_file("src/a.rs", "fn a() {}\n").unwrap();
        let second = repo.commit_all("add a").unwrap();
        assert_ne!(first, second);
        assert_eq!(second.len(), 40);
        assert_eq!(
            repo.git(["show", "--name-only", "--format=%s", "HEAD"])
                .unwrap(),
            "add a\n\nsrc/a.rs"
        );
        assert_eq!(
            repo.git(["log", "-1", "--format=%an"]).unwrap(),
            "Tako Test"
        );
    }

    #[test]
    fn a_failing_git_command_reports_its_stderr() {
        let repo = TempRepo::new().unwrap();
        match repo.git(["checkout", "no-such-branch"]).unwrap_err() {
            TestkitError::Git { args, stderr, .. } => {
                assert_eq!(args, "checkout no-such-branch");
                assert!(stderr.contains("no-such-branch"), "{stderr}");
            }
            other => panic!("unexpected error {other}"),
        }
    }

    #[test]
    fn repos_are_removed_on_drop() {
        let repo = TempRepo::new().unwrap();
        let path = repo.path().to_path_buf();
        drop(repo);
        assert!(!path.exists());
    }
}
