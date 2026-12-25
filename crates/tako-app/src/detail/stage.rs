//! The details of a selected stage or delivery step: facts, what you can do, and its content as
//! typed blocks (a result, an error, files, a command, checks, a handoff, a decision, a
//! question, what it received), so each kind is drawn its own way. Pure and tested here.

use serde_json::{Map, Value};
use tako_proto::detail::{
    Detail, DetailApproval, DetailAttempt, DetailDelivery, DetailDeliveryStep, DetailRun,
    DetailStage, DetailTrack,
};

use super::graph::{ago, assigned, step_name, step_status, took, workspace_name};
use crate::components::badge::status_label;

/// A file and what happened to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct File {
    /// `added`, `modified`, `deleted`, or empty when only its name is known.
    pub(crate) kind: String,
    /// Its path.
    pub(crate) path: String,
    /// What the agent says about it.
    pub(crate) note: String,
    /// Lines added and removed.
    pub(crate) lines: Option<(u32, u32)>,
}

/// One thing that was checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Check {
    /// `passed`, `failed`, `pending`.
    pub(crate) status: String,
    /// `Test`.
    pub(crate) name: String,
    /// Its result in a line.
    pub(crate) note: String,
    /// The rest, as Markdown.
    pub(crate) more: String,
}

/// One piece of content, by what it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Block {
    /// How it ended (or where it stands), in the status's colour.
    Result {
        /// A status, for the colour and icon.
        status: String,
        /// `Passed`.
        title: String,
        /// Markdown.
        text: String,
    },
    /// Why it failed, as the terminal said it.
    Error {
        /// A few words on the right.
        meta: String,
        /// As written.
        text: String,
    },
    /// Commands to run, or what they printed.
    Command {
        /// What it is for.
        title: String,
        /// As written.
        text: String,
    },
    /// Files.
    Files {
        /// What about them.
        title: String,
        /// The files.
        files: Vec<File>,
    },
    /// Checks.
    Checks(Vec<Check>),
    /// Acceptance criteria: each with whether it is met.
    Criteria(Vec<(bool, String)>),
    /// What one agent told the next.
    Message {
        /// Who wrote it.
        from: String,
        /// Who it is for.
        to: String,
        /// When.
        when: String,
        /// Markdown.
        text: String,
    },
    /// Something that was decided.
    Decision {
        /// Markdown.
        text: String,
        /// Who and when.
        meta: String,
    },
    /// Something you have to decide.
    Ask {
        /// The question.
        title: String,
        /// Markdown.
        text: String,
        /// The answers offered.
        options: Vec<String>,
    },
    /// What the agent read when it started; folded until asked for.
    Brief(String),
    /// Other text, with a heading when it has one.
    Prose {
        /// The heading.
        title: String,
        /// Markdown.
        text: String,
    },
}

/// A fact about the selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fact {
    /// `Agent`.
    pub(crate) label: &'static str,
    /// Its value.
    pub(crate) value: String,
    /// The agent or session it names.
    pub(crate) to: Named,
}

/// What a fact's value names.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Named {
    /// Nothing to open.
    #[default]
    Nothing,
    /// An agent, by name.
    Agent,
    /// A session, by id.
    Session(String),
    /// A commit or a branch.
    Code,
}

/// The selected stage or step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Each is one action that may or may not be there.
pub(crate) struct Panel {
    /// The track's id; empty for a delivery step.
    pub(crate) track: String,
    /// The stage's key.
    pub(crate) key: String,
    /// Its name.
    pub(crate) name: String,
    /// `Test · Backend · optional`.
    pub(crate) kind: String,
    /// The workspace's short code.
    pub(crate) workspace: String,
    /// The newest attempt's status, or `not_started`.
    pub(crate) status: String,
    /// The newest attempt's agent.
    pub(crate) agent: Option<String>,
    /// The attempt on show, from 0.
    pub(crate) attempt: usize,
    /// Every attempt's number and status, oldest first.
    pub(crate) attempts: Vec<(u32, String)>,
    /// Facts about the attempt on show.
    pub(crate) facts: Vec<Fact>,
    /// Its content.
    pub(crate) blocks: Vec<Block>,
    /// Retry may run (the run is going).
    pub(crate) can_retry: bool,
    /// Resume: the track is blocked or waiting here and nothing is going.
    pub(crate) can_resume: bool,
    /// Skip: optional and not passed.
    pub(crate) can_skip: bool,
    /// Approve or send back: a manual stage waiting for you.
    pub(crate) can_decide: bool,
    /// An attempt is going (retry and reassign lose its work).
    pub(crate) going: bool,
}

