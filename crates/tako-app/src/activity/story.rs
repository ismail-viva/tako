//! What each row of Activity says (pure): takod's feed entries and tool calls as a sentence, how
//! it came out, and the details behind it. Entries that tell one story (a message on its way, a
//! run of started sessions) become one row.

use std::collections::HashSet;

use jiff::tz::TimeZone;
use serde_json::Value;
use tako_proto::feed::{
    FeedApproval, FeedCall, FeedCheck, FeedDetail, FeedMessage, FeedStage, FeedStep, FeedTools,
    REPLACED,
};
use tako_proto::setup::{Feed, FeedEntry};

use super::model::{Actor, Outcome, Target, clock, kind_icon};
use crate::components::badge::status_label;
use crate::components::icon::{Glyph, path};
use crate::dashboard::model::{approval_label, span};
use crate::shell::nav::Destination;
use crate::watch::model::{Group, group, is_command, took};

/// The most steps shown of one row.
const STEPS: usize = 40;
/// Entries further apart than this are not one row.
const FOLD_MS: i64 = 60 * 60_000;
/// The most characters of a title or a command within a sentence.
const SAID: usize = 90;

/// What names a row while the feed moves on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum RowId {
    /// An entry, or the oldest of a run of them, by seq.
    Event(i64),
    /// A message, whatever happened to it last.
    Message(String),
    /// A session's tool calls in one stretch of time.
    Tools(String, i64),
}

impl Default for RowId {
    fn default() -> Self {
        Self::Event(0)
    }
}

/// One line of a row's details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Step {
    /// Its colour; none for a plain one.
    pub(crate) tone: Option<Outcome>,
    /// Its icon.
    pub(crate) icon: Glyph,
    /// What happened.
    pub(crate) text: String,
    /// When, or how long it took.
    pub(crate) note: String,
}

impl Step {
    fn new(
        tone: Option<Outcome>,
        icon: Glyph,
        text: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            tone,
            icon,
            text: text.into(),
            note: note.into(),
        }
    }
}

/// One stage of the strip on a workflow row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stage {
    /// Its name.
    pub(crate) name: String,
    /// How it stood; none when it hadn't started.
    pub(crate) outcome: Option<Outcome>,
    /// The row is about this one.
    pub(crate) here: bool,
}

/// One row of Activity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Its name.
    pub(crate) id: RowId,
    /// Its kind, a key of [`super::model::KINDS`].
    pub(crate) kind: &'static str,
    /// Unix ms: the newest of what it tells.
    pub(crate) at: i64,
    /// Its icon.
    pub(crate) icon: Glyph,
    /// Who it is about.
    pub(crate) actor: Actor,
    /// Their name (`You`, `Tako`, `Nova`).
    pub(crate) who: String,
    /// The sentence after the name.
    pub(crate) text: String,
    /// Moved from, to.
    pub(crate) moved: Option<(String, String)>,
    /// A message's text.
    pub(crate) quote: Option<String>,
    /// What an agent used, in a few words each.
    pub(crate) chips: Vec<(Glyph, String)>,
    /// The workflow's stages.
    pub(crate) stages: Vec<Stage>,
    /// Why, or what was found.
    pub(crate) reason: Option<String>,
    /// How it came out.
    pub(crate) outcome: Option<Outcome>,
    /// The pill's text.
    pub(crate) pill: Option<String>,
    /// The task's key.
    pub(crate) task: Option<String>,
    /// The answers you can pick, while it waits for one.
    pub(crate) options: Vec<String>,
    /// The details' lines.
    pub(crate) steps: Vec<Step>,
    /// Output as the tool or the agent wrote it.
    pub(crate) raw: Option<String>,
    /// The technical facts.
    pub(crate) facts: Vec<(&'static str, String)>,
    /// What Enter opens.
    pub(crate) target: Target,
    /// Everything the search looks in, in lower case.
    pub(crate) found: String,
}

impl Default for Row {
    fn default() -> Self {
        Self {
            id: RowId::default(),
            kind: "",
            at: 0,
            icon: path::ACTIVITY,
            actor: Actor::Tako,
            who: String::new(),
            text: String::new(),
            moved: None,
            quote: None,
            chips: Vec::new(),
            stages: Vec::new(),
            reason: None,
            outcome: None,
            pill: None,
            task: None,
            options: Vec::new(),
            steps: Vec::new(),
            raw: None,
            facts: Vec::new(),
            target: Target::Nothing,
            found: String::new(),
        }
    }
}

impl Row {
    /// The sentence with the name in front.
    #[must_use]
    pub(crate) fn sentence(&self) -> String {
        let gap = if self.text.starts_with('’') {
            ""
        } else {
            " "
        };
        format!("{}{gap}{}", self.who, self.text)
    }

    /// The row and its details as plain text, for the clipboard.
    #[must_use]
    pub(crate) fn copied(&self, tz: &TimeZone) -> String {
        let mut out = vec![format!("{} {}", clock(self.at, tz), self.sentence())];
        if let Some((from, to)) = &self.moved {
            out.push(format!("{from} → {to}"));
        }
        out.extend(self.pill.clone());
        out.extend(self.quote.clone());
        out.extend(self.reason.clone());
        out.extend(self.options.iter().map(|o| format!("- {o}")));
        out.extend(self.steps.iter().map(|s| match s.note.as_str() {
            "" => s.text.clone(),
            note => format!("{} ({note})", s.text),
        }));
        out.extend(self.raw.clone());
        out.extend(self.task.iter().map(|t| format!("Task: {t}")));
        out.extend(self.facts.iter().map(|(k, v)| format!("{k}: {v}")));
        out.join("\n")
    }

    fn done(mut self) -> Self {
        let mut all = vec![self.who.as_str(), self.text.as_str()];
        all.extend(
            [&self.task, &self.quote, &self.reason, &self.raw, &self.pill]
                .into_iter()
                .filter_map(|x| x.as_deref()),
        );
        all.extend(self.chips.iter().map(|(_, c)| c.as_str()));
        all.extend(self.steps.iter().map(|s| s.text.as_str()));
        all.extend(self.facts.iter().map(|(_, v)| v.as_str()));
        if let Some((from, to)) = &self.moved {
            all.extend([from.as_str(), to.as_str()]);
        }
        self.found = all.join("\n").to_lowercase();
        self
    }
}

