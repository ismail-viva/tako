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
    /// Your model prices ([`crate::prices`]).
    Prices,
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
    /// Where it may be set.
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
    /// Per project, and for one workspace, source or task of it; never for all projects.
    Delivery,
    /// As [`Scopes::Delivery`], but never for one workspace.
    DeliveryRun,
    /// Per project only.
    OneProject,
}

impl Scopes {
    /// Whether a row at `scope` is allowed.
    #[must_use]
    pub const fn allows(self, scope: SettingScope) -> bool {
        match scope {
            SettingScope::Global => {
                !matches!(self, Self::Delivery | Self::DeliveryRun | Self::OneProject)
            }
            SettingScope::Project => !matches!(self, Self::Global),
            SettingScope::Workspace => matches!(self, Self::Workspace | Self::Delivery),
            SettingScope::Agent => matches!(self, Self::Agent),
            SettingScope::Source | SettingScope::Task => {
                matches!(self, Self::Delivery | Self::DeliveryRun)
            }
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
        if scope == SettingScope::Global && !self.scopes.allows(scope) {
            return Err(self.invalid("is set per project, not for all of them".to_owned()));
        }
        if !self.scopes.allows(scope) {
            return Err(self.invalid(format!("can't be set per {scope}")));
        }
        let ok = match self.ty {
            SettingType::Prices => {
                return crate::prices::yours(value)
                    .map(drop)
                    .map_err(|e| self.invalid(e));
            }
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
            SettingType::Prices => "models with their prices".into(),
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

const NOTIFY: &[&str] = &["approval", "blocker", "clarification", "done"];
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

use SettingType::{Bool, Choice, Int, List, Prices, Text};

defs! {
    "automation.autonomy", Choice(&["when_stuck", "before_merge", "every_step"]), r#""before_merge""#, Project, "When Tako asks you: only when agents are stuck, before each merge, or at every step (the task, the plan and the merge)";
    "automation.review_outside", Bool, "true", Project, "Tasks from GitHub, GitLab, Planio and Slack wait for you, unless you trust their source";
    "automation.send_backs", Int { min: 0, max: 5 }, "2", Project, "How often a failed merge or check goes back to the developer before you hear of it";
    "automation.stage_timeout_minutes", Int { min: 5, max: 1440 }, "120", Project, "Minutes a stage may run when it sets no timeout of its own";
    "automation.max_parallel_tasks", Int { min: 1, max: 50 }, "2", Project, "Tasks running at once per project";
    "automation.max_active_stages", Int { min: 1, max: 100 }, "8", Global, "Workflow stages running at once across all projects";
    "automation.profile", Choice(&["economy", "balanced", "performance"]), r#""balanced""#, Project, "Profile new tasks run on: it picks each workflow's graph and each agent's model";
    "automation.notify_on", List(NOTIFY), r#"["approval","blocker","clarification","done"]"#, Project, "What reaches you";
    "verify.command", Text { multiline: false }, r#""""#, Workspace, "What checks a merge, e.g. cargo test (empty: Tako finds it in the repo; none: nothing is run)";
    "delivery.health_command", Text { multiline: false }, r#""""#, Delivery, "Health check after a workflow task merges (empty: none)";
    "delivery.release_tag", Text { multiline: false }, r#""""#, OneProject, "Release tag for a delivered workflow task, {key} is the task key (empty: none)";
    "delivery.deploy_command", Text { multiline: false }, r#""""#, Delivery, "Deploy command after the health check, run in the repo (empty: no deploy)";
    "delivery.deploy_env", Text { multiline: false }, r#""""#, DeliveryRun, "Environment the deploy goes to, given to the command as TAKO_DEPLOY_ENV";
    "delivery.target_branch", Text { multiline: false }, r#""""#, Delivery, "Branch a task merges into (empty: the workspace's default branch)";
    "task.definition_of_done", Text { multiline: true }, "\"- [ ] Tests added and passing\\n- [ ] Reviewed by a reviewer agent\\n- [ ] Docs updated\"", Project, "Checklist for new tasks";
    "task.writer", Text { multiline: false }, r#""""#, Project, "Code name of the agent that writes tasks (empty: the built-in Writer)";
    "task.analyst", Text { multiline: false }, r#""""#, Project, "Code name of the agent that clarifies goals first (empty: the built-in Analyst)";
    "resume.on_start", Bool, "true", Global, "Resume interrupted sessions at start";
    "resume.max_parallel", Int { min: 1, max: 10 }, "3", Global, "Interrupted sessions resume in batches of this size";
    "resume.recap", Bool, "true", Global, "Paste a recap when there is no resume token";
    "session.heartbeat_seconds", Int { min: 1, max: 30 }, "5", Global, "Heartbeat every this many seconds while a session is alive";
    "session.failed_after_seconds", Int { min: 10, max: 300 }, "30", Global, "Seconds with no heartbeat and no process before a session counts as failed";
    "data.keep_days", Int { min: 0, max: 3650 }, "90", Global, "Days activity, transcripts of finished tasks and automatic backups are kept (0: for ever)";
    "usage.model_prices", Prices, "{}", Global, "Your model prices for Usage's cost estimates, in US dollars per 1M tokens, over the built-in ones";
    "ui.theme", Choice(ANY_NAME), r#""tako-dark""#, Global, "Theme when the system appearance is not followed";
    "ui.theme_light", Choice(ANY_NAME), r#""tako-light""#, Global, "Light theme when following the system";
    "ui.theme_dark", Choice(ANY_NAME), r#""tako-dark""#, Global, "Dark theme when following the system";
    "ui.follow_system", Bool, "false", Global, "Light theme by day, dark theme at night";
    "ui.accent", Choice(&["auto", "indigo", "violet", "blue", "teal", "coral"]), r#""auto""#, Global, "Accent colour; auto follows the system's accent, else the theme's own";
    "ui.glass", Choice(&["auto", "off", "sidebar", "window"]), r#""auto""#, Global, "Glass effect: off, behind the sidebar or behind the whole window; auto is the sidebar where the system blurs";
    "ui.glass_opacity", Int { min: 40, max: 100 }, "85", Global, "How solid the glass is, in percent; lower lets more of the desktop through";
    "ui.font", Choice(ANY_NAME), r#""System""#, Global, "Interface font: System or any installed font";
    "ui.font_mono", Choice(ANY_NAME), r#""JetBrainsMono Nerd Font""#, Global, "Font for keys, ids and code: any installed font; Tako bundles JetBrainsMono Nerd Font";
    "ui.font_size", Int { min: 11, max: 16 }, "13", Global, "Interface size in points";
    "ui.menu_bar", Bool, "true", Global, "Show in the menu bar, with a count of what waits for you";
    "ui.launch_at_login", Bool, "false", Global, "Open at login";
    "keys.leader", Text { multiline: false }, r#""space""#, Global, "Leader key that starts which-key sequences";
    "keys.preset", Choice(&["vim", "mac"]), r#""vim""#, Global, "Keybinding preset the keybindings come from";
    "template.launch", Choice(ANY_NAME), r#""default""#, Agent, "Launch template name";
    "template.recap", Choice(ANY_NAME), r#""default""#, Agent, "Recap template name";
    "template.collaboration", Choice(ANY_NAME), r#""default""#, Agent, "Agent collaboration template name";
}
