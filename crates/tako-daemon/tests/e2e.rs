//! Step 5.6: the runner for daemon scenarios in `tests/e2e/*.toml` (`kind = "daemon"`).
//!
//! Each scenario gets its own folder with `TAKO_HOME`, temp git repos and its fake agent
//! scripts, starts a real takod, and runs its steps in order: the `tako` CLI as the user,
//! waits on SQL queries against `tako.db`, gates the agents wait for, a clean daemon restart,
//! approvals answered over RPC (as the app will) and git checks. The whole scenario must finish
//! within its `time_limit_secs`. `cargo xtask e2e <name>` sets `TAKO_E2E_SCENARIO` to run one;
//! otherwise every daemon scenario runs. Scenarios of other kinds run in tako-fake-agent's
//! `e2e_scenarios`.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use tako_client::Client;
use tako_proto::PROTOCOL_VERSION;
use tako_proto::approval::{Decide, DecideParams};
use tako_proto::methods::HelloParams;
use tako_proto::setup::{
    ActivityFeed, AgentCreate, CreateParams, FeedParams, Fields, StageAction, TaskConfigure,
    TaskMove, WorkflowDuplicate, WorkflowMappingSet, WorkflowPublish, WorkflowSave,
};
use tako_proto::usage::{ReportParams, UsageReport};
use tako_testkit::{TempRepo, scaled, temp_dir, workspace_bin, write_file};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scenario {
    description: String,
    kind: String,
    #[serde(default = "default_limit")]
    time_limit_secs: u64,
    #[serde(default)]
    repo: Vec<RepoSpec>,
    /// Written into the scenario folder, placeholders filled in.
    #[serde(default)]
    files: BTreeMap<String, String>,
    #[serde(rename = "step")]
    steps: Vec<Step>,
}

