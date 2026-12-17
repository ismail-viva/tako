//! CLI adapters: create, edit, reset, checked the way sessions load them, and a test launch
//! that runs the launch command's program with `--version`. Activity records them under
//! `setting` (the data model's entity types have no adapter).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _};
use serde_json::{Value, json};
use tako_core::status::EntityType;
use tako_db::repo::{Record, cli_adapter::CliAdapter};
use tako_db::seed::{self, Builtin};
use tako_proto::setup::{AdapterCodeParams, AdapterTest, CreateParams, UpdateParams};

use super::{change, done, insert, read_back, update as update_row};
use crate::command::Change;

const EDIT: &[&str] = &[
    "name",
    "launch_cmd",
    "resume_cmd",
    "resume_strategy",
    "resume_pattern",
    "idle_pattern",
    "permission_pattern",
    "clear_pattern",
    "interrupt_keys",
    "transcript_locator",
    "transcript_format",
];

/// How long the test launch waits for `--version`.
const TEST_TIMEOUT: Duration = Duration::from_secs(5);

pub(super) fn create(c: &Connection, p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let mut allow = vec!["code"];
    allow.extend_from_slice(EDIT);
    let r = checked(insert::<CliAdapter>(c, &p.fields, &allow)?)?;
    done(&r, entry(&r, "cli_adapter.created"))
}

pub(super) fn update(c: &Connection, p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    let r = checked(update_row::<CliAdapter>(c, &p.id, &p.fields, EDIT)?)?;
    done(&r, entry(&r, "cli_adapter.updated"))
}

pub(super) fn reset(c: &Connection, p: &AdapterCodeParams) -> Result<(Value, Vec<Change>)> {
    seed::reset(c, Builtin::CliAdapter(&p.code))?;
    let r = by_code(c, &p.code)?;
    done(&r, entry(&r, "cli_adapter.reset"))
}

/// Runs the adapter's program with `--version` (argv, no shell), waiting a few seconds.
pub(super) fn test(c: &Connection, p: &AdapterCodeParams) -> Result<(Value, Vec<Change>)> {
    let r = by_code(c, &p.code)?;
    let words = tako_adapters::render::words(&r.data.launch_cmd, "launch_cmd")?;
    let program = words
        .first()
        .cloned()
        .ok_or_else(|| anyhow!("{} has an empty launch command", p.code))?;
    Ok((json!(run_version(&program)), vec![]))
}

fn run_version(program: &str) -> AdapterTest {
    let Some(path) = find(program) else {
        return AdapterTest {
            ok: false,
            program: program.to_owned(),
            path: None,
            output: format!("{program} isn't on PATH"),
        };
    };
    let shown = Some(path.display().to_string());
    let child = Command::new(&path)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            return AdapterTest {
                ok: false,
                program: program.to_owned(),
                path: shown,
                output: format!("didn't start: {e}"),
            };
        }
    };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < TEST_TIMEOUT => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return AdapterTest {
                    ok: false,
                    program: program.to_owned(),
                    path: shown,
                    output: "started, but --version didn't finish in 5 seconds".into(),
                };
            }
        }
    }
    let out = child.wait_with_output();
    let line = out
        .map(|o| {
            let text = if o.stdout.is_empty() {
                o.stderr
            } else {
                o.stdout
            };
            String::from_utf8_lossy(&text)
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("")
                .chars()
                .take(200)
                .collect::<String>()
        })
        .unwrap_or_default();
    AdapterTest {
        ok: true,
        program: program.to_owned(),
        path: shown,
        output: if line.is_empty() {
            "started".into()
        } else {
            line
        },
    }
}

/// `program` as given when it has a path, else the first match on `PATH`.
fn find(program: &str) -> Option<PathBuf> {
    let direct = Path::new(program);
    if direct.components().count() > 1 {
        return direct.is_file().then(|| direct.to_path_buf());
    }
    let exts: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(str::to_lowercase)
            .chain([String::new()])
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|dir| {
        exts.iter()
            .map(|ext| dir.join(format!("{program}{ext}")))
            .find(|p| p.is_file())
    })
}

fn by_code(c: &Connection, code: &str) -> Result<Record<CliAdapter>> {
    let id: Option<String> = c
        .query_row("SELECT id FROM cli_adapter WHERE code = ?1", [code], |r| {
            r.get(0)
        })
        .optional()?;
    let id = id.ok_or_else(|| anyhow!("no CLI adapter {code:?}"))?;
    read_back::<CliAdapter>(c, id.parse().map_err(|e| anyhow!("{e}"))?)
}

fn checked(r: Record<CliAdapter>) -> Result<Record<CliAdapter>> {
    tako_adapters::Adapter::new(&r.data)?;
    Ok(r)
}

fn entry(r: &Record<CliAdapter>, action: &'static str) -> Change {
    change(None, EntityType::Setting, action, r)
}

#[cfg(test)]
mod tests {
    use super::run_version;

    #[test]
    fn a_missing_program_is_reported() {
        let t = run_version("tako-no-such-cli-xyz");
        assert!(!t.ok);
        assert!(t.output.contains("isn't on PATH"), "{}", t.output);
    }

    #[test]
    fn a_real_program_starts() {
        // cargo is on PATH wherever these tests run.
        let t = run_version("cargo");
        assert!(t.ok, "{}", t.output);
        assert!(t.output.contains("cargo"), "{}", t.output);
    }
}
