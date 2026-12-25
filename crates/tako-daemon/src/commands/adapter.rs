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

/// The logo column: not part of the row type, so the shipped rows' hashes stay as they are.
const LOGO: &str = "logo";
/// The image types a logo can be.
const LOGO_TYPES: &[&str] = &["png", "jpg", "jpeg", "webp", "svg"];

pub(super) fn create(c: &Connection, mut p: CreateParams) -> Result<(Value, Vec<Change>)> {
    let logo = p.fields.remove(LOGO);
    let mut allow = vec!["code"];
    allow.extend_from_slice(EDIT);
    let r = checked(insert::<CliAdapter>(c, &p.fields, &allow)?)?;
    set_logo(c, &r.id.to_string(), logo.as_ref())?;
    done(&r, entry(&r, "cli_adapter.created"))
}

pub(super) fn update(c: &Connection, mut p: UpdateParams) -> Result<(Value, Vec<Change>)> {
    let logo = p.fields.remove(LOGO);
    let r = checked(update_row::<CliAdapter>(c, &p.id, &p.fields, EDIT)?)?;
    set_logo(c, &r.id.to_string(), logo.as_ref())?;
    done(&r, entry(&r, "cli_adapter.updated"))
}

/// Stores `logo` when the call names one: null clears it, text must be a plain image file name
/// (the app keeps the files; a path or anything else is refused).
fn set_logo(c: &Connection, id: &str, logo: Option<&Value>) -> Result<()> {
    let name = match logo {
        None => return Ok(()),
        Some(Value::Null) => None,
        Some(Value::String(name)) if logo_name_ok(name) => Some(name.as_str()),
        Some(other) => return Err(anyhow!("{other} isn't a logo file name")),
    };
    c.execute(
        "UPDATE cli_adapter SET logo = ?2 WHERE id = ?1",
        rusqlite::params![id, name],
    )?;
    Ok(())
}

/// A file name with nothing of a path in it and an image type.
fn logo_name_ok(name: &str) -> bool {
    let plain = !name.is_empty()
        && name.len() <= 96
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    let kind = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    plain && kind.is_some_and(|k| LOGO_TYPES.contains(&k.as_str()))
}

/// The setup rows of `cli_adapter`, each with its `logo`, where its program is on `PATH`
/// (`installed_at`) and, for a built-in, the columns as Tako ships them (`shipped`).
pub(super) fn list(c: &Connection, rows: Value) -> Result<Value> {
    let mut stmt = c.prepare("SELECT id, logo FROM cli_adapter WHERE logo IS NOT NULL")?;
    let logos: std::collections::HashMap<String, String> = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let shipped = seed::shipped_cli_adapters()?;
    let Value::Array(mut rows) = rows else {
        return Ok(rows);
    };
    for row in &mut rows {
        let text = |key: &str| {
            row.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };
        let (id, code, launch) = (text("id"), text("code"), text("launch_cmd"));
        let program = tako_adapters::render::words(&launch, "launch_cmd")
            .ok()
            .and_then(|w| w.into_iter().next());
        let at = program.as_deref().and_then(find);
        row[LOGO] = json!(logos.get(&id));
        row["installed_at"] = json!(at.map(|p| p.display().to_string()));
        if let Some(s) = shipped.iter().find(|s| s.code == code) {
            use tako_db::repo::Row as _;
            let columns = CliAdapter::COLUMNS.iter().zip(s.values());
            let fields: serde_json::Map<String, Value> = columns
                .map(|(column, value)| {
                    let v = match value {
                        rusqlite::types::Value::Text(t) => json!(t),
                        rusqlite::types::Value::Integer(i) => json!(i),
                        _ => Value::Null,
                    };
                    ((*column).to_owned(), v)
                })
                .collect();
            row["shipped"] = Value::Object(fields);
        }
    }
    Ok(Value::Array(rows))
}

pub(super) fn reset(c: &Connection, p: &AdapterCodeParams) -> Result<(Value, Vec<Change>)> {
    seed::reset(c, Builtin::CliAdapter(&p.code))?;
    c.execute(
        "UPDATE cli_adapter SET logo = NULL WHERE code = ?1",
        [&p.code],
    )?;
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
    let mut cmd = Command::new(&path);
    tako_git::hide_own_vars(&mut cmd);
    let child = cmd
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

/// The program of a launch command.
pub(super) fn program_of(launch: &str) -> Option<String> {
    tako_adapters::render::words(launch, "launch_cmd")
        .ok()?
        .into_iter()
        .next()
}

/// Checks that the CLI `agent` runs on is on this machine.
///
/// # Errors
///
/// When it isn't, with what to do about it.
pub(crate) fn there(c: &Connection, agent: tako_core::ids::AgentId) -> Result<()> {
    let (who, cli, launch): (String, String, String) = c.query_row(
        "SELECT a.name, x.name, x.launch_cmd FROM agent a
         JOIN cli_adapter x ON x.id = a.cli_adapter_id WHERE a.id = ?1",
        [agent.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let Some(program) = program_of(&launch) else {
        return Ok(());
    };
    if find(&program).is_none() {
        anyhow::bail!(
            "{cli} isn't on this machine: Tako looked for `{program}` on your PATH. Install it, or \
             give {who} another CLI in Agents"
        );
    }
    Ok(())
}

/// `program` as given when it has a path, else the first match on `PATH`.
pub(super) fn find(program: &str) -> Option<PathBuf> {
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
    use super::{logo_name_ok, run_version};

    #[test]
    fn a_logo_is_a_plain_image_file_name() {
        for ok in ["claude-1a2b3c.png", "my_cli.SVG", "a.webp"] {
            assert!(logo_name_ok(ok), "{ok}");
        }
        for bad in [
            "",
            "logo",
            "../x.png",
            "a/b.png",
            "C:\\x.png",
            ".hidden.png",
            "x.exe",
            "x .png",
        ] {
            assert!(!logo_name_ok(bad), "{bad}");
        }
    }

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
