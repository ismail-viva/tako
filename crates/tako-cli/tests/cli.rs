//! Step 2.6: the user CLI against a real takod. Each test has its own TAKO_HOME; the daemon
//! starts on the first command and is killed (by pid) when the test's `Env` drops.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::Once;

use assert_cmd::Command;
use serde_json::Value;

struct Env {
    home: tempfile::TempDir,
    repos: tempfile::TempDir,
}

fn takod() -> PathBuf {
    static BUILD: Once = Once::new();
    let tako = assert_cmd::cargo::cargo_bin("tako");
    let takod = tako.with_file_name(format!("takod{}", std::env::consts::EXE_SUFFIX));
    BUILD.call_once(|| {
        if !takod.exists() {
            let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
            let ok = Process::new(cargo)
                .args(["build", "-p", "tako-daemon", "--bin", "takod"])
                .status()
                .unwrap()
                .success();
            assert!(ok, "building takod");
        }
    });
    takod
}

impl Env {
    fn new() -> Self {
        let _ = takod();
        Self {
            home: tempfile::tempdir().unwrap(),
            repos: tempfile::tempdir().unwrap(),
        }
    }

    fn tako(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(assert_cmd::cargo::cargo_bin("tako"));
        cmd.args(args)
            .env("TAKO_HOME", self.home.path())
            .env("TAKO_DAEMON", takod())
            .env(
                "PATH",
                tako_testkit::path_without_agents(&self.home.path().join("stubs")).unwrap(),
            )
            .env_remove("TAKO_TOKEN")
            .env_remove("TAKO_SESSION_ID")
            .env_remove("EDITOR")
            .env_remove("VISUAL")
            .timeout(std::time::Duration::from_secs(60));
        cmd
    }

    /// Runs `tako args` and answers its stdout; it must succeed.
    fn ok(&self, args: &[&str]) -> String {
        let out = self.tako(args).assert().success().get_output().clone();
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut all = vec!["--json"];
        all.extend_from_slice(args);
        serde_json::from_str(&self.ok(&all)).unwrap()
    }