const OPEN: [&str; 3] = ["pending", "running", "waiting"];

/// The fields stages pass on, in reading order, and what they are called here.
const FIELDS: [(&str, &str); 8] = [
    ("changes", "What it did"),
    ("steps", "Steps, in order"),
    ("files", "Files to change"),
    ("must_not_break", "What must not break"),
    ("tests", "Tests and how to run them"),
    ("how_to_test", "How to check it"),
    ("checked", "What was checked"),
    ("notes", "Notes"),
];

/// An agent's text as the block that fits it.
fn field(title: &str, text: &str) -> Block {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let title = title.to_owned();
    if !lines.is_empty() && lines.iter().all(|l| l.starts_with("$ ")) {
        return Block::Command {
            title,
            text: lines.join("\n"),
        };
    }
    if let Some(command) = lone_code(&lines) {
        return Block::Command {
            title,
            text: format!("$ {command}"),
        };
    }
    let files: Option<Vec<File>> = lines.iter().map(|l| file_line(l)).collect();
    match files {
        Some(files) if !files.is_empty() => Block::Files { title, files },
        _ => Block::Prose {
            title,
            text: text.trim().to_owned(),
        },
    }
}

/// One line that is nothing but inline code.
fn lone_code<'a>(lines: &[&'a str]) -> Option<&'a str> {
    let [one] = lines else { return None };
    one.strip_prefix('`')?
        .strip_suffix('`')
        .filter(|c| c.contains(' ') && !c.contains('`'))
}

/// `- src/a.rs: what about it`, with or without the bullet and the backticks.
fn file_line(line: &str) -> Option<File> {
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line)
        .trim();
    let (path, rest) = match line.strip_prefix('`') {
        Some(rest) => rest.split_once('`')?,
        None => line.split_at(line.find([' ', ':']).unwrap_or(line.len())),
    };
    let named = std::path::Path::new(path).extension().is_some_and(|e| {
        (1..=5).contains(&e.len()) && e.to_string_lossy().chars().all(char::is_alphanumeric)
    });
    // Words that happen to follow a name are a sentence, not a note on a file.
    let rest = rest.trim();
    let apart = rest.is_empty() || rest.starts_with([':', '-', '–', '—', '(']);
    let ok = apart
        && (named || path.ends_with('/'))
        && !path.contains(char::is_whitespace)
        && !rest.starts_with("://");
    ok.then(|| File {
        kind: String::new(),
        path: path.to_owned(),
        note: rest
            .trim_start_matches([' ', ':', '-', '–', '—', '('])
            .trim_end_matches(')')
            .trim()
            .to_owned(),
        lines: None,
    })
}

/// The files the attempt changed, with what the agent said about each.
fn changed(a: &DetailAttempt, said: &str) -> Vec<File> {
    let notes: Vec<File> = said.lines().filter_map(|l| file_line(l.trim())).collect();
    a.files
        .iter()
        .map(|f| File {
            kind: f.kind.clone(),
            path: f.path.clone(),
            note: notes
                .iter()
                .find(|n| n.path == f.path)
                .map(|n| n.note.clone())
                .unwrap_or_default(),
            lines: f.added.zip(f.removed),
        })
        .collect()
}