/// The feed as rows, newest first.
#[must_use]
pub(crate) fn rows(feed: &Feed, tz: &TimeZone) -> Vec<Row> {
    let asked: HashSet<&str> = feed
        .entries
        .iter()
        .filter(|e| e.action == "approval.created")
        .map(|e| e.entity_id.as_str())
        .collect();
    let mut messages: HashSet<&str> = HashSet::new();
    let mut events: Vec<Row> = Vec::with_capacity(feed.entries.len());
    let mut run: Vec<&FeedEntry> = Vec::new();
    for e in &feed.entries {
        // A message's row says where it got to; one entry is enough for that.
        if e.entity_type == "message"
            && e.action != "message.escalated"
            && !messages.insert(&e.entity_id)
        {
            continue;
        }
        // The question's own row stands for the notice about it.
        if e.action == "approval.notified" && asked.contains(e.entity_id.as_str()) {
            continue;
        }
        if run.first().is_some_and(|newest| !joins(newest, e)) {
            events.push(told(&run, tz));
            run.clear();
        }
        run.push(e);
    }
    if !run.is_empty() {
        events.push(told(&run, tz));
    }
    let mut out = Vec::with_capacity(events.len() + feed.tools.len());
    let mut tools = feed.tools.iter().map(|t| used(t, tz)).peekable();
    for r in events {
        while let Some(t) = tools.next_if(|t| t.at > r.at) {
            out.push(t);
        }
        out.push(r);
    }
    out.extend(tools);
    out
}

/// Whether `e` goes in the run of everyday entries that starts with `newest`.
fn joins(newest: &FeedEntry, e: &FeedEntry) -> bool {
    let alike = newest.action == e.action
        && newest.actor_type == e.actor_type
        && newest.actor_id == e.actor_id
        && newest.created_at - e.created_at < FOLD_MS;
    alike
        && match e.action.as_str() {
            "session.created" | "setting.changed" => true,
            "task.progress_changed" => newest.entity_id == e.entity_id,
            "session.status_changed" => session_outcome(newest).or(session_outcome(e)).is_none(),
            _ => false,
        }
}

fn told(run: &[&FeedEntry], tz: &TimeZone) -> Row {
    let Some((newest, rest)) = run.split_first() else {
        return Row::default();
    };
    let mut r = row(newest, tz);
    if let Some(oldest) = rest.last() {
        let n = run.len();
        let singles: Vec<Row> = run.iter().map(|e| row(e, tz)).collect();
        r.id = RowId::Event(oldest.seq);
        match newest.action.as_str() {
            "session.created" => r.text = format!("started {n} sessions"),
            "setting.changed" => r.text = format!("changed {n} settings"),
            "session.status_changed" => {
                if singles.iter().all(|s| s.who == r.who) {
                    r.text = format!("’s session changed {n} times");
                } else {
                    (r.actor, r.who) = (Actor::Tako, "Tako".into());
                    r.text = format!("saw {n} session changes");
                    r.task = None;
                }
            }
            // The newest progress says it all.
            _ => {}
        }
        if newest.action == "session.created" && !singles.iter().all(|s| s.task == r.task) {
            r.task = None;
        }
        let steps: Vec<Step> = singles
            .iter()
            .rev()
            .map(|s| {
                let session = s.facts.iter().find(|(k, _)| *k == "Session");
                let setting = s.facts.iter().find(|(k, _)| *k == "Setting");
                let text = match (session.or(setting), &s.moved) {
                    (Some((_, v)), Some((from, to))) => format!("{v}: {from} → {to}"),
                    (Some((_, v)), None) => v.clone(),
                    _ => capital(&s.text),
                };
                Step::new(None, s.icon, text, clock(s.at, tz))
            })
            .collect();
        r.moved = None;
        r.reason = None;
        r.steps = cut_steps(steps);
        r.facts = vec![("Events", n.to_string()), ("Event", newest.action.clone())];
    }
    r.done()
}

fn capital(s: &str) -> String {
    let mut chars = s.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// `s` on one line, short enough to be part of a sentence.
fn short(s: &str) -> String {
    let line = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SAID) {
        Some((at, _)) => format!("{}…", line[..at].trim_end()),
        None => line,
    }
}

fn count(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// The last [`STEPS`] steps, with how many came before them.
fn cut_steps(mut steps: Vec<Step>) -> Vec<Step> {
    let more = steps.len().saturating_sub(STEPS);
    if more > 0 {
        steps.drain(..more);
        steps.insert(
            0,
            Step::new(None, path::MORE, format!("{more} earlier"), ""),
        );
    }
    steps
}

fn session_outcome(e: &FeedEntry) -> Option<Outcome> {
    if e.action != "session.status_changed" {
        return None;
    }
    match data(e)["to"].as_str() {
        Some("interrupted") => Some(Outcome::Interrupted),
        Some("failed") => Some(Outcome::Failed),
        _ => None,
    }
}

fn data(e: &FeedEntry) -> Value {
    e.data_json
        .as_deref()
        .and_then(|d| serde_json::from_str(d).ok())
        .unwrap_or_default()
}

/// The kind of a row about `e`: a tab's key.
fn kind_of(e: &FeedEntry) -> &'static str {
    let flow = ["stage.", "run.", "track.", "delivery."];
    match e.entity_type.as_str() {
        "task" if flow.iter().any(|p| e.action.starts_with(p)) => "workflow",
        "task" => "task",
        "message" => "message",
        "check_run" => "check_run",
        "approval" => "approval",
        "session" => "session",
        "work_item" => "work_item",
        "agent" => "agent",
        "project" | "workspace" => "project",
        // Workflows, templates and the like are set up as settings are.
        _ => "setting",
    }
}

/// One entry as a row.
fn row(e: &FeedEntry, tz: &TimeZone) -> Row {
    let kind = kind_of(e);
    let (actor, who) = match (e.actor_type.as_str(), &e.actor) {
        ("agent", Some(name)) => (Actor::Agent, name.clone()),
        ("agent", None) => (Actor::Agent, "An agent".to_owned()),
        ("daemon", _) => (Actor::Tako, "Tako".to_owned()),
        _ => (Actor::You, "You".to_owned()),
    };
    let mut r = Row {
        id: RowId::Event(e.seq),
        kind,
        at: e.created_at,
        icon: kind_icon(kind),
        actor,
        who,
        task: e.task_key.clone(),
        target: target(e),
        ..Row::default()
    };
    if let Some(s) = &e.session {
        r.facts.push(("Session", s.clone()));
    }
    let d = data(e);
    match kind {
        "task" => task(&mut r, e, &d),
        "workflow" => workflow(&mut r, e, &d, tz),
        "session" => session(&mut r, e, &d),
        _ => match &e.detail {
            Some(FeedDetail::Message(m)) => message(&mut r, e, m, tz),
            Some(FeedDetail::Check(c)) => check(&mut r, e, c),
            Some(FeedDetail::Approval(a)) => approval(&mut r, e, a),
            _ => other(&mut r, e, &d),
        },
    }
    r.facts.push(("Event", e.action.clone()));
    r
}

