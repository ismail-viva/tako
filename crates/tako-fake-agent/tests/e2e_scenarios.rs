//! Executor for the end-to-end scenarios in `tests/e2e/*.toml` (step 0.3
//! skeleton: fake agents as child processes). `cargo xtask e2e <name>` sets
//! `TAKO_E2E_SCENARIO` to run one scenario; otherwise every scenario runs.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use tako_testkit::{TestProcess, temp_dir};

const AGENT: &str = env!("CARGO_BIN_EXE_tako-fake-agent");

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    description: String,
    #[serde(default)]
    agent: Vec<AgentRun>,
}

/// Only a scenario's `kind`: `daemon` scenarios run in tako-daemon's
/// `e2e_daemon_scenarios`, everything else here.
#[derive(Debug, Deserialize)]
struct Kind {
    kind: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentRun {
    script: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    input: Vec<String>,
    expect_exit: Option<i32>,
    #[serde(default)]
    expect_crash: bool,
    #[serde(default)]
    expect_stdout: Vec<String>,
    #[serde(default)]
    expect_stderr: Vec<String>,
    expect_transcript_lines: Option<usize>,
    #[serde(default = "default_timeout_secs")]
    timeout_secs: u64,
}

fn default_timeout_secs() -> u64 {
    30
}

fn scenario_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/e2e")
}

fn scenarios() -> Vec<PathBuf> {
    if let Some(one) = std::env::var_os("TAKO_E2E_SCENARIO") {
        return vec![PathBuf::from(one)];
    }
    let Ok(entries) = std::fs::read_dir(scenario_dir()) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    found.sort();
    found
}

#[test]
fn e2e_scenarios() {
    let scenarios = scenarios();
    assert!(!scenarios.is_empty(), "no scenarios in tests/e2e");
    let failures: Vec<String> = scenarios
        .iter()
        .filter_map(|path| run_scenario(path).err())
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

fn run_scenario(path: &Path) -> Result<(), String> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let fail = |msg: String| format!("scenario {name}: {msg}");
    let text = std::fs::read_to_string(path).map_err(|err| fail(err.to_string()))?;
    let kind: Kind = toml::from_str(&text).map_err(|err| fail(err.to_string()))?;
    if kind.kind.as_deref() == Some("daemon") {
        return Ok(());
    }
    let scenario: Scenario = toml::from_str(&text).map_err(|err| fail(err.to_string()))?;
    if scenario.description.trim().is_empty() || scenario.agent.is_empty() {
        return Err(fail(
            "needs a description and at least one [[agent]]".to_owned(),
        ));
    }
    let base = path.parent().unwrap_or_else(|| Path::new("."));
    for (index, run) in scenario.agent.iter().enumerate() {
        run_agent(base, run).map_err(|msg| fail(format!("agent {}: {msg}", index + 1)))?;
    }
    println!("scenario {name}: ok ({})", scenario.description);
    Ok(())
}

fn run_agent(base: &Path, run: &AgentRun) -> Result<(), String> {
    let work = temp_dir().map_err(|err| err.to_string())?;
    let transcripts = work.path().join("transcripts");
    let mut command = Command::new(AGENT);
    command
        .arg("--script")
        .arg(base.join(&run.script))
        .args(&run.args)
        .current_dir(work.path());
    if run.expect_transcript_lines.is_some() {
        command
            .arg("--transcript")
            .arg(transcripts.join("{session_id}.jsonl"));
    }
    let mut agent = TestProcess::spawn(&mut command).map_err(|err| err.to_string())?;
    for line in &run.input {
        agent.send_line(line).map_err(|err| err.to_string())?;
    }
    let status = agent
        .wait_for_exit(Duration::from_secs(run.timeout_secs))
        .map_err(|err| err.to_string())?;
    let (out, err) = (agent.stdout(), agent.stderr());
    let shown = || format!("\n--- stdout ---\n{out}\n--- stderr ---\n{err}");

    if run.expect_crash {
        let crashed = !status.success() && !matches!(status.code(), Some(1..=5));
        if !crashed {
            return Err(format!("expected a crash, got {status}{}", shown()));
        }
    } else if status.code() != Some(run.expect_exit.unwrap_or(0)) {
        return Err(format!(
            "expected exit {}, got {status}{}",
            run.expect_exit.unwrap_or(0),
            shown()
        ));
    }
    for needle in &run.expect_stdout {
        if !out.contains(needle.as_str()) {
            return Err(format!("stdout lacks {needle:?}{}", shown()));
        }
    }
    for needle in &run.expect_stderr {
        if !err.contains(needle.as_str()) {
            return Err(format!("stderr lacks {needle:?}{}", shown()));
        }
    }
    if let Some(expected) = run.expect_transcript_lines {
        let lines: usize = std::fs::read_dir(&transcripts)
            .map_err(|e| format!("no transcripts: {e}"))?
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
            .map(|text| text.lines().count())
            .sum();
        if lines != expected {
            return Err(format!("expected {expected} transcript lines, got {lines}"));
        }
    }
    Ok(())
}