    fn repo(&self, name: &str) -> PathBuf {
        let path = self.repos.path().join(name);
        std::fs::create_dir(&path).unwrap();
        assert!(
            Process::new("git")
                .arg("init")
                .arg("-q")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        path
    }
}

impl Drop for Env {
    fn drop(&mut self) {
        let Ok(pid) = std::fs::read_to_string(self.home.path().join("takod.pid")) else {
            return;
        };
        let pid = pid.trim();
        #[cfg(unix)]
        let _ = Process::new("kill").arg(pid).status();
        #[cfg(windows)]
        let _ = Process::new("taskkill").args(["/F", "/PID", pid]).status();
    }
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn help_for_every_command() {
    let env = Env::new();
    let all: &[&[&str]] = &[
        &[],
        &["project"],
        &["project", "list"],
        &["project", "create"],
        &["project", "update"],
        &["project", "archive"],
        &["workspace"],
        &["workspace", "list"],
        &["workspace", "add"],
        &["agent"],
        &["agent", "list"],
        &["agent", "create"],
        &["agent", "update"],
        &["agent", "retire"],
        &["task", "rewrite"],
        &["config"],
        &["config", "get"],
        &["config", "set"],
        &["config", "export"],
        &["config", "import"],
        &["daemon"],
        &["daemon", "status"],
        &["daemon", "stop"],
        &["daemon", "restart"],
        &["daemon", "logs"],
        &["log"],
        &["whoami"],
        &["who"],
        &["send"],
        &["ask"],
        &["inbox"],
        &["ack"],
        &["reply"],
        &["check"],
        &["check", "pass"],
        &["check", "fail"],
        &["approval"],
        &["approval", "clarify"],
        &["approval", "blocker"],
        &["task"],
        &["task", "new"],
        &["stage"],
        &["stage", "approve"],
    ];
    for args in all {
        let mut full = args.to_vec();
        full.push("--help");
        let out = env.tako(&full).assert().success().get_output().clone();
        let name = format!("help_tako_{}", args.join("_"));
        insta::assert_snapshot!(name, String::from_utf8(out.stdout).unwrap());
    }
}

/// A stand-in for tako-app that leaves a file when it is opened.
#[cfg(unix)]
fn stub_app(env: &Env) -> (PathBuf, PathBuf) {
    use std::os::unix::fs::PermissionsExt as _;
    let (app, opened) = (
        env.repos.path().join("app"),
        env.repos.path().join("opened"),
    );
    let script = format!(
        "#!/bin/sh\necho \"$#\" > '{0}.tmp'\nmv '{0}.tmp' '{0}'\n",
        p(&opened)
    );
    std::fs::write(&app, script).unwrap();
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    (app, opened)
}

#[cfg(unix)]
#[test]
fn tako_alone_opens_the_app() {
    let env = Env::new();
    let (app, opened) = stub_app(&env);
    let out = env
        .tako(&[])
        .env("TAKO_APP", &app)
        .env("DISPLAY", ":0")
        .assert()
        .success()
        .get_output()
        .clone();
    assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
    let started = std::time::Instant::now();
    while !opened.exists() {
        assert!(started.elapsed().as_secs() < 30, "the app wasn't opened");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&opened).unwrap(), "0\n");
}

#[cfg(unix)]
#[test]
fn tako_alone_opens_no_window_for_an_agent_or_a_mistake() {
    let env = Env::new();
    let (app, opened) = stub_app(&env);
    let run = |args: &[&str], vars: &[(&str, &str)]| {
        let mut cmd = env.tako(args);
        cmd.env("TAKO_APP", &app).env("DISPLAY", ":0");
        for (name, value) in vars {
            cmd.env(name, value);
        }
        let out = cmd.assert().failure().code(1).get_output().clone();
        String::from_utf8(out.stderr).unwrap()
    };
    // Inside an agent's session: the commands, as before.
    for name in ["TAKO_TOKEN", "TAKO_SESSION_ID"] {
        assert!(run(&[], &[(name, "x")]).contains("Usage: tako"));
    }
    assert!(run(&["--json"], &[]).contains("say which command"));
    let gone = env.repos.path().join("gone");
    assert!(run(&[], &[("TAKO_APP", p(&gone))]).contains("can't find tako-app"));
    assert!(run(&[], &[("TAKO_APP", "false")]).contains("didn't open"));
    #[cfg(target_os = "linux")]
    assert!(run(&[], &[("DISPLAY", ""), ("WAYLAND_DISPLAY", "")]).contains("no screen"));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!opened.exists(), "a window would have opened");
}

