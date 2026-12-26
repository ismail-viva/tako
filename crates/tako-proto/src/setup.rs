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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    /// The columns to set.
    pub fields: Fields,
}

/// Parameters changing one row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// [`ArchiveSet`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveSetParams {
    /// `project`, `workspace`, `agent`, `task`, `task_type`, `workflow_definition`,
    /// `cli_adapter` or `prompt_template`.
    pub table: String,
    /// The row's id (a task's key works too).
    pub id: String,
    /// Archive it, or bring it back.
    pub archived: bool,
}

/// [`SetupList`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListParams {
    /// `project`, `workspace`, `agent`, `project_role_default`, `prompt_template`, `setting`,
    /// `cli_adapter` or `theme`.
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
    /// The branch tasks start from and merge into; must exist in the repo. The repo's own
    /// default (origin's HEAD, else the checked-out branch) when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<String>,
    /// The workspace's `verify.command` setting, stored with the row when given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verify_command: Option<String>,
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
    /// The task source, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
    /// The task, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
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
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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

/// [`TemplatePreview`]'s parameters: a body to render with sample values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplatePreviewParams {
    /// The template body, e.g. `You are {{agent.name}}`.
    pub body: String,
}

/// [`TemplatePreview`]'s result.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preview {
    /// The body rendered with each variable's sample value.
    pub text: String,
    /// The variables it uses, in order of first use.
    pub variables: Vec<String>,
    /// Every variable a template can use.
    #[serde(default)]
    pub known: Vec<String>,
    /// What each of them stands for, in the order of `known`.
    #[serde(default)]
    pub about: Vec<Variable>,
}

/// A template variable as the editor explains it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variable {
    /// Its name, e.g. `task.key`.
    pub name: String,
    /// The value the preview fills in.
    pub sample: String,
    /// One line on what it is.
    pub help: String,
}

/// [`SourcePreview`]'s parameters: a source as the form holds it, saved or not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourcePreviewParams {
    /// `manual`, `github`, `gitlab`, `slack` or `planio`.
    pub kind: String,
    /// Connection details, e.g. `{"repo": "owner/name"}`.
    #[serde(default)]
    pub config: Value,
    /// Import filters, e.g. `{"labels": ["bug"], "include_prs": false}`.
    #[serde(default)]
    pub filters: Value,
}

/// One item a source's filters let through, as [`SourcePreview`] shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewItem {
    /// The issue number.
    pub external_id: String,
    /// Its title.
    pub title: String,
    /// Its labels.
    pub labels: Vec<String>,
    /// Already imported as a task of this source.
    #[serde(default)]
    pub known: bool,
}

/// What [`SourcePreview`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePreviewResult {
    /// Open items that match, newest first, at most 50.
    pub items: Vec<PreviewItem>,
    /// Open items the filters leave out.
    pub skipped: usize,
}

/// [`WorkflowMappingSet`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappingSetParams {
    /// `source`, `project_workspace`, `workspace` or `project`.
    pub level: String,
    /// The source, workspace or project id the level names.
    pub scope_id: String,
    /// The task type.
    pub task_type_id: String,
    /// The workflow definition it uses there.
    pub workflow_definition_id: String,
}

/// A CLI adapter named by its code: [`CliAdapterReset`] and [`CliAdapterTest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterCodeParams {
    /// e.g. `claude`.
    pub code: String,
}

/// [`CliAdapterTest`]'s answer: whether the launch command's program starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterTest {
    /// The program ran and exited (any exit code counts: it was found and started).
    pub ok: bool,
    /// The launch command's first word, e.g. `claude`.
    pub program: String,
    /// Where it was found on `PATH`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The first line it printed for `--version`, or why it didn't start.
    pub output: String,
}

/// [`KeybindingRebind`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RebindParams {
    /// The keybinding row.
    pub id: String,
    /// The new keys, e.g. `cmd-shift-k` or `g t`.
    pub keys: String,
    /// Keep the row's own keys and give its command these as well.
    #[serde(default)]
    pub add: bool,
    /// Turn off whatever else these keys run in the row's context, instead of refusing.
    #[serde(default)]
    pub take_over: bool,
}

/// [`KeybindingDisable`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisableParams {
    /// The keybinding row.
    pub id: String,
    /// Off (true) or back on (false).
    pub disabled: bool,
}

/// [`KeybindingPreset`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetParams {
    /// `vim` or `mac`.
    pub preset: String,
}

