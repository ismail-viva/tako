//! The Settings screen's pure parts: its sections, the keys it edits with their limits, values
//! as takod resolves them, and the template and row forms.

use serde_json::{Map, Value, json};
use tako_proto::setup::{
    CreateParams, SettingSetParams, TemplateDuplicateParams, TemplateResetParams, UpdateParams,
};

use crate::connection::SetupCall;
use crate::store::Setup;

/// One entry of the section list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Section {
    /// Its name in `settings.open`.
    pub(crate) code: &'static str,
    /// What the list and the heading say.
    pub(crate) name: &'static str,
    /// The line under the heading.
    pub(crate) desc: &'static str,
}

/// Settings' sections, the everyday ones first ([`GROUPS`]). What belongs to one project (its sources and delivery) is on Projects.
pub(crate) const SECTIONS: [Section; 10] = [
    Section {
        code: "general",
        name: "General",
        desc: "Text, the window, and how Tako starts. Changes apply at once.",
    },
    Section {
        code: "automation",
        name: "Automation",
        desc: "How far Tako goes before it asks you. A project can have its own, and so can a task.",
    },
    Section {
        code: "sessions",
        name: "Sessions",
        desc: "How agent sessions resume and when Tako calls a session failed.",
    },
    Section {
        code: "keybindings",
        name: "Keybindings",
        desc: "Every action, the keys that run it, and where. Changes apply at once.",
    },
    Section {
        code: "themes",
        name: "Themes",
        desc: "How Tako looks. Move over a theme to preview it, press Enter to use it.",
    },
    Section {
        code: "data",
        name: "Data and daemon",
        desc: "The background daemon, your backups, and everything Tako stores.",
    },
    Section {
        code: "task_types",
        name: "Task types",
        desc: "What kind of work a task is, and which workflow each kind runs at every level. \
               Built-ins can be edited but not archived; a project row with the same code \
               overrides the global one.",
    },
    Section {
        code: "workflows",
        name: "Workflows",
        desc: "The stages a task's workspace goes through, as one graph per profile. Built-in \
               workflows are read only: make a copy, edit its draft, then publish. Running \
               tasks keep the version they started on.",
    },
    Section {
        code: "templates",
        name: "Prompt templates",
        desc: "What Tako tells an agent, and when. Each moment sends one template: the one in use.",
    },
    Section {
        code: "clis",
        name: "Agent CLIs",
        desc: "How the daemon drives each coding agent: launch and resume commands, the \
               patterns it watches for and where transcripts live.",
    },
];

/// The list's headings, each with the first section under it.
pub(crate) const GROUPS: [(usize, &str); 2] = [(GENERAL, "Everyday"), (TYPES, "Advanced")];

/// General.
pub(crate) const GENERAL: usize = 0;
/// Automation.
pub(crate) const AUTOMATION: usize = 1;
/// Sessions.
pub(crate) const SESSIONS: usize = 2;
/// Keybindings.
pub(crate) const KEYS: usize = 3;
/// Themes.
pub(crate) const THEMES: usize = 4;
/// Data and daemon.
pub(crate) const DATA: usize = 5;
/// Task types and the workflow each uses per level (step 11.7).
pub(crate) const TYPES: usize = 6;
/// The workflow builder (step 11.5).
pub(crate) const WORKFLOWS: usize = 7;
/// Prompt templates.
pub(crate) const TEMPLATES: usize = 8;
/// Agent CLIs.
pub(crate) const CLIS: usize = 9;
/// A project's task sources: a tab on Projects, drawn and edited like a section here.
pub(crate) const SOURCES: usize = 10;
/// A project's delivery pipeline: a tab on Projects too.
pub(crate) const DELIVERY: usize = 11;

/// What kind of control a key gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A switch.
    Bool,
    /// A number with − and + inside takod's limits.
    Int {
        /// The smallest value takod takes.
        min: i64,
        /// The largest value takod takes.
        max: i64,
        /// How much − and + move it.
        by: i64,
    },
    /// A number that goes through a list of sensible values, said in words.
    Steps(&'static [i64], Unit),
    /// A switch: whether the list the key holds has this value.
    Has(&'static str),
    /// One of a fixed list (takod's choices), cycled.
    Choice(&'static [&'static str]),
    /// A font installed on the system (or bundled), picked from a list.
    Font,
    /// One line of text, edited in a small form.
    Text,
}

/// What a [`Kind::Steps`] number counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    /// How often something is done.
    Times,
    /// Minutes, said in hours from one on.
    Minutes,
    /// Days, said in years from one on; 0 is for ever.
    Days,
}

/// `n` in words: `2 times`, `1.5 hours`, `90 days`.
#[must_use]
pub(crate) fn said(n: i64, unit: Unit) -> String {
    let of = |n: i64, one: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {one}s")
        }
    };
    match unit {
        Unit::Times if n == 0 => "Never".into(),
        Unit::Times => of(n, "time"),
        Unit::Minutes if n < 60 => of(n, "minute"),
        Unit::Minutes if n % 60 == 0 => of(n / 60, "hour"),
        Unit::Minutes if n % 30 == 0 => format!("{}.5 hours", n / 60),
        Unit::Minutes => format!("{} h {} min", n / 60, n % 60),
        Unit::Days if n == 0 => "For ever".into(),
        Unit::Days if n % 365 == 0 => of(n / 365, "year"),
        Unit::Days => of(n, "day"),
    }
}

/// A setting the screen edits; `default` is takod's schema default, as JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key {
    /// The setting key.
    pub(crate) key: &'static str,
    /// The row's title.
    pub(crate) title: &'static str,
    /// The row's help line.
    pub(crate) help: &'static str,
    /// Its control.
    pub(crate) kind: Kind,
    /// takod's default, as JSON text.
    pub(crate) default: &'static str,
}

const fn key(
    key: &'static str,
    title: &'static str,
    help: &'static str,
    kind: Kind,
    default: &'static str,
) -> Key {
    Key {
        key,
        title,
        help,
        kind,
        default,
    }
}

/// General: Text.
pub(crate) const TEXT: [Key; 3] = [
    key(
        "ui.font",
        "Interface font",
        "System, or any font installed on this computer",
        Kind::Font,
        "\"System\"",
    ),
    key(
        "ui.font_size",
        "Interface size",
        "In points",
        Kind::Int {
            min: 11,
            max: 16,
            by: 1,
        },
        "13",
    ),
    key(
        "ui.font_mono",
        "Code font",
        "For keys, ids, handles and terminals",
        Kind::Font,
        "\"JetBrainsMono Nerd Font\"",
    ),
];

/// General: Window.
pub(crate) const WINDOW: [Key; 2] = [
    key(
        "ui.glass",
        "Glass effect",
        "A soft blur of what is behind the window",
        Kind::Choice(&["auto", "off", "sidebar", "window"]),
        "\"auto\"",
    ),
    key(
        "ui.glass_opacity",
        "Glass opacity",
        "Lower lets more of the desktop through",
        Kind::Int {
            min: 40,
            max: 100,
            by: 5,
        },
        "85",
    ),
];