fn target(e: &FeedEntry) -> Target {
    match e.entity_type.as_str() {
        "session" => Target::Session {
            id: e.entity_id.clone(),
            handle: e.session.clone().unwrap_or_default(),
        },
        "approval" => Target::Approval(e.entity_id.clone()),
        "agent" => Target::Screen(Destination::Agents),
        "project" | "workspace" => Target::Screen(Destination::Projects),
        "setting" => Target::Screen(Destination::Settings),
        _ => e.task_key.clone().map_or(Target::Nothing, Target::Task),
    }
}

/// The task as a sentence names it: its title, else its key.
fn named(e: &FeedEntry) -> String {
    match (&e.title, &e.task_key) {
        (Some(t), _) if !t.trim().is_empty() => format!("“{}”", short(t)),
        (_, Some(k)) => k.clone(),
        _ => "a task".into(),
    }
}

/// `agent` as the one the row is about, when takod acted for them.
fn about(r: &mut Row, agent: Option<&String>) {
    if r.actor == Actor::Tako
        && let Some(name) = agent
    {
        r.actor = Actor::Agent;
        r.who.clone_from(name);
    }
}

/// A reason people can read: takod also logs short codes (`scheduler`) as reasons.
fn reason(d: &Value) -> Option<String> {
    let said = d["reason"].as_str()?.trim();
    said.contains(' ').then(|| said.to_owned())
}

fn come(r: &mut Row, outcome: Outcome, pill: Option<&str>) {
    r.outcome = Some(outcome);
    r.pill = pill.map(str::to_owned);
}

fn task(r: &mut Row, e: &FeedEntry, d: &Value) {
    let it = named(e);
    let of = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
    match e.action.as_str() {
        "task.lifecycle_changed" | "task.status_changed" if d["to"].is_string() => {
            let to = of("to");
            r.text = format!("moved {it}");
            r.moved = Some((status_label(&of("from")), status_label(&to)));
            r.reason = reason(d);
            match to.as_str() {
                "done" => come(r, Outcome::Done, None),
                "blocked" => come(r, Outcome::Failed, None),
                _ => {}
            }
        }
        "task.priority_changed" => {
            r.icon = path::FLAG;
            r.text = format!("changed the priority of {it}");
            if let (Some(from), Some(to)) = (d["from"].as_u64(), d["to"].as_u64()) {
                r.moved = Some((format!("P{from}"), format!("P{to}")));
            }
        }
        "task.progress_changed" if d["progress"].is_u64() => {
            r.text = format!("brought {it} to {}%", d["progress"]);
        }
        "task.committed" if d["subject"].is_string() => {
            r.icon = path::COMMIT;
            r.text = format!("committed “{}”", short(&of("subject")));
            if let Some(sha) = of("sha").get(..7) {
                r.facts.push(("Commit", sha.to_owned()));
            }
            if !of("workspace").is_empty() {
                r.facts.push(("Workspace", of("workspace")));
            }
        }
        "task.created" => {
            r.icon = path::PLUS;
            r.text = format!("created {it}");
        }
        "task.queue_moved" => r.text = format!("moved {it} in the queue"),
        "task.note_added" | "task.noted" => r.text = format!("added a note to {it}"),
        "task.rewrite_requested" => {
            r.icon = path::PENCIL;
            r.text = format!("asked for a rewrite of {it}");
        }
        "task.workspace_added" if !of("workspace").is_empty() => {
            r.text = format!("added the {} workspace to {it}", of("workspace"));
        }
        "task.dependency_added" if !of("after").is_empty() => {
            r.icon = path::LINK;
            r.text = format!("made {it} wait for {}", of("after"));
        }
        "task.configured" if !of("field").is_empty() => {
            r.icon = path::SETTINGS;
            r.text = format!("set the {} of {it}", of("field").replace('_', " "));
        }
        "task.git_changed" => {
            r.icon = path::BRANCH;
            r.text = format!("saw changes on the branch of {it}");
        }
        "task.source_updated" => r.text = format!("updated {it} from its source"),
        _ => r.text = generic(&e.action, &it),
    }
}

/// How a stage's status reads on the strip.
fn stage_outcome(status: &str) -> Option<Outcome> {
    match status {
        "passed" | "skipped" => Some(Outcome::Done),
        "failed" | "timed_out" | "cancelled" => Some(Outcome::Failed),
        "waiting" => Some(Outcome::Needs),
        "running" => Some(Outcome::Running),
        _ => None,
    }
}

fn workflow(r: &mut Row, e: &FeedEntry, d: &Value, tz: &TimeZone) {
    let it = named(e);
    if let Some(FeedDetail::Stage(s)) = &e.detail {
        about(r, e.agent.as_ref());
        stage(r, e, s, &it, tz);
        return;
    }
    let of = d["stage"]
        .as_str()
        .map(|s| status_label(&s.replace('-', "_")));
    r.reason = reason(d);
    match e.action.as_str() {
        "run.opened" => r.text = format!("started work on {it}"),
        "run.succeeded" => {
            r.text = format!("finished the work on {it}");
            come(r, Outcome::Done, Some("Done"));
        }
        "delivery.started" => {
            r.icon = path::ROCKET;
            r.text = format!("started the delivery of {it}");
        }
        "delivery.done" => {
            r.icon = path::ROCKET;
            r.text = format!("delivered {it}");
            come(r, Outcome::Done, Some("Delivered"));
        }
        "delivery.failed" => {
            r.icon = path::ROCKET;
            r.text = format!("couldn’t deliver {it}");
            come(r, Outcome::Failed, Some("Failed"));
        }
        action => match (action.strip_prefix("stage."), of) {
            (Some(verb), Some(name)) => ended(r, verb, &name, &it, false),
            _ => r.text = generic(action, &it),
        },
    }
}

