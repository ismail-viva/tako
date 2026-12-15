//! Setup methods: projects, workspaces, agents, role defaults, settings and templates. Rows go
//! out as JSON objects (`id`, every column, `created_at`, `updated_at`; bools as 0 or 1) and
//! come in as a `fields` object naming columns; the daemon refuses unknown or read-only fields
//! and checks every value.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::methods::Method;

/// Column values by name.
pub type Fields = Map<String, Value>;

/// Parameters naming new rows' fields.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    /// The columns to set.
    pub fields: Fields,
}

/// Parameters changing one row.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateParams {
    /// The row.
    pub id: String,
    /// The columns to change.
    pub fields: Fields,
}

/// Parameters naming one row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdParams {
    /// The row.
    pub id: String,
}

/// [`SetupList`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// `project`, `workspace`, `agent`, `project_role_default`, `prompt_template`, `setting`,
    /// `work_mode`, `cli_adapter` or `theme`.
    pub table: String,
}

/// [`WorkspaceAdd`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceAddParams {
    /// The project.
    pub project_id: String,
    /// The repo's main checkout; must be the top of a git repo.
    pub path: String,
    /// e.g. Backend.
    pub name: String,
    /// What it holds; the planner reads it.
    pub description: String,
    /// e.g. `be`; derived from the name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_code: Option<String>,
    /// Hex colour; the next free palette colour when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// [`SettingGet`]'s parameters: the key and where it is read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingGetParams {
    /// e.g. `automation.max_parallel_tasks`.
    pub key: String,
    /// The project, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// The workspace, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<String>,
    /// The agent, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
}

/// [`SettingGet`]'s result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingValue {
    /// The value.
    pub value: Value,
    /// The scope it came from; absent for the schema default.
    pub from: Option<String>,
}

/// [`SettingSet`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingSetParams {
    /// The key.
    pub key: String,
    /// `global`, `project`, `workspace` or `agent`.
    pub scope: String,
    /// The project, workspace or agent id; absent for global.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_id: Option<String>,
    /// The value, checked against the setting's schema.
    pub value: Value,
}

/// [`TemplateDuplicate`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateDuplicateParams {
    /// The template to copy.
    pub id: String,
    /// The copy's name.
    pub name: String,
}

/// [`TemplateReset`]'s parameters: a built-in global template.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateResetParams {
    /// e.g. `launch`.
    pub kind: String,
    /// The built-in's name.
    pub name: String,
}

/// `config.import`: a TOML config file; `dry_run` only reports what would change.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigImportParams {
    /// The file's text.
    pub text: String,
    /// Check and report only; write nothing.
    #[serde(default)]
    pub dry_run: bool,
}

/// What `config.import` did (or would do): one `+`/`~` line per row, and rows written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigImportResult {
    /// `+ section key` per added row, `~` per updated row, or `no changes`.
    pub diff: String,
    /// Rows added or updated (0 on a dry run).
    pub written: usize,
}

/// [`TaskCreate`]'s parameters: a goal you type.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskCreateParams {
    /// The project's key prefix or id; may be left out when there is one active project.
    #[serde(default)]
    pub project: Option<String>,
    /// The goal, in your words. Its first line is the task's title until the planner sets one.
    pub goal: String,
    /// 0 (highest) to 4; 2 when left out.
    #[serde(default)]
    pub priority: Option<u8>,
}

/// [`DashboardCounts`]'s answer: the live numbers the app's dashboard shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    /// Projects that aren't archived.
    pub projects: u64,
    /// Agents that aren't retired.
    pub agents: u64,
    /// Tasks by status (only statuses with at least one task).
    pub tasks: std::collections::BTreeMap<String, u64>,
    /// Sessions not closed.
    pub live_sessions: u64,
    /// Approvals waiting for you.
    pub pending_approvals: u64,
    /// The newest activity entry's seq when counted; 0 when there is none.
    pub seq: i64,
}

impl Counts {
    /// Every task, whatever its status.
    #[must_use]
    pub fn total_tasks(&self) -> u64 {
        self.tasks.values().sum()
    }
}

macro_rules! methods {
    ($( $(#[$doc:meta])* $ty:ident = $name:literal ($params:ty) -> $result:ty; )*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, Copy)]
            pub struct $ty;

            impl Method for $ty {
                const NAME: &'static str = $name;
                type Params = $params;
                type Result = $result;
            }
        )*
        /// Every setup method name.
        pub const ALL: &[&str] = &[$($name),*];
    };
}

methods! {
    /// Every row of a setup table, oldest first.
    SetupList = "setup.list" (ListParams) -> Vec<Value>;
    /// Creates a project: `name`, `key_prefix` (unique), `description`, `status`,
    /// `lead_agent_id`, and `max_parallel_tasks` (stored as the project's setting).
    ProjectCreate = "project.create" (CreateParams) -> Value;
    /// Changes a project's `name`, `description`, `status`, `lead_agent_id` or
    /// `max_parallel_tasks`. The key prefix never changes.
    ProjectUpdate = "project.update" (UpdateParams) -> Value;
    /// Archives a project (soft delete).
    ProjectArchive = "project.archive" (IdParams) -> Value;
    /// Adds a git repo to a project.
    WorkspaceAdd = "workspace.add" (WorkspaceAddParams) -> Value;
    /// Creates an agent. `capabilities_json` is a list of strings, `permissions_json` an
    /// object of the documented permission keys (either as JSON or as JSON text).
    AgentCreate = "agent.create" (CreateParams) -> Value;
    /// Changes an agent; `code_name` never changes.
    AgentUpdate = "agent.update" (UpdateParams) -> Value;
    /// Retires an agent: it is never assigned again.
    AgentRetire = "agent.retire" (IdParams) -> Value;
    /// Adds a role default (`project_id`, `workspace_id`, `role`, `agent_id`, `sort`), or moves
    /// the existing one to the new `sort`.
    RoleDefaultSet = "role_default.set" (CreateParams) -> Value;
    /// Removes a role default; answers whether it existed.
    RoleDefaultRemove = "role_default.remove" (IdParams) -> bool;
    /// A setting's value where it is read, and where it came from.
    SettingGet = "setting.get" (SettingGetParams) -> SettingValue;
    /// Sets a setting at a scope.
    SettingSet = "setting.set" (SettingSetParams) -> Value;
    /// Creates a prompt template (`project_id`, `kind`, `name`, `body`).
    TemplateCreate = "template.create" (CreateParams) -> Value;
    /// Copies a template under a new name.
    TemplateDuplicate = "template.duplicate" (TemplateDuplicateParams) -> Value;
    /// Puts a built-in template back as Tako ships it.
    TemplateReset = "template.reset" (TemplateResetParams) -> Value;
    /// The configuration as TOML (keybindings, themes, templates, policy).
    ConfigExport = "config.export" (()) -> String;
    /// Checks a TOML config file and applies it in one transaction.
    ConfigImport = "config.import" (ConfigImportParams) -> ConfigImportResult;
    /// Creates a backlog task from a goal; the intake reactor hands it to the planner.
    TaskCreate = "task.create" (TaskCreateParams) -> Value;
    /// The dashboard's counts, read in one transaction.
    DashboardCounts = "dashboard.counts" (()) -> Counts;
    /// Stops the daemon; the answer may be lost as it shuts down.
    DaemonStop = "daemon.stop" (()) -> bool;
}