/// [`DaemonStatus`]'s answer: the Settings Data and daemon pane.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonInfo {
    /// takod's version.
    pub version: String,
    /// takod's process id.
    pub pid: u32,
    /// The socket or pipe it listens on.
    pub socket: String,
    /// The database file.
    pub database: String,
    /// The database's size in bytes (WAL included).
    pub database_bytes: u64,
    /// Where backups go.
    pub backups_dir: String,
    /// When this run started (unix ms).
    pub started_at: i64,
    /// Sessions with a live process.
    pub live_sessions: i64,
    /// The latest daemon runs, newest first.
    pub starts: Vec<DaemonStart>,
    /// The newest activity seq, which the event readers work towards.
    #[serde(default)]
    pub latest_seq: i64,
    /// Event readers and how far behind the activity log each is.
    pub consumers: Vec<Consumer>,
    /// Every table and its row count.
    pub tables: Vec<TableCount>,
    /// Backups on disk, newest first.
    pub backups: Vec<Backup>,
}

/// One `daemon_instance` row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStart {
    /// Unix ms.
    pub started_at: i64,
    /// Unix ms; none while running. For a crash, its last heartbeat.
    pub stopped_at: Option<i64>,
    /// `running`, `clean` or `crash`.
    pub state: String,
}

/// One `event_consumer` row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consumer {
    /// e.g. `orchestrator.queue`.
    pub name: String,
    /// Last activity seq handled.
    pub last_seq: i64,
    /// Entries not handled yet.
    pub behind: i64,
}

/// A table and its row count.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCount {
    /// e.g. `task`.
    pub name: String,
    /// Rows.
    pub rows: i64,
}

/// A backup file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Backup {
    /// Its full path.
    pub path: String,
    /// Its file name, e.g. `tako-20261217-101500.db`.
    pub name: String,
    /// Bytes.
    pub bytes: u64,
    /// Unix ms, from the file's modified time.
    pub created_at: i64,
}

/// [`DataDeleteBackup`]'s parameters: a backup from [`DaemonInfo::backups`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteBackupParams {
    /// The backup's path; must be in the backups folder.
    pub path: String,
}

/// [`DataRestore`]'s parameters: a backup from [`DaemonInfo::backups`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreParams {
    /// The backup's path; must be in the backups folder.
    pub path: String,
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
    /// 0 (highest) to 4; the writer picks it (2 until then) when left out.
    #[serde(default)]
    pub priority: Option<u8>,
    /// Workspaces (short code or name) the task touches; the planner picks when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workspaces: Vec<String>,
    /// Keys of tasks this one waits for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    /// `rewrite` (the Writer completes it, the default) or `goal` (the Analyst asks you about
    /// it first).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The profile it runs on (`economy`, `balanced`, `performance`); the project's when left
    /// out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// When Tako asks you about it (`when_stuck`, `before_merge`, `every_step`); the project's
    /// when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<String>,
}

/// [`ProjectOpen`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectOpenParams {
    /// The repository's folder.
    pub path: String,
}

/// [`ProjectOpen`]'s answer: the project a folder is, and what Tako picked for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectOpened {
    /// The project's id.
    pub project_id: String,
    /// Its name.
    pub name: String,
    /// Its key prefix.
    pub key_prefix: String,
    /// The workspace's id.
    pub workspace_id: String,
    /// The branch work merges into.
    pub branch: String,
    /// The folder was a workspace already.
    pub existing: bool,
    /// What checks a merge, if anything says so.
    pub check: Option<String>,
    /// The file it was found in; none when you set it.
    pub check_from: Option<String>,
    /// The agent CLIs Tako knows, those of the team first.
    pub clis: Vec<CliFound>,
}

/// One agent CLI on this machine, or not.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliFound {
    /// Its adapter's code.
    pub code: String,
    /// Its name.
    pub name: String,
    /// The program Tako looks for.
    pub program: String,
    /// Where it is; none when it isn't on PATH.
    pub path: Option<String>,
    /// An active agent runs on it.
    pub used: bool,
}

/// [`TaskRetry`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRetryParams {
    /// The task, by id or key.
    pub id: String,
    /// The code name of the agent that takes over where the task is stuck; none keeps the one
    /// it had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// [`TaskSendBack`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskSendBackParams {
    /// The task, by id or key.
    pub id: String,
    /// What must change.
    pub note: String,
}

