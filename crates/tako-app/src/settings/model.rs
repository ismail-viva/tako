//! The Settings screen's pure parts: its sections, the keys it edits with their limits, values
//! as takod resolves them, and the work mode and template forms.

use serde_json::{Map, Value, json};
use tako_proto::setup::{
    CreateParams, SettingSetParams, TemplateDuplicateParams, TemplateResetParams, UpdateParams,
    WorkModeResetParams,
};

use crate::connection::SetupCall;
use crate::store::Setup;

/// One entry of the section list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Section {
    /// What the list and the heading say.
    pub(crate) name: &'static str,
    /// The line under the heading.
    pub(crate) desc: &'static str,
}

/// Settings' sections, in the design's order (step 11.7: the flow's panes after Automation).
pub(crate) const SECTIONS: [Section; 14] = [
    Section {
        name: "General",
        desc: "How Tako looks and how it starts.",
    },
    Section {
        name: "Automation",
        desc: "How far Tako goes before it asks you. Pick a scope to override the global defaults.",
    },
    Section {
        name: "Task types",
        desc: "What kind of work a task is, and which workflow each kind runs at every level. \
               Built-ins can be edited but not archived; a project row with the same code \
               overrides the global one.",
    },
    Section {
        name: "Workflows",
        desc: "The stages a task's workspace goes through. Templates are read only: make a copy, \
               edit its draft, then publish. Running tasks keep the version they started on.",
    },
    Section {
        name: "Sources",
        desc: "Where this project's tasks come from. New items land in the state you pick and \
               go through intake.",
    },
    Section {
        name: "Delivery",
        desc: "What happens after every workspace of a task is done: approval, merge, checks, \
               deploy, release and cleanup. Workspaces can override these in Projects.",
    },
    Section {
        name: "Prompt templates",
        desc: "Text Tako gives to agents or shows you. One template per kind is active.",
    },
    Section {
        name: "Work modes",
        desc: "How a classic task (workflow engine off) is run. Built-ins can be changed, \
               duplicated or reset. A project row with the same code overrides the global one.",
    },
    Section {
        name: "Agent CLIs",
        desc: "How the daemon drives each coding agent: launch and resume commands, the \
               patterns it watches for and where transcripts live.",
    },
    Section {
        name: "Sessions and terminal",
        desc: "How agent sessions resume, how terminals look and when Tako calls a session \
               failed.",
    },
    Section {
        name: "Watch and transcripts",
        desc: "The read-only view of saved transcripts, and how long they are kept.",
    },
    Section {
        name: "Keybindings",
        desc: "Vim-style by default, and everything also works with the mouse. Every command \
               can be rebound per context.",
    },
    Section {
        name: "Themes",
        desc: "Pick how Tako looks. Workspace colours sit on top of the theme.",
    },
    Section {
        name: "Data and daemon",
        desc: "The background daemon, its event readers, backups, and every table Tako keeps.",
    },
];

/// The sections that are lists of setting rows.
pub(crate) const GENERAL: usize = 0;
/// Automation.
pub(crate) const AUTOMATION: usize = 1;
/// Task types and the workflow each uses per level (step 11.7).
pub(crate) const TYPES: usize = 2;
/// The workflow builder (step 11.5).
pub(crate) const WORKFLOWS: usize = 3;
/// Task sources (step 11.7).
pub(crate) const SOURCES: usize = 4;
/// The delivery pipeline (step 11.7).
pub(crate) const DELIVERY: usize = 5;
/// Prompt templates.
pub(crate) const TEMPLATES: usize = 6;
/// Work modes (the classic engine).
pub(crate) const MODES: usize = 7;
/// Agent CLIs.
pub(crate) const CLIS: usize = 8;
/// Sessions and terminal.
pub(crate) const SESSIONS: usize = 9;
/// Watch and transcripts.
pub(crate) const WATCH: usize = 10;
/// Keybindings.
pub(crate) const KEYS: usize = 11;
/// Themes.
pub(crate) const THEMES: usize = 12;
/// Data and daemon.
pub(crate) const DATA: usize = 13;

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
    /// One of the theme names.
    Theme,
    /// One of a fixed list (takod's choices), cycled.
    Choice(&'static [&'static str]),
    /// A font installed on the system (or bundled), picked from a list.
    Font,
    /// One line of text, edited in a small form.
    Text,
    /// A list of names, edited as comma separated text.
    Names,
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