/// What happened to the stage `name`; `now` when it still goes on.
fn ended(r: &mut Row, verb: &str, name: &str, it: &str, now: bool) {
    r.text = match verb {
        "started" => {
            if now {
                come(r, Outcome::Running, Some("Running"));
            }
            format!("started {name} of {it}")
        }
        "passed" => {
            come(r, Outcome::Done, Some("Passed"));
            format!("finished {name} of {it}")
        }
        "failed" => {
            come(r, Outcome::Failed, Some("Failed"));
            format!("couldn’t finish {name} of {it}")
        }
        "timed_out" => {
            come(r, Outcome::Failed, Some("Timed out"));
            format!("ran out of time on {name} of {it}")
        }
        "waiting" => format!("needs your go-ahead after {name} of {it}"),
        "retried" => format!("started {name} of {it} again"),
        "skipped" => format!("skipped {name} of {it}"),
        "reassigned" => format!("gave {name} of {it} to another agent"),
        "files_changed" => format!("changed files in {name} of {it}"),
        other => format!("{} {name} of {it}", other.replace('_', " ")),
    };
}

fn stage(r: &mut Row, e: &FeedEntry, s: &FeedStage, it: &str, tz: &TimeZone) {
    let verb = e.action.strip_prefix("stage.").unwrap_or(&e.action);
    ended(r, verb, &s.name, it, s.status == "running");
    if r.outcome == Some(Outcome::Failed) {
        r.reason.clone_from(&s.error);
    }
    r.stages = s
        .steps
        .iter()
        .map(|x| Stage {
            name: x.name.clone(),
            outcome: stage_outcome(&x.status),
            here: x.here,
        })
        .collect();
    r.steps = s
        .steps
        .iter()
        .filter(|x| x.started_at.is_some())
        .map(|x| stage_step(x, tz))
        .collect();
    r.facts.push(("Stage", s.name.clone()));
    r.facts.push(("Attempt", s.attempt.to_string()));
    if !s.workspace.is_empty() {
        r.facts.push(("Workspace", s.workspace.clone()));
    }
}

fn stage_step(x: &FeedStep, tz: &TimeZone) -> Step {
    let who = x.agent.as_deref().unwrap_or("Tako");
    let outcome = stage_outcome(&x.status);
    let (icon, did) = match x.status.as_str() {
        "passed" => (path::CHECK, "finished"),
        "failed" => (path::CLOSE, "couldn’t finish"),
        "timed_out" => (path::TIMER, "ran out of time on"),
        "skipped" => (path::CHECK, "skipped"),
        "waiting" => (path::QUESTION, "needs your go-ahead on"),
        "cancelled" => (path::CLOSE, "stopped"),
        _ => (path::PLAY, "started"),
    };
    let note = match (x.started_at, x.finished_at) {
        (Some(from), Some(to)) if to > from => format!("took {}", span(to - from)),
        (Some(at), _) => clock(at, tz),
        _ => String::new(),
    };
    Step::new(outcome, icon, format!("{who} {did} {}", x.name), note)
}

