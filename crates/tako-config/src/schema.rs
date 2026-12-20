//! Every setting key, declared once: its type, default, allowed values, help text and the scopes
//! it may be set at. The app builds its Settings forms from this, the CLI validates against it,
//! and the TOML import checks values with it.

use serde_json::Value;
use tako_core::status::SettingScope;

use crate::ConfigError;

/// What a setting holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingType {
    /// true or false.
    Bool,
    /// A whole number from `min` to `max`.
    Int {
        /// Smallest allowed value.
        min: i64,
        /// Largest allowed value.
        max: i64,
    },
    /// Free text; `multiline` text is edited in a text area.
    Text {
        /// Shown as a text area.
        multiline: bool,
    },
    /// One of a fixed list. An empty list means any non-empty name (e.g. a theme name, checked
    /// against the database by the caller).
    Choice(&'static [&'static str]),
    /// A list of distinct values, each from `values`.
    List(&'static [&'static str]),
}

/// One setting key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SettingDef {
    /// The key, e.g. `automation.max_retries`.
    pub key: &'static str,
    /// What it holds.
    pub ty: SettingType,
    /// The default, as JSON.
    pub default: &'static str,
    /// One line of help for forms and `tako config`.
    pub help: &'static str,
    /// Where it may be set; global is always allowed.
    pub scopes: Scopes,
}

/// Where a setting may be set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scopes {
    /// Global only.
    Global,
    /// Global and per project.
    Project,
    /// Global, per project and per workspace.
    Workspace,
    /// Global, per project and per agent.
    Agent,
    /// Global, per project, per workspace, per source and per task: settings of the workflow
    /// flow that a source's or a task's own row may override.
    Flow,
}

impl Scopes {
    /// Whether a row at `scope` is allowed.
    #[must_use]
    pub const fn allows(self, scope: SettingScope) -> bool {
        match scope {
            SettingScope::Global => true,
            SettingScope::Project => !matches!(self, Self::Global),
            SettingScope::Workspace => matches!(self, Self::Workspace | Self::Flow),
            SettingScope::Agent => matches!(self, Self::Agent),
            SettingScope::Source | SettingScope::Task => matches!(self, Self::Flow),
        }
    }
}

impl SettingDef {
    /// The default as a JSON value.
    ///
    /// # Panics
    ///
    /// Never: every default is checked by a test.
    #[must_use]
    pub fn default_value(&self) -> Value {
        serde_json::from_str(self.default).unwrap_or(Value::Null)
    }

    /// Checks `value` for this key at `scope`.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Invalid`] with a sentence that names the key, what it takes and what it
    /// got.
    pub fn validate(&self, scope: SettingScope, value: &Value) -> Result<(), ConfigError> {
        if !self.scopes.allows(scope) {
            return Err(self.invalid(format!("can't be set per {scope}")));
        }
        let ok = match self.ty {
            SettingType::Bool => value.is_boolean(),
            SettingType::Int { min, max } => {
                value.as_i64().is_some_and(|n| (min..=max).contains(&n))
            }
            SettingType::Text { .. } => value.is_string(),
            SettingType::Choice(values) => value.as_str().is_some_and(|s| {
                if values.is_empty() {
                    !s.is_empty()
                } else {
                    values.contains(&s)
                }
            }),
            SettingType::List(values) => value.as_array().is_some_and(|items| {
                items.iter().enumerate().all(|(i, item)| {
                    item.as_str().is_some_and(|s| {
                        if values.is_empty() {
                            !s.trim().is_empty()
                        } else {
                            values.contains(&s)
                        }
                    }) && !items[..i].contains(item)
                })
            }),
        };
        if ok {
            Ok(())
        } else {
            Err(self.invalid(format!("must be {}, got {value}", self.expects())))
        }
    }

    /// What the key takes, in words.
    #[must_use]
    pub fn expects(&self) -> String {
        match self.ty {
            SettingType::Bool => "true or false".into(),
            SettingType::Int { min, max } => format!("a whole number from {min} to {max}"),
            SettingType::Text { .. } => "text".into(),
            SettingType::Choice([]) => "a name".into(),
            SettingType::Choice(values) => format!("one of {}", values.join(", ")),
            SettingType::List([]) => "a list of distinct names".into(),
            SettingType::List(values) => {
                format!("a list of distinct values from {}", values.join(", "))
            }
        }
    }

    fn invalid(&self, problem: String) -> ConfigError {
        ConfigError::Invalid {
            at: self.key.to_owned(),
            problem,
        }
    }
}

/// The definition of `key`, if Tako knows it.
#[must_use]
pub fn find(key: &str) -> Option<&'static SettingDef> {
    SETTINGS.iter().find(|d| d.key == key)
}

/// Checks a setting value: the key must be known and the value fit it.
///
/// # Errors
///
/// [`ConfigError::Invalid`] for an unknown key or a value that doesn't fit.
pub fn validate(key: &str, scope: SettingScope, value: &Value) -> Result<(), ConfigError> {
    find(key)
        .ok_or_else(|| ConfigError::Invalid {
            at: key.to_owned(),
            problem: "is not a Tako setting".into(),
        })?
        .validate(scope, value)
}

