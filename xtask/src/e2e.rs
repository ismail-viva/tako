//! `cargo xtask e2e`: runs end-to-end scenarios from `tests/e2e/*.toml`.
//!
//! The scenario executor is a test (`e2e_scenarios`) selected by the
//! nextest `e2e` profile in `.config/nextest.toml`. To run one scenario,
//! xtask passes its absolute path in `TAKO_E2E_SCENARIO`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// What `cargo xtask e2e <arg>` asks for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Request {
    /// Print the scenario names.
    List,
    /// Run every scenario.
    All,
    /// Run the scenario at this path.
    One(PathBuf),
}

pub(crate) const USAGE: &str = "\
usage: cargo xtask e2e <scenario> | all | --list

  <scenario>  run tests/e2e/<scenario>.toml
  all         run every scenario
  --list      list the scenarios";

/// The folder that holds the scenarios.
pub(crate) fn scenario_dir(root: &Path) -> PathBuf {
    root.join("tests").join("e2e")
}

/// Scenario names (file stems), sorted. Only top-level `*.toml` files count;
/// subfolders hold fake agent scripts.
pub(crate) fn list_scenarios(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "toml"))
                .filter_map(|path| path.file_stem().map(|s| s.to_string_lossy().into_owned()))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Turns the task's argument into a request, or explains what is wrong.
pub(crate) fn resolve(dir: &Path, arg: Option<&str>) -> Result<Request, String> {
    let names = list_scenarios(dir);
    match arg {
        None => Err(format!("no scenario given\n\n{USAGE}")),
        Some("--list" | "list") => Ok(Request::List),
        Some("all") => Ok(Request::All),
        Some(name) => {
            let name = name.strip_suffix(".toml").unwrap_or(name);
            if names.iter().any(|known| known == name) {
                Ok(Request::One(dir.join(format!("{name}.toml"))))
            } else if names.is_empty() {
                Err(format!(
                    "unknown scenario `{name}`; tests/e2e has no scenarios yet"
                ))
            } else {
                Err(format!(
                    "unknown scenario `{name}`; known scenarios: {}",
                    names.join(", ")
                ))
            }
        }
    }
}

/// The nextest command that runs the scenarios.
pub(crate) const NEXTEST_ARGS: &[&str] = &[
    "nextest",
    "run",
    "--workspace",
    "--locked",
    "--profile",
    "e2e",
];

/// Runs `cargo xtask e2e`.
/// `nextest_ready` checks, and explains, whether cargo-nextest is installed;
/// it is only called when a scenario is about to run.
pub(crate) fn run(
    root: &Path,
    cargo: &OsString,
    arg: Option<&str>,
    nextest_ready: impl FnOnce() -> bool,
) -> ExitCode {
    let dir = scenario_dir(root);
    let request = match resolve(&dir, arg) {
        Ok(request) => request,
        Err(err) => {
            eprintln!("xtask: {err}");
            return ExitCode::from(2);
        }
    };
    if request == Request::List {
        for name in list_scenarios(&dir) {
            println!("{name}");
        }
        return ExitCode::SUCCESS;
    }
    if !nextest_ready() {
        return ExitCode::FAILURE;
    }
    let mut command = Command::new(cargo);
    command.args(NEXTEST_ARGS).current_dir(root);
    match request {
        Request::List => {}
        Request::All => {
            command.env_remove("TAKO_E2E_SCENARIO");
            println!("xtask: ==> e2e: every scenario in {}", dir.display());
        }
        Request::One(path) => {
            println!("xtask: ==> e2e: {}", path.display());
            command.env("TAKO_E2E_SCENARIO", path);
        }
    }
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("xtask: e2e failed ({status})");
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("xtask: could not start cargo nextest: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Request, list_scenarios, resolve, scenario_dir};
    use crate::workspace_root;

    #[test]
    fn lists_the_scenarios_in_tests_e2e() {
        let names = list_scenarios(&scenario_dir(&workspace_root()));
        assert!(names.contains(&"fake-agent-smoke".to_owned()), "{names:?}");
        // Fake agent scripts in subfolders are not scenarios.
        assert!(!names.iter().any(|name| name.contains("smoke-agent")));
    }

    #[test]
    fn resolves_names_with_or_without_the_extension() {
        let dir = scenario_dir(&workspace_root());
        let expected = Request::One(dir.join("fake-agent-smoke.toml"));
        assert_eq!(resolve(&dir, Some("fake-agent-smoke")), Ok(expected));
        assert_eq!(
            resolve(&dir, Some("fake-agent-smoke.toml")),
            Ok(Request::One(dir.join("fake-agent-smoke.toml")))
        );
        assert_eq!(resolve(&dir, Some("all")), Ok(Request::All));
        assert_eq!(resolve(&dir, Some("--list")), Ok(Request::List));
    }

    #[test]
    fn unknown_or_missing_scenarios_are_explained() {
        let dir = scenario_dir(&workspace_root());
        let err = resolve(&dir, Some("nope")).unwrap_err();
        assert!(err.contains("unknown scenario `nope`"), "{err}");
        assert!(err.contains("fake-agent-smoke"), "{err}");
        assert!(resolve(&dir, None).unwrap_err().contains("usage"));
        let empty = resolve(&dir.join("no-such-dir"), Some("x")).unwrap_err();
        assert!(empty.contains("no scenarios yet"), "{empty}");
    }
}