fn session(r: &mut Row, e: &FeedEntry, d: &Value) {
    match e.action.as_str() {
        "session.created" => {
            r.text = e.agent.as_ref().map_or_else(
                || "started a session".to_owned(),
                |a| format!("started a session for {a}"),
            );
        }
        "session.status_changed" => {
            let to = d["to"].as_str().unwrap_or_default();
            about(r, e.agent.as_ref());
            r.text = match to {
                "interrupted" => "’s session was interrupted".into(),
                "failed" => "’s session failed".into(),
                "waiting_approval" => "’s session waits for an answer".into(),
                "completed" | "closed" => "’s session ended".into(),
                "stopped" => "’s session was stopped".into(),
                other => format!("’s session is {}", status_label(other).to_lowercase()),
            };
            if r.actor == Actor::You {
                // You did it to an agent's session.
                r.text = format!(
                    "changed {}’s session",
                    e.agent.as_deref().unwrap_or("an agent")
                );
            }
            r.moved = Some((
                status_label(d["from"].as_str().unwrap_or_default()),
                status_label(to),
            ));
            r.reason = reason(d);
            if let Some(o) = session_outcome(e) {
                come(r, o, Some(o.label()));
            }
        }
        "session.status_note" => {
            about(r, e.agent.as_ref());
            r.icon = path::MESSAGE;
            r.text = "shared a status".into();
            r.quote = d["note"].as_str().map(str::to_owned);
        }
        "session.done" => {
            about(r, e.agent.as_ref());
            r.text = "finished its work".into();
            r.reason = d["summary"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            come(r, Outcome::Done, Some("Done"));
        }
        action => {
            let whose = e
                .agent
                .as_ref()
                .map_or_else(|| "a session".to_owned(), |a| format!("{a}’s session"));
            r.text = generic(action, &whose);
        }
    }
}

fn check(r: &mut Row, e: &FeedEntry, c: &FeedCheck) {
    about(r, e.agent.as_ref());
    let kind = status_label(&c.kind);
    let summary = c.summary.trim();
    r.reason = (!summary.is_empty()).then(|| summary.to_owned());
    r.raw = c.details.clone().filter(|d| !d.trim().is_empty());
    match e.action.as_str() {
        "check_run.passed" => {
            r.text = format!("checked {kind}: passed");
            come(r, Outcome::Done, Some("Passed"));
        }
        "check_run.failed" => {
            r.text = format!("checked {kind}: failed");
            come(r, Outcome::Failed, Some("Failed"));
        }
        action => r.text = generic(action, &format!("the {kind} check")),
    }
}

fn approval(r: &mut Row, e: &FeedEntry, a: &FeedApproval) {
    let title = short(&a.title);
    let status = status_label(&a.status);
    match e.action.as_str() {
        "approval.created" => {
            about(r, e.agent.as_ref());
            let how = match a.kind.as_str() {
                "failure" => "ran into a problem",
                "blocker" => "is blocked",
                "delivered" => "finished",
                _ => "asked you",
            };
            r.text = format!("{how}: {title}");
            if a.status == "pending" {
                come(r, Outcome::Needs, Some(Outcome::Needs.label()));
                r.options.clone_from(&a.options);
            } else {
                r.pill = Some(status);
            }
        }
        "approval.notified" => r.text = format!("told you about: {title}"),
        _ => {
            r.text = match a.status.as_str() {
                "approved" => format!("approved: {title}"),
                "rejected" => format!("said no to: {title}"),
                "changes_requested" => format!("asked for changes to: {title}"),
                "answered" => format!("answered: {title}"),
                "acknowledged" => format!("noted: {title}"),
                _ => format!("closed the question: {title}"),
            };
            if matches!(a.status.as_str(), "approved" | "answered") {
                come(r, Outcome::Done, Some(&status));
            } else {
                r.pill = Some(status);
            }
        }
    }
    r.reason = a
        .answer
        .as_ref()
        .filter(|x| !x.trim().is_empty())
        .map(|x| format!("Answer: {}", x.trim()));
    r.facts.push(("Kind", approval_label(&a.kind).to_owned()));
}

fn message(r: &mut Row, e: &FeedEntry, m: &FeedMessage, tz: &TimeZone) {
    let to: Vec<&str> = m
        .copies
        .iter()
        .map(|c| c.agent.as_deref().unwrap_or("you"))
        .collect();
    let to = match to.as_slice() {
        [] => "an agent".to_owned(),
        [one] => (*one).to_owned(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    };
    if e.action == "message.escalated" {
        r.text = format!("passed a message for {to} on to you");
    } else {
        r.id = RowId::Message(e.entity_id.clone());
        // Whoever moved it last (Tako types it, its reader reads it), the row is its sender's.
        (r.actor, r.who) = match (&m.from, m.kind.as_str()) {
            (Some(from), _) => (Actor::Agent, from.clone()),
            (None, "prompt" | "nudge") => (Actor::Tako, "Tako".into()),
            _ => (Actor::You, "You".into()),
        };
        r.text = match m.kind.as_str() {
            "prompt" => format!("gave {to} its next job"),
            "nudge" => format!("reminded {to} to go on"),
            _ => format!("sent a message to {to}"),
        };
    }
    let body = Some(m.body.trim().to_owned()).filter(|b| !b.is_empty());
    if matches!(m.kind.as_str(), "prompt" | "nudge") {
        r.raw = body;
    } else {
        r.quote = body;
    }
    r.steps.push(Step::new(
        Some(Outcome::Done),
        path::CHECK,
        "Queued",
        clock(m.sent_at, tz),
    ));
    let (mut failed, mut replaced) = (false, false);
    for c in &m.copies {
        let who = c.agent.as_deref().unwrap_or("you");
        let place = c.handle.as_deref().unwrap_or("your Inbox");
        if let Some(at) = c.delivered_at {
            let text = format!("Delivered to {place}");
            let at = clock(at, tz);
            r.steps
                .push(Step::new(Some(Outcome::Done), path::CHECK, text, at));
        }
        if let Some(at) = c.read_at {
            let text = format!("Read by {who}");
            let at = clock(at, tz);
            r.steps
                .push(Step::new(Some(Outcome::Done), path::CHECK, text, at));
        }
        if c.state == "failed" && c.error.as_deref() == Some(REPLACED) {
            replaced = true;
            r.steps
                .push(Step::new(None, path::MORE, "Replaced by a newer one", ""));
        } else if c.state == "failed" {
            failed = true;
            let text = format!("Couldn’t deliver it to {place}");
            r.steps
                .push(Step::new(Some(Outcome::Failed), path::CLOSE, text, ""));
            r.reason = r.reason.take().or_else(|| c.error.clone());
        }
    }
    if failed {
        come(r, Outcome::Failed, Some("Not delivered"));
    } else if replaced {
        r.pill = Some("Replaced".into());
    } else if !m.copies.is_empty() {
        let all = |s: &[&str]| m.copies.iter().all(|c| s.contains(&c.state.as_str()));
        r.pill = Some(if all(&["read"]) {
            "Read".into()
        } else if all(&["read", "delivered"]) {
            "Delivered".into()
        } else {
            "Queued".into()
        });
    }
}

fn other(r: &mut Row, e: &FeedEntry, d: &Value) {
    if e.action == "setting.changed" {
        r.text = "changed a setting".into();
        if let Some(key) = d["key"].as_str() {
            r.facts.push(("Setting", key.to_owned()));
        }
        return;
    }
    if e.entity_type == "work_item" {
        let of = format!("a work item of {}", named(e));
        r.text = match e.action.as_str() {
            "work_item.created" => format!("added a work item to {}", named(e)),
            action => generic(action, &of),
        };
    } else {
        let thing = e.entity_type.replace('_', " ");
        let a = if thing.starts_with(['a', 'e', 'i', 'o']) {
            "an"
        } else {
            "a"
        };
        r.text = generic(&e.action, &format!("{a} {thing}"));
    }
    if let (Some(from), Some(to)) = (d["from"].as_str(), d["to"].as_str()) {
        r.moved = Some((status_label(from), status_label(to)));
    }
}

/// `agent.unarchived` and `an agent` as `unarchived an agent`; `x.status_changed` as `changed
/// the status of x`.
fn generic(action: &str, it: &str) -> String {
    let verb = action.split_once('.').map_or(action, |(_, v)| v);
    let words = verb.replace('_', " ");
    match words.rsplit_once(' ') {
        Some((what, did @ ("changed" | "set" | "added" | "removed" | "updated"))) => {
            format!("{did} the {what} of {it}")
        }
        _ if words.ends_with("ed") => format!("{words} {it}"),
        _ => format!("logged “{words}” about {it}"),
    }
}

/// Tools that only look at a file, across the CLIs' names.
const READ_TOOLS: &[&str] = &[
    "read",
    "read_file",
    "read_many_files",
    "view",
    "open_file",
    "notebookread",
];

/// What one call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Did {
    Read,
    Edit,
    Run,
    Other,
}

fn did(call: &FeedCall) -> Did {
    if READ_TOOLS.contains(&call.tool.to_ascii_lowercase().as_str()) {
        Did::Read
    } else if is_command(&call.tool) {
        Did::Run
    } else if group("tool_call", Some(&call.tool)) == Group::Edit {
        Did::Edit
    } else {
        Did::Other
    }
}

fn did_icon(d: Did) -> Glyph {
    match d {
        Did::Read => path::DOC,
        Did::Edit => path::EDIT,
        Did::Run => path::SESSIONS,
        Did::Other => path::WRENCH,
    }
}

/// The call without the tool's name in front.
fn detail(call: &FeedCall) -> &str {
    call.summary
        .strip_prefix(call.tool.as_str())
        .map_or(call.summary.as_str(), |s| s.trim_start_matches([':', ' ']))
}

fn file_name(p: &str) -> &str {
    p.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(p)
}

/// The distinct files of the calls that did `what`, the newest first.
fn files(calls: &[FeedCall], what: Did) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for c in calls.iter().rev().filter(|c| did(c) == what) {
        let f = c.file.as_deref().unwrap_or_else(|| detail(c));
        if !f.is_empty() && !out.contains(&f) {
            out.push(f);
        }
    }
    out
}

