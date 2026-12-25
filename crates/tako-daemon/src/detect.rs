//! What Tako finds in a repository by itself, so a project needs no setup: the command that
//! checks a merge. It only looks at files at the repository's top and runs nothing.

use std::path::Path;

use anyhow::Result;
use rusqlite::Connection;
use serde_json::Value;
use tako_config::lookup::{self, Context};

/// The `verify.command` that says a workspace has nothing to run.
pub(crate) const NONE: &str = "none";

/// A command Tako found and the file it found it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) command: String,
    pub(crate) from: String,
}

/// `line` as one command: it has more than one step, and a verify command never gets a shell of
/// Tako's own.
fn steps(line: &str) -> String {
    if cfg!(windows) {
        format!("cmd /c \"{line}\"")
    } else {
        format!("sh -c '{line}'")
    }
}

/// The command that checks a merge in the repository at `dir`: from `Cargo.toml`,
/// `package.json`, `pyproject.toml` (or `pytest.ini`), `go.mod`, or a Makefile with a `test`
/// target. A merge is checked in a fresh checkout, so a Node project installs its packages first.
pub(crate) fn verify(dir: &Path) -> Option<Found> {
    let has = |name: &str| dir.join(name).is_file();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    let found = |command: String, from: &str| {
        Some(Found {
            command,
            from: from.to_owned(),
        })
    };
    if has("Cargo.toml") {
        return found("cargo test".into(), "Cargo.toml");
    }
    if has("package.json") {
        let json: Value = serde_json::from_str(&read("package.json")).unwrap_or(Value::Null);
        let test = json["scripts"]["test"].as_str().unwrap_or_default();
        // What `npm init` writes when there are no tests.
        if !test.trim().is_empty() && !test.contains("no test specified") {
            let line = if has("pnpm-lock.yaml") {
                "pnpm install --frozen-lockfile && pnpm test"
            } else if has("yarn.lock") {
                "yarn install --frozen-lockfile && yarn test"
            } else if has("bun.lock") || has("bun.lockb") {
                "bun install --frozen-lockfile && bun run test"
            } else if has("package-lock.json") {
                "npm ci && npm test"
            } else {
                "npm install && npm test"
            };
            return found(steps(line), "package.json");
        }
    }
    let pyproject = read("pyproject.toml");
    let python = has("pytest.ini")
        || pyproject.contains("pytest")
        || (has("pyproject.toml") && (dir.join("tests").is_dir() || dir.join("test").is_dir()));
    if python {
        let command = if has("uv.lock") {
            "uv run pytest".to_owned()
        } else if has("poetry.lock") {
            steps("poetry install && poetry run pytest")
        } else {
            "pytest".to_owned()
        };
        let from = if has("pytest.ini") {
            "pytest.ini"
        } else {
            "pyproject.toml"
        };
        return found(command, from);
    }
    if has("go.mod") {
        return found("go test ./...".into(), "go.mod");
    }
    for name in ["Makefile", "makefile", "GNUmakefile"] {
        if read(name).lines().any(|l| {
            l.strip_prefix("test")
                .is_some_and(|rest| rest.trim_start().starts_with(':') && !rest.contains(":="))
        }) {
            return found("make test".into(), name);
        }
    }
    None
}

/// The command that checks a merge in a workspace: the one that is set, else the one found in
/// its repository at `dir`. `None` when there is neither.
///
/// # Errors
///
/// A database error.
pub(crate) fn verify_for(c: &Connection, ctx: Context, dir: &Path) -> Result<Option<String>> {
    let set = lookup::get(c, "verify.command", ctx)?.value;
    let set = set.as_str().unwrap_or_default().trim();
    if !set.is_empty() {
        return Ok(Some(set.to_owned()));
    }
    Ok(verify(dir).map(|f| f.command))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn repo(files: &[(&str, &str)]) -> Option<String> {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        verify(dir.path()).map(|f| f.command)
    }

    #[test]
    fn the_check_command_comes_from_the_repository() {
        assert_eq!(repo(&[]), None);
        assert_eq!(repo(&[("Cargo.toml", "")]).unwrap(), "cargo test");
        assert_eq!(repo(&[("go.mod", "")]).unwrap(), "go test ./...");
        let node = r#"{"scripts": {"test": "vitest run"}}"#;
        assert!(
            repo(&[("package.json", node)])
                .unwrap()
                .contains("npm install && npm test")
        );
        assert!(
            repo(&[("package.json", node), ("pnpm-lock.yaml", "")])
                .unwrap()
                .contains("pnpm test")
        );
        let empty = r#"{"scripts": {"test": "echo \"Error: no test specified\" && exit 1"}}"#;
        assert_eq!(repo(&[("package.json", empty)]), None);
        let py = "[tool.pytest.ini_options]\n";
        assert_eq!(repo(&[("pyproject.toml", py)]).unwrap(), "pytest");
        assert_eq!(
            repo(&[("pyproject.toml", py), ("uv.lock", "")]).unwrap(),
            "uv run pytest"
        );
        assert_eq!(repo(&[("pyproject.toml", "[project]\n")]), None);
        assert_eq!(
            repo(&[("Makefile", "test: build\n\tgo\n")]).unwrap(),
            "make test"
        );
        assert_eq!(repo(&[("Makefile", "tests:\n\ttrue\ntest := x\n")]), None);
    }

    #[test]
    fn a_found_command_splits_into_a_program_and_its_words() {
        for f in [steps("npm ci && npm test"), "cargo test".to_owned()] {
            let words = crate::orchestrator::delivery::argv(&f).unwrap();
            assert!(words.len() >= 2, "{words:?}");
        }
    }
}