fn object(json: &str) -> Map<String, Value> {
    match serde_json::from_str(json) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn string(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.trim().to_owned(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

fn list(json: Option<&str>) -> Vec<String> {
    json.and_then(|j| serde_json::from_str::<Vec<Value>>(j).ok())
        .unwrap_or_default()
        .iter()
        .map(|v| match v {
            // An option may be an object with a label.
            Value::Object(o) => string(o.get("label").or_else(|| o.get("text"))),
            other => string(Some(other)),
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// The acceptance criteria a check went through: whether each is met, and its words.
pub(super) fn criteria(json: Option<&str>) -> Vec<(bool, String)> {
    json.and_then(|j| serde_json::from_str::<Vec<Value>>(j).ok())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| {
            let o = v.as_object()?;
            let name = ["criterion", "text", "name"]
                .iter()
                .map(|k| string(o.get(*k)))
                .find(|s| !s.is_empty())?;
            let note = string(o.get("note"));
            let text = if note.is_empty() {
                name
            } else {
                format!("{name} ({note})")
            };
            let met = ["met", "passed"]
                .iter()
                .any(|k| o.get(*k).and_then(Value::as_bool).unwrap_or(false));
            Some((met, text))
        })
        .collect()
}

/// What an approval asks, or what you decided.
fn approval(now: i64, a: &DetailApproval) -> Block {
    if a.status == "pending" {
        return Block::Ask {
            title: a.title.clone(),
            text: a.body.clone().unwrap_or_default(),
            options: list(a.options_json.as_deref()),
        };
    }
    let said = [&a.answer, &a.decision_note]
        .into_iter()
        .flatten()
        .map(|s| s.trim())
        .find(|s| !s.is_empty());
    let mut meta = a.decided_at.map(|at| ago(now, at)).unwrap_or_default();
    if let Some(s) = said {
        meta = if meta.is_empty() {
            s.to_owned()
        } else {
            format!("“{s}” · {meta}")
        };
    }
    Block::Decision {
        text: match a.status.as_str() {
            "approved" => format!("You approved: {}", a.title),
            "denied" | "rejected" => format!("You said no: {}", a.title),
            other => format!("{}: {}", status_label(other), a.title),
        },
        meta,
    }
}

/// The attempt's content, most telling first.
fn blocks(d: &Detail, t: &DetailTrack, s: &DetailStage, a: &DetailAttempt) -> Vec<Block> {
    let mut out = Vec::new();
    let asked: Vec<&DetailApproval> = d
        .approvals
        .iter()
        .filter(|p| p.stage.as_deref() == Some(a.id.as_str()))
        .collect();
    out.extend(asked.iter().map(|p| approval(d.now, p)));

    let mut fields = object(&a.outputs_json);
    let summary = string(fields.remove("summary").as_ref());
    let error = a.error.clone().unwrap_or_default().trim().to_owned();
    let who = a.agent.clone().unwrap_or_else(|| "Tako".into());
    let result = |title: &str, text: String| Block::Result {
        status: a.status.clone(),
        title: title.to_owned(),
        text,
    };
    // The first line says what; a longer one is shown as it was printed.
    let (short, long) = match error.split_once('\n') {
        Some((first, _)) => (first.trim().to_owned(), Some(error.clone())),
        None if error.chars().count() > 160 => (String::new(), Some(error.clone())),
        None => (error.clone(), None),
    };
    match a.status.as_str() {
        "passed" if s.manual && !asked.is_empty() => {}
        "passed" => {
            let title = match &a.result {
                Some(r) => status_label(r),
                None => "Passed".into(),
            };
            out.push(result(&title, summary));
        }
        "failed" => out.push(result("Failed", short)),
        "timed_out" => out.push(result("Timed out", short)),
        "cancelled" => out.push(result("Cancelled", error.clone())),
        "skipped" => out.push(result(
            "Skipped",
            if summary.is_empty() {
                "This stage is optional.".into()
            } else {
                summary
            },
        )),
        "running" => out.push(result(
            "Running",
            match a.started_at {
                Some(at) => format!("{who} started {}.", ago(d.now, at)),
                None => String::new(),
            },
        )),
        "waiting" if asked.is_empty() => out.push(Block::Ask {
            title: format!("{} waits for you", s.name),
            text: String::new(),
            options: Vec::new(),
        }),
        "waiting" => {}
        other => out.push(result(&status_label(other), String::new())),
    }
    if matches!(a.status.as_str(), "failed" | "timed_out")
        && let Some(text) = long
    {
        out.push(Block::Error {
            meta: format!("attempt {}", a.attempt),
            text,
        });
    }

    let checks: Vec<&tako_proto::detail::DetailCheck> = d
        .checks
        .iter()
        .filter(|c| c.stage.as_deref() == Some(a.id.as_str()))
        .collect();
    if !checks.is_empty() {
        out.push(Block::Checks(checks.iter().map(|c| check(c)).collect()));
        let met: Vec<(bool, String)> = checks
            .iter()
            .rev()
            .map(|c| criteria(c.criteria_json.as_deref()))
            .find(|c| !c.is_empty())
            .unwrap_or_default();
        if !met.is_empty() {
            out.push(Block::Criteria(met));
        }
    }

    let said = string(fields.get("changes"));
    let files = changed(a, &said);
    if !files.is_empty() {
        // Everything it said is beside the files already.
        if !said.is_empty()
            && said
                .lines()
                .filter(|l| !l.trim().is_empty())
                .all(|l| file_line(l.trim()).is_some())
        {
            fields.remove("changes");
        }
        out.push(Block::Files {
            title: if a.status == "running" {
                "Changed so far".into()
            } else {
                "What changed".into()
            },
            files,
        });
    }
    for (key, title) in FIELDS {
        let text = string(fields.remove(key).as_ref());
        if !text.is_empty() {
            out.push(field(title, &text));
        }
    }
    for (key, v) in &fields {
        let text = string(Some(v));
        if !text.is_empty() {
            out.push(field(&status_label(key), &text));
        }
    }
    let made = list(Some(&a.artifacts_json));
    if !made.is_empty() {
        let title = "Made".to_owned();
        let files: Option<Vec<File>> = made.iter().map(|m| file_line(m)).collect();
        out.push(match files {
            Some(files) => Block::Files { title, files },
            None => Block::Prose {
                title,
                text: made.iter().map(|m| format!("- {m}\n")).collect(),
            },
        });
    }

    // Decisions the agent noted while it worked.
    let (from, to) = (
        a.started_at.unwrap_or(i64::MAX),
        a.finished_at.unwrap_or(d.now),
    );
    out.extend(
        d.notes
            .iter()
            .filter(|n| {
                n.kind == "decision"
                    && n.author.is_some()
                    && n.author == a.agent
                    && (from..=to).contains(&n.created_at)
            })
            .map(|n| Block::Decision {
                text: n.body.clone(),
                meta: format!("{who} decided this {}", ago(d.now, n.created_at)),
            }),
    );
    if let Some(h) = t
        .handoffs
        .iter()
        .rev()
        .find(|h| h.to_id.as_deref() == Some(a.id.as_str()))
        && !h.summary.trim().is_empty()
    {
        out.push(Block::Message {
            from: h.from_agent.clone().unwrap_or_else(|| "Tako".into()),
            to: h.to_agent.clone().unwrap_or_else(|| "you".into()),
            when: ago(d.now, h.created_at),
            text: h.summary.clone(),
        });
    }
    if !a.received.trim().is_empty() {
        out.push(Block::Brief(a.received.clone()));
    }
    out
}

/// The first line of `text` that says something.
pub(super) fn first_line(text: &str) -> &str {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
}

/// A check run as a row.
pub(super) fn check(c: &tako_proto::detail::DetailCheck) -> Check {
    Check {
        status: c.status.clone(),
        name: status_label(&c.kind),
        note: c.summary.clone(),
        more: c.details.clone().unwrap_or_default().trim().to_owned(),
    }
}

/// The details of stage `si` of track `ti` of run `r`, on its attempt `attempt` (the newest
/// without one).
pub(crate) fn stage(
    d: &Detail,
    r: &DetailRun,
    (ti, si): (usize, usize),
    attempt: Option<usize>,
) -> Option<Panel> {
    let t = r.tracks.get(ti)?;
    let s = t.stages.get(si)?;
    let running = r.status == "running";
    let all: Vec<&DetailAttempt> = t.attempts.iter().filter(|a| a.stage_key == s.key).collect();
    let last = all.last().copied();
    let at = attempt
        .unwrap_or(usize::MAX)
        .min(all.len().saturating_sub(1));
    let a = all.get(at).copied();
    let status = last.map_or("not_started", |a| a.status.as_str());
    let going = OPEN.contains(&status);
    let mut kind = vec![workspace_name(d, &t.workspace)];
    if !s.name.eq_ignore_ascii_case(&status_label(&s.kind)) {
        kind.insert(0, status_label(&s.kind));
    }
    if s.optional {
        kind.push("optional".into());
    }
    if s.group.is_some() {
        kind.push("runs alongside others".into());
    }
    let here = t.current_stage_key.is_some()
        && (t.current_stage_key.as_deref() == Some(s.key.as_str())
            || (s.group.is_some() && s.group == t.current_stage_key));
    let next = assigned(d, &t.workspace, s.role.as_deref());
    Some(Panel {
        track: t.id.clone(),
        key: s.key.clone(),
        name: s.name.clone(),
        kind: kind.join(" · "),
        workspace: t.workspace.clone(),
        status: status.to_owned(),
        agent: last.and_then(|a| a.agent.clone()),
        attempt: at,
        attempts: all.iter().map(|a| (a.attempt, a.status.clone())).collect(),
        facts: facts(d, s, a, next),
        blocks: match a {
            Some(a) => blocks(d, t, s, a),
            None => vec![Block::Prose {
                title: String::new(),
                text: if !running {
                    "The run ended before this stage.".into()
                } else if s.manual {
                    "It waits for your decision once the stages before it pass.".into()
                } else {
                    "It starts once the stages before it pass.".into()
                },
            }],
        },
        can_retry: running,
        can_resume: running
            && here
            && !going
            && matches!(t.status.as_str(), "blocked" | "waiting" | "failed"),
        can_skip: running && s.optional && !matches!(status, "passed" | "skipped"),
        can_decide: running && s.manual && status == "waiting",
        going,
    })
}

fn facts(
    d: &Detail,
    s: &DetailStage,
    a: Option<&DetailAttempt>,
    next: Option<String>,
) -> Vec<Fact> {
    let fact = |label, value: String, to| Fact { label, value, to };
    let mut out = Vec::new();
    match a.and_then(|a| a.agent.clone()).or(next) {
        Some(who) if !s.manual => out.push(fact("Agent", who, Named::Agent)),
        _ if s.manual => out.push(fact("Who", "You".into(), Named::Nothing)),
        _ => {}
    }
    if let Some(a) = a {
        if let (Some(id), Some(handle)) = (&a.session_id, &a.session) {
            out.push(fact("Session", handle.clone(), Named::Session(id.clone())));
        }
        if let Some(model) = a.model.as_ref().filter(|_| a.session_id.is_some()) {
            out.push(fact("Model", model.clone(), Named::Nothing));
        }
        if let Some(start) = a.started_at {
            let time = match a.finished_at {
                Some(end) => format!("{}, {}", took(start, end), ago(d.now, end)),
                None => format!("{} so far", took(start, d.now)),
            };
            out.push(fact("Time", time, Named::Nothing));
        }
        let short = |c: &str| c.get(..8).unwrap_or(c).to_owned();
        if let Some(start) = &a.start_commit {
            let commits = match &a.end_commit {
                Some(end) if end != start => format!("{} to {}", short(start), short(end)),
                Some(_) => format!("{}, no new commit", short(start)),
                None => format!("from {}", short(start)),
            };
            out.push(fact("Commits", commits, Named::Code));
        }
    }
    if !s.manual {
        let retries = match s.retries {
            0 => "none".into(),
            1 => "1 allowed".into(),
            n => format!("{n} allowed"),
        };
        out.push(fact("Retries", retries, Named::Nothing));
    }
    out
}

/// The details of step `i` of the delivery `run`.
pub(crate) fn step(d: &Detail, run: &DetailDelivery, i: usize) -> Option<Panel> {
    let s = run.steps.get(i)?;
    let status = step_status(run, s);
    let mut facts = Vec::new();
    let mut fact = |label, value: String, to| facts.push(Fact { label, value, to });
    if let Some(code) = &s.workspace
        && let Some(w) = d.workspaces.iter().find(|w| w.code == *code)
    {
        fact("Branch", w.branch.clone(), Named::Code);
        if let Some(target) = &s.target_branch {
            fact("Into", target.clone(), Named::Code);
        }
    }
    if let Some(start) = s.started_at {
        let time = match s.finished_at {
            Some(end) => format!("{}, {}", took(start, end), ago(d.now, end)),
            None => format!("{} so far", took(start, d.now)),
        };
        fact("Time", time, Named::Nothing);
    }
    Some(Panel {
        key: s.step.clone(),
        name: step_name(d, s),
        kind: step_about(s).to_owned(),
        workspace: s.workspace.clone().unwrap_or_default(),
        blocks: step_blocks(d, s, &status),
        status,
        facts,
        ..Panel::default()
    })
}

fn step_about(s: &DetailDeliveryStep) -> &'static str {
    match s.step.as_str() {
        "changes_ready" => "Every workspace is done",
        "trial" => "Merges on a copy and runs the check",
        "merge_approval" => "Your decision",
        "merge" => "Merge and health check",
        "deploy" => "Runs the deploy command",
        "release" => "Tags the merge",
        "cleanup" => "Worktrees and branches",
        "complete" => "The task moves to Done",
        _ => "",
    }
}

/// What trying the merge found: the check, and how much there is to merge.
fn trial(v: &Map<String, Value>) -> String {
    let n = |k: &str| v.get(k).and_then(Value::as_i64);
    let mut out = Vec::new();
    let check = string(v.get("check"));
    if !check.is_empty() {
        out.push(match n("seconds") {
            Some(s) => format!("`{check}` passed in {}.", took(0, s * 1000)),
            None => format!("`{check}` passed."),
        });
    }
    if let (Some(commits), Some(files)) = (n("commits"), n("files")) {
        let many = |n: i64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        out.push(format!(
            "{}, {}, +{} −{}.",
            many(commits, "commit"),
            many(files, "file"),
            n("added").unwrap_or(0),
            n("removed").unwrap_or(0)
        ));
    }
    out.join(" ")
}

/// The delivery's telling steps so far, each with what it came to, for the Overview.
pub(super) fn delivered(d: &Detail) -> Vec<Check> {
    let Some(run) = d.delivery.as_ref() else {
        return Vec::new();
    };
    run.steps
        .iter()
        .filter(|s| {
            super::graph::telling_step(&s.step) || matches!(s.status.as_str(), "failed" | "running")
        })
        .map(|s| {
            let status = step_status(run, s);
            let v = object(&s.detail_json);
            let commit = string(v.get("merge_commit"));
            let note = match (status.as_str(), s.step.as_str()) {
                ("passed", "trial") => trial(&v),
                ("passed", "merge") => format!(
                    "Into `{}`{}{}",
                    s.target_branch.as_deref().unwrap_or("the target branch"),
                    match commit.get(..8) {
                        Some(c) => format!(" as `{c}`"),
                        None => String::new(),
                    },
                    match s.finished_at {
                        Some(at) => format!(", {}", ago(d.now, at)),
                        None => String::new(),
                    }
                ),
                ("passed", "merge_approval") => "You said yes".into(),
                ("waiting", _) => "Waits for you".into(),
                ("failed", _) => string(v.get("error"))
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
                _ => String::new(),
            };
            Check {
                name: step_name(d, s),
                status,
                note,
                more: String::new(),
            }
        })
        .collect()
}

fn step_blocks(d: &Detail, s: &DetailDeliveryStep, status: &str) -> Vec<Block> {
    let v = object(&s.detail_json);
    let mut out = Vec::new();
    if s.step == "merge_approval" {
        out.extend(
            d.approvals
                .iter()
                .find(|a| a.kind == "merge")
                .map(|a| approval(d.now, a)),
        );
    }
    let error = string(v.get("error"));
    let commit = string(v.get("merge_commit"));
    let text = match status {
        "passed" if !commit.is_empty() => format!(
            "Went into `{}` as `{}`.",
            s.target_branch.as_deref().unwrap_or("the target branch"),
            commit.get(..8).unwrap_or(&commit)
        ),
        "failed" => error.lines().next().unwrap_or_default().to_owned(),
        "passed" if s.step == "trial" => trial(&v),
        _ => string(v.get("note")),
    };
    if out.is_empty() {
        out.push(match status {
            "not_started" => Block::Prose {
                title: String::new(),
                text: "It starts once the steps before it are done.".into(),
            },
            other => Block::Result {
                status: other.to_owned(),
                title: match (other, s.step.as_str()) {
                    ("passed", "merge") => "Merged".into(),
                    ("passed", "trial") => "It merges cleanly".into(),
                    ("failed", "trial") => "It doesn't merge".into(),
                    ("failed", "merge") => "Merge stopped".into(),
                    ("passed", _) => "Done".into(),
                    _ => status_label(other),
                },
                text,
            },
        });
    }
    if error.contains('\n') {
        out.push(Block::Error {
            meta: String::new(),
            text: error,
        });
    }
    let health = string(v.get("health"));
    if !health.is_empty() {
        out.push(Block::Command {
            title: "Health check".into(),
            text: health,
        });
    }
    let lines = |key: &str| -> Vec<String> {
        v.get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|l| string(Some(l))).collect())
            .unwrap_or_default()
    };
    let printed = lines("lines");
    if !printed.is_empty() {
        out.push(Block::Command {
            title: "What Tako did".into(),
            text: printed.join("\n"),
        });
    }
    let more = string(v.get("details"));
    if !more.is_empty() {
        out.push(Block::Error {
            meta: String::new(),
            text: more,
        });
    }
    let tags = lines("tags");
    if !tags.is_empty() {
        out.push(Block::Prose {
            title: "Tags".into(),
            text: tags.iter().map(|t| format!("- `{t}`\n")).collect(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn a_field_becomes_the_block_that_fits_it() {
        let Block::Command { text, .. } = field("x", "$ cargo test\n$ cargo run") else {
            panic!()
        };
        assert_eq!(text, "$ cargo test\n$ cargo run");
        assert!(
            matches!(field("x", "`cargo test export`"), Block::Command { text, .. } if text == "$ cargo test export")
        );
        let Block::Files { files, .. } = field(
            "x",
            "- `src/a.rs`: the route\n- docs/b.md (words)\nCargo.toml",
        ) else {
            panic!()
        };
        let got: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.note.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("src/a.rs", "the route"),
                ("docs/b.md", "words"),
                ("Cargo.toml", "")
            ]
        );
        for prose in [
            "Added a route.",
            "- one\n- two",
            "See https://a.b/c",
            "`src/a.rs` and\nmore words here",
            "and/or both",
            "Node.js is what it runs on",
        ] {
            let b = field("x", prose);
            assert!(matches!(b, Block::Prose { .. }), "{b:?}");
        }
    }

    #[test]
    fn criteria_take_the_shapes_agents_send() {
        let json = r#"[{"criterion":"a","met":true,"note":"seen"},{"text":"b","passed":false},7]"#;
        assert_eq!(
            criteria(Some(json)),
            [(true, "a (seen)".to_owned()), (false, "b".to_owned())]
        );
        assert!(criteria(None).is_empty() && criteria(Some("nope")).is_empty());
    }
}