/// A stretch of tool calls as one row.
fn used(t: &FeedTools, tz: &TimeZone) -> Row {
    let n = |d: Did| t.calls.iter().filter(|c| did(c) == d).count();
    let (read, edited) = (files(&t.calls, Did::Read), files(&t.calls, Did::Edit));
    let (ran, others) = (n(Did::Run), n(Did::Other));
    let now = t.calls.last().filter(|_| t.running);
    let some = |files: &[&str]| match files {
        [] => String::new(),
        [one] => file_name(one).to_owned(),
        [first, rest @ ..] => format!("{} and {} more", file_name(first), rest.len()),
    };
    let text = match now {
        Some(c) => match did(c) {
            Did::Run => format!("is running {}", short(detail(c))),
            Did::Edit => format!(
                "is editing {}",
                edited.first().map_or("a file", |f| file_name(f))
            ),
            Did::Read => format!(
                "is reading {}",
                read.first().map_or("a file", |f| file_name(f))
            ),
            Did::Other => format!("is using {}", c.tool),
        },
        None if !edited.is_empty() => format!("edited {}", some(&edited)),
        None if ran == 1 => t
            .calls
            .iter()
            .find(|c| did(c) == Did::Run)
            .map_or_else(String::new, |c| format!("ran {}", short(detail(c)))),
        None if ran > 1 => format!("ran {}", count(ran, "command")),
        None if !read.is_empty() => format!("read {}", some(&read)),
        None => format!("made {}", count(others.max(1), "tool call")),
    };
    let mut chips = Vec::new();
    let mut chip = |d: Did, n: usize, verb: &str, one: &str| {
        if n > 0 {
            chips.push((did_icon(d), format!("{verb} {}", count(n, one))));
        }
    };
    chip(Did::Read, read.len(), "read", "file");
    chip(Did::Edit, edited.len(), "edited", "file");
    chip(Did::Run, ran, "ran", "command");
    chip(Did::Other, others, "used", "other tool");
    let last = t.calls.len().saturating_sub(1);
    let steps = t
        .calls
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let what = did(c);
            let of = c.file.as_deref().unwrap_or_else(|| detail(c));
            let text = match what {
                Did::Run => detail(c).to_owned(),
                Did::Edit => format!("Edited {of}"),
                Did::Read => format!("Read {of}"),
                Did::Other if detail(c).is_empty() => c.tool.clone(),
                Did::Other => format!("{} {}", c.tool, detail(c)),
            };
            let on = t.running && i == last;
            let tone = match c.ok {
                Some(true) => Some(Outcome::Done),
                Some(false) => Some(Outcome::Failed),
                None if on => Some(Outcome::Running),
                None => None,
            };
            let note = match c.took_ms {
                _ if on => format!("since {}", clock(c.at, tz)),
                Some(ms) if ms >= 1000 => took(ms),
                _ => clock(c.at, tz),
            };
            Step::new(tone, did_icon(what), text, note)
        })
        .collect();
    let mut r = Row {
        id: RowId::Tools(t.session.clone(), t.slot),
        kind: "tool",
        at: t.at,
        icon: kind_icon("tool"),
        actor: Actor::Agent,
        who: t.agent.clone(),
        text,
        chips,
        task: t.task_key.clone(),
        steps: cut_steps(steps),
        facts: vec![
            ("Session", t.handle.clone()),
            ("Calls", t.calls.len().to_string()),
        ],
        target: Target::Session {
            id: t.session.clone(),
            handle: t.handle.clone(),
        },
        ..Row::default()
    };
    let o = if t.running {
        Outcome::Running
    } else {
        Outcome::Done
    };
    come(&mut r, o, Some(o.label()));
    r.done()
}

#[cfg(test)]
mod tests {
    use tako_proto::feed::FeedCopy;

    use super::*;

    const AT: i64 = 1_800_000_000_000;

    fn entry(seq: i64, kind: &str, action: &str, data: &str) -> FeedEntry {
        FeedEntry {
            seq,
            actor_type: "daemon".into(),
            action: action.into(),
            entity_type: kind.into(),
            entity_id: format!("E{seq}"),
            task_key: Some("SHOP-1".into()),
            title: Some("Cart total".into()),
            data_json: (!data.is_empty()).then(|| data.to_owned()),
            created_at: AT + seq * 60_000,
            ..FeedEntry::default()
        }
    }

    fn told(entries: Vec<FeedEntry>) -> Vec<Row> {
        let feed = Feed {
            entries,
            ..Feed::default()
        };
        rows(&feed, &TimeZone::UTC)
    }