/// General: Appearance.
pub(crate) const APPEARANCE: [Key; 8] = [
    key(
        "ui.follow_system",
        "Match the system",
        "Light theme by day, dark theme at night",
        Kind::Bool,
        "false",
    ),
    key(
        "ui.theme",
        "Theme",
        "Used when the system appearance isn't followed",
        Kind::Theme,
        "\"tako-dark\"",
    ),
    key(
        "ui.theme_light",
        "Light theme",
        "Used by day when matching the system",
        Kind::Theme,
        "\"tako-light\"",
    ),
    key(
        "ui.theme_dark",
        "Dark theme",
        "Used at night when matching the system",
        Kind::Theme,
        "\"tako-dark\"",
    ),
    key(
        "ui.accent",
        "Accent colour",
        "Auto follows the system's accent, else the theme's own",
        Kind::Choice(&["auto", "indigo", "violet", "blue", "teal", "coral"]),
        "\"auto\"",
    ),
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
        "Points; every screen scales with it",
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
        "Keys, ids and handles; Tako bundles JetBrainsMono Nerd Font",
        Kind::Font,
        "\"JetBrainsMono Nerd Font\"",
    ),
];

/// General: App.
pub(crate) const APP: [Key; 2] = [
    key(
        "ui.launch_at_login",
        "Open at login",
        "The daemon keeps running either way",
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

/// Automation: the policy switches.
pub(crate) const POLICY: [Key; 5] = [
    key(
        "automation.auto_queue",
        "Queue valid tasks without me",
        "A task that passes intake joins the queue",
        Kind::Bool,
        "true",
    ),
    key(
        "automation.auto_assign",
        "Let the planner pick agents",
        "Off means you assign every work item",
        Kind::Bool,
        "true",
    ),
    key(
        "automation.plan_approval",
        "Approve plans before work starts",
        "Agents wait until you accept the plan",
        Kind::Bool,
        "false",
    ),
    key(
        "automation.auto_merge",
        "Merge without my approval",
        "Only when every required check passes",
        Kind::Bool,
        "false",
    ),
    key(
        "automation.workflow_engine",
        "Run new tasks on workflows",
        "Structured intake, task types and per-workspace workflows",
        Kind::Bool,
        "false",
    ),
];

/// Automation: the limits.
pub(crate) const LIMITS: [Key; 5] = [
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
        "automation.max_retries",
        "Retries before reassigning",
        "Per work item, 0 to 10",
        Kind::Int {
            min: 0,
            max: 10,
            by: 1,
        },
        "2",
    ),
    key(
        "automation.max_qa_iterations",
        "QA cycles before blocking",
        "Test and fix rounds, 1 to 50",
        Kind::Int {
            min: 1,
            max: 50,
            by: 1,
        },
        "5",
    ),
    key(
        "automation.stall_minutes",
        "Minutes without progress",
        "Then the task counts as stalled, 1 to 1440",
        Kind::Int {
            min: 1,
            max: 1440,
            by: 1,
        },
        "20",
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

/// Sessions: Terminal.
pub(crate) const TERMINAL: [Key; 6] = [
    key(
        "terminal.font",
        "Font",
        "Used by every session pane",
        Kind::Font,
        r#""JetBrainsMono Nerd Font""#,
    ),
    key(
        "terminal.font_size",
        "Font size",
        "Points",
        Kind::Int {
            min: 10,
            max: 18,
            by: 1,
        },
        "12",
    ),
    key(
        "terminal.scrollback",
        "Scrollback",
        "Lines kept per session",
        Kind::Int {
            min: 1000,
            max: 100_000,
            by: 1000,
        },
        "10000",
    ),
    key(
        "terminal.cursor",
        "Cursor",
        "Its shape",
        Kind::Choice(&["block", "bar", "underline"]),
        r#""block""#,
    ),
    key(
        "terminal.copy_on_select",
        "Copy on select",
        "Selected text goes to the clipboard",
        Kind::Bool,
        "true",
    ),
    key(
        "terminal.bell",
        "Bell",
        "What a bell in a session does",
        Kind::Choice(&["off", "visual", "sound"]),
        r#""visual""#,
    ),
];

/// Sessions: Health and messages.
pub(crate) const HEALTH: [Key; 4] = [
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
    key(
        "delivery.max_attempts",
        "Delivery attempts",
        "Then a message is marked failed",
        Kind::Int {
            min: 1,
            max: 10,
            by: 1,
        },
        "3",
    ),
    key(
        "delivery.expire_minutes",
        "Queued messages expire after",
        "Minutes",
        Kind::Int {
            min: 5,
            max: 1440,
            by: 5,
        },
        "60",
    ),
];

/// Watch: Watch mode.
pub(crate) const WATCH_MODE: [Key; 5] = [
    key(
        "watch.default_view",
        "Default view",
        "Minimal shows prompts, replies and summaries",
        Kind::Choice(&["minimal", "everything"]),
        r#""minimal""#,
    ),
    key(
        "watch.tabs_position",
        "Session tabs",
        "Where the tabs sit",
        Kind::Choice(&["top", "bottom"]),
        r#""top""#,
    ),
    key(
        "watch.follow_live",
        "Follow live sessions",
        "F pauses",
        Kind::Bool,
        "true",
    ),
    key(
        "watch.fold_lines",
        "Fold tool output longer than",
        "Lines",
        Kind::Int {
            min: 4,
            max: 80,
            by: 2,
        },
        "12",
    ),
    key(
        "watch.dim_thinking",
        "Dim thinking",
        "Thinking shows fainter than replies",
        Kind::Bool,
        "true",
    ),
];

/// Watch: Transcripts.
pub(crate) const TRANSCRIPTS: [Key; 2] = [
    key(
        "transcript.retention_days",
        "Keep bodies of archived tasks",
        "Days. 0 keeps them. Summaries always stay",
        Kind::Int {
            min: 0,
            max: 365,
            by: 30,
        },
        "0",
    ),
    key(
        "transcript.search",
        "Full-text search",
        "Indexes summaries and bodies",
        Kind::Bool,
        "true",
    ),
];

/// Delivery: the pipeline's steps.
pub(crate) const PIPELINE: [Key; 4] = [
    key(
        "automation.auto_merge",
        "Merge without my approval",
        "Off adds the merge approval step",
        Kind::Bool,
        "false",
    ),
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
pub(crate) const MERGE: [Key; 4] = [
    key(
        "delivery.merge_strategy",
        "Merge strategy",
        "How a task branch lands on its target",
        Kind::Choice(&["merge", "squash", "rebase"]),
        r#""merge""#,
    ),
    key(
        "delivery.target_branch",
        "Target branch",
        "Empty uses each workspace's default branch",
        Kind::Text,
        r#""""#,
    ),
    key(
        "delivery.ci_checks",
        "Required CI checks",
        "Check names, comma separated",
        Kind::Names,
        "[]",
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
        GENERAL => vec![("Appearance", "", &APPEARANCE), ("App", "", &APP)],
        AUTOMATION => vec![
            ("Policy", "space flips", &POLICY),
            ("Limits", "− + change", &LIMITS),
        ],
        DELIVERY => vec![
            ("Pipeline", "enter edits", &PIPELINE),
            ("Merge and deploy", "", &MERGE),
        ],
        SESSIONS => vec![
            ("Resume", "", &RESUME),
            ("Terminal", "", &TERMINAL),
            ("Health and messages", "", &HEALTH),
        ],
        WATCH => vec![
            ("Watch mode", "", &WATCH_MODE),
            ("Transcripts", "", &TRANSCRIPTS),
        ],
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
    let Kind::Int { min, max, by } = kind else {
        return None;
    };
    let now = value.as_i64().unwrap_or(min);
    let to = now.saturating_add(delta.saturating_mul(by)).clamp(min, max);
    (to != now).then(|| json!(to))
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

fn list(v: &Value, k: &str) -> Vec<String> {
    let parsed = match v.get(k) {
        Some(Value::String(raw)) => serde_json::from_str(raw).unwrap_or(Value::Null),
        other => other.cloned().unwrap_or(Value::Null),
    };
    parsed
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn live(v: &Value) -> bool {
    v.get("archived_at").is_none_or(Value::is_null)
}

/// A work mode row as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mode {
    /// Its id.
    pub(crate) id: String,
    /// Its code (`tdd`).
    pub(crate) code: String,
    /// Its display name.
    pub(crate) name: String,
    /// One line on what it's for.
    pub(crate) description: String,
    /// What agents are told, with template variables.
    pub(crate) instructions: String,
    /// Work item kinds in order.
    pub(crate) order: Vec<String>,
    /// `policy`, `always` or `never`.
    pub(crate) approval: &'static str,
    /// Checks that must pass.
    pub(crate) checks: Vec<String>,
    /// Whether agents may change code.
    pub(crate) code_changes: bool,
    /// Its definition of done.
    pub(crate) done: String,
    /// Shipped with Tako.
    pub(crate) builtin: bool,
    /// Its project's name, for a project's own row.
    pub(crate) project: Option<String>,
}

/// The work modes: global rows, then each project's own, archived ones left out.
pub(crate) fn modes(setup: &Setup) -> Vec<Mode> {
    let project_name = |id: &str| {
        setup
            .projects
            .iter()
            .find(|p| text(p, "id") == id)
            .map_or_else(|| id.to_owned(), |p| text(p, "name").to_owned())
    };
    let mut out: Vec<Mode> = setup
        .work_modes
        .iter()
        .filter(|m| live(m))
        .map(|m| Mode {
            id: text(m, "id").to_owned(),
            code: text(m, "code").to_owned(),
            name: text(m, "name").to_owned(),
            description: text(m, "description").to_owned(),
            instructions: text(m, "instructions").to_owned(),
            order: list(m, "work_item_order_json"),
            approval: match flag(m, "plan_approval") {
                None => "policy",
                Some(true) => "always",
                Some(false) => "never",
            },
            checks: list(m, "required_checks_json"),
            code_changes: flag(m, "allow_code_changes").unwrap_or(true),
            done: text(m, "definition_of_done").to_owned(),
            builtin: flag(m, "is_builtin").unwrap_or(false),
            project: m
                .get("project_id")
                .and_then(Value::as_str)
                .map(project_name),
        })
        .collect();
    out.sort_by_key(|m| m.project.is_some());
    out
}

/// The template kinds, in the design's order; others follow by name.
pub(crate) const KINDS: [&str; 7] = [
    "launch",
    "intake",
    "recap",
    "review_summary",
    "message_header",
    "clarification",
    "definition_of_done",
];

/// A kind as a heading says it.
pub(crate) fn kind_label(kind: &str) -> String {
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

/// The work item kinds a mode's order may list.
pub(crate) const ITEM_KINDS: [&str; 5] = ["implement", "test", "review", "fix", "verify"];

/// The checks a mode may require.
pub(crate) const CHECKS: [&str; 4] = ["test", "review", "build", "lint"];

/// A form field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// Mode or template name.
    Name,
    /// Mode code (new modes only).
    Code,
    /// Mode description.
    Description,
    /// Mode instructions.
    Instructions,
    /// Work item order, comma separated.
    Order,
    /// Plan approval: policy, always or never.
    Approval,
    /// Required checks, comma separated.
    Checks,
    /// Code changes allowed: yes or no.
    CodeChanges,
    /// Definition of done.
    Done,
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
    /// Start approved items without waiting.
    AutoStart,
    /// Let intake pick workspaces.
    Detect,
    /// Let intake pick agents.
    AutoAssign,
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
            Self::Instructions => "Instructions",
            Self::Order => "Work items",
            Self::Approval => "Plan approval",
            Self::Checks => "Checks",
            Self::CodeChanges => "Code changes",
            Self::Done => "Done when",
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
            Self::AutoStart => "Auto-start",
            Self::Detect => "Detect workspaces",
            Self::AutoAssign => "Assign agents",
            Self::Value => "Value",
        }
    }

    /// The hint in an empty field.
    pub(crate) fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "Strict TDD",
            Self::Code => "strict_tdd",
            Self::Description => "One line on when to use it",
            Self::Instructions => "What agents are told, e.g. Claim {{task.key}} first.",
            Self::Order => "test, implement, review",
            Self::Checks => "None yet, e.g. test, review",
            Self::Done => "None yet, e.g. - [ ] Tests pass",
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
            Self::Approval
            | Self::CodeChanges
            | Self::Strategy
            | Self::Format
            | Self::Workflow
            | Self::Kind
            | Self::IncludePrs
            | Self::Initial
            | Self::DefaultType
            | Self::Priority
            | Self::AutoApprove
            | Self::AutoStart
            | Self::Detect
            | Self::AutoAssign => "",
        }
    }

    /// Picked from a few options.
    pub(crate) fn choice(self) -> bool {
        matches!(
            self,
            Self::Approval
                | Self::CodeChanges
                | Self::Strategy
                | Self::Format
                | Self::Workflow
                | Self::Kind
                | Self::IncludePrs
                | Self::Initial
                | Self::DefaultType
                | Self::Priority
                | Self::AutoApprove
                | Self::AutoStart
                | Self::Detect
                | Self::AutoAssign
        )
    }

    /// Takes several lines.
    pub(crate) fn multiline(self) -> bool {
        matches!(self, Self::Instructions | Self::Done | Self::Body)
    }

    /// Set in a monospaced font.
    pub(crate) fn mono(self) -> bool {
        matches!(
            self,
            Self::Code
                | Self::Order
                | Self::Checks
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
            Self::Approval => &["policy", "always", "never"],
            Self::CodeChanges => &["yes", "no"],
            Self::Strategy => &STRATEGIES,
            Self::Format => &FORMATS,
            Self::IncludePrs
            | Self::AutoApprove
            | Self::AutoStart
            | Self::Detect
            | Self::AutoAssign => &["yes", "no"],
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
    /// A new global work mode.
    NewMode,
    /// Editing a work mode.
    EditMode {
        /// Its id.
        id: String,
    },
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
        /// A list of names (comma separated in the field).
        names: bool,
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

/// A work mode or template form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// What it makes.
    pub(crate) kind: FormKind,
    /// The fields and their text, in order.
    pub(crate) fields: Vec<(Field, String)>,
    /// The focused field's index.
    pub(crate) focus: usize,
    /// Why takod (or the form) refused it.
    pub(crate) error: Option<Invalid>,
    /// Sent; waiting for takod.
    pub(crate) submitting: bool,
    /// Choices read from takod's rows (workflows, task types): (field, [(value, label)]).
    pub(crate) dynamic: Vec<(Field, Vec<(String, String)>)>,
}

fn joined(items: &[String]) -> String {
    items.join(", ")
}

fn split(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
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
            focus: 0,
            error: None,
            submitting: false,
            dynamic: Vec::new(),
        }
    }

    /// A new work mode, starting from `from` when duplicating.
    pub(crate) fn new_mode(from: Option<&Mode>) -> Self {
        let base = from.cloned().unwrap_or(Mode {
            order: vec!["implement".into(), "test".into(), "review".into()],
            approval: "policy",
            checks: vec!["test".into(), "review".into()],
            code_changes: true,
            ..Mode::default()
        });
        let (name, code) = match from {
            Some(m) => (format!("{} copy", m.name), format!("{}_copy", m.code)),
            None => (String::new(), String::new()),
        };
        Self::new(
            FormKind::NewMode,
            vec![
                (Field::Name, name),
                (Field::Code, code),
                (Field::Description, base.description.clone()),
                (Field::Instructions, base.instructions.clone()),
                (Field::Order, joined(&base.order)),
                (Field::Approval, base.approval.to_owned()),
                (Field::Checks, joined(&base.checks)),
                (Field::CodeChanges, yes_no(base.code_changes)),
                (Field::Done, base.done),
            ],
        )
    }

    /// Editing `m`.
    pub(crate) fn edit_mode(m: &Mode) -> Self {
        let mut f = Self::new_mode(Some(m));
        f.kind = FormKind::EditMode { id: m.id.clone() };
        f.fields.retain(|(field, _)| *field != Field::Code);
        f.set(Field::Name, m.name.clone());
        f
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
            FormKind::NewMode => "New work mode",
            FormKind::EditMode { .. } => "Edit work mode",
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

    /// The focused field.
    pub(crate) fn focused(&self) -> Field {
        self.fields.get(self.focus).map_or(Field::Name, |(f, _)| *f)
    }

    /// Focuses `field`.
    pub(crate) fn focus_on(&mut self, field: Field) {
        if let Some(i) = self.fields.iter().position(|(f, _)| *f == field) {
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
    }

    /// Types `text` into the focused text field.
    pub(crate) fn type_text(&mut self, text: &str) {
        let f = self.focused();
        if f.choice() || (text == "\n" && !f.multiline()) {
            return;
        }
        if let Some((_, v)) = self.fields.get_mut(self.focus) {
            v.push_str(text);
        }
        self.error = None;
    }

    /// Deletes the last character of the focused text field.
    pub(crate) fn backspace(&mut self) {
        if self.focused().choice() {
            return;
        }
        if let Some((_, v)) = self.fields.get_mut(self.focus) {
            v.pop();
        }
        self.error = None;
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
        if let FormKind::SettingText { key, scope, names } = &self.kind {
            let text = self.get(Field::Value).trim();
            let value = if *names {
                json!(split(text))
            } else {
                json!(text)
            };
            return Ok(set(key, scope, value));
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
            FormKind::NewMode | FormKind::EditMode { .. } => {
                let order = split(self.get(Field::Order));
                if let Some(x) = order.iter().find(|x| !ITEM_KINDS.contains(&x.as_str())) {
                    return Err(bad(
                        Field::Order,
                        &format!("{x} isn't a work item; use {}", ITEM_KINDS.join(", ")),
                    ));
                }
                let checks = split(self.get(Field::Checks));
                if let Some(x) = checks.iter().find(|x| !CHECKS.contains(&x.as_str())) {
                    return Err(bad(
                        Field::Checks,
                        &format!("{x} isn't a check; use {}", CHECKS.join(", ")),
                    ));
                }
                let mut f = Map::new();
                f.insert("name".into(), json!(name));
                f.insert(
                    "description".into(),
                    json!(self.get(Field::Description).trim()),
                );
                f.insert("instructions".into(), json!(self.get(Field::Instructions)));
                f.insert("work_item_order_json".into(), json!(order));
                f.insert(
                    "plan_approval".into(),
                    match self.get(Field::Approval) {
                        "always" => json!(true),
                        "never" => json!(false),
                        _ => Value::Null,
                    },
                );
                f.insert("required_checks_json".into(), json!(checks));
                f.insert(
                    "allow_code_changes".into(),
                    json!(self.get(Field::CodeChanges) != "no"),
                );
                f.insert("definition_of_done".into(), json!(self.get(Field::Done)));
                match &self.kind {
                    FormKind::EditMode { id } => Ok(SetupCall::UpdateWorkMode(UpdateParams {
                        id: id.clone(),
                        fields: f,
                    })),
                    _ => {
                        let code = self.code()?;
                        f.insert("code".into(), json!(code));
                        Ok(SetupCall::CreateWorkMode(CreateParams { fields: f }))
                    }
                }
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

/// The keybinding rows a table shows: your own rows, then built-ins that no row of yours
/// replaces (a rebound built-in is kept turned off), ordered by context then command.
pub(crate) fn keybindings(setup: &Setup) -> Vec<KeyRow> {
    let rows: Vec<KeyRow> = setup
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
        .collect();
    let replaced = |b: &KeyRow| {
        b.builtin
            && b.disabled
            && rows.iter().any(|u| {
                !u.builtin && u.context == b.context && u.command == b.command && u.args == b.args
            })
    };
    let mut out: Vec<KeyRow> = rows.iter().filter(|r| !replaced(r)).cloned().collect();
    out.sort_by(|a, b| {
        context_rank(&a.context)
            .cmp(&context_rank(&b.context))
            .then_with(|| a.command.cmp(&b.command))
            .then_with(|| a.keys.cmp(&b.keys))
    });
    out
}

fn context_rank(c: &str) -> (usize, String) {
    let at = KEY_CONTEXTS
        .iter()
        .position(|x| *x == c)
        .unwrap_or(KEY_CONTEXTS.len());
    (at, c.to_owned())
}

/// Contexts in the order the filter shows them; others follow by name.
pub(crate) const KEY_CONTEXTS: [&str; 7] = [
    "global",
    "dashboard",
    "task_list",
    "task",
    "approval",
    "watch",
    "terminal",
];

/// A global setting's value as stored, if set.
pub(crate) fn global(setup: &Setup, key: &str) -> Option<Value> {
    row_value(setup, key, "global", None)
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.to_owned()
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

/// `work_mode.reset` of a built-in global mode; `None` for others.
pub(crate) fn reset_mode(m: &Mode) -> Option<SetupCall> {
    (m.builtin && m.project.is_none()).then(|| {
        SetupCall::ResetWorkMode(WorkModeResetParams {
            code: m.code.clone(),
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
            .filter(|_| !self.focused().choice())
            .map(|f| f.1.clone())
    }

    fn clear_field(&mut self) {
        if !self.focused().choice()
            && let Some(f) = self.fields.get_mut(self.focus)
        {
            f.1.clear();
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
            work_modes: vec![
                json!({"id": "m2", "code": "tdd", "name": "TDD", "project_id": "p1",
                       "work_item_order_json": "[\"test\",\"implement\"]",
                       "plan_approval": 1, "is_builtin": 0, "allow_code_changes": 1}),
                json!({"id": "m1", "code": "standard", "name": "Standard",
                       "work_item_order_json": "[\"implement\",\"test\",\"review\"]",
                       "required_checks_json": "[\"test\"]",
                       "plan_approval": null, "is_builtin": 1, "allow_code_changes": 0}),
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
            resolve(&s, &LIMITS[1], &p1),
            (json!(2), Source::Default),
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
    fn work_modes_and_templates_read_their_rows() {
        let s = setup();
        let m = modes(&s);
        assert_eq!(
            m.iter().map(|m| m.code.as_str()).collect::<Vec<_>>(),
            ["standard", "tdd"],
            "global first"
        );
        assert_eq!(
            (m[0].approval, m[0].code_changes, m[0].builtin),
            ("policy", false, true)
        );
        assert_eq!(
            (m[1].approval, m[1].project.as_deref()),
            ("always", Some("Shop"))
        );
        assert!(reset_mode(&m[0]).is_some() && reset_mode(&m[1]).is_none());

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

    /// The forms send what takod's work mode and template calls take, and catch bad input
    /// before it goes.
    #[test]
    fn forms_send_takods_fields() {
        let s = setup();
        let std = &modes(&s)[0];
        let mut f = Form::new_mode(Some(std));
        assert_eq!(
            (f.get(Field::Name), f.get(Field::Code)),
            ("Standard copy", "standard_copy")
        );
        f.focus_on(Field::Approval);
        f.step(false);
        f.focus_on(Field::Order);
        f.type_text(", nap");
        assert_eq!(f.validate().unwrap_err().field, Field::Order);
        for _ in 0..5 {
            f.backspace();
        }
        let Ok(SetupCall::CreateWorkMode(p)) = f.validate() else {
            panic!("not work_mode.create");
        };
        assert_eq!(p.fields["code"], "standard_copy");
        assert_eq!(p.fields["plan_approval"], json!(true));
        assert_eq!(
            p.fields["work_item_order_json"],
            json!(["implement", "test", "review"])
        );
        assert_eq!(p.fields["allow_code_changes"], json!(false));

        let mut e = Form::edit_mode(std);
        assert!(e.fields.iter().all(|(f, _)| *f != Field::Code));
        e.focus_on(Field::Name);
        while !e.get(Field::Name).is_empty() {
            e.backspace();
        }
        assert_eq!(e.validate().unwrap_err().field, Field::Name);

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
        assert!(Form::edit_mode(std).body().is_none());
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
        let ids: Vec<String> = keybindings(&s).into_iter().map(|k| k.id).collect();
        assert_eq!(
            ids,
            ["u", "off"],
            "a rebound built-in hides; a turned-off one shows"
        );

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