/// General: App.
pub(crate) const APP: [Key; 2] = [
    key(
        "ui.launch_at_login",
        "Open Tako at login",
        "The background daemon keeps running either way",
        Kind::Bool,
        "false",
    ),
    key(
        "ui.menu_bar",
        "Show the Needs you count",
        "On the app icon and its menu",
        Kind::Bool,
        "true",
    ),
];

/// Automation: when Tako asks you, drawn as three cards.
pub(crate) const AUTONOMY: [Key; 1] = [key(
    "automation.autonomy",
    "When Tako asks you",
    "Only when agents are stuck, before each merge, or at every step",
    Kind::Choice(&["when_stuck", "before_merge", "every_step"]),
    r#""before_merge""#,
)];

/// Automation: what else decides whether you hear of a task.
pub(crate) const HEAR: [Key; 4] = [
    key(
        "automation.review_outside",
        "Review tasks from outside",
        "GitHub, GitLab, Planio and Slack tasks wait for you, unless you trust the source.",
        Kind::Bool,
        "true",
    ),
    key(
        "automation.notify_on",
        "Tell me when a task is done",
        "A system notification, besides everything that needs you.",
        Kind::Has("done"),
        r#"["approval","blocker","clarification","done"]"#,
    ),
    key(
        "automation.send_backs",
        "Fix a failed merge or check by itself",
        "How often it goes back to the developer before you hear of it.",
        Kind::Steps(&[0, 1, 2, 3, 4, 5], Unit::Times),
        "2",
    ),
    key(
        "automation.stage_timeout_minutes",
        "Stage time limit",
        "A stage that runs longer is stopped and tried again.",
        Kind::Steps(
            &[
                5, 10, 15, 30, 45, 60, 90, 120, 180, 240, 360, 480, 720, 1440,
            ],
            Unit::Minutes,
        ),
        "120",
    ),
];

/// Data and daemon: how long the old stays.
pub(crate) const KEEP: Key = key(
    "data.keep_days",
    "Keep old data for",
    "Activity, transcripts of finished tasks and automatic backups. Tasks and token counts stay.",
    Kind::Steps(&[7, 14, 30, 60, 90, 180, 365, 730, 3650, 0], Unit::Days),
    "90",
);

/// Automation: the profile new tasks run on.
pub(crate) const PROFILE: [Key; 1] = [key(
    "automation.profile",
    "Profile for new tasks",
    "Picks each workflow's graph and each agent's model; a task can set its own",
    Kind::Choice(&["economy", "balanced", "performance"]),
    "\"balanced\"",
)];

/// Automation: the limits.
pub(crate) const LIMITS: [Key; 2] = [
    key(
        "automation.max_parallel_tasks",
        "Tasks running at once",
        "Per project, 1 to 50",
        Kind::Int {
            min: 1,
            max: 50,
            by: 1,
        },
        "2",
    ),
    key(
        "automation.max_active_stages",
        "Workflow stages at once",
        "Across all projects, 1 to 100; always global",
        Kind::Int {
            min: 1,
            max: 100,
            by: 1,
        },
        "8",
    ),
];

/// Sessions: Resume.
pub(crate) const RESUME: [Key; 3] = [
    key(
        "resume.on_start",
        "Resume interrupted sessions at start",
        "Only sessions that were working come back by themselves",
        Kind::Bool,
        "true",
    ),
    key(
        "resume.max_parallel",
        "Sessions resumed at once",
        "Interrupted sessions resume in batches",
        Kind::Int {
            min: 1,
            max: 10,
            by: 1,
        },
        "3",
    ),
    key(
        "resume.recap",
        "Paste a recap when there is no resume token",
        "Task, pinned notes, last status and unread messages",
        Kind::Bool,
        "true",
    ),
];

/// Sessions: Health.
pub(crate) const HEALTH: [Key; 2] = [
    key(
        "session.heartbeat_seconds",
        "Heartbeat every",
        "Seconds, while a session is alive",
        Kind::Int {
            min: 1,
            max: 30,
            by: 1,
        },
        "5",
    ),
    key(
        "session.failed_after_seconds",
        "Failed after silence of",
        "Seconds with no heartbeat and no process",
        Kind::Int {
            min: 10,
            max: 300,
            by: 10,
        },
        "30",
    ),
];

/// Delivery: the pipeline's steps.
pub(crate) const PIPELINE: [Key; 3] = [
    key(
        "delivery.health_command",
        "Health check",
        "Runs in each repo after the merge; empty skips it",
        Kind::Text,
        r#""""#,
    ),
    key(
        "delivery.deploy_command",
        "Deploy command",
        "Runs in each repo after the health check; empty skips deploy",
        Kind::Text,
        r#""""#,
    ),
    key(
        "delivery.release_tag",
        "Release tag",
        "Tag on each merge commit, {key} is the task key; empty skips it",
        Kind::Text,
        r#""""#,
    ),
];

/// Delivery: how branches land.
pub(crate) const MERGE: [Key; 2] = [
    key(
        "delivery.target_branch",
        "Target branch",
        "Empty uses each workspace's default branch",
        Kind::Text,
        r#""""#,
    ),
    key(
        "delivery.deploy_env",
        "Deploy environment",
        "Given to the deploy command as TAKO_DEPLOY_ENV",
        Kind::Text,
        r#""""#,
    ),
];

/// A section's titled groups of setting rows: title, the hint beside it, the rows.
pub(crate) fn groups(at: usize) -> Vec<(&'static str, &'static str, &'static [Key])> {
    match at {
        GENERAL => vec![
            ("Text", "every screen scales with the size", &TEXT),
            ("Window", "how much of the desktop shows through", &WINDOW),
            ("Startup and notifications", "", &APP),
        ],
        AUTOMATION => vec![
            ("When Tako asks you", "", &AUTONOMY),
            ("More", "", &HEAR),
            ("Limits", "", &LIMITS),
            ("Profile", "", &PROFILE),
        ],
        DELIVERY => vec![
            ("Pipeline", "enter edits", &PIPELINE),
            ("Merge and deploy", "", &MERGE),
        ],
        SESSIONS => vec![("Resume", "", &RESUME), ("Health", "", &HEALTH)],
        _ => Vec::new(),
    }
}

/// The keys section `at` lists, in row order; empty for the editors.
pub(crate) fn keys(at: usize) -> Vec<Key> {
    groups(at)
        .into_iter()
        .flat_map(|(_, _, k)| k.iter().copied())
        .collect()
}

/// What the setting `key` is called here; `None` for one no screen shows by name.
pub(crate) fn title_of(name: &str) -> Option<&'static str> {
    (0..=DELIVERY)
        .flat_map(keys)
        .chain([KEEP])
        .find(|k| k.key == name)
        .map(|k| k.title)
}

/// Where a setting is written: everywhere, or one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The global row.
    #[default]
    Global,
    /// One project's row (its id).
    Project(String),
}

/// Where a shown value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// No row: takod's default.
    Default,
    /// The global row.
    Global,
    /// The project's own row.
    Project,
}

impl Source {
    /// The note after a row's title.
    pub(crate) fn note(self, scope: &Scope) -> &'static str {
        match (self, scope) {
            (Self::Default, _) => "built-in default",
            (Self::Global, Scope::Project(_)) => "set globally",
            (Self::Global, Scope::Global) | (Self::Project, Scope::Global) => "",
            (Self::Project, Scope::Project(_)) => "this project",
        }
    }
}

