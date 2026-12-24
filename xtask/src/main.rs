//! Developer tasks for the Tako workspace, run as `cargo xtask <task>`.
//!
//! `ci` is the gate every step must pass: formatting, clippy with warnings
//! denied, the test suite under nextest, doc tests and `cargo deny`.
//! `e2e` runs end-to-end scenarios from `tests/e2e`. `bench` checks the performance budgets in
//! release (`TAKO_BENCH_SLACK` loosens the time budgets on shared CI runners). `dist` builds this
//! system's installers.

mod dist;
mod e2e;

use std::env;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

/// One command in a task, run from the workspace root.
struct Step {
    name: &'static str,
    args: &'static [&'static str],
    /// The cargo subcommand plugin this step needs, with its install hint.
    needs: Option<Tool>,
}

/// A cargo plugin that must be installed for a step to run.
#[derive(Clone, Copy)]
struct Tool {
    subcommand: &'static str,
    install: &'static str,
}

const NEXTEST: Tool = Tool {
    subcommand: "nextest",
    install: "cargo install --locked cargo-nextest",
};

const DENY: Tool = Tool {
    subcommand: "deny",
    install: "cargo install --locked cargo-deny",
};

/// The steps of `cargo xtask ci`, in order. Cheap checks run first.
const CI_STEPS: &[Step] = &[
    Step {
        name: "fmt",
        args: &["fmt", "--all", "--check"],
        needs: None,
    },
    Step {
        name: "clippy",
        args: &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--",
            "-D",
            "warnings",
        ],
        needs: None,
    },
    Step {
        name: "tests",
        // The `e2e_*` scenarios run in their own step below.
        args: &[
            "nextest",
            "run",
            "--workspace",
            "--locked",
            "-E",
            "not test(/(^|::)e2e_/)",
        ],
        needs: Some(NEXTEST),
    },
    Step {
        name: "e2e",
        args: e2e::NEXTEST_ARGS,
        needs: Some(NEXTEST),
    },
    Step {
        name: "doc tests",
        args: &["test", "--doc", "--workspace", "--locked"],
        needs: None,
    },
    Step {
        name: "deny",
        args: &["deny", "check"],
        needs: Some(DENY),
    },
];

/// The steps of `cargo xtask bench`: ignored budget tests, run in release.
const BENCH_STEPS: &[Step] = &[
    Step {
        name: "transcript search",
        args: &[
            "test",
            "--release",
            "--locked",
            "-p",
            "tako-db",
            "--test",
            "transcript_bench",
            "--",
            "--ignored",
            "--nocapture",
        ],
        needs: None,
    },
    Step {
        name: "binaries (release)",
        args: &[
            "build",
            "--release",
            "--locked",
            "-p",
            "tako-fake-agent",
            "-p",
            "tako-daemon",
            "-p",
            "tako-app",
        ],
        needs: None,
    },
    Step {
        name: "typing latency",
        args: &[
            "test",
            "--release",
            "--locked",
            "-p",
            "tako-app",
            "--bin",
            "tako-app",
            "terminal::bench",
            "--",
            "--ignored",
            "--nocapture",
        ],
        needs: None,
    },
    Step {
        name: "app searches and cold start",
        args: &[
            "test",
            "--release",
            "--locked",
            "-p",
            "tako-app",
            "--bin",
            "tako-app",
            "perf::",
            "--",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ],
        needs: None,
    },
    Step {
        name: "daemon under load",
        args: &[
            "test",
            "--release",
            "--locked",
            "-p",
            "tako-daemon",
            "--test",
            "load_bench",
            "--",
            "--ignored",
            "--nocapture",
        ],
        needs: None,
    },
];

const USAGE: &str = "\
usage: cargo xtask <task>

tasks:
  ci              run the full gate: fmt, clippy -D warnings, nextest, doc tests, cargo deny
  e2e <scenario>  run one end-to-end scenario from tests/e2e (or `all`, or `--list`)
  bench           check performance budgets in release (search, typing, cold start, daemon load)
  dist            build this system's installers into target/dist
  help            show this message";