/// [`TaskRewrite`]'s parameters: hands a task that hasn't started to the Writer or the Analyst.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRewriteParams {
    /// The task, by id or key.
    pub id: String,
    /// What to change, in your words; empty only opens the writer on a task it has written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// `rewrite` or `goal`; the task's own mode when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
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
    /// Approvals waiting for you, of projects that aren't archived.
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

/// [`DashboardSummary`]'s answer: what the dashboard lists, read in one transaction so every
/// number agrees with the others.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// The newest activity entry's seq when read; 0 when there is none.
    pub seq: i64,
    /// takod's clock when read, Unix milliseconds (ages are counted from it).
    pub now: i64,
    /// Every task that isn't cancelled or archived, plus done tasks finished in the last 7 days.
    pub tasks: Vec<SummaryTask>,
    /// Approvals waiting for you, newest first.
    pub approvals: Vec<SummaryApproval>,
    /// Sessions not closed, newest first.
    pub sessions: Vec<SummarySession>,
    /// The newest activity entries, newest first (at most [`SUMMARY_ACTIVITY`]).
    pub activity: Vec<SummaryActivity>,
    /// Each project that isn't archived: its task slots.
    pub slots: Vec<SummarySlots>,
}

/// How many activity entries [`Summary::activity`] holds at most.
pub const SUMMARY_ACTIVITY: usize = 12;

/// A task on the dashboard.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryTask {
    /// Its id.
    pub id: String,
    /// Its project.
    pub project_id: String,
    /// `SHOP-42`.
    pub key: String,
    /// Title.
    pub title: String,
    /// Its board column: the lifecycle state (`inbox`, `ready`...).
    pub lifecycle: String,
    /// 0 (highest) to 4.
    pub priority: u32,
    /// QA iteration.
    pub iteration: u32,
    /// Its workspaces' short codes.
    pub workspaces: Vec<String>,
    /// The names of the agents assigned now (lead first).
    pub agents: Vec<String>,
    /// Approvals on it waiting for you.
    pub pending: u32,
    /// When it was queued, Unix ms.
    pub queued_at: Option<i64>,
    /// When it finished, Unix ms.
    pub completed_at: Option<i64>,
    /// Last change, Unix ms.
    pub updated_at: i64,
    /// When it was made, Unix ms.
    #[serde(default)]
    pub created_at: i64,
    /// The Backlog "Needs answer" badge.
    #[serde(default)]
    pub needs_answer: bool,
    /// Its task type, when it has one.
    #[serde(default)]
    pub task_type: Option<SummaryType>,
    /// Percent of required workflow stages done.
    #[serde(default)]
    pub progress: u32,
    /// Intake (an agent) decided some of it.
    #[serde(default)]
    pub ai: bool,
    /// It waits for a task that isn't done.
    #[serde(default)]
    pub waiting: bool,
    /// Its labels.
    #[serde(default)]
    pub labels: Vec<String>,
    /// The name of the source it came from.
    #[serde(default)]
    pub source: Option<String>,
    /// The profile set on the task itself (`economy`, `balanced`, `performance`); none means
    /// its project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Its workspace tracks in the newest run, in workspace order.
    #[serde(default)]
    pub tracks: Vec<SummaryTrack>,
    /// Its delivery, once its tracks are done; on a finished task only when its work was
    /// merged, and without the steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<SummaryDelivery>,
    /// Why it stands where it does, in words: what it asks you, or what it waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// The type of the oldest approval it waits for (`merge`, `problem`...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<String>,
    /// The autonomy level set on the task itself; none means its project's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autonomy: Option<String>,
}

/// One stage or delivery step in a strip.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryStage {
    /// Its key.
    pub key: String,
    /// Its name.
    pub name: String,
    /// `todo`, `running`, `waiting` (for you), `done`, `skipped` or `failed`.
    pub state: String,
}

/// A task's delivery on a card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryDelivery {
    /// `pending`, `running`, `awaiting_approval`, `failed` or `done`.
    pub status: String,
    /// When it started, Unix ms.
    pub since: Option<i64>,
    /// Its steps: trial merge, your OK, merge, deploy and release, those it has.
    pub steps: Vec<SummaryStage>,
    /// What it is doing, in words; empty when nothing runs.
    pub doing: String,
}

/// A task type's look on a card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryType {
    /// `feature`.
    pub code: String,
    /// `Feature`.
    pub name: String,
    /// Its icon name (`sparkles`).
    pub icon: String,
    /// `#RRGGBB`.
    pub color: String,
}