fn row_value(setup: &Setup, key: &str, scope: &str, id: Option<&str>) -> Option<Value> {
    setup
        .settings
        .iter()
        .find(|s| {
            // Global rows carry an empty scope id.
            text(s, "key") == key
                && text(s, "scope") == scope
                && (id.is_none() || s.get("scope_id").and_then(Value::as_str) == id)
        })
        .and_then(|s| match s.get("value_json") {
            Some(Value::String(raw)) => serde_json::from_str(raw).ok(),
            other => other.cloned(),
        })
}

/// A key's value at `scope` as takod's lookup gives it, and where it came from.
pub(crate) fn resolve(setup: &Setup, key: &Key, scope: &Scope) -> (Value, Source) {
    if let Scope::Project(id) = scope
        && let Some(v) = row_value(setup, key.key, "project", Some(id))
    {
        return (v, Source::Project);
    }
    if let Some(v) = row_value(setup, key.key, "global", None) {
        return (v, Source::Global);
    }
    (
        serde_json::from_str(key.default).unwrap_or(Value::Null),
        Source::Default,
    )
}

/// Whether `key` follows the scope card (global or this project); the rest are global only.
pub(crate) fn scoped(key: &str) -> bool {
    (key.starts_with("automation.") || key.starts_with("delivery."))
        && key != "automation.max_active_stages"
}

/// `setting.set` for `key` at `scope`.
pub(crate) fn set(key: &str, scope: &Scope, value: Value) -> SetupCall {
    let (scope, scope_id) = match scope {
        Scope::Global => ("global".to_owned(), None),
        Scope::Project(id) => ("project".to_owned(), Some(id.clone())),
    };
    SetupCall::SetSetting(SettingSetParams {
        key: key.to_owned(),
        scope,
        scope_id,
        value,
    })
}

/// A number moved by `delta`, kept inside the key's limits; `None` when nothing changes.
pub(crate) fn step(value: &Value, kind: Kind, delta: i64) -> Option<Value> {
    let (now, to) = match kind {
        Kind::Int { min, max, by } => {
            let now = value.as_i64().unwrap_or(min);
            let to = now.saturating_add(delta.saturating_mul(by)).clamp(min, max);
            (now, to)
        }
        Kind::Steps(list, _) => {
            let now = value.as_i64().unwrap_or_default();
            // A value set elsewhere sits between two steps.
            let at = list.iter().position(|n| *n == now);
            let above = || list.iter().position(|n| *n > now).unwrap_or(list.len());
            let to = match (at, delta > 0) {
                (Some(i), true) => (i + 1).min(list.len().saturating_sub(1)),
                (Some(i), false) => i.saturating_sub(1),
                (None, true) => above().min(list.len().saturating_sub(1)),
                (None, false) => above().saturating_sub(1),
            };
            (now, list.get(to).copied().unwrap_or(now))
        }
        _ => return None,
    };
    (to != now).then(|| json!(to))
}

/// The list `value` with `item` in it, or without it.
pub(crate) fn with_item(value: &Value, item: &str, on: bool) -> Value {
    let mut list: Vec<Value> = value.as_array().cloned().unwrap_or_default();
    list.retain(|v| v.as_str() != Some(item));
    if on {
        list.push(json!(item));
    }
    json!(list)
}

/// Whether the list `value` has `item`.
pub(crate) fn has_item(value: &Value, item: &str) -> bool {
    value
        .as_array()
        .is_some_and(|l| l.iter().any(|v| v.as_str() == Some(item)))
}

/// The item after (or before) `now` in `list`, wrapping.
pub(crate) fn cycle<'a>(list: &[&'a str], now: &str, back: bool) -> &'a str {
    let n = list.len();
    if n == 0 {
        return "";
    }
    let at = list.iter().position(|x| *x == now).unwrap_or(0);
    list[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn flag(v: &Value, k: &str) -> Option<bool> {
    match v.get(k) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => Some(n.as_i64() != Some(0)),
        _ => None,
    }
}

fn is_archived(v: &Value) -> bool {
    v.get("archived_at").is_some_and(|a| !a.is_null())
}

/// The template kinds, in order; others follow by name.
pub(crate) const KINDS: [&str; 3] = ["launch", "recap", "collaboration"];

/// A kind as a heading says it.
pub(crate) fn kind_label(kind: &str) -> String {
    if kind == "collaboration" {
        return "Agent Collaboration".to_owned();
    }
    let mut s = kind.replace('_', " ");
    if let Some(first) = s.get(..1).map(str::to_uppercase) {
        s.replace_range(..1, &first);
    }
    s
}

/// A template row as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Template {
    /// Its id.
    pub(crate) id: String,
    /// `launch`, `intake`, ….
    pub(crate) kind: String,
    /// Its name; `template.<kind>` picks one by name.
    pub(crate) name: String,
    /// Its text, with `{{variables}}`.
    pub(crate) body: String,
    /// Shipped with Tako.
    pub(crate) builtin: bool,
    /// The one `template.<kind>` picks globally.
    pub(crate) active: bool,
    /// Archived.
    pub(crate) archived: bool,
    /// A built-in whose body is no longer the one Tako ships.
    pub(crate) edited: bool,
}

/// The templates, grouped by kind in [`KINDS`] order, each marked when it's the active one.
pub(crate) fn templates(setup: &Setup) -> Vec<Template> {
    let mut out: Vec<Template> = setup
        .templates
        .iter()
        .filter(|t| t.get("project_id").is_none_or(Value::is_null))
        .map(|t| {
            let kind = text(t, "kind").to_owned();
            let name = text(t, "name").to_owned();
            let active = active_name(setup, &kind) == name;
            Template {
                id: text(t, "id").to_owned(),
                builtin: flag(t, "is_builtin").unwrap_or(false),
                body: text(t, "body").to_owned(),
                kind,
                name,
                active,
                archived: is_archived(t),
                edited: flag(t, "edited").unwrap_or(false),
            }
        })
        .collect();
    let rank = |k: &str| KINDS.iter().position(|x| *x == k).unwrap_or(KINDS.len());
    out.sort_by(|a, b| {
        (rank(&a.kind), &a.kind, !a.builtin, &a.name).cmp(&(
            rank(&b.kind),
            &b.kind,
            !b.builtin,
            &b.name,
        ))
    });
    out
}

/// The template name `template.<kind>` picks globally.
pub(crate) fn active_name(setup: &Setup, kind: &str) -> String {
    row_value(setup, &format!("template.{kind}"), "global", None)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "default".to_owned())
}

/// The kinds of source a project can add (the manual one comes with it).
pub(crate) const SOURCE_KINDS: [&str; 4] = ["github", "gitlab", "slack", "planio"];