fn main() -> ExitCode {
    let task: Option<String> = env::args().nth(1);
    match task.as_deref() {
        Some("ci") => run_steps(CI_STEPS),
        Some("e2e") => {
            let (root, cargo) = (workspace_root(), cargo_path());
            let nextest_ready = || {
                let ready = tool_installed(&cargo, &root, NEXTEST);
                if !ready {
                    eprintln!(
                        "xtask: `e2e` needs `cargo {}`, which is not installed. Install it with:\n    {}",
                        NEXTEST.subcommand, NEXTEST.install
                    );
                }
                ready
            };
            e2e::run(&root, &cargo, env::args().nth(2).as_deref(), nextest_ready)
        }
        Some("bench") => run_steps(BENCH_STEPS),
        Some("dist") => dist::run(&workspace_root(), &cargo_path()),
        Some("help" | "-h" | "--help") => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("unknown task `{other}`\n\n{USAGE}");
            ExitCode::from(2)
        }
        None => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

/// Runs each step in order and stops at the first failure.
fn run_steps(steps: &[Step]) -> ExitCode {
    let root = workspace_root();
    let cargo = cargo_path();
    let started = Instant::now();

    for step in steps {
        if let Some(tool) = step.needs
            && !tool_installed(&cargo, &root, tool)
        {
            eprintln!(
                "xtask: step `{}` needs `cargo {}`, which is not installed. Install it with:\n    {}",
                step.name, tool.subcommand, tool.install
            );
            return ExitCode::FAILURE;
        }

        println!("xtask: ==> {} (cargo {})", step.name, step.args.join(" "));
        let step_started = Instant::now();
        let status = Command::new(&cargo)
            .args(step.args)
            .current_dir(&root)
            .status();

        match status {
            Ok(status) if status.success() => {
                println!(
                    "xtask: ok  {} in {:.1}s",
                    step.name,
                    step_started.elapsed().as_secs_f64()
                );
            }
            Ok(status) => {
                eprintln!("xtask: step `{}` failed ({status})", step.name);
                return ExitCode::FAILURE;
            }
            Err(err) => {
                eprintln!("xtask: could not start cargo for `{}`: {err}", step.name);
                return ExitCode::FAILURE;
            }
        }
    }

    println!(
        "xtask: all {} steps passed in {:.1}s",
        steps.len(),
        started.elapsed().as_secs_f64()
    );
    ExitCode::SUCCESS
}

/// The cargo that launched us, so the pinned toolchain is used throughout.
fn cargo_path() -> OsString {
    env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"))
}

/// The workspace root: the parent of this crate's manifest directory.
fn workspace_root() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .map_or_else(|| manifest_dir.to_path_buf(), Path::to_path_buf)
}

/// Whether `cargo <subcommand> --version` runs successfully.
fn tool_installed(cargo: &OsString, root: &Path, tool: Tool) -> bool {
    Command::new(cargo)
        .args([tool.subcommand, "--version"])
        .current_dir(root)
        .output()
        .is_ok_and(|out| out.status.success())
}

#[cfg(test)]
mod tests {
    use super::{CI_STEPS, workspace_root};

    #[test]
    fn workspace_root_holds_the_workspace_manifest() {
        assert!(workspace_root().join("Cargo.toml").is_file());
        assert!(workspace_root().join("rust-toolchain.toml").is_file());
    }

    #[test]
    fn ci_runs_every_gate_step_in_order() {
        let names: Vec<&str> = CI_STEPS.iter().map(|step| step.name).collect();
        assert_eq!(
            names,
            ["fmt", "clippy", "tests", "e2e", "doc tests", "deny"]
        );
    }

    #[test]
    fn clippy_denies_warnings_on_all_targets() {
        let clippy = CI_STEPS
            .iter()
            .find(|step| step.name == "clippy")
            .map(|step| step.args)
            .unwrap_or_default();
        assert!(clippy.contains(&"--all-targets"));
        assert!(clippy.ends_with(&["--", "-D", "warnings"]));
    }
}