fn default_limit() -> u64 {
    180
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepoSpec {
    name: String,
    /// Files committed on `main` after the first commit.
    #[serde(default)]
    files: BTreeMap<String, String>,
}

/// One step; exactly one of `tako`, `wait`, `gate`, `restart`, `decide`, `create_agent`, `feed`,
/// `usage`, `rpc` and `git` is set.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    /// `tako` CLI arguments, run as the user; must succeed.
    tako: Option<Vec<String>>,
    /// An SQL query polled until its rows print as `equals`.
    wait: Option<String>,
    equals: Option<String>,
    /// Seconds to wait (default 60, scaled on slow machines).
    timeout_secs: Option<u64>,
    /// Creates `$GATES/<name>`.
    gate: Option<String>,
    /// Stops takod cleanly and starts it again.
    #[serde(default)]
    restart: bool,
    /// An SQL query that finds one approval id, answered with `decision`.
    decide: Option<String>,
    decision: Option<String>,
    note: Option<String>,
    /// The answer to a question (`decision = "answer"`).
    answer: Option<String>,
    /// git in one of the scenario's repos.
    git: Option<GitStep>,
    /// Checks the Activity screen's feed against `activity_log`.
    #[serde(default)]
    feed: bool,
    /// Checks Usage's report against `transcript_entry`.
    #[serde(default)]
    usage: bool,
    /// Text the `tako` or `git` step's stdout must contain.
    expect_stdout: Option<String>,
    /// Creates an agent over `agent.create` with these fields, as the Agents screen does;
    /// `cli_adapter` is an SQL query that finds its CLI's id.
    create_agent: Option<Fields>,
    cli_adapter: Option<String>,
    /// An RPC method called as the user, as the app does (step 13.1), with `params`; a string
    /// param that starts with `SELECT ` is replaced by that query's result.
    rpc: Option<String>,
    params: Option<toml::Table>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GitStep {
    repo: String,
    args: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Kind {
    kind: Option<String>,
}

fn scenario_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/e2e")
}

/// The daemon scenarios to run.
fn scenarios() -> Vec<PathBuf> {
    let candidates: Vec<PathBuf> = match std::env::var_os("TAKO_E2E_SCENARIO") {
        Some(one) => vec![PathBuf::from(one)],
        None => {
            let mut found: Vec<PathBuf> = std::fs::read_dir(scenario_dir())
                .map(|entries| {
                    entries
                        .filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
                        .collect()
                })
                .unwrap_or_default();
            found.sort();
            found
        }
    };
    candidates
        .into_iter()
        .filter(|path| {
            let text = std::fs::read_to_string(path).unwrap_or_default();
            toml::from_str::<Kind>(&text)
                .ok()
                .and_then(|k| k.kind)
                .as_deref()
                == Some("daemon")
        })
        .collect()
}

#[test]
fn e2e_daemon_scenarios() {
    let failures: Vec<String> = scenarios()
        .iter()
        .filter_map(|path| run_scenario(path).err())
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n\n"));
}

/// A running takod in one `TAKO_HOME`.
struct Daemon {
    child: Child,
    socket: String,
}

impl Daemon {
    fn start(home: &Path, log: &Path) -> Result<Self, String> {
        let stderr = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .map_err(|e| format!("opening {}: {e}", log.display()))?;
        let stubs = tako_testkit::path_without_agents(&home.with_extension("stubs"))
            .map_err(|e| e.to_string())?;
        let mut child = Command::new(env!("CARGO_BIN_EXE_takod"))
            .arg("--exit-on-stdin-close")
            .env("TAKO_HOME", home)
            .env("PATH", stubs)
            .env_remove("TAKO_TOKEN")
            .env_remove("TAKO_SOCKET")
            .env_remove("TAKO_SESSION_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .spawn()
            .map_err(|e| format!("starting takod: {e}"))?;
        let stdout = child.stdout.take().ok_or("takod has no stdout")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _n = BufReader::new(stdout).read_line(&mut line);
            let _sent = tx.send(line);
        });
        let ready = rx
            .recv_timeout(scaled(Duration::from_secs(60)))
            .map_err(|_| "takod never said ready".to_owned())?;
        let socket = ready
            .trim_end()
            .split_once(" socket=")
            .ok_or_else(|| format!("unexpected ready line {ready:?}"))?
            .1
            .to_owned();
        Ok(Self { child, socket })
    }

    /// Closes stdin (a clean stop) and waits for takod to exit.
    fn stop(&mut self) -> Result<(), String> {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + scaled(Duration::from_secs(60));
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("takod stopped with {status}")),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Ok(None) => {
                    let _ = self.child.kill();
                    return Err("takod did not stop within 60 s".into());
                }
                Err(e) => return Err(format!("waiting for takod: {e}")),
            }
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.stop();
        }
    }
}

/// Everything one scenario run needs.
struct Run {
    dir: PathBuf,
    home: PathBuf,
    gates: PathBuf,
    tako: PathBuf,
    repos: BTreeMap<String, TempRepo>,
    vars: Vec<(String, String)>,
    daemon: Option<Daemon>,
}

impl Run {
    /// Fills in the placeholders; `toml` escapes backslashes for TOML strings.
    fn expand(&self, text: &str, toml: bool) -> String {
        let mut out = text.to_owned();
        for (name, value) in &self.vars {
            let value = if toml {
                value.replace('\\', "\\\\")
            } else {
                value.clone()
            };
            out = out.replace(name.as_str(), &value);
        }
        out
    }

    /// With `TAKO_E2E_KEEP=<dir>`, copies this run's folder there to look at after a failure.
    fn keep(&self) {
        if let Some(to) = std::env::var_os("TAKO_E2E_KEEP") {
            let status = Command::new("cp")
                .arg("-R")
                .arg(&self.dir)
                .arg(&to)
                .status();
            println!(
                "kept {} in {}: {status:?}",
                self.dir.display(),
                Path::new(&to).display()
            );
        }
    }