/// One workspace's track on a card.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryTrack {
    /// The workspace's short code.
    pub workspace: String,
    /// The stage it is on (its key), or empty.
    pub stage: String,
    /// Percent of its required stages done.
    pub progress: u32,
    /// `pending`, `running`, `waiting`, `blocked`, `done`...
    pub status: String,
    /// Every stage of its workflow, in order (only while the task is under way).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<SummaryStage>,
    /// The agent at the current stage; empty when nobody is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub agent: String,
    /// That agent's session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    /// When the current stage started, Unix ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// The agent's latest step, in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub doing: String,
}

/// [`TaskIntake`]'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntakeView {
    /// Its id.
    pub id: String,
    /// `SHOP-42`.
    pub key: String,
    /// Title.
    pub title: String,
    /// What it asks for.
    pub description: Option<String>,
    /// Its lifecycle state.
    pub lifecycle: String,
    /// The Backlog "Needs answer" badge.
    pub needs_answer: bool,
    /// The source it came from.
    pub source: Option<String>,
    /// The item's web address in the source.
    pub source_url: Option<String>,
    /// Every intake decision, oldest first (a human edit comes after the AI's).
    pub decisions: Vec<IntakeDecisionView>,
    /// Its workspaces, in order.
    pub workspaces: Vec<IntakeWorkspace>,
    /// Why a rule moved it out of Inbox, when one did.
    pub moved_by_rule: Option<String>,
}

/// One intake decision.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntakeDecisionView {
    /// `type`, `priority`, `acceptance_criteria`, `workspace`, `workflow`, `agent`,
    /// `depends_on`, `open_questions`...
    pub field: String,
    /// The workspace's short code, for a per-workspace decision.
    pub workspace: Option<String>,
    /// What was decided.
    pub value: Value,
    /// Why.
    pub reason: Option<String>,
    /// Percent, for the agent's decisions.
    pub confidence: Option<u32>,
    /// `agent` or `human`.
    pub decided_by: String,
}

/// One of a task's workspaces as intake set it up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntakeWorkspace {
    /// Short code.
    pub code: String,
    /// Name.
    pub name: String,
    /// Who picked it: `ai`, `human`, or none.
    pub recommended_by: Option<String>,
    /// The workflow it resolves to now, `Standard Development v1`.
    pub workflow: Option<String>,
    /// The level that picked it (`task`, `source`, `workspace`, `project`, `global`...).
    pub level: Option<String>,
    /// The workspace code it waits for.
    pub depends_on: Option<String>,
}

/// One workflow definition with its versions, for the workflow builder (step 11.5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowView {
    /// Id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Description.
    pub description: String,
    /// `global`, `project`, `workspace`, `source` or `task`.
    pub scope: String,
    /// The scope's row id (empty for global).
    pub scope_id: String,
    /// The built-in template it is or came from.
    pub template_code: Option<String>,
    /// One of the built-in templates (they can't be edited, only used as a template).
    pub is_builtin: bool,
    /// The version new runs use.
    pub current_version: Option<u32>,
    /// Every version, newest first.
    pub versions: Vec<WorkflowVersionView>,
    /// The draft if there is one, else the current version: a Balanced graph and, where they
    /// differ from it, an Economy and a Performance one (tako-core `WorkflowDoc`). A version
    /// stored before graphs per profile reads as one with a Balanced graph alone.
    pub doc: Value,
    /// The graph shown is an unpublished draft.
    pub is_draft: bool,
    /// Tracks of running runs on any version of it.
    pub running: u32,
}

/// One version of a workflow.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowVersionView {
    /// Id.
    pub id: String,
    /// 1, 2, 3...
    pub version: u32,
    /// `draft`, `published` or `retired`.
    pub status: String,
    /// Unix ms.
    pub published_at: Option<i64>,
}

/// [`WorkflowSave`]'s parameters: the whole draft.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowSaveParams {
    /// The definition's id.
    pub id: String,
    /// The tako-core `WorkflowDoc`, a graph per profile.
    pub graph: Value,
}

/// [`WorkflowDryRun`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDryRunParams {
    /// The definition's id.
    pub id: String,
    /// The profile whose graph to walk (`economy`, `balanced`, `performance`); Balanced when
    /// left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The document to walk, for one with changes that aren't saved; the stored draft or
    /// version when left out. Nothing is stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<Value>,
}

/// [`WorkflowDuplicate`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowDuplicateParams {
    /// The definition to copy.
    pub id: String,
    /// The copy's name.
    pub name: String,
    /// `global` or `project`.
    pub scope: String,
    /// The project's id for `project`.
    #[serde(default)]
    pub scope_id: String,
}