const CHECKS: &[&str] = &["test", "review", "build", "lint", "final_verification"];
const NOTIFY: &[&str] = &["approval", "blocker", "clarification", "failure"];
const MODES: &[&str] = &[];
const ANY_NAME: &[&str] = &[];

macro_rules! defs {
    ($($key:literal, $ty:expr, $default:literal, $scopes:ident, $help:literal;)+) => {
        /// Every setting Tako knows, in Settings order.
        pub const SETTINGS: &[SettingDef] = &[$(SettingDef {
            key: $key,
            ty: $ty,
            default: $default,
            help: $help,
            scopes: Scopes::$scopes,
        }),+];
    };
}

use SettingType::{Bool, Choice, Int, List, Text};

defs! {
    "automation.auto_queue", Bool, "true", Project, "Valid tasks join the queue without you";
    "automation.auto_assign", Bool, "true", Project, "Planner picks agents; off means you assign";
    "automation.plan_approval", Bool, "false", Project, "You approve the plan before agents start";
    "automation.auto_merge", Bool, "false", Project, "Merge without your approval when every required check passes";
    "automation.required_checks", List(CHECKS), r#"["test","review"]"#, Project, "Checks that must pass before approval";
    "automation.max_parallel_tasks", Int { min: 1, max: 50 }, "2", Project, "Tasks running at once per project";
    "automation.workflow_engine", Bool, "false", Project, "New tasks go through structured intake and run on workflows";
    "automation.max_active_stages", Int { min: 1, max: 100 }, "8", Global, "Workflow stages running at once across all projects";
    "automation.max_retries", Int { min: 0, max: 10 }, "2", Flow, "Retries of a work item before reassigning";
    "automation.max_qa_iterations", Int { min: 1, max: 50 }, "5", Project, "QA cycles before the task is blocked";
    "automation.stall_minutes", Int { min: 1, max: 1440 }, "20", Project, "No progress for this long counts as stalled";
    "automation.notify_on", List(NOTIFY), r#"["approval","blocker","clarification","failure"]"#, Project, "What reaches you";
    "verify.command", Text { multiline: false }, r#""make test""#, Workspace, "Final verification per workspace, e.g. cargo test";
    "delivery.health_command", Text { multiline: false }, r#""""#, Flow, "Health check after a workflow task merges (empty: none)";
    "delivery.release_tag", Text { multiline: false }, r#""""#, Project, "Release tag for a delivered workflow task, {key} is the task key (empty: none)";
    "delivery.deploy_command", Text { multiline: false }, r#""""#, Flow, "Deploy command after the health check, run in the repo (empty: no deploy)";
    "delivery.deploy_env", Text { multiline: false }, r#""""#, Flow, "Environment the deploy goes to, given to the command as TAKO_DEPLOY_ENV";
    "delivery.merge_strategy", Choice(&["merge", "squash", "rebase"]), r#""merge""#, Workspace, "How a task branch lands on the target branch";
    "delivery.target_branch", Text { multiline: false }, r#""""#, Workspace, "Branch a task merges into (empty: the workspace's default branch)";
    "delivery.ci_checks", List(ANY_NAME), "[]", Workspace, "CI checks that must pass before a merge";
    "workspace.branch_pattern", Text { multiline: false }, r#""tako/{key}""#, Workspace, "Name of a task branch; {key} is the task key";
    "workspace.agents_available", List(ANY_NAME), "[]", Workspace, "Agents that may work here (empty: any)";
    "workspace.agents_preferred", List(ANY_NAME), "[]", Workspace, "Agents intake picks first";
    "task.definition_of_done", Text { multiline: true }, "\"- [ ] Tests added and passing\\n- [ ] Reviewed by a reviewer agent\\n- [ ] Docs updated\"", Project, "Checklist for new tasks, unless the work mode has one";
    "task.default_work_mode", Choice(MODES), r#""standard""#, Project, "When the planner does not pick one";
    "task.default_priority", Int { min: 0, max: 4 }, "2", Project, "0 is urgent, 4 is low";
    "resume.on_start", Bool, "true", Global, "Resume interrupted sessions at start";
    "resume.max_parallel", Int { min: 1, max: 10 }, "3", Global, "Interrupted sessions resume in batches of this size";
    "resume.recap", Bool, "true", Global, "Paste a recap when there is no resume token";
    "session.heartbeat_seconds", Int { min: 1, max: 30 }, "5", Global, "Heartbeat every this many seconds while a session is alive";
    "session.failed_after_seconds", Int { min: 10, max: 300 }, "30", Global, "Seconds with no heartbeat and no process before a session counts as failed";
    "delivery.max_attempts", Int { min: 1, max: 10 }, "3", Global, "Delivery attempts before a message is marked failed";
    "delivery.expire_minutes", Int { min: 5, max: 1440 }, "60", Global, "Queued messages expire after this many minutes";
    "sessions.default_mode", Choice(&["attach", "watch"]), r#""attach""#, Global, "Attach for live terminals, watch for read-only transcripts";
    "sessions.launch_picker", Bool, "true", Global, "Ask which sessions to open when a task has more than one";
    "watch.default_view", Choice(&["minimal", "everything"]), r#""minimal""#, Global, "Minimal shows prompts, replies and summaries";
    "watch.tabs_position", Choice(&["top", "bottom"]), r#""top""#, Global, "Where the session tabs sit";
    "watch.follow_live", Bool, "true", Global, "Follow live sessions";
    "watch.fold_lines", Int { min: 4, max: 80 }, "12", Global, "Fold tool output longer than this many lines";
    "watch.dim_thinking", Bool, "true", Global, "Dim thinking";
    "transcript.retention_days", Int { min: 0, max: 365 }, "0", Project, "Days to keep bodies of archived tasks; 0 keeps them";
    "transcript.search", Bool, "true", Global, "Full-text search over summaries and bodies";
    "terminal.font", Choice(ANY_NAME), r#""JetBrainsMono Nerd Font""#, Global, "Terminal font: any installed font; Tako bundles JetBrainsMono Nerd Font";
    "terminal.font_size", Int { min: 10, max: 18 }, "12", Global, "Terminal font size in points";
    "terminal.scrollback", Int { min: 1000, max: 100_000 }, "10000", Global, "Lines kept per session";
    "terminal.cursor", Choice(&["block", "bar", "underline"]), r#""block""#, Global, "Cursor shape";
    "terminal.copy_on_select", Bool, "true", Global, "Copy on select";
    "terminal.bell", Choice(&["off", "visual", "sound"]), r#""visual""#, Global, "Bell";
    "ui.theme", Choice(ANY_NAME), r#""tako-dark""#, Global, "Theme when the system appearance is not followed";
    "ui.theme_light", Choice(ANY_NAME), r#""tako-light""#, Global, "Light theme when following the system";
    "ui.theme_dark", Choice(ANY_NAME), r#""tako-dark""#, Global, "Dark theme when following the system";
    "ui.follow_system", Bool, "false", Global, "Light theme by day, dark theme at night";
    "ui.accent", Choice(&["auto", "indigo", "violet", "blue", "teal", "coral"]), r#""auto""#, Global, "Accent colour; auto follows the system's accent, else the theme's own";
    "ui.font", Choice(ANY_NAME), r#""System""#, Global, "Interface font: System or any installed font";
    "ui.font_mono", Choice(ANY_NAME), r#""JetBrainsMono Nerd Font""#, Global, "Font for keys, ids and code: any installed font; Tako bundles JetBrainsMono Nerd Font";
    "ui.font_size", Int { min: 11, max: 16 }, "13", Global, "Interface size in points";
    "ui.density", Choice(&["compact", "regular", "roomy"]), r#""regular""#, Global, "How tall lists and boards are";
    "ui.sidebar", Choice(&["full", "icons", "hidden"]), r#""full""#, Global, "Sidebar: full, icons only, or hidden";
    "ui.inspector", Choice(&["auto", "full", "icons", "hidden"]), r#""auto""#, Global, "The details panel on the right";
    "ui.agent_click", Choice(&["profile", "tasks", "sessions"]), r#""profile""#, Global, "What clicking an agent opens";
    "ui.avatar_role_icon", Bool, "false", Global, "Role badge on avatars";
    "ui.avatar_ring", Bool, "true", Global, "A ring in the agent's colour around every avatar";
    "ui.avatar_photos", Bool, "true", Global, "Allow photo avatars";
    "ui.menu_bar", Bool, "true", Global, "Show in the menu bar, with a count of what waits for you";
    "ui.launch_at_login", Bool, "false", Global, "Open at login";
    "ui.sound", Bool, "false", Global, "Sound for approvals";
    "usage.monthly_budget", Int { min: 0, max: 100_000 }, "300", Global, "Estimated monthly spend that turns the bar orange; 0 means no budget";
    "usage.currency", Choice(&["USD", "EUR", "GBP", "BDT"]), r#""USD""#, Global, "Currency for cost estimates";
    "usage.track_cache", Bool, "true", Global, "Count cached tokens apart";
    "usage.price_table", Text { multiline: false }, r#""built-in""#, Global, "Prices per model";
    "keys.leader", Text { multiline: false }, r#""space""#, Global, "Leader key that starts which-key sequences";
    "keys.preset", Choice(&["vim", "mac"]), r#""vim""#, Global, "Keybinding preset the keybindings come from";
    "template.intake", Choice(ANY_NAME), r#""default""#, Agent, "Intake template name";
    "template.launch", Choice(ANY_NAME), r#""default""#, Agent, "Launch template name";
    "template.recap", Choice(ANY_NAME), r#""default""#, Agent, "Recap template name";
    "template.review_summary", Choice(ANY_NAME), r#""default""#, Agent, "Review summary template name";
    "template.message_header", Choice(ANY_NAME), r#""default""#, Agent, "Message header template name";
    "template.clarification", Choice(ANY_NAME), r#""default""#, Agent, "Clarification template name";
    "template.definition_of_done", Choice(ANY_NAME), r#""default""#, Agent, "Definition of done template name";
}