    fn one(e: FeedEntry) -> Row {
        let mut all = told(vec![e]);
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    /// Tasks say what moved and how that is; short codes takod logs as reasons stay out.
    #[test]
    fn tasks_read_as_sentences() {
        let r = one(entry(
            1,
            "task",
            "task.lifecycle_changed",
            r#"{"from":"in_progress","to":"done","reason":"scheduler"}"#,
        ));
        assert_eq!(r.sentence(), "Tako moved “Cart total”");
        assert_eq!(r.moved, Some(("In progress".into(), "Done".into())));
        assert_eq!((r.outcome, r.reason), (Some(Outcome::Done), None));
        assert_eq!(r.target, Target::Task("SHOP-1".into()));

        let r = one(entry(
            1,
            "task",
            "task.lifecycle_changed",
            r#"{"from":"in_progress","to":"blocked","reason":"no agent can run it"}"#,
        ));
        assert_eq!(r.outcome, Some(Outcome::Failed));
        assert_eq!(r.reason.as_deref(), Some("no agent can run it"));

        let mut e = entry(1, "task", "task.priority_changed", r#"{"from":2,"to":1}"#);
        e.actor_type = "user".into();
        let r = one(e);
        assert_eq!(r.sentence(), "You changed the priority of “Cart total”");
        assert_eq!(r.moved, Some(("P2".into(), "P1".into())));

        let mut e = entry(
            1,
            "task",
            "task.committed",
            r#"{"workspace":"Backend","sha":"a41c9e2ff","subject":"Fix it"}"#,
        );
        (e.actor_type, e.actor) = ("agent".into(), Some("Nova".into()));
        let r = one(e);
        assert_eq!(r.sentence(), "Nova committed “Fix it”");
        assert!(r.facts.contains(&("Commit", "a41c9e2".into())));
        assert!(r.found.contains("fix it") && r.found.contains("shop-1"));
    }

    /// What nothing has words for still reads as a sentence.
    #[test]
    fn anything_else_reads_too() {
        let said = |kind: &str, action: &str| {
            let mut e = entry(1, kind, action, "");
            e.actor_type = "user".into();
            one(e).sentence()
        };
        assert_eq!(said("agent", "agent.unarchived"), "You unarchived an agent");
        assert_eq!(
            said("workspace", "workspace.status_changed"),
            "You changed the status of a workspace"
        );
        assert_eq!(
            said("task", "task.due"),
            "You logged “due” about “Cart total”"
        );
        assert_eq!(
            said("work_item", "work_item.created"),
            "You added a work item to “Cart total”"
        );
        assert_eq!(
            one(entry(1, "workflow", "workflow.saved", "")).kind,
            "setting"
        );
    }

    fn stage_entry(action: &str, status: &str) -> FeedEntry {
        let step = |name: &str, status: &str, from: i64, to: Option<i64>| FeedStep {
            name: name.into(),
            status: status.into(),
            agent: Some("Nova".into()),
            started_at: Some(from),
            finished_at: to,
            here: name == "Review",
        };
        let mut e = entry(1, "task", action, "");
        e.agent = Some("Nova".into());
        e.detail = Some(FeedDetail::Stage(FeedStage {
            name: "Review".into(),
            attempt: 2,
            status: status.into(),
            error: Some("no answer in 30 minutes".into()),
            workspace: "Backend".into(),
            steps: vec![
                step("Build", "passed", AT, Some(AT + 42 * 60_000)),
                step("Review", status, AT + 42 * 60_000, None),
                FeedStep {
                    name: "Validate".into(),
                    status: "not_started".into(),
                    ..FeedStep::default()
                },
            ],
        }));
        e
    }

    /// A stage is its agent's, shows its place in the workflow, and runs only while it does.
    #[test]
    fn stages_show_their_place() {
        let r = one(stage_entry("stage.started", "running"));
        assert_eq!(r.sentence(), "Nova started Review of “Cart total”");
        assert_eq!((r.kind, r.outcome), ("workflow", Some(Outcome::Running)));
        assert_eq!(r.reason, None);
        let strip: Vec<_> = r.stages.iter().map(|s| (s.outcome, s.here)).collect();
        assert_eq!(
            strip,
            [
                (Some(Outcome::Done), false),
                (Some(Outcome::Running), true),
                (None, false)
            ]
        );
        let steps: Vec<_> = r.steps.iter().map(|s| (&*s.text, &*s.note)).collect();
        assert_eq!(
            steps,
            [
                ("Nova finished Build", "took 42m"),
                ("Nova started Review", "08:42")
            ]
        );
        assert_eq!(one(stage_entry("stage.started", "passed")).outcome, None);
        let r = one(stage_entry("stage.timed_out", "timed_out"));
        assert_eq!(r.pill.as_deref(), Some("Timed out"));
        assert_eq!(r.reason.as_deref(), Some("no answer in 30 minutes"));
        // Waiting for you is the question's to count.
        assert_eq!(one(stage_entry("stage.waiting", "waiting")).outcome, None);
        // Without its details the entry's own data does.
        let r = one(entry(
            1,
            "task",
            "stage.passed",
            r#"{"stage":"code_review"}"#,
        ));
        assert_eq!(r.sentence(), "Tako finished Code review of “Cart total”");
    }

    fn message_entry(seq: i64, action: &str, kind: &str, state: &str) -> FeedEntry {
        let mut e = entry(seq, "message", action, "");
        e.entity_id = "M1".into();
        e.detail = Some(FeedDetail::Message(FeedMessage {
            kind: kind.into(),
            from: (kind == "message").then(|| "Orion".into()),
            body: "Please fix the badge.".into(),
            sent_at: AT,
            copies: vec![FeedCopy {
                agent: Some("Nova".into()),
                handle: Some("nova@SHOP-1.be".into()),
                state: state.into(),
                delivered_at: Some(AT + 60_000),
                read_at: (state == "read").then_some(AT + 120_000),
                error: (state == "failed").then(|| "the session ended".into()),
            }],
        }));
        e
    }

    /// A message is one row, its sender's, with its way as steps; a job Tako typed is no bubble.
    #[test]
    fn a_message_is_one_row() {
        let all = told(
            ["message.read", "message.delivered", "message.sent"]
                .iter()
                .zip([3, 2, 1])
                .map(|(a, seq)| message_entry(seq, a, "message", "read"))
                .collect(),
        );
        assert_eq!(all.len(), 1);
        let r = &all[0];
        assert_eq!(r.id, RowId::Message("M1".into()));
        assert_eq!(r.sentence(), "Orion sent a message to Nova");
        assert_eq!(r.quote.as_deref(), Some("Please fix the badge."));
        assert_eq!((r.outcome, r.pill.as_deref()), (None, Some("Read")));
        let steps: Vec<_> = r.steps.iter().map(|s| &*s.text).collect();
        assert_eq!(
            steps,
            ["Queued", "Delivered to nova@SHOP-1.be", "Read by Nova"]
        );

        let r = one(message_entry(1, "message.failed", "message", "failed"));
        assert_eq!(r.outcome, Some(Outcome::Failed));
        assert_eq!(r.reason.as_deref(), Some("the session ended"));
        let mut e = message_entry(1, "message.sent", "nudge", "failed");
        if let Some(FeedDetail::Message(m)) = &mut e.detail {
            m.copies[0].error = Some(REPLACED.into());
        }
        let r = one(e);
        assert_eq!((r.outcome, r.pill.as_deref()), (None, Some("Replaced")));
        let r = one(message_entry(1, "message.sent", "prompt", "delivered"));
        assert_eq!(r.sentence(), "Tako gave Nova its next job");
        assert_eq!((r.quote, r.pill.as_deref()), (None, Some("Delivered")));
        assert!(r.raw.is_some());
    }

    fn approval_entry(seq: i64, action: &str, status: &str) -> FeedEntry {
        let mut e = entry(seq, "approval", action, "");
        e.entity_id = "A1".into();
        e.agent = Some("Nova".into());
        e.detail = Some(FeedDetail::Approval(FeedApproval {
            kind: "clarification".into(),
            title: "Local dates or UTC?".into(),
            options: vec!["Local".into(), "UTC".into()],
            status: status.into(),
            answer: (status == "answered").then(|| "UTC".into()),
        }));
        e
    }

    /// A question needs you until it is answered; the notice about it is no row of its own.
    #[test]
    fn a_question_waits_until_it_is_answered() {
        let all = told(vec![
            approval_entry(2, "approval.notified", "pending"),
            approval_entry(1, "approval.created", "pending"),
        ]);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].sentence(), "Nova asked you: Local dates or UTC?");
        assert_eq!(all[0].outcome, Some(Outcome::Needs));
        assert_eq!(all[0].options, ["Local", "UTC"]);
        // A notice asks nothing.
        let mut e = approval_entry(1, "approval.created", "pending");
        if let Some(FeedDetail::Approval(a)) = &mut e.detail {
            a.kind = "failure".into();
            a.title = "nova@SHOP-2.be stopped".into();
        }
        let r = one(e);
        assert_eq!(
            r.sentence(),
            "Nova ran into a problem: nova@SHOP-2.be stopped"
        );
        assert_eq!(r.outcome, Some(Outcome::Needs));
        let r = one(approval_entry(1, "approval.created", "answered"));
        assert_eq!((r.outcome, r.pill.as_deref()), (None, Some("Answered")));
        assert!(r.options.is_empty());
        assert_eq!(r.reason.as_deref(), Some("Answer: UTC"));
    }