#[test]
fn setting_up_a_project_end_to_end() {
    let env = Env::new();
    let (be, fe) = (env.repo("be"), env.repo("fe"));
    // The daemon isn't running; the first command starts it.
    env.tako(&["daemon", "status"]).assert().failure().code(1);
    assert!(
        env.ok(&["project", "create", "name=Shop", "key_prefix=SHOP"])
            .starts_with("SHOP  Shop")
    );
    env.ok(&[
        "workspace",
        "add",
        p(&be),
        "--project",
        "SHOP",
        "--name",
        "Backend",
    ]);
    env.ok(&[
        "workspace",
        "add",
        p(&fe),
        "--project",
        "SHOP",
        "--name",
        "Frontend",
    ]);
    for (name, code) in [
        ("Nova", "nova"),
        ("Atlas", "atlas"),
        ("Pixel", "pixel"),
        ("Rune", "rune"),
        ("Echo", "echo"),
    ] {
        env.ok(&[
            "agent",
            "create",
            &format!("name={name}"),
            &format!("code_name={code}"),
            "role=developer",
            "rank=1",
            "cli_adapter_id=claude",
            "default_worktree_mode=shared",
        ]);
    }
    assert_eq!(
        env.json(&["agent", "list"]).as_array().unwrap().len(),
        11,
        "with the six built-in ones"
    );
    let ws = env.json(&["workspace", "list", "--project", "SHOP"]);
    let codes: Vec<&str> = ws
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["short_code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["bac", "fro"]);
    let status = env.json(&["daemon", "status"]);
    assert_eq!(status["running"], true);
    // An update and an archive by natural key.
    env.ok(&["project", "update", "SHOP", "description=A shop"]);
    assert_eq!(env.json(&["project", "list"])[0]["description"], "A shop");
    env.ok(&["agent", "retire", "echo"]);
    env.ok(&["project", "archive", "SHOP"]);
    assert!(!env.json(&["project", "list"])[0]["archived_at"].is_null());
}

#[test]
fn config_round_trips_and_dry_run_shows_changes() {
    let env = Env::new();
    let file = env.repos.path().join("config.toml");
    std::fs::write(&file, env.ok(&["config", "export"])).unwrap();
    assert_eq!(env.ok(&["config", "import", p(&file)]).trim(), "no changes");

    let edited = std::fs::read_to_string(&file).unwrap().replace(
        "\"automation.max_parallel_tasks\" = 2",
        "\"automation.max_parallel_tasks\" = 4",
    );
    assert_ne!(edited, std::fs::read_to_string(&file).unwrap());
    std::fs::write(&file, edited).unwrap();
    let dry = env.ok(&["config", "import", p(&file), "--dry-run"]);
    assert!(dry.contains('~'), "{dry}");
    assert!(
        env.ok(&["config", "get", "automation.max_parallel_tasks"])
            .starts_with('2'),
        "dry run wrote"
    );
    env.ok(&["config", "import", p(&file)]);
    assert!(
        env.ok(&["config", "get", "automation.max_parallel_tasks"])
            .starts_with('4')
    );
    assert_eq!(env.ok(&["config", "import", p(&file)]).trim(), "no changes");

    // config set/get with --json, and a bad value.
    env.ok(&["config", "set", "automation.max_parallel_tasks", "6"]);
    let got = env.json(&["config", "get", "automation.max_parallel_tasks"]);
    assert_eq!(
        (got["value"].clone(), got["from"].clone()),
        (6.into(), "global".into())
    );
    env.tako(&["config", "set", "automation.max_parallel_tasks", "lots"])
        .assert()
        .failure()
        .code(1);
    // A broken file is refused and changes nothing.
    std::fs::write(&file, "version = 1\n[settings]\n\"no.such\" = 1\n").unwrap();
    env.tako(&["config", "import", p(&file)])
        .assert()
        .failure()
        .code(1);
    env.tako(&["config", "import", "/no/such/file.toml"])
        .assert()
        .failure()
        .code(1);
}

#[test]
fn json_output_and_exit_codes() {
    let env = Env::new();
    // Usage errors, bad fields, and unknown names all exit 1.
    env.tako(&["bogus"]).assert().failure().code(1);
    env.tako(&["project", "create"]).assert().failure().code(1);
    env.tako(&["project", "create", "nope"])
        .assert()
        .failure()
        .code(1);
    env.tako(&["project", "create", "name=A", "key_prefix=lower"])
        .assert()
        .failure()
        .code(1);
    env.tako(&["project", "create", "name=A", "key_prefix=A", "colour=red"])
        .assert()
        .failure()
        .code(1);
    env.tako(&["project", "archive", "NOPE"])
        .assert()
        .failure()
        .code(1);
    env.tako(&[
        "workspace",
        "add",
        p(env.repos.path()),
        "--project",
        "NOPE",
        "--name",
        "x",
    ])
    .assert()
    .failure()
    .code(1);
    // --help and --version exit 0.
    env.tako(&["--version"]).assert().success();
    // Empty lists, in both forms.
    assert_eq!(env.ok(&["project", "list"]).trim(), "no project rows");
    assert_eq!(env.json(&["project", "list"]), Value::Array(vec![]));
    // JSON rows carry the row.
    let made = env.json(&[
        "project",
        "create",
        "name=Shop",
        "key_prefix=SHOP",
        "max_parallel_tasks=3",
    ]);
    assert_eq!(made["key_prefix"], "SHOP");
    let got = env.json(&[
        "config",
        "get",
        "automation.max_parallel_tasks",
        "--project",
        "SHOP",
    ]);
    assert_eq!(
        (got["value"].clone(), got["from"].clone()),
        (3.into(), "project".into())
    );
    // A duplicate key prefix is refused.
    env.tako(&["project", "create", "name=B", "key_prefix=SHOP"])
        .assert()
        .failure()
        .code(1);
    // Two scopes at once is a usage error.
    env.tako(&["config", "get", "x", "--project", "SHOP", "--agent", "nova"])
        .assert()
        .failure()
        .code(1);
}

#[test]
fn daemon_status_restart_and_logs() {
    let env = Env::new();
    let off = env
        .tako(&["--json", "daemon", "status"])
        .assert()
        .failure()
        .code(1)
        .get_output()
        .clone();
    assert_eq!(
        serde_json::from_slice::<Value>(&off.stdout).unwrap()["running"],
        false
    );

    env.ok(&["project", "list"]); // starts it
    let status = env.json(&["daemon", "status"]);
    assert_eq!(status["running"], true);
    let pid = status["pid"].as_str().unwrap().to_owned();
    assert!(
        env.ok(&["daemon", "status"])
            .contains(&format!("pid {pid}"))
    );

    assert_eq!(env.json(&["daemon", "restart"])["restarted"], true);
    let after = env.json(&["daemon", "status"]);
    assert_eq!(after["running"], true);
    assert_ne!(after["pid"].as_str().unwrap(), pid, "a new process");

    let logs = env.ok(&["daemon", "logs", "-n", "5"]);
    assert!(logs.contains("takod"), "{logs}");
    assert!(logs.lines().count() <= 5);
    assert!(env.json(&["daemon", "logs"])["lines"].is_array());

    assert_eq!(env.json(&["daemon", "stop"])["stopped"], true);
    env.tako(&["daemon", "status"]).assert().failure().code(1);
    assert!(env.ok(&["daemon", "stop"]).contains("wasn't running"));
}

/// A database an earlier build made is named, with what to do about it, and left alone.
#[test]
fn a_database_from_an_earlier_build_says_what_to_do() {
    let env = Env::new();
    let db = env.home.path().join("tako.db");
    let old = rusqlite::Connection::open(&db).unwrap();
    old.execute_batch("CREATE TABLE task (id TEXT); PRAGMA user_version = 33")
        .unwrap();
    drop(old);
    let bytes = std::fs::read(&db).unwrap();

    let out = env
        .tako(&["project", "list"])
        .assert()
        .failure()
        .get_output()
        .clone();
    let said = String::from_utf8(out.stderr).unwrap();
    assert!(
        said.contains("tako.db was made by an earlier build of Tako") && said.contains("delete"),
        "{said}"
    );
    assert_eq!(std::fs::read(&db).unwrap(), bytes);
}

#[test]
fn agent_mode_needs_a_real_token() {
    let env = Env::new();
    // Starts the daemon as the user.
    env.ok(&["project", "list"]);
    let forged = "0".repeat(64);
    env.tako(&["whoami"])
        .env("TAKO_TOKEN", &forged)
        .env("TAKO_SESSION_ID", "01JXXXXXXXXXXXXXXXXXXXXXXX")
        .assert()
        .code(4);
    env.tako(&["who", "--all"])
        .env("TAKO_TOKEN", &forged)
        .assert()
        .code(4);
    env.tako(&["send", "@task", "hello"])
        .env("TAKO_TOKEN", &forged)
        .assert()
        .code(4);
    // A forged token never falls back to the user, even for setup commands.
    env.tako(&["project", "list"])
        .env("TAKO_TOKEN", &forged)
        .assert()
        .code(4);
    // Without a token, agent mode refuses before connecting.
    let out = env.tako(&["whoami"]).assert().code(1).get_output().clone();
    assert!(String::from_utf8_lossy(&out.stderr).contains("TAKO_TOKEN is not set"));
}