/// [`WorkflowDryRun`]'s answer: the stages a sample task goes through.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DryRun {
    /// Every stage passing, in order (groups as `lint + docs`).
    pub happy: Vec<String>,
    /// The first stage failing once, then every stage passing.
    pub with_failure: Vec<String>,
    /// Problems the graph has (empty when it would publish).
    pub problems: Vec<String>,
}

/// [`TaskConfigure`]'s parameters: one change to a workflow task's setup, recorded as your
/// decision over intake's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskConfigureParams {
    /// The task's id or key.
    pub id: String,
    /// `type` (a type code), `priority` (0 to 4), `profile` (`economy`, `balanced` or
    /// `performance`; null for the project's), `labels` (a list), `workflow` (a workflow's
    /// name, per workspace), `agent` (`{"role", "agent"}` per workspace) or `depends_on` (a
    /// workspace code, per workspace).
    pub field: String,
    /// The workspace's short code, for the per-workspace fields.
    #[serde(default)]
    pub workspace: Option<String>,
    /// The new value; null resets it (type and priority back to intake's, the workflow back
    /// to the inherited one, the dependency off).
    #[serde(default)]
    pub value: Value,
}

/// [`TaskMove`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskMoveParams {
    /// The task's id or key.
    pub id: String,
    /// `approve` (to Ready), `backlog`, or `reject` (to Archived).
    pub action: String,
    /// Why, for the transition row (`duplicate`, `rejected`).
    #[serde(default)]
    pub reason: Option<String>,
}

/// [`TaskBoard`]'s answer: every task the Tasks screen shows, in queue order (priority, then
/// queue time, then creation).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Board {
    /// The newest activity entry's seq when read; 0 when there is none.
    pub seq: i64,
    /// takod's clock when read, Unix milliseconds.
    pub now: i64,
    /// Every task that isn't cancelled or archived, in projects that aren't archived.
    pub tasks: Vec<SummaryTask>,
}

/// [`TaskSetPriority`]'s parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskPriorityParams {
    /// The task's id or key.
    pub id: String,
    /// 0 (urgent) to 4.
    pub priority: u32,
}

/// [`TaskQueueMove`]'s parameters: put a queued task just before another queued task of the
/// same project, or last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskQueueMoveParams {
    /// The task's id or key.
    pub id: String,
    /// The queued task it goes before (id or key); none puts it last.
    #[serde(default)]
    pub before: Option<String>,
}

/// An approval waiting for you.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryApproval {
    /// Its id.
    pub id: String,
    /// Its project.
    pub project_id: String,
    /// `clarification`, `plan`, `work`, `merge`, `permission`, `blocker`, `failure` or
    /// `delivered`.
    pub approval_type: String,
    /// What it asks.
    pub title: String,
    /// The task's key, when it is about one.
    pub task_key: Option<String>,
    /// The asking agent's name, when an agent asked.
    pub from: Option<String>,
    /// When it was asked, Unix ms.
    pub created_at: i64,
}

/// A session that isn't closed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummarySession {
    /// Its id.
    pub id: String,
    /// Its project.
    pub project_id: String,
    /// `nova@SHOP-42.be`.
    pub handle: String,
    /// Status.
    pub status: String,
    /// The agent's name.
    pub agent: String,
    /// The task's title, when it works on one.
    pub task_title: Option<String>,
    /// Last change, Unix ms.
    pub updated_at: i64,
}

/// An activity entry, with names looked up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryActivity {
    /// Its seq.
    pub seq: i64,
    /// Its project, when it has one.
    pub project_id: Option<String>,
    /// `user`, `agent`, `daemon` or `cli`.
    pub actor_type: String,
    /// The agent's name when an agent acted.
    pub actor: Option<String>,
    /// e.g. `task.status_changed`.
    pub action: String,
    /// e.g. `task`.
    pub entity_type: String,
    /// The task's key when the entry is about a task, or a session or approval of one.
    pub task_key: Option<String>,
    /// JSON text: before and after values.
    pub data_json: Option<String>,
    /// Unix ms.
    pub created_at: i64,
}

/// [`ActivityFeed`]'s parameters: every filter that is set must match.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedParams {
    /// Only this project's entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Only entries about this task, or a session, approval or check run of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    /// Only entries this agent made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// Only entries about this kind of entity (`task`, `session`, `approval`...). `workflow` is
    /// what stages, runs and deliveries did, which `task` leaves out; `tool` is no entry at all,
    /// only [`Feed::tools`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Only entries older than this seq (the next page).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    /// How many entries at most (default and maximum [`FEED_MAX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Also answer what agents did lately with their tools, as far back as the entries go
    /// (`before` doesn't move it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tools: bool,
}