/// A form field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// A row's name.
    Name,
    /// A new row's code.
    Code,
    /// A row's description.
    Description,
    /// Template body.
    Body,
    /// CLI launch command.
    Launch,
    /// CLI resume command.
    Resume,
    /// CLI resume strategy: flag, capture or none.
    Strategy,
    /// The pattern that reads a resume token from the screen.
    ResumePattern,
    /// The pattern that shows the CLI is idle.
    Idle,
    /// The pattern of a permission prompt.
    Permission,
    /// The pattern that shows a cleared conversation.
    Clear,
    /// The keys that interrupt the CLI.
    Interrupt,
    /// Where the transcript file is.
    Locator,
    /// The transcript format.
    Format,
    /// A task type's icon name.
    Icon,
    /// A hex colour.
    Color,
    /// A workflow, picked from the definitions (step 11.7).
    Workflow,
    /// A source's kind: github, gitlab, slack or planio (new sources only, step 12.1).
    Kind,
    /// Where a source reads: a GitHub repository, GitLab or Planio project, or Slack channel.
    Repo,
    /// A GitLab or Planio host.
    Host,
    /// The `TAKO_` environment variable that holds a Slack or Planio token.
    TokenEnv,
    /// The Planio status a Done issue moves to.
    DoneStatus,
    /// A source's label filter, comma separated.
    Labels,
    /// Whether a source imports pull requests too.
    IncludePrs,
    /// A source's sync interval in minutes.
    Sync,
    /// The state a source's new items start in.
    Initial,
    /// A source's default task type.
    DefaultType,
    /// A source's default priority.
    Priority,
    /// Approve imported items that intake is sure about.
    AutoApprove,
    /// A setting's text value.
    Value,
}

impl Field {
    /// The label left of the field.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Code => "Code",
            Self::Description => "Description",
            Self::Body => "Body",
            Self::Launch => "Launch",
            Self::Resume => "Resume",
            Self::Strategy => "Strategy",
            Self::ResumePattern => "Resume pattern",
            Self::Idle => "Idle",
            Self::Permission => "Permission",
            Self::Clear => "Clear",
            Self::Interrupt => "Interrupt",
            Self::Locator => "Transcript",
            Self::Format => "Format",
            Self::Icon => "Icon",
            Self::Color => "Colour",
            Self::Workflow => "Workflow",
            Self::Kind => "Kind",
            Self::Repo => "Repository",
            Self::Host => "Host",
            Self::TokenEnv => "Token variable",
            Self::DoneStatus => "Done status",
            Self::Labels => "Labels",
            Self::IncludePrs => "Pull requests",
            Self::Sync => "Sync every",
            Self::Initial => "New items start in",
            Self::DefaultType => "Default type",
            Self::Priority => "Default priority",
            Self::AutoApprove => "Auto-approve",
            Self::Value => "Value",
        }
    }

    /// The hint in an empty field.
    pub(crate) fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "Strict TDD",
            Self::Code => "strict_tdd",
            Self::Description => "One line on when to use it",
            Self::Body => "You are {{agent.name}} on {{task.key}}.",
            Self::Launch => "claude --model {model} {args}",
            Self::Resume => "claude --resume {resume_token}",
            Self::ResumePattern => "None, e.g. session id: (\\S+)",
            Self::Idle => "a regex, e.g. ^> $",
            Self::Permission => "None, e.g. Allow .*\\?",
            Self::Clear => "None, e.g. ^/clear",
            Self::Interrupt => "None, e.g. escape",
            Self::Locator => "None, e.g. ~/.claude/projects/{cwd_slug}/{resume_token}.jsonl",
            Self::Icon => "bug, spark, flask…",
            Self::Color => "#3fcad8",
            Self::Repo => "owner/name",
            Self::Host => "gitlab.com",
            Self::TokenEnv => "TAKO_SLACK_TOKEN",
            Self::DoneStatus => "None: a note only, e.g. 5",
            Self::Labels => "All, or e.g. tako, bug",
            Self::Sync => "5",
            Self::Value => "Empty turns it off",
            Self::Strategy
            | Self::Format
            | Self::Workflow
            | Self::Kind
            | Self::IncludePrs
            | Self::Initial
            | Self::DefaultType
            | Self::Priority
            | Self::AutoApprove => "",
        }
    }

    /// Picked from a few options.
    pub(crate) fn choice(self) -> bool {
        matches!(
            self,
            Self::Strategy
                | Self::Format
                | Self::Workflow
                | Self::Kind
                | Self::IncludePrs
                | Self::Initial
                | Self::DefaultType
                | Self::Priority
                | Self::AutoApprove
        )
    }

    /// Takes several lines.
    pub(crate) fn multiline(self) -> bool {
        matches!(self, Self::Body)
    }

    /// Set in a monospaced font.
    pub(crate) fn mono(self) -> bool {
        matches!(
            self,
            Self::Code
                | Self::Body
                | Self::Launch
                | Self::Resume
                | Self::ResumePattern
                | Self::Idle
                | Self::Permission
                | Self::Clear
                | Self::Interrupt
                | Self::Locator
                | Self::Icon
                | Self::Color
                | Self::Repo
                | Self::Host
                | Self::TokenEnv
                | Self::DoneStatus
                | Self::Labels
                | Self::Value
        )
    }

    /// The options of a choice field.
    pub(crate) fn options(self) -> &'static [&'static str] {
        match self {
            Self::Strategy => &STRATEGIES,
            Self::Format => &FORMATS,
            Self::IncludePrs | Self::AutoApprove => &["yes", "no"],
            Self::Initial => &["inbox", "backlog", "ready"],
            Self::Kind => &SOURCE_KINDS,
            Self::Priority => &["none", "0", "1", "2", "3", "4"],
            _ => &[],
        }
    }
}

/// What a form makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormKind {
    /// A new global template of a kind.
    NewTemplate {
        /// Its kind.
        kind: String,
    },
    /// Editing a template.
    EditTemplate {
        /// Its id.
        id: String,
    },
    /// A new agent CLI.
    NewAdapter,
    /// Editing an agent CLI.
    EditAdapter {
        /// Its id.
        id: String,
    },
    /// A new task type: global, or one project's override of a code.
    NewType {
        /// The project, when it is a project row.
        project: Option<String>,
    },
    /// Editing a task type.
    EditType {
        /// Its id.
        id: String,
    },
    /// A new source for a project.
    NewSource {
        /// The project.
        project: String,
    },
    /// Editing a source.
    EditSource {
        /// Its id.
        id: String,
        /// Its kind, which doesn't change.
        kind: String,
        /// Manual sources have no repository or filters.
        manual: bool,
    },
    /// A text setting at a scope.
    SettingText {
        /// The key.
        key: &'static str,
        /// Where it's written.
        scope: Scope,
    },
}

/// Why a form can't be sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    /// The field to fix.
    pub(crate) field: Field,
    /// What's wrong.
    pub(crate) message: String,
}

/// A row or setting form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// What it makes.
    pub(crate) kind: FormKind,
    /// The fields and their text, in order.
    pub(crate) fields: Vec<(Field, String)>,
    /// What they held when the form opened.
    pub(crate) was: Vec<(Field, String)>,
    /// The focused field's index.
    pub(crate) focus: usize,
    /// The caret and selection in the focused text field.
    pub(crate) caret: crate::textedit::Caret,
    /// Why takod (or the form) refused it.
    pub(crate) error: Option<Invalid>,
    /// Sent; waiting for takod.
    pub(crate) submitting: bool,
    /// Choices read from takod's rows (workflows, task types): (field, [(value, label)]).
    pub(crate) dynamic: Vec<(Field, Vec<(String, String)>)>,
    /// A CLI's logo, once changed in this form: a kept image's file name, or `None` for
    /// Tako's own icon.
    pub(crate) logo: Option<Option<String>>,
}