    fn start(&mut self) -> Result<(), String> {
        self.daemon = Some(Daemon::start(&self.home, &self.dir.join("takod.stderr"))?);
        Ok(())
    }

    fn socket(&self) -> Result<String, String> {
        Ok(self
            .daemon
            .as_ref()
            .ok_or("takod isn't running")?
            .socket
            .clone())
    }

    /// The rows of `sql` on tako.db: columns joined by spaces, rows by newlines.
    fn query(&self, sql: &str) -> Result<String, String> {
        let conn = Connection::open_with_flags(
            self.home.join("tako.db"),
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        let mut stmt = conn.prepare(sql).map_err(|e| format!("{sql}: {e}"))?;
        let columns = stmt.column_count();
        let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
        let mut lines = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let mut cells = Vec::new();
            for i in 0..columns {
                cells.push(match row.get_ref(i).map_err(|e| e.to_string())? {
                    ValueRef::Null => "null".to_owned(),
                    ValueRef::Integer(n) => n.to_string(),
                    ValueRef::Real(f) => f.to_string(),
                    ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into(),
                });
            }
            lines.push(cells.join(" "));
        }
        Ok(lines.join("\n"))
    }

    fn tako(&self, args: &[String]) -> Result<String, String> {
        let args: Vec<String> = args.iter().map(|a| self.expand(a, false)).collect();
        let out = Command::new(&self.tako)
            .args(&args)
            .env("TAKO_HOME", &self.home)
            .env("TAKO_DAEMON", env!("CARGO_BIN_EXE_takod"))
            .env_remove("TAKO_TOKEN")
            .env_remove("TAKO_SOCKET")
            .env_remove("TAKO_SESSION_ID")
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("running tako: {e}"))?;
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if !out.status.success() {
            return Err(format!(
                "tako {} exited with {}:\n{stdout}{}",
                args.join(" "),
                out.status,
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(stdout)
    }

    /// One RPC call as the user.
    fn rpc<M: tako_proto::methods::Method>(&self, params: &M::Params) -> Result<M::Result, String> {
        let token = std::fs::read_to_string(self.home.join("user.token"))
            .map_err(|e| format!("reading user.token: {e}"))?;
        let socket = self.socket()?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        runtime.block_on(async {
            let hello = HelloParams {
                protocol_version: PROTOCOL_VERSION,
                client: "e2e".into(),
                agent: None,
                user_token: Some(token.trim().to_owned()),
            };
            let (mut client, _) = Client::connect(&socket, &hello)
                .await
                .map_err(|e| format!("connecting: {e}"))?;
            client
                .call::<M>(params)
                .await
                .map_err(|e| format!("{}: {e}", M::NAME))
        })
    }

    /// `params` as JSON, placeholders filled in and `SELECT ` strings replaced by their result.
    fn params(&self, table: Option<&toml::Table>) -> Result<serde_json::Value, String> {
        fn fill(run: &Run, v: &toml::Value) -> Result<serde_json::Value, String> {
            Ok(match v {
                toml::Value::String(s) if s.starts_with("SELECT ") => {
                    serde_json::Value::String(run.query(s)?)
                }
                toml::Value::String(s) => serde_json::Value::String(run.expand(s, false)),
                toml::Value::Array(a) => serde_json::Value::Array(
                    a.iter().map(|v| fill(run, v)).collect::<Result<_, _>>()?,
                ),
                toml::Value::Table(t) => serde_json::Value::Object(
                    t.iter()
                        .map(|(k, v)| Ok((k.clone(), fill(run, v)?)))
                        .collect::<Result<_, String>>()?,
                ),
                other => serde_json::to_value(other).map_err(|e| e.to_string())?,
            })
        }
        fill(
            self,
            &toml::Value::Table(table.cloned().unwrap_or_default()),
        )
    }

    /// One user RPC by name, its result as JSON text.
    fn rpc_named(&self, method: &str, params: serde_json::Value) -> Result<String, String> {
        fn call<M: tako_proto::methods::Method>(
            run: &Run,
            params: serde_json::Value,
        ) -> Result<String, String> {
            let params: M::Params =
                serde_json::from_value(params).map_err(|e| format!("{} params: {e}", M::NAME))?;
            let out = run.rpc::<M>(&params)?;
            serde_json::to_string(&out).map_err(|e| e.to_string())
        }
        match method {
            "task.move" => call::<TaskMove>(self, params),
            "task.configure" => call::<TaskConfigure>(self, params),
            "workflow_mapping.set" => call::<WorkflowMappingSet>(self, params),
            "stage.action" => call::<StageAction>(self, params),
            "workflow.duplicate" => call::<WorkflowDuplicate>(self, params),
            "workflow.save" => call::<WorkflowSave>(self, params),
            "workflow.publish" => call::<WorkflowPublish>(self, params),
            other => Err(format!("the runner has no rpc step for {other}")),
        }
    }

    fn decide(&self, id: &str, decision: &str, step: &Step) -> Result<(), String> {
        let params = DecideParams {
            approval: id.to_owned(),
            decision: decision.to_owned(),
            answer: step.answer.clone(),
            note: step.note.clone(),
        };
        self.rpc::<Decide>(&params).map(drop)
    }

    /// The Activity screen's feed, paged 100 at a time with `filter`, as `seq action` lines.
    fn feed(&self, filter: &FeedParams) -> Result<String, String> {
        let mut lines = Vec::new();
        let mut before = None;
        loop {
            let page = self.rpc::<ActivityFeed>(&FeedParams {
                before,
                limit: Some(100),
                ..filter.clone()
            })?;
            for e in &page.entries {
                lines.push(format!("{} {}", e.seq, e.action));
            }
            if !page.more {
                return Ok(lines.join("\n"));
            }
            before = page.entries.last().map(|e| e.seq);
        }
    }

    /// Every activity entry shows in the feed, newest first, and the task and project filters
    /// keep exactly that task's and project's entries.
    fn check_feed(&self) -> Result<(), String> {
        let all = self.query("SELECT seq, action FROM activity_log ORDER BY seq DESC")?;
        let got = self.feed(&FeedParams::default())?;
        if got != all || all.is_empty() {
            return Err(format!(
                "the feed shows\n{got}\nbut activity_log has\n{all}"
            ));
        }
        let task = self.query("SELECT id FROM task WHERE key = 'SHOP-1'")?;
        let project = self.query("SELECT project_id FROM task WHERE key = 'SHOP-1'")?;
        let of_task = self.query(&format!(
            "SELECT l.seq, l.action FROM activity_log l
             WHERE (l.entity_type = 'task' AND l.entity_id = '{task}')
                OR (l.entity_type = 'session' AND l.entity_id IN (SELECT id FROM agent_session WHERE task_id = '{task}'))
                OR (l.entity_type = 'approval' AND l.entity_id IN (SELECT id FROM approval WHERE task_id = '{task}'))
                OR (l.entity_type = 'work_item' AND l.entity_id IN (SELECT id FROM work_item WHERE task_id = '{task}'))
                OR (l.entity_type = 'check_run' AND l.entity_id IN (SELECT id FROM check_run WHERE task_id = '{task}'))
                OR (l.entity_type = 'message' AND l.entity_id IN (SELECT id FROM message WHERE task_id = '{task}'))
             ORDER BY l.seq DESC"
        ))?;
        let got = self.feed(&FeedParams {
            task_id: Some(task),
            ..FeedParams::default()
        })?;
        if got != of_task || of_task.is_empty() {
            return Err(format!(
                "SHOP-1's feed shows\n{got}\nbut its entries are\n{of_task}"
            ));
        }
        let of_project = self.query(&format!(
            "SELECT seq, action FROM activity_log WHERE project_id = '{project}' ORDER BY seq DESC"
        ))?;
        let got = self.feed(&FeedParams {
            project_id: Some(project),
            ..FeedParams::default()
        })?;
        if got != of_project {
            return Err(format!(
                "the project's feed shows\n{got}\nbut its entries are\n{of_project}"
            ));
        }
        Ok(())
    }

    /// Usage's report over everything so far, as `task agent cli tokens entries` lines, with
    /// its buckets checked against its totals.
    fn usage_lines(&self) -> Result<String, String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_millis();
        let to = i64::try_from(now).map_err(|e| e.to_string())? + 3_600_000;
        let from = to - 30 * 86_400_000;
        let report = self.rpc::<UsageReport>(&ReportParams {
            from,
            to,
            bucket_ms: 86_400_000,
            detail: false,
        })?;
        let mut groups: BTreeMap<(String, String, String), (i64, i64)> = BTreeMap::new();
        for s in &report.sessions {
            let mut sum = tako_proto::usage::Totals::default();
            s.buckets.iter().for_each(|b| sum.add(&b.totals));
            if sum != s.totals {
                return Err(format!(
                    "{}'s buckets add up to {sum:?}, not {:?}",
                    s.handle, s.totals
                ));
            }
            let key = (
                s.task.clone().unwrap_or_else(|| "-".into()),
                s.agent.clone(),
                s.cli.clone(),
            );
            let g = groups.entry(key).or_default();
            g.0 += s.totals.tokens;
            g.1 += s.totals.entries;
        }
        Ok(groups
            .iter()
            .filter(|(_, (_, entries))| *entries > 0)
            .map(|((task, agent, cli), (tokens, entries))| {
                format!("{task} {agent} {cli} {tokens} {entries}")
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Usage's totals by task, agent and CLI match `transcript_entry`'s, and some agent time
    /// was counted.
    fn check_usage(&self, step: &Step) -> Result<(), String> {
        let sql = "SELECT ifnull(t.key, '-'), a.name, c.code, ifnull(sum(e.tokens), 0), count(*)
             FROM transcript_entry e JOIN agent_session s ON s.id = e.session_id
             JOIN agent a ON a.id = s.agent_id JOIN cli_adapter c ON c.id = a.cli_adapter_id
             LEFT JOIN task t ON t.id = s.task_id GROUP BY 1, 2, 3 ORDER BY 1, 2, 3";
        let deadline =
            Instant::now() + scaled(Duration::from_secs(step.timeout_secs.unwrap_or(20)));
        loop {
            let want = self.query(sql)?;
            let got = self.usage_lines()?;
            if got == want && !want.is_empty() {
                break;
            }
            if Instant::now() > deadline {
                return Err(format!(
                    "Usage shows\n{got}\nbut the transcripts have\n{want}"
                ));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let running = self
            .query("SELECT count(*) > 0 FROM session_status_change WHERE to_status = 'running'")?;
        if running != "1" {
            return Err("no running time to count".into());
        }
        Ok(())
    }

    fn step(&mut self, step: &Step) -> Result<(), String> {
        if let Some(args) = &step.tako {
            let out = self.tako(args)?;
            return expect_stdout(&out, step.expect_stdout.as_deref());
        }
        if let Some(sql) = &step.wait {
            let want = step.equals.as_deref().ok_or("wait needs equals")?;
            let limit = scaled(Duration::from_secs(step.timeout_secs.unwrap_or(60)));
            let deadline = Instant::now() + limit;
            loop {
                let got = self.query(sql);
                if got.as_deref() == Ok(want) {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(format!(
                        "waited {}s for\n  {sql}\nto print\n  {want:?}\nbut it printed\n  {got:?}",
                        limit.as_secs()
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        if let Some(name) = &step.gate {
            return write_file(&self.gates.join(name), "open").map_err(|e| e.to_string());
        }
        if step.restart {
            if let Some(mut daemon) = self.daemon.take() {
                daemon.stop()?;
            }
            return self.start();
        }
        if let Some(sql) = &step.decide {
            let id = self.query(sql)?;
            if id.is_empty() || id.contains('\n') {
                return Err(format!("{sql} should find one approval, found {id:?}"));
            }
            let decision = step.decision.as_deref().ok_or("decide needs decision")?;
            return self.decide(&id, decision, step);
        }
        if let Some(fields) = &step.create_agent {
            let sql = step
                .cli_adapter
                .as_deref()
                .ok_or("create_agent needs cli_adapter")?;
            let id = self.query(sql)?;
            if id.is_empty() || id.contains('\n') {
                return Err(format!("{sql} should find one CLI, found {id:?}"));
            }
            let mut fields = fields.clone();
            fields.insert("cli_adapter_id".into(), id.into());
            return self.rpc::<AgentCreate>(&CreateParams { fields }).map(drop);
        }
        if step.feed {
            return self.check_feed();
        }
        if step.usage {
            return self.check_usage(step);
        }
        if let Some(method) = &step.rpc {
            let params = self.params(step.params.as_ref())?;
            let out = self.rpc_named(method, params)?;
            return expect_stdout(&out, step.expect_stdout.as_deref());
        }
        if let Some(git) = &step.git {
            let repo = self
                .repos
                .get(&git.repo)
                .ok_or_else(|| format!("no repo {}", git.repo))?;
            let out = repo.git(&git.args).map_err(|e| e.to_string())?;
            return expect_stdout(&out, step.expect_stdout.as_deref());
        }
        Err(
            "a step needs one of tako, wait, gate, restart, decide, create_agent, feed, usage, rpc or git"
                .into(),
        )
    }

    /// The state worth seeing when a step fails.
    fn dump(&self) -> String {
        let mut out = String::new();
        for (title, sql) in [
            (
                "tasks",
                "SELECT key, lifecycle_state, blocked_from_state, blocked_reason FROM task",
            ),
            (
                "work items",
                "SELECT title, kind, status FROM work_item ORDER BY rowid",
            ),
            (
                "sessions",
                "SELECT handle, status, stop_reason, closed_at IS NOT NULL FROM agent_session \
                 ORDER BY rowid",
            ),
            (
                "checks",
                "SELECT kind, status, iteration, summary FROM check_run ORDER BY rowid",
            ),
            (
                "verification output",
                "SELECT details FROM check_run WHERE kind = 'final_verification'",
            ),
            (
                "approvals",
                "SELECT type, status, title FROM approval ORDER BY rowid",
            ),
            (
                "last activity",
                "SELECT action, entity_type FROM (SELECT rowid, action, entity_type \
                 FROM activity_log ORDER BY rowid DESC LIMIT 40) ORDER BY rowid",
            ),
        ] {
            let rows = self.query(sql).unwrap_or_else(|e| format!("({e})"));
            let _ = write!(out, "\n-- {title}\n{rows}");
        }
        for (name, repo) in &self.repos {
            let log = std::process::Command::new("git")
                .arg("-C")
                .arg(repo.path())
                .args(["log", "--all", "--oneline", "--decorate", "--name-status"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
                .unwrap_or_default();
            let _ = write!(out, "\n-- repo {name}\n{log}");
        }
        let stderr = std::fs::read_to_string(self.dir.join("takod.stderr")).unwrap_or_default();
        if !stderr.trim().is_empty() {
            let _ = write!(out, "\n-- takod stderr\n{stderr}");
        }
        out
    }
}

fn expect_stdout(out: &str, want: Option<&str>) -> Result<(), String> {
    match want {
        Some(want) if !out.contains(want) => Err(format!("expected {want:?} in:\n{out}")),
        _ => Ok(()),
    }
}

fn run_scenario(path: &Path) -> Result<(), String> {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let fail = |msg: String| format!("scenario {name}: {msg}");
    let text = std::fs::read_to_string(path).map_err(|e| fail(e.to_string()))?;
    let scenario: Scenario = toml::from_str(&text).map_err(|e| fail(e.to_string()))?;
    assert_eq!(scenario.kind, "daemon");
    let started = Instant::now();
    println!("e2e {name}: {}", scenario.description);

    let root = temp_dir().map_err(|e| fail(e.to_string()))?;
    let dir = root.path().to_owned();
    let (home, gates, agents) = (dir.join("home"), dir.join("gates"), dir.join("agents"));
    for d in [&home, &gates, &agents] {
        std::fs::create_dir_all(d).map_err(|e| fail(e.to_string()))?;
    }
    let mut run = Run {
        dir: dir.clone(),
        home,
        gates: gates.clone(),
        tako: workspace_bin("tako", "tako-cli").map_err(|e| fail(e.to_string()))?,
        repos: BTreeMap::new(),
        vars: Vec::new(),
        daemon: None,
    };
    let fake =
        workspace_bin("tako-fake-agent", "tako-fake-agent").map_err(|e| fail(e.to_string()))?;
    for spec in &scenario.repo {
        let repo = TempRepo::new().map_err(|e| fail(e.to_string()))?;
        for (file, body) in &spec.files {
            repo.write_file(file, body)
                .map_err(|e| fail(e.to_string()))?;
        }
        if !spec.files.is_empty() {
            repo.commit_all("project files")
                .map_err(|e| fail(e.to_string()))?;
        }
        run.vars.push((
            format!("$REPO_{}", spec.name),
            repo.path().display().to_string(),
        ));
        run.repos.insert(spec.name.clone(), repo);
    }
    // Longer names first, so `$AGENTS` isn't read as `$A...`.
    run.vars.extend([
        ("$AGENTS".to_owned(), agents.display().to_string()),
        ("$GATES".to_owned(), gates.display().to_string()),
        ("$TAKO".to_owned(), run.tako.display().to_string()),
        ("$FAKE".to_owned(), fake.display().to_string()),
        // $DIR with forward slashes, for transcript locators (they split on `/`).
        (
            "$DIRF".to_owned(),
            dir.display().to_string().replace('\\', "/"),
        ),
        ("$DIR".to_owned(), dir.display().to_string()),
    ]);
    // The agent scripts, filled in.
    let scripts = scenario_dir().join("agents");
    if let Ok(entries) = std::fs::read_dir(&scripts) {
        for entry in entries.filter_map(Result::ok) {
            let from = entry.path();
            let body = std::fs::read_to_string(&from).map_err(|e| fail(e.to_string()))?;
            write_file(&agents.join(entry.file_name()), run.expand(&body, true))
                .map_err(|e| fail(e.to_string()))?;
        }
    }
    for (file, body) in &scenario.files {
        let toml = Path::new(file).extension().is_some_and(|x| x == "toml");
        write_file(&dir.join(file), run.expand(body, toml)).map_err(|e| fail(e.to_string()))?;
    }

    run.start().map_err(fail)?;
    let limit = Duration::from_secs(scenario.time_limit_secs);
    for (i, step) in scenario.steps.iter().enumerate() {
        let at = Instant::now();
        if let Err(e) = run.step(step) {
            run.keep();
            return Err(fail(format!("step {} failed: {e}\n{}", i + 1, run.dump())));
        }
        println!(
            "e2e {name}: step {} ok in {:.1}s",
            i + 1,
            at.elapsed().as_secs_f64()
        );
        if started.elapsed() > scaled(limit) {
            return Err(fail(format!(
                "over the {}s limit after step {}\n{}",
                limit.as_secs(),
                i + 1,
                run.dump()
            )));
        }
    }
    if let Some(mut daemon) = run.daemon.take() {
        daemon.stop().map_err(&fail)?;
    }
    println!(
        "e2e {name}: passed in {:.1}s",
        started.elapsed().as_secs_f64()
    );
    Ok(())
}