/// The most entries one [`ActivityFeed`] call returns.
pub const FEED_MAX: u32 = 1000;

/// One activity entry on the Activity screen, with names looked up.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedEntry {
    /// Its seq.
    pub seq: i64,
    /// Its project, when it has one.
    pub project_id: Option<String>,
    /// `user`, `agent`, `daemon` or `cli`.
    pub actor_type: String,
    /// The actor's id, when there is one.
    pub actor_id: Option<String>,
    /// The agent's name when an agent acted.
    pub actor: Option<String>,
    /// e.g. `task.status_changed`.
    pub action: String,
    /// e.g. `task`.
    pub entity_type: String,
    /// The entity's id.
    pub entity_id: String,
    /// The task it is about (itself, or the task of a session, approval or check
    /// run).
    pub task_id: Option<String>,
    /// That task's key.
    pub task_key: Option<String>,
    /// A session's handle (`nova@SHOP-1`) when the entry is about a session.
    pub session: Option<String>,
    /// JSON text: before and after values.
    pub data_json: Option<String>,
    /// Unix ms.
    pub created_at: i64,
    /// The task's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The agent it is about, who isn't always the one who acted (takod starts a stage, the
    /// stage's agent runs it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// More about it, when there is more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<crate::feed::FeedDetail>,
}

/// [`ActivityFeed`]'s answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    /// The newest activity entry's seq when read; 0 when there is none.
    pub seq: i64,
    /// takod's clock when read, Unix milliseconds.
    pub now: i64,
    /// The matching entries, newest first.
    pub entries: Vec<FeedEntry>,
    /// Older matching entries are left: ask again with `before` the last entry's seq.
    pub more: bool,
    /// What agents did with their tools, newest first (only when [`FeedParams::tools`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<crate::feed::FeedTools>,
}