impl Form {
    /// A form of `kind` with `fields`, nothing focused past the first.
    pub(super) fn blank(kind: FormKind, fields: Vec<(Field, String)>) -> Self {
        Self::new(kind, fields)
    }

    fn new(kind: FormKind, fields: Vec<(Field, String)>) -> Self {
        Self {
            kind,
            fields,
            was: Vec::new(),
            focus: 0,
            caret: crate::textedit::Caret::default(),
            error: None,
            submitting: false,
            dynamic: Vec::new(),
            logo: None,
        }
    }

    /// A new template of `kind`, starting from `from`'s body when given.
    pub(crate) fn new_template(kind: &str, from: Option<&Template>) -> Self {
        Self::new(
            FormKind::NewTemplate {
                kind: kind.to_owned(),
            },
            vec![
                (
                    Field::Name,
                    from.map(|t| format!("{}-copy", t.name)).unwrap_or_default(),
                ),
                (
                    Field::Body,
                    from.map(|t| t.body.clone()).unwrap_or_default(),
                ),
            ],
        )
    }

    /// Editing template `t`.
    pub(crate) fn edit_template(t: &Template) -> Self {
        let mut f = Self::new(
            FormKind::EditTemplate { id: t.id.clone() },
            vec![(Field::Name, t.name.clone()), (Field::Body, t.body.clone())],
        );
        f.focus = 1;
        f
    }

    /// The sheet's title.
    pub(crate) fn title(&self) -> &'static str {
        match self.kind {
            FormKind::NewTemplate { .. } => "New template",
            FormKind::EditTemplate { .. } => "Edit template",
            FormKind::NewAdapter => "New agent CLI",
            FormKind::EditAdapter { .. } => "Edit agent CLI",
            FormKind::NewType { .. } => "New task type",
            FormKind::EditType { .. } => "Edit task type",
            FormKind::NewSource { .. } => "New source",
            FormKind::EditSource { .. } => "Edit source",
            FormKind::SettingText { .. } => "Edit setting",
        }
    }

    /// The text of `field`.
    pub(crate) fn get(&self, field: Field) -> &str {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map_or("", |(_, v)| v.as_str())
    }

    /// Sets `field`'s text.
    pub(crate) fn set(&mut self, field: Field, value: String) {
        if let Some((_, v)) = self.fields.iter_mut().find(|(f, _)| *f == field) {
            *v = value;
        }
        if field == Field::Kind {
            self.reshape_source();
        }
    }

    /// Notes what the form opens with, for [`Self::changed`].
    pub(crate) fn opened(mut self) -> Self {
        self.was.clone_from(&self.fields);
        self
    }

    /// Whether closing it would lose something you put in.
    pub(crate) fn changed(&self) -> bool {
        self.fields != self.was || self.logo.is_some()
    }

    /// The focused field.
    pub(crate) fn focused(&self) -> Field {
        self.fields.get(self.focus).map_or(Field::Name, |(f, _)| *f)
    }

    /// Focuses `field`.
    pub(crate) fn focus_on(&mut self, field: Field) {
        if let Some(i) = self.fields.iter().position(|(f, _)| *f == field) {
            // A click in the focused field places the caret; only a change of field moves it.
            if self.focus != i {
                self.caret.reset();
            }
            self.focus = i;
        }
    }

    /// Tab (or shift tab).
    pub(crate) fn tab(&mut self, back: bool) {
        let n = self.fields.len().max(1);
        self.focus = if back {
            (self.focus + n - 1) % n
        } else {
            (self.focus + 1) % n
        };
        self.caret.reset();
    }

    /// Types `text` into the focused text field.
    pub(crate) fn type_text(&mut self, text: &str) {
        let f = self.focused();
        if f.choice() || (text == "\n" && !f.multiline()) {
            return;
        }
        if let Some((_, v)) = self.fields.get_mut(self.focus) {
            self.caret.insert(v, text, None);
        }
        self.error = None;
    }

    /// An editing key in the focused text field (the arrows, Home and End, Backspace and
    /// Delete, by word and with Shift, select all): whether it was one.
    pub(crate) fn edit_key(&mut self, ks: &gpui::Keystroke) -> bool {
        if self.focused().choice() {
            return false;
        }
        let multiline = self.focused().multiline();
        let Some(f) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let used = self.caret.key(&mut f.1, ks, multiline);
        if used == Some(true) {
            self.error = None;
        }
        used.is_some()
    }

    /// A click in the focused text field: the caret goes to byte `at`, and with `extend`
    /// (Shift) the selection reaches there.
    pub(crate) fn place(&mut self, at: usize, extend: bool) {
        if let Some(f) = self.fields.get(self.focus) {
            self.caret.place(&f.1, at, extend);
        }
    }

    /// The options of choice field `f` as (value, label): takod's rows for the dynamic ones.
    pub(crate) fn choices(&self, f: Field) -> Vec<(String, String)> {
        self.dynamic.iter().find(|(x, _)| *x == f).map_or_else(
            || {
                f.options()
                    .iter()
                    .map(|o| ((*o).to_owned(), (*o).to_owned()))
                    .collect()
            },
            |(_, list)| list.clone(),
        )
    }

    /// Moves a choice field to its previous or next option.
    pub(crate) fn step(&mut self, back: bool) {
        let f = self.focused();
        if !f.choice() {
            return;
        }
        let now = self.get(f).to_owned();
        let values: Vec<String> = self.choices(f).into_iter().map(|(v, _)| v).collect();
        let refs: Vec<&str> = values.iter().map(String::as_str).collect();
        self.set(f, cycle(&refs, &now, back).to_owned());
    }

    /// Picks `option` for choice field `field`.
    pub(crate) fn pick(&mut self, field: Field, option: &str) {
        self.set(field, option.to_owned());
    }

    /// The placeholder name being typed at the caret in a template's body, and the text before
    /// the caret; `None` when no `{{` is open there.
    pub(crate) fn typing(&self) -> Option<&str> {
        let (f, text) = self.fields.get(self.focus)?;
        let before = text.get(..self.caret.at(text))?;
        (*f == Field::Body && tako_core::placeholder::typing(before).is_some()).then_some(before)
    }

    /// The body a template form previews.
    pub(crate) fn body(&self) -> Option<&str> {
        self.fields
            .iter()
            .any(|(f, _)| *f == Field::Body)
            .then(|| self.get(Field::Body))
    }

    /// Checks the form and turns it into takod's call.
    pub(crate) fn validate(&self) -> Result<SetupCall, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        if let FormKind::SettingText { key, scope } = &self.kind {
            return Ok(set(key, scope, json!(self.get(Field::Value).trim())));
        }
        let name = self.get(Field::Name).trim();
        if name.is_empty() {
            return Err(bad(Field::Name, "give it a name"));
        }
        match &self.kind {
            FormKind::SettingText { .. } => Err(bad(Field::Value, "not a row")),
            FormKind::NewType { .. } | FormKind::EditType { .. } => self.type_call(name),
            FormKind::NewSource { .. } | FormKind::EditSource { .. } => self.source_call(name),
            FormKind::NewAdapter | FormKind::EditAdapter { .. } => self.adapter_call(),
            FormKind::NewTemplate { kind } => {
                let mut f = Map::new();
                f.insert("kind".into(), json!(kind));
                f.insert("name".into(), json!(name));
                f.insert("body".into(), json!(self.get(Field::Body)));
                Ok(SetupCall::CreateTemplate(CreateParams { fields: f }))
            }
            FormKind::EditTemplate { id } => {
                let mut f = Map::new();
                f.insert("name".into(), json!(name));
                f.insert("body".into(), json!(self.get(Field::Body)));
                Ok(SetupCall::UpdateTemplate(UpdateParams {
                    id: id.clone(),
                    fields: f,
                }))
            }
        }
    }
}