    /// Everyday entries in a row become one that lists them; what went wrong stands alone.
    #[test]
    fn everyday_entries_fold() {
        let session = |seq: i64, action: &str, data: &str| {
            let mut e = entry(seq, "session", action, data);
            e.session = Some(format!("nova@SHOP-{seq}.be"));
            e.agent = Some("Nova".into());
            e.task_key = Some(format!("SHOP-{seq}"));
            e
        };
        let to = |s: &str| format!(r#"{{"from":"running","to":"{s}"}}"#);
        let all = told(vec![
            session(9, "session.status_changed", &to("idle")),
            session(8, "session.status_changed", &to("waiting_approval")),
            session(7, "session.status_changed", &to("interrupted")),
            session(6, "session.status_changed", &to("idle")),
            session(5, "session.created", ""),
            session(4, "session.created", ""),
            session(3, "session.created", ""),
        ]);
        let said: Vec<String> = all.iter().map(Row::sentence).collect();
        assert_eq!(
            said,
            [
                "Nova’s session changed 2 times",
                "Nova’s session was interrupted",
                "Nova’s session is idle",
                "Tako started 3 sessions"
            ]
        );
        assert_eq!(all[0].id, RowId::Event(8), "named by its oldest entry");
        assert_eq!(all[0].steps[1].text, "nova@SHOP-9.be: Running → Idle");
        assert_eq!(all[1].outcome, Some(Outcome::Interrupted));
        assert_eq!((all[3].steps.len(), &all[3].task), (3, &None));
        // Two hours apart they are two stories.
        let mut old = session(1, "session.created", "");
        old.created_at -= 2 * FOLD_MS;
        assert_eq!(told(vec![session(2, "session.created", ""), old]).len(), 2);
    }

    fn call(tool: &str, of: &str, ok: Option<bool>) -> FeedCall {
        FeedCall {
            tool: tool.into(),
            file: of.starts_with("src/").then(|| of.to_owned()),
            summary: format!("{tool}: {of}"),
            at: AT,
            took_ms: ok.map(|_| 3_100),
            ok,
        }
    }

    /// Tool calls read as what the agent did, with each call behind it, among the entries.
    #[test]
    fn tool_calls_say_what_was_done() {
        let mut t = FeedTools {
            session: "S1".into(),
            handle: "nova@SHOP-1.be".into(),
            agent: "Nova".into(),
            slot: 4,
            at: AT + 90_000,
            calls: vec![
                call("Read", "src/a.ts", Some(true)),
                call("Edit", "src/a.ts", Some(true)),
                call("Edit", "src/a.ts", Some(true)),
                call("Edit", "src/ui/badge.tsx", Some(true)),
                call("Bash", "npm test", Some(false)),
            ],
            ..FeedTools::default()
        };
        let feed = |t: &FeedTools| Feed {
            entries: vec![
                entry(2, "task", "task.created", ""),
                entry(1, "task", "task.created", ""),
            ],
            tools: vec![t.clone()],
            ..Feed::default()
        };
        let all = rows(&feed(&t), &TimeZone::UTC);
        assert_eq!(all[1].kind, "tool", "between the entries, by time");
        let r = &all[1];
        assert_eq!(r.sentence(), "Nova edited badge.tsx and 1 more");
        let chips: Vec<_> = r.chips.iter().map(|(_, c)| &**c).collect();
        assert_eq!(chips, ["read 1 file", "edited 2 files", "ran 1 command"]);
        assert_eq!(
            (r.steps[4].text.as_str(), r.steps[4].note.as_str()),
            ("npm test", "3.1s")
        );
        assert_eq!(r.steps[4].tone, Some(Outcome::Failed));
        assert_eq!(r.outcome, Some(Outcome::Done));

        t.running = true;
        t.calls.push(call("Bash", "pytest -q tests/cart", None));
        let r = &rows(&feed(&t), &TimeZone::UTC)[1];
        assert_eq!(r.sentence(), "Nova is running pytest -q tests/cart");
        assert_eq!(r.outcome, Some(Outcome::Running));
        t.running = false;
        t.calls = vec![call("Grep", "coupon", Some(true)); 60];
        let r = &rows(&feed(&t), &TimeZone::UTC)[1];
        assert_eq!(r.sentence(), "Nova made 60 tool calls");
        assert_eq!(r.steps.len(), STEPS + 1);
        assert_eq!(r.steps[0].text, "20 earlier");
    }
}