/// A project's task slots.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummarySlots {
    /// The project.
    pub project_id: String,
    /// Tasks running (planned to merging, and blocked), as the queue counts them.
    pub used: u32,
    /// `automation.max_parallel_tasks`.
    pub max: u32,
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
    /// Creates a project: `name`, `key_prefix` (unique), `description`,
    /// `lead_agent_id`, and `max_parallel_tasks` (stored as the project's setting).
    ProjectCreate = "project.create" (CreateParams) -> Value;
    /// Changes a project's `name`, `description`, `lead_agent_id` or `max_parallel_tasks`, and
    /// its `key_prefix` until a task has a key.
    ProjectUpdate = "project.update" (UpdateParams) -> Value;
    /// Archives a project (soft delete).
    ProjectArchive = "project.archive" (IdParams) -> Value;
    /// Archives a row or brings it back. Built-in task types and workflow templates can't be
    /// archived. An un-archived task goes to Done when it was done, else to Backlog.
    ArchiveSet = "archive.set" (ArchiveSetParams) -> Value;
    /// Adds a git repo to a project.
    WorkspaceAdd = "workspace.add" (WorkspaceAddParams) -> Value;
    /// Creates an agent. `permissions_json` is an object of the documented permission keys (as
    /// JSON or as JSON text).
    AgentCreate = "agent.create" (CreateParams) -> Value;
    /// Changes an agent; `code_name` never changes.
    AgentUpdate = "agent.update" (UpdateParams) -> Value;
    /// Retires (archives) an agent: it isn't assigned again until `archive.set` brings it back.
    AgentRetire = "agent.retire" (IdParams) -> Value;
    /// Puts a built-in agent's name, role and rules back as Tako ships them; its CLI, model and
    /// limits stay.
    AgentReset = "agent.reset" (IdParams) -> Value;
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
    /// Changes a template's `name` or `body` (checked: every variable must be known).
    TemplateUpdate = "template.update" (UpdateParams) -> Value;
    /// Renders a template body with sample values, as the template editor's preview.
    TemplatePreview = "template.preview" (TemplatePreviewParams) -> Preview;
    /// Creates a task type (`project_id`, `code`, `name`, `description`, `icon`, `color`,
    /// `default_workflow_id`, `required_workspace_ids_json`, `fields_schema_json`).
    TaskTypeCreate = "task_type.create" (CreateParams) -> Value;
    /// Changes a task type; `code` and `project_id` never change.
    TaskTypeUpdate = "task_type.update" (UpdateParams) -> Value;
    /// Creates a task source (`project_id`, `kind`, `name`, `config_json`, `filters_json`,
    /// `initial_state`, `default_type_id`, `default_workflow_id`, `default_priority`,
    /// `policies_json`). Each project has one manual source already.
    SourceCreate = "source.create" (CreateParams) -> Value;
    /// Changes a task source; `kind` and `project_id` never change.
    SourceUpdate = "source.update" (UpdateParams) -> Value;
    /// Archives a source: it stops syncing; its tasks stay. The manual source stays.
    SourceArchive = "source.archive" (IdParams) -> Value;
    /// The open items a source's filters would import now (GitHub through `gh`), nothing saved.
    SourcePreview = "source.preview" (SourcePreviewParams) -> SourcePreviewResult;
    /// Sets which workflow a task type uses at one level, replacing that level's row.
    WorkflowMappingSet = "workflow_mapping.set" (MappingSetParams) -> Value;
    /// Removes a mapping; the level below applies again. Answers whether it existed.
    WorkflowMappingRemove = "workflow_mapping.remove" (IdParams) -> bool;
    /// Changes a workspace's `name`, `description` (read by intake), `color` or
    /// `default_branch`.
    WorkspaceUpdate = "workspace.update" (UpdateParams) -> Value;
    /// The configuration as TOML (keybindings, themes, templates, policy).
    ConfigExport = "config.export" (()) -> String;
    /// Checks a TOML config file and applies it in one transaction.
    ConfigImport = "config.import" (ConfigImportParams) -> ConfigImportResult;
    /// Creates a task from your words; the Writer (or the Analyst) completes it.
    TaskCreate = "task.create" (TaskCreateParams) -> Value;
    /// Opens the Writer (or the Analyst) on a task that hasn't started, in the session it wrote it
    /// in; answers with `key`, `agent`, `mode`, `session` and `handle`.
    TaskRewrite = "task.rewrite" (TaskRewriteParams) -> Value;
    /// Makes a project of a git repository's folder, or finds the one it is in: name, key,
    /// branch, team and check command are picked for you, and each can be changed later.
    ProjectOpen = "project.open" (ProjectOpenParams) -> ProjectOpened;
    /// Tries a blocked task again where it stopped.
    TaskRetry = "task.retry" (TaskRetryParams) -> Value;
    /// Sends a blocked task's work back to its developer with your note.
    TaskSendBack = "task.send_back" (TaskSendBackParams) -> Value;
    /// Stops a task's agents and takes it off the board; its branches stay.
    TaskCancel = "task.cancel" (IdParams) -> Value;
    /// The dashboard's counts, read in one transaction.
    DashboardCounts = "dashboard.counts" (()) -> Counts;
    /// The dashboard's lists: tasks, approvals, sessions, recent activity and slots.
    DashboardSummary = "dashboard.summary" (()) -> Summary;
    /// The Tasks screen's tasks, in queue order.
    TaskBoard = "task.board" (()) -> Board;
    /// Changes a task's priority (not a done or cancelled one).
    TaskSetPriority = "task.set_priority" (TaskPriorityParams) -> Value;
    /// Moves a queued task in its project's queue; it takes the priority of the task it now
    /// sits before (or after, when last), and queue times shift so the order holds.
    TaskQueueMove = "task.queue_move" (TaskQueueMoveParams) -> Value;
    /// One workflow task's intake: its decisions and workspaces, for the Inbox review card.
    TaskIntake = "task.intake" (IdParams) -> IntakeView;
    /// Changes one part of a workflow task's setup (type, priority, labels, a workspace's
    /// workflow, agent or dependency) and records it as your decision.
    TaskConfigure = "task.configure" (TaskConfigureParams) -> Value;
    /// Retries, skips, reassigns or resumes one stage of a running workflow track.
    StageAction = "stage.action" (crate::detail::StageActionParams) -> Value;
    /// One workflow definition with its versions and its draft (or current) graph.
    WorkflowGet = "workflow.get" (IdParams) -> WorkflowView;
    /// Saves a definition's draft graph (a new draft version when there is none).
    WorkflowSave = "workflow.save" (WorkflowSaveParams) -> Value;
    /// Publishes the draft as an immutable version that new runs use; running tracks keep
    /// the version they started on.
    WorkflowPublish = "workflow.publish" (IdParams) -> Value;
    /// Drops the draft.
    WorkflowDiscard = "workflow.discard" (IdParams) -> Value;
    /// Copies a definition (a template, or any other) into a new global or project one.
    WorkflowDuplicate = "workflow.duplicate" (WorkflowDuplicateParams) -> Value;
    /// Walks the draft (or current) graph as a sample task would, passing and failing once.
    WorkflowDryRun = "workflow.dry_run" (WorkflowDryRunParams) -> DryRun;
    /// Adds a role of your own (`code`, `name`, `description`, `sort`). The code never changes.
    RoleCreate = "role.create" (CreateParams) -> Value;
    /// Changes one of your roles (`name`, `description`, `sort`); built-in roles are read only.
    RoleUpdate = "role.update" (UpdateParams) -> Value;
    /// Archives one of your roles; refused while an agent, an assignment, a project default
    /// or a workflow names it.
    RoleArchive = "role.archive" (IdParams) -> Value;
    /// Adds a stage type of your own (`code`, `name`, `guidance`, `passes_json`).
    StageTypeCreate = "stage_type.create" (CreateParams) -> Value;
    /// Changes one of your stage types (`name`, `guidance`, `passes_json`).
    StageTypeUpdate = "stage_type.update" (UpdateParams) -> Value;
    /// Archives one of your stage types; refused while a workflow has a stage of it.
    StageTypeArchive = "stage_type.archive" (IdParams) -> Value;
    /// Moves a workflow task between Inbox, Backlog, Ready and Archived as you decide
    /// (`approve`, `backlog`, `reject`), with a transition row.
    TaskMove = "task.move" (TaskMoveParams) -> Value;
    /// The Activity screen's feed: activity entries newest first, filtered, names looked up.
    ActivityFeed = "activity.feed" (FeedParams) -> Feed;
    /// Everything about one task (by id or key), for the task detail screen.
    TaskDetail = "task.detail" (crate::detail::TaskRef) -> crate::detail::Detail;
    /// The changed lines of one file of a task's commit, or of what isn't committed yet.
    TaskCommitDiff = "task.commit_diff" (crate::detail::CommitDiffParams)
        -> crate::detail::CommitDiff;
    /// Creates a CLI adapter (`code`, `name`, `launch_cmd`, `resume_cmd`, `resume_strategy`,
    /// `resume_pattern`, `idle_pattern`, `permission_pattern`, `clear_pattern`,
    /// `interrupt_keys`, `transcript_locator`, `transcript_format`), checked as takod loads it.
    CliAdapterCreate = "cli_adapter.create" (CreateParams) -> Value;
    /// Changes a CLI adapter; `code` never changes.
    CliAdapterUpdate = "cli_adapter.update" (UpdateParams) -> Value;
    /// Puts a built-in CLI adapter back as Tako ships it.
    CliAdapterReset = "cli_adapter.reset" (AdapterCodeParams) -> Value;
    /// Runs the launch command's program with `--version`: is it installed and does it start?
    CliAdapterTest = "cli_adapter.test" (AdapterCodeParams) -> AdapterTest;
    /// Gives a keybinding new keys: a built-in row is turned off and your own row takes its
    /// command; your own row changes in place. Refused when the keys clash in that context.
    KeybindingRebind = "keybinding.rebind" (RebindParams) -> Value;
    /// Turns a keybinding off or back on.
    KeybindingDisable = "keybinding.disable" (DisableParams) -> Value;
    /// Undoes your change: your own row goes and the built-in it replaced comes back on; a
    /// built-in row is put back as Tako ships it.
    KeybindingReset = "keybinding.reset" (IdParams) -> Value;
    /// Switches the built-in keybindings to a preset (`keys.preset`); your own rows stay.
    KeybindingPreset = "keybinding.preset" (PresetParams) -> Value;
    /// The daemon, its event readers, its tables and the backups on disk.
    DaemonStatus = "daemon.status" (()) -> DaemonInfo;
    /// Copies the database into the backups folder now.
    DataBackup = "data.backup" (()) -> Backup;
    /// Replaces the database with a backup (after backing up the current one); refused while
    /// a session is live. takod should be restarted afterwards.
    DataRestore = "data.restore" (RestoreParams) -> Backup;
    /// Deletes a backup file from the backups folder; the answer is the file that went.
    DataDeleteBackup = "data.delete_backup" (DeleteBackupParams) -> Backup;
    /// Stops the daemon; the answer may be lost as it shuts down.
    DaemonStop = "daemon.stop" (()) -> bool;
}