impl Form {
    /// The new row's code, checked.
    pub(super) fn checked_code(&self) -> Result<&str, Invalid> {
        self.code()
    }

    /// The new row's code, checked.
    fn code(&self) -> Result<&str, Invalid> {
        let code = self.get(Field::Code).trim();
        let ok = code.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && code
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if ok {
            Ok(code)
        } else {
            Err(Invalid {
                field: Field::Code,
                message: "lower-case letters, digits and _, starting with a letter".into(),
            })
        }
    }

    /// A new agent CLI, starting from `from` when duplicating.
    pub(crate) fn new_adapter(from: Option<&Adapter>) -> Self {
        let base = from.cloned().unwrap_or(Adapter {
            strategy: "none".into(),
            format: "pty_only".into(),
            ..Adapter::default()
        });
        let (name, code) = match from {
            Some(a) => (format!("{} copy", a.name), format!("{}_copy", a.code)),
            None => (String::new(), String::new()),
        };
        Self::new(
            FormKind::NewAdapter,
            vec![
                (Field::Name, name),
                (Field::Code, code),
                (Field::Launch, base.launch),
                (Field::Resume, base.resume),
                (Field::Strategy, base.strategy),
                (Field::ResumePattern, base.resume_pattern),
                (Field::Idle, base.idle),
                (Field::Permission, base.permission),
                (Field::Clear, base.clear),
                (Field::Interrupt, base.interrupt),
                (Field::Locator, base.locator),
                (Field::Format, base.format),
            ],
        )
    }

    /// Editing agent CLI `a`.
    pub(crate) fn edit_adapter(a: &Adapter) -> Self {
        let mut f = Self::new_adapter(Some(a));
        f.kind = FormKind::EditAdapter { id: a.id.clone() };
        f.fields.retain(|(field, _)| *field != Field::Code);
        f.set(Field::Name, a.name.clone());
        f
    }

    /// `cli_adapter.create` or `.update`; empty optional fields are cleared.
    fn adapter_call(&self) -> Result<SetupCall, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        if self.get(Field::Launch).trim().is_empty() {
            return Err(bad(Field::Launch, "give the command that starts it"));
        }
        if self.get(Field::Idle).trim().is_empty() {
            return Err(bad(Field::Idle, "give the pattern that shows it's idle"));
        }
        if self.get(Field::Strategy) == "capture"
            && self.get(Field::ResumePattern).trim().is_empty()
        {
            return Err(bad(
                Field::ResumePattern,
                "capture reads the token with this pattern",
            ));
        }
        let mut f = Map::new();
        f.insert("name".into(), json!(self.get(Field::Name).trim()));
        for (field, column) in ADAPTER_COLUMNS {
            let v = self.get(field).trim();
            let required = matches!(
                field,
                Field::Launch | Field::Idle | Field::Strategy | Field::Format
            );
            f.insert(
                column.into(),
                if v.is_empty() && !required {
                    Value::Null
                } else {
                    json!(v)
                },
            );
        }
        if let Some(logo) = &self.logo {
            f.insert("logo".into(), json!(logo));
        }
        match &self.kind {
            FormKind::EditAdapter { id } => Ok(SetupCall::UpdateAdapter(UpdateParams {
                id: id.clone(),
                fields: f,
            })),
            _ => {
                f.insert("code".into(), json!(self.code()?));
                Ok(SetupCall::CreateAdapter(CreateParams { fields: f }))
            }
        }
    }
}

/// Resume strategies, as takod's schema lists them.
pub(crate) const STRATEGIES: [&str; 3] = ["flag", "capture", "none"];

/// Transcript formats, as takod's schema lists them.
pub(crate) const FORMATS: [&str; 4] = ["claude_jsonl", "codex_jsonl", "gemini_json", "pty_only"];

/// The CLI form's fields and their columns, after the name.
const ADAPTER_COLUMNS: [(Field, &str); 10] = [
    (Field::Launch, "launch_cmd"),
    (Field::Resume, "resume_cmd"),
    (Field::Strategy, "resume_strategy"),
    (Field::ResumePattern, "resume_pattern"),
    (Field::Idle, "idle_pattern"),
    (Field::Permission, "permission_pattern"),
    (Field::Clear, "clear_pattern"),
    (Field::Interrupt, "interrupt_keys"),
    (Field::Locator, "transcript_locator"),
    (Field::Format, "transcript_format"),
];

/// An agent CLI row as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Adapter {
    /// Archived.
    pub(crate) archived: bool,
    /// Its id.
    pub(crate) id: String,
    /// Its code (`claude`).
    pub(crate) code: String,
    /// Its display name.
    pub(crate) name: String,
    /// The launch command.
    pub(crate) launch: String,
    /// The resume command.
    pub(crate) resume: String,
    /// flag, capture or none.
    pub(crate) strategy: String,
    /// Reads the resume token from the screen.
    pub(crate) resume_pattern: String,
    /// Shows the CLI is idle.
    pub(crate) idle: String,
    /// A permission prompt.
    pub(crate) permission: String,
    /// A cleared conversation.
    pub(crate) clear: String,
    /// Keys that interrupt.
    pub(crate) interrupt: String,
    /// Where the transcript is.
    pub(crate) locator: String,
    /// The transcript format.
    pub(crate) format: String,
    /// Your own logo's file name; empty shows Tako's icon for it.
    pub(crate) logo: String,
    /// Where its program is on `PATH`; empty when it isn't installed.
    pub(crate) installed_at: String,
    /// A built-in's fields as Tako ships them; empty for your own.
    pub(crate) shipped: Vec<(Field, String)>,
}

impl Adapter {
    /// The value shown for `field`.
    pub(crate) fn get(&self, field: Field) -> &str {
        match field {
            Field::Name => &self.name,
            Field::Code => &self.code,
            Field::Launch => &self.launch,
            Field::Resume => &self.resume,
            Field::Strategy => &self.strategy,
            Field::ResumePattern => &self.resume_pattern,
            Field::Idle => &self.idle,
            Field::Permission => &self.permission,
            Field::Clear => &self.clear,
            Field::Interrupt => &self.interrupt,
            Field::Locator => &self.locator,
            Field::Format => &self.format,
            _ => "",
        }
    }
}

/// The CLI fields the detail shows, in order.
#[cfg(test)]
pub(crate) const ADAPTER_FIELDS: [Field; 10] = [
    Field::Launch,
    Field::Resume,
    Field::Strategy,
    Field::ResumePattern,
    Field::Idle,
    Field::Permission,
    Field::Clear,
    Field::Interrupt,
    Field::Locator,
    Field::Format,
];

/// The agent CLIs, by name.
pub(crate) fn adapters(setup: &Setup) -> Vec<Adapter> {
    let mut out: Vec<Adapter> = setup
        .cli_adapters
        .iter()
        .map(|a| Adapter {
            id: text(a, "id").to_owned(),
            code: text(a, "code").to_owned(),
            name: text(a, "name").to_owned(),
            launch: text(a, "launch_cmd").to_owned(),
            resume: text(a, "resume_cmd").to_owned(),
            strategy: text(a, "resume_strategy").to_owned(),
            resume_pattern: text(a, "resume_pattern").to_owned(),
            idle: text(a, "idle_pattern").to_owned(),
            permission: text(a, "permission_pattern").to_owned(),
            clear: text(a, "clear_pattern").to_owned(),
            interrupt: text(a, "interrupt_keys").to_owned(),
            locator: text(a, "transcript_locator").to_owned(),
            format: text(a, "transcript_format").to_owned(),
            archived: is_archived(a),
            logo: text(a, "logo").to_owned(),
            installed_at: text(a, "installed_at").to_owned(),
            shipped: a.get("shipped").map_or_else(Vec::new, |s| {
                std::iter::once((Field::Name, "name"))
                    .chain(ADAPTER_COLUMNS)
                    .map(|(field, column)| (field, text(s, column).to_owned()))
                    .collect()
            }),
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// A keybinding row as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct KeyRow {
    /// Its id.
    pub(crate) id: String,
    /// Where it applies.
    pub(crate) context: String,
    /// The keys as stored.
    pub(crate) keys: String,
    /// The command.
    pub(crate) command: String,
    /// The command's arguments as stored (JSON), if any.
    pub(crate) args: Option<String>,
    /// Shipped with Tako.
    pub(crate) builtin: bool,
    /// Turned off.
    pub(crate) disabled: bool,
}

impl KeyRow {
    /// The command with its arguments, as the table shows it.
    pub(crate) fn command_label(&self) -> String {
        let args: Vec<String> = match self.args.as_deref().map(serde_json::from_str::<Value>) {
            Some(Ok(Value::Object(m))) => m
                .values()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect(),
            Some(Ok(Value::Null) | Err(_)) | None => Vec::new(),
            Some(Ok(v)) => vec![v.to_string()],
        };
        if args.is_empty() {
            self.command.clone()
        } else {
            format!("{} {}", self.command, args.join(" "))
        }
    }
}

/// Every keybinding row, as stored: a rebound built-in is kept, turned off, beside the row
/// that took its command.
pub(crate) fn key_rows(setup: &Setup) -> Vec<KeyRow> {
    setup
        .keybindings
        .iter()
        .map(|k| KeyRow {
            id: text(k, "id").to_owned(),
            context: text(k, "context").to_owned(),
            keys: text(k, "keys").to_owned(),
            command: text(k, "command").to_owned(),
            args: k
                .get("args_json")
                .and_then(Value::as_str)
                .map(str::to_owned),
            builtin: flag(k, "is_builtin").unwrap_or(false),
            disabled: flag(k, "disabled").unwrap_or(false),
        })
        .collect()
}

/// Contexts in the order the filter shows them; others follow by name.
pub(crate) const KEY_CONTEXTS: [&str; 14] = [
    "global",
    "dashboard",
    "approval",
    "task_list",
    "task",
    "terminal",
    "watch",
    "activity",
    "usage",
    "projects",
    "agents",
    "settings",
    "workflow",
    "start",
];

/// A global setting's value as stored, if set.
pub(crate) fn global(setup: &Setup, key: &str) -> Option<Value> {
    row_value(setup, key, "global", None)
}

/// `template.duplicate` of `t` as `<name>-copy`.
pub(crate) fn duplicate_template(t: &Template) -> SetupCall {
    SetupCall::DuplicateTemplate(TemplateDuplicateParams {
        id: t.id.clone(),
        name: format!("{}-copy", t.name),
    })
}

/// `template.reset` of a built-in template; `None` for others.
pub(crate) fn reset_template(t: &Template) -> Option<SetupCall> {
    t.builtin.then(|| {
        SetupCall::ResetTemplate(TemplateResetParams {
            kind: t.kind.clone(),
            name: t.name.clone(),
        })
    })
}

impl crate::keys::TextForm for Form {
    fn type_text(&mut self, text: &str) {
        Form::type_text(self, text);
    }

    fn field_text(&self) -> Option<String> {
        self.fields
            .get(self.focus)
            .filter(|_| !(self.focused().choice()))
            .map(|f| self.caret.copied(&f.1))
    }

    fn clear_field(&mut self) {
        if !(self.focused().choice())
            && let Some(f) = self.fields.get_mut(self.focus)
        {
            self.caret.cut(&mut f.1);
        }
    }

    fn multiline(&self) -> bool {
        self.focused().multiline()
    }
}

/// `command` with its first word (the program) replaced by `program`, quoted when it has a
/// space; the rest of the command is kept.
pub(crate) fn with_program(command: &str, program: &str) -> String {
    let rest = command
        .trim_start()
        .split_once(char::is_whitespace)
        .map_or("", |(_, rest)| rest.trim_start());
    let program = if program.contains(' ') {
        format!("\"{program}\"")
    } else {
        program.to_owned()
    };
    if rest.is_empty() {
        program
    } else {
        format!("{program} {rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stepped_numbers_go_through_their_list_and_read_as_words() {
        let time = HEAR[3].kind;
        assert_eq!(step(&json!(120), time, 1), Some(json!(180)));
        assert_eq!(step(&json!(120), time, -1), Some(json!(90)));
        assert_eq!(step(&json!(1440), time, 1), None);
        // Set to something else from the CLI: the next step either way.
        assert_eq!(step(&json!(100), time, 1), Some(json!(120)));
        assert_eq!(step(&json!(100), time, -1), Some(json!(90)));
        // For ever comes after the longest time.
        assert_eq!(step(&json!(3650), KEEP.kind, 1), Some(json!(0)));
        assert_eq!(step(&json!(0), KEEP.kind, -1), Some(json!(3650)));
        for (n, unit, words) in [
            (0, Unit::Times, "Never"),
            (1, Unit::Times, "1 time"),
            (2, Unit::Times, "2 times"),
            (45, Unit::Minutes, "45 minutes"),
            (60, Unit::Minutes, "1 hour"),
            (90, Unit::Minutes, "1.5 hours"),
            (100, Unit::Minutes, "1 h 40 min"),
            (90, Unit::Days, "90 days"),
            (730, Unit::Days, "2 years"),
            (0, Unit::Days, "For ever"),
        ] {
            assert_eq!(said(n, unit), words);
        }
    }

    #[test]
    fn a_switch_over_a_list_leaves_the_rest_of_it() {
        let list = json!(["approval", "done"]);
        assert!(has_item(&list, "done"));
        assert_eq!(with_item(&list, "done", false), json!(["approval"]));
        assert_eq!(with_item(&list, "done", true), list);
    }

    #[test]
    fn a_browsed_program_replaces_only_the_first_word() {
        assert_eq!(
            with_program("claude --model {model} {args}", "/opt/bin/claude"),
            "/opt/bin/claude --model {model} {args}"
        );
        assert_eq!(with_program("", "/usr/bin/codex"), "/usr/bin/codex");
        assert_eq!(
            with_program("gemini {args}", "/Apps/My Tools/gemini"),
            "\"/Apps/My Tools/gemini\" {args}"
        );
    }

    fn setup() -> Setup {
        Setup {
            projects: vec![json!({"id": "p1", "name": "Shop"})],
            settings: vec![
                json!({"scope": "global", "scope_id": "",
                       "key": "automation.max_parallel_tasks", "value_json": "3"}),
                json!({"scope": "project", "scope_id": "p1",
                       "key": "automation.max_parallel_tasks", "value_json": "6"}),
                json!({"scope": "global", "scope_id": null,
                       "key": "template.launch", "value_json": "\"strict\""}),
            ],
            templates: vec![
                json!({"id": "t2", "kind": "intake", "name": "default", "body": "Read it",
                       "is_builtin": 1}),
                json!({"id": "t3", "kind": "launch", "name": "strict", "body": "STRICT",
                       "is_builtin": 0}),
                json!({"id": "t1", "kind": "launch", "name": "default",
                       "body": "You are {{agent.name}}", "is_builtin": 1}),
            ],
            ..Setup::default()
        }
    }

    /// A value comes from the project row, then the global row, then takod's default.
    #[test]
    fn values_resolve_like_takod_and_round_trip_to_setting_set() {
        let s = setup();
        let max = LIMITS[0];
        let p1 = Scope::Project("p1".into());
        assert_eq!(resolve(&s, &max, &p1), (json!(6), Source::Project));
        assert_eq!(
            resolve(&s, &max, &Scope::Global),
            (json!(3), Source::Global)
        );
        assert_eq!(
            resolve(&s, &AUTONOMY[0], &p1),
            (json!("before_merge"), Source::Default),
            "no row: the schema default"
        );
        assert_eq!(Source::Global.note(&p1), "set globally");
        assert_eq!(Source::Default.note(&Scope::Global), "built-in default");

        // + on 50 stays put; − moves inside the limits; a switch flips.
        assert_eq!(step(&json!(50), max.kind, 1), None);
        assert_eq!(step(&json!(6), max.kind, -1), Some(json!(5)));
        assert_eq!(step(&json!(1), max.kind, -1), None);
        let SetupCall::SetSetting(p) = set(max.key, &p1, json!(5)) else {
            panic!("not setting.set");
        };
        assert_eq!(
            (
                p.key.as_str(),
                p.scope.as_str(),
                p.scope_id.as_deref(),
                p.value
            ),
            (
                "automation.max_parallel_tasks",
                "project",
                Some("p1"),
                json!(5)
            )
        );
        let SetupCall::SetSetting(p) = set("ui.launch_at_login", &Scope::Global, json!(true))
        else {
            panic!("not setting.set");
        };
        assert_eq!((p.scope.as_str(), p.scope_id), ("global", None));
        assert_eq!(cycle(&["a", "b", "c"], "a", true), "c");
    }

    #[test]
    fn templates_read_their_rows() {
        let s = setup();
        let t = templates(&s);
        assert_eq!(
            t.iter()
                .map(|t| (t.kind.as_str(), t.name.as_str(), t.active))
                .collect::<Vec<_>>(),
            [
                ("launch", "default", false),
                ("launch", "strict", true),
                ("intake", "default", true)
            ]
        );
        assert_eq!(kind_label("review_summary"), "Review summary");
    }

    /// An open `{{` in a template's body is completed at the caret, and nowhere else.
    #[test]
    fn an_open_placeholder_in_the_body_is_completed() {
        let s = setup();
        let mut te = Form::edit_template(&templates(&s)[0]);
        assert_eq!(te.typing(), None, "every placeholder is closed");
        te.type_text(" {{ta");
        let rest = te
            .typing()
            .and_then(|b| tako_core::placeholder::complete(b, ["agent.name", "task.key"], 0));
        assert_eq!(rest.as_deref(), Some("sk.key}}"));
        te.type_text(&rest.unwrap());
        assert_eq!(te.body(), Some("You are {{agent.name}} {{task.key}}"));
        te.focus_on(Field::Name);
        te.type_text("{{ta");
        assert_eq!(te.typing(), None, "only the body takes placeholders");
    }

    /// The template forms send what takod's template calls take, and catch bad input before it
    /// goes.
    #[test]
    fn forms_send_takods_fields() {
        let s = setup();
        let tpl = &templates(&s)[0];
        let mut te = Form::edit_template(tpl);
        assert_eq!(te.focused(), Field::Body);
        te.type_text("\non {{task.key}}");
        assert_eq!(te.body(), Some("You are {{agent.name}}\non {{task.key}}"));
        let Ok(SetupCall::UpdateTemplate(p)) = te.validate() else {
            panic!("not template.update");
        };
        assert_eq!(
            (p.id.as_str(), &p.fields["name"]),
            ("t1", &json!("default"))
        );
        while !te.get(Field::Name).is_empty() {
            te.focus_on(Field::Name);
            te.edit_key(&crate::textedit::backspace());
        }
        assert_eq!(te.validate().unwrap_err().field, Field::Name);
        assert!(matches!(
            duplicate_template(tpl),
            SetupCall::DuplicateTemplate(TemplateDuplicateParams { ref name, .. }) if name == "default-copy"
        ));
    }

    #[test]
    fn rebound_builtins_hide_and_cli_forms_check_their_patterns() {
        let s = Setup {
            keybindings: vec![
                json!({"id": "b", "context": "global", "keys": "cmd-1", "command": "nav.go",
                       "args_json": "{}", "is_builtin": 1, "disabled": 1}),
                json!({"id": "u", "context": "global", "keys": "cmd-9", "command": "nav.go",
                       "args_json": "{}", "is_builtin": 0, "disabled": 0}),
                json!({"id": "off", "context": "watch", "keys": "f", "command": "watch.follow",
                       "is_builtin": 1, "disabled": 1}),
            ],
            ..Setup::default()
        };
        let all = super::super::keymap::actions(key_rows(&s));
        assert_eq!(
            all.len(),
            2,
            "a rebound built-in and its replacement are one action"
        );
        assert_eq!(all[0].shown()[0].id, "u");
        assert_eq!(all[0].was(), ["cmd-1"]);
        assert!(all[1].off());

        let mut f = Form::new_adapter(None);
        for (field, text) in [
            (Field::Name, "Mine"),
            (Field::Code, "mine"),
            (Field::Launch, "mine {args}"),
            (Field::Idle, "^> $"),
        ] {
            f.focus_on(field);
            f.type_text(text);
        }
        f.focus_on(Field::Strategy);
        f.step(false);
        f.step(false);
        assert_eq!(f.get(Field::Strategy), "capture");
        assert_eq!(f.validate().unwrap_err().field, Field::ResumePattern);
        f.focus_on(Field::ResumePattern);
        f.type_text("id: (\\S+)");
        let Ok(SetupCall::CreateAdapter(p)) = f.validate() else {
            panic!("not cli_adapter.create");
        };
        assert_eq!(p.fields["code"], json!("mine"));
        assert_eq!(p.fields["resume_strategy"], json!("capture"));
        assert_eq!(p.fields["permission_pattern"], Value::Null);
    }
}
