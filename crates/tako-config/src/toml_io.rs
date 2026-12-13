//! TOML export and import of keybindings, themes, templates, global settings (policy), work
//! modes, CLI adapters and agents.
//!
//! Import is two steps: [`plan_import`] parses and checks the whole file against the schema and
//! the database and returns an [`ImportPlan`] (its [`ImportPlan::diff`] is the dry run); nothing
//! is written until [`apply`], which writes the plan in one transaction. Import adds and updates
//! by natural key and never deletes. Only global templates and work modes are exported; project
//! ones belong to their project.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use tako_core::ids::{
    AgentId, CliAdapterId, KeybindingId, PromptTemplateId, SettingId, ThemeId, WorkModeId,
};
use tako_core::status::{
    AgentRole, AgentStatus, KeyContext, PromptTemplateKind, ResumeStrategy, SettingScope,
    StringEnum, ThemeBase, TranscriptFormat, WorkItemKind, WorktreeMode,
};
use tako_core::{CodeName, UnixMs};
use tako_db::DbError;
use tako_db::repo::agent::Agent;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::keybinding::Keybinding;
use tako_db::repo::prompt_template::PromptTemplate;
use tako_db::repo::setting::Setting;
use tako_db::repo::theme::Theme;
use tako_db::repo::work_mode::WorkMode;
use tako_db::repo::{self, Record, Row};

use crate::{ConfigError, schema, template};

/// The file format version this build writes and reads.
pub const VERSION: u32 = 1;

/// A config file. Sections are optional; a missing section changes nothing.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    /// Always [`VERSION`].
    pub version: u32,
    /// Global settings, the automation policy included, by key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, toml::Value>,
    /// CLI adapters.
    #[serde(default, rename = "cli_adapter", skip_serializing_if = "Vec::is_empty")]
    pub cli_adapters: Vec<AdapterEntry>,
    /// Global work modes (archived ones are left out).
    #[serde(default, rename = "work_mode", skip_serializing_if = "Vec::is_empty")]
    pub work_modes: Vec<WorkModeEntry>,
    /// Global prompt templates.
    #[serde(default, rename = "template", skip_serializing_if = "Vec::is_empty")]
    pub templates: Vec<TemplateEntry>,
    /// Themes.
    #[serde(default, rename = "theme", skip_serializing_if = "Vec::is_empty")]
    pub themes: Vec<ThemeEntry>,
    /// Keybindings.
    #[serde(default, rename = "keybinding", skip_serializing_if = "Vec::is_empty")]
    pub keybindings: Vec<KeybindingEntry>,
    /// Agents; `cli_adapter` and `reports_to` name an adapter code and an agent code name.
    #[serde(default, rename = "agent", skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AgentEntry>,
}

/// A CLI adapter in a config file.
#[allow(missing_docs, reason = "fields are the cli_adapter columns")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdapterEntry {
    pub code: String,
    pub name: String,
    pub launch_cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_cmd: Option<String>,
    pub resume_strategy: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_pattern: Option<String>,
    pub idle_pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interrupt_keys: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_locator: Option<String>,
    pub transcript_format: String,
}

/// A work mode in a config file.
#[allow(missing_docs, reason = "fields are the work_mode columns")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkModeEntry {
    pub code: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub instructions: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_approval: Option<bool>,
    pub allow_code_changes: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub definition_of_done: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item_order: Option<toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_checks: Option<toml::Value>,
}

/// A prompt template in a config file.
#[allow(missing_docs, reason = "fields are the prompt_template columns")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TemplateEntry {
    pub kind: String,
    pub name: String,
    pub body: String,
}

/// A theme in a config file.
#[allow(missing_docs, reason = "fields are the theme columns")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeEntry {
    pub name: String,
    pub base: String,
    pub tokens: toml::Value,
}

/// A keybinding in a config file.
#[allow(missing_docs, reason = "fields are the keybinding columns")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeybindingEntry {
    pub context: String,
    pub keys: String,
    pub command: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<toml::Value>,
}

/// An agent in a config file.
#[allow(missing_docs, reason = "fields are the agent columns")]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEntry {
    pub code_name: String,
    pub name: String,
    pub role: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    pub rank: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reports_to: Option<String>,
    pub cli_adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_args: Option<String>,
    pub default_worktree_mode: String,
    pub max_concurrent_sessions: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    pub capabilities: toml::Value,
    pub permissions: toml::Value,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if takes &T"
)]
const fn is_false(b: &bool) -> bool {
    !*b
}

/// What an import does to one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A new row.
    Add,
    /// An existing row changes.
    Update,
    /// The row is already as the file says.
    Unchanged,
}

/// One row the file names.
#[derive(Debug, Clone)]
pub struct Change {
    /// The file section, e.g. `theme`.
    pub section: &'static str,
    /// The row's natural key, e.g. `tako-dark` or `global ctrl-k`.
    pub key: String,
    /// What applying does to it.
    pub action: Action,
    op: Op,
}

#[derive(Debug, Clone)]
enum Op {
    Setting(SettingId, Setting),
    Adapter(CliAdapterId, CliAdapter),
    WorkMode(WorkModeId, WorkMode),
    Template(PromptTemplateId, PromptTemplate),
    Theme(ThemeId, Theme),
    Keybinding(KeybindingId, Keybinding),
    Agent(AgentId, Agent),
}

/// A checked import, ready to apply.
#[derive(Debug, Clone, Default)]
pub struct ImportPlan {
    /// Every row the file names, in apply order.
    pub changes: Vec<Change>,
}

impl ImportPlan {
    /// True when applying would change nothing.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        self.changes.iter().all(|c| c.action == Action::Unchanged)
    }

    /// The dry run: one line per added (`+`) or updated (`~`) row, or `no changes`.
    #[must_use]
    pub fn diff(&self) -> String {
        let mut out = String::new();
        for change in &self.changes {
            let mark = match change.action {
                Action::Add => '+',
                Action::Update => '~',
                Action::Unchanged => continue,
            };
            let _infallible = writeln!(out, "{mark} {} {}", change.section, change.key);
        }
        if out.is_empty() {
            out.push_str("no changes\n");
        }
        out
    }
}

/// Exports the database's configuration as a TOML config file.
///
/// # Errors
///
/// [`ConfigError::Db`] when a read fails, or [`ConfigError::Invalid`] when a stored JSON value
/// can't be written as TOML (TOML has no null).
pub fn export(conn: &Connection) -> Result<String, ConfigError> {
    let file = export_file(conn)?;
    toml::to_string(&file).map_err(|e| ConfigError::Toml(e.to_string()))
}

/// The database's configuration as a [`ConfigFile`].
///
/// # Errors
///
/// As [`export`].
pub fn export_file(conn: &Connection) -> Result<ConfigFile, ConfigError> {
    let mut file = ConfigFile {
        version: VERSION,
        ..ConfigFile::default()
    };
    for r in repo::list::<Setting>(conn)? {
        let s = r.data;
        if s.scope == SettingScope::Global {
            let at = format!("settings.{}", s.key);
            let value = to_toml(&s.value_json, &at)?;
            file.settings.insert(s.key, value);
        }
    }
    let adapters = repo::list::<CliAdapter>(conn)?;
    for r in &adapters {
        let a = r.data.clone();
        file.cli_adapters.push(AdapterEntry {
            code: a.code,
            name: a.name,
            launch_cmd: a.launch_cmd,
            resume_cmd: a.resume_cmd,
            resume_strategy: a.resume_strategy.to_string(),
            resume_pattern: a.resume_pattern,
            idle_pattern: a.idle_pattern,
            permission_pattern: a.permission_pattern,
            clear_pattern: a.clear_pattern,
            interrupt_keys: a.interrupt_keys,
            transcript_locator: a.transcript_locator,
            transcript_format: a.transcript_format.to_string(),
        });
    }
    for r in repo::list::<WorkMode>(conn)? {
        let w = r.data;
        if w.project_id.is_some() || w.archived_at.is_some() {
            continue;
        }
        let at = format!("work_mode {}", w.code);
        file.work_modes.push(WorkModeEntry {
            work_item_order: w
                .work_item_order_json
                .as_deref()
                .map(|j| to_toml(j, &at))
                .transpose()?,
            required_checks: w
                .required_checks_json
                .as_deref()
                .map(|j| to_toml(j, &at))
                .transpose()?,
            code: w.code,
            name: w.name,
            description: w.description,
            instructions: w.instructions,
            plan_approval: w.plan_approval,
            allow_code_changes: w.allow_code_changes,
            definition_of_done: w.definition_of_done,
        });
    }
    for r in repo::list::<PromptTemplate>(conn)? {
        let t = r.data;
        if t.project_id.is_none() {
            file.templates.push(TemplateEntry {
                kind: t.kind.to_string(),
                name: t.name,
                body: t.body,
            });
        }
    }
    for r in repo::list::<Theme>(conn)? {
        let t = r.data;
        file.themes.push(ThemeEntry {
            tokens: to_toml(&t.tokens_json, &format!("theme {}", t.name))?,
            name: t.name,
            base: t.base.to_string(),
        });
    }
    for r in repo::list::<Keybinding>(conn)? {
        let k = r.data;
        let at = format!("keybinding {} {}", k.context, k.keys);
        file.keybindings.push(KeybindingEntry {
            args: k
                .args_json
                .as_deref()
                .map(|j| to_toml(j, &at))
                .transpose()?,
            context: k.context.to_string(),
            keys: k.keys,
            command: k.command,
            disabled: k.disabled,
        });
    }
    let agents = repo::list::<Agent>(conn)?;
    let adapter_code: HashMap<CliAdapterId, &str> = adapters
        .iter()
        .map(|r| (r.id, r.data.code.as_str()))
        .collect();
    let agent_code: HashMap<AgentId, String> = agents
        .iter()
        .map(|r| (r.id, r.data.code_name.to_string()))
        .collect();
    for r in &agents {
        let a = r.data.clone();
        let at = format!("agent {}", a.code_name);
        file.agents.push(AgentEntry {
            cli_adapter: adapter_code
                .get(&a.cli_adapter_id)
                .map(|c| (*c).to_owned())
                .unwrap_or_default(),
            reports_to: a
                .reports_to_agent_id
                .and_then(|id| agent_code.get(&id).cloned()),
            capabilities: to_toml(&a.capabilities_json, &at)?,
            permissions: to_toml(&a.permissions_json, &at)?,
            code_name: a.code_name.to_string(),
            name: a.name,
            role: a.role.to_string(),
            status: a.status.to_string(),
            title: a.title,
            icon: a.icon,
            color: a.color,
            rank: a.rank,
            model: a.model,
            extra_args: a.extra_args,
            default_worktree_mode: a.default_worktree_mode.to_string(),
            max_concurrent_sessions: a.max_concurrent_sessions,
            instructions: a.instructions,
        });
    }
    Ok(file)
}

/// Parses and checks `text` against the schema and the database; writes nothing. `now` is the
/// time part of new rows' ids.
///
/// # Errors
///
/// [`ConfigError::Toml`] when the text doesn't parse, [`ConfigError::Invalid`] naming the first
/// bad entry and field, or [`ConfigError::Db`] when a read fails.
pub fn plan_import(conn: &Connection, text: &str, now: UnixMs) -> Result<ImportPlan, ConfigError> {
    let file: ConfigFile = toml::from_str(text).map_err(|e| ConfigError::Toml(e.to_string()))?;
    plan_file(conn, &file, now)
}

/// As [`plan_import`], for a parsed file.
///
/// # Errors
///
/// As [`plan_import`].
#[allow(
    clippy::too_many_lines,
    reason = "one block per section, in apply order"
)]
pub fn plan_file(
    conn: &Connection,
    file: &ConfigFile,
    now: UnixMs,
) -> Result<ImportPlan, ConfigError> {
    if file.version != VERSION {
        return Err(invalid(
            "version",
            format!("must be {VERSION}, got {}", file.version),
        ));
    }
    let mut plan = ImportPlan::default();
    let fresh = |section: &str, key: &str| fresh_random(section, key, now);

    let settings = repo::list::<Setting>(conn)?;
    for (key, value) in &file.settings {
        let json = to_json(value);
        schema::validate(key, SettingScope::Global, &json)?;
        let existing = settings
            .iter()
            .find(|r| r.data.scope == SettingScope::Global && r.data.key == *key);
        let row = Setting {
            scope: SettingScope::Global,
            scope_id: String::new(),
            key: key.clone(),
            value_json: keep_json(existing.map(|r| r.data.value_json.as_str()), &json),
        };
        let (id, action) = classify(existing, &row, || {
            SettingId::from_parts(now, fresh("setting", key))
        });
        plan.push("setting", key.clone(), action, Op::Setting(id, row));
    }

    let adapters = repo::list::<CliAdapter>(conn)?;
    let mut adapter_ids: HashMap<String, CliAdapterId> = adapters
        .iter()
        .map(|r| (r.data.code.clone(), r.id))
        .collect();
    let mut seen = HashSet::new();
    for e in &file.cli_adapters {
        let at = format!("cli_adapter {}", e.code);
        once(&mut seen, &at)?;
        nonempty(&at, "code", &e.code)?;
        let row = CliAdapter {
            code: e.code.clone(),
            name: e.name.clone(),
            launch_cmd: e.launch_cmd.clone(),
            resume_cmd: e.resume_cmd.clone(),
            resume_strategy: parse_enum::<ResumeStrategy>(
                &at,
                "resume_strategy",
                &e.resume_strategy,
            )?,
            resume_pattern: e.resume_pattern.clone(),
            idle_pattern: e.idle_pattern.clone(),
            permission_pattern: e.permission_pattern.clone(),
            clear_pattern: e.clear_pattern.clone(),
            interrupt_keys: e.interrupt_keys.clone(),
            transcript_locator: e.transcript_locator.clone(),
            transcript_format: parse_enum::<TranscriptFormat>(
                &at,
                "transcript_format",
                &e.transcript_format,
            )?,
        };
        let existing = adapters.iter().find(|r| r.data.code == e.code);
        let (id, action) = classify(existing, &row, || {
            CliAdapterId::from_parts(now, fresh("cli_adapter", &e.code))
        });
        adapter_ids.insert(e.code.clone(), id);
        plan.push("cli_adapter", e.code.clone(), action, Op::Adapter(id, row));
    }

    let modes = repo::list::<WorkMode>(conn)?;
    seen.clear();
    for e in &file.work_modes {
        let at = format!("work_mode {}", e.code);
        once(&mut seen, &at)?;
        nonempty(&at, "code", &e.code)?;
        let existing = modes
            .iter()
            .find(|r| r.data.project_id.is_none() && r.data.code == e.code);
        let old = existing.map(|r| &r.data);
        let order = e.work_item_order.as_ref().map(to_json);
        let checks = e.required_checks.as_ref().map(to_json);
        if let Some(checks) = &checks {
            schema::validate("automation.required_checks", SettingScope::Project, checks)
                .map_err(|e| invalid(&format!("{at}: required_checks"), e.to_string()))?;
        }
        if let Some(order) = &order {
            let kinds = order.as_array().ok_or_else(|| {
                invalid(
                    &format!("{at}: work_item_order"),
                    "must be a list of kinds".into(),
                )
            })?;
            for kind in kinds {
                parse_enum::<WorkItemKind>(&at, "work_item_order", kind.as_str().unwrap_or(""))?;
            }
        }
        let row = WorkMode {
            project_id: None,
            code: e.code.clone(),
            name: e.name.clone(),
            description: e.description.clone(),
            instructions: e.instructions.clone(),
            work_item_order_json: order
                .map(|j| keep_json(old.and_then(|o| o.work_item_order_json.as_deref()), &j)),
            plan_approval: e.plan_approval,
            required_checks_json: checks
                .map(|j| keep_json(old.and_then(|o| o.required_checks_json.as_deref()), &j)),
            allow_code_changes: e.allow_code_changes,
            definition_of_done: e.definition_of_done.clone(),
            is_builtin: old.is_some_and(|o| o.is_builtin),
            archived_at: old.and_then(|o| o.archived_at),
        };
        let (id, action) = classify(existing, &row, || {
            WorkModeId::from_parts(now, fresh("work_mode", &e.code))
        });
        plan.push("work_mode", e.code.clone(), action, Op::WorkMode(id, row));
    }

    let templates = repo::list::<PromptTemplate>(conn)?;
    seen.clear();
    for e in &file.templates {
        let at = format!("template {} {}", e.kind, e.name);
        once(&mut seen, &at)?;
        let kind = parse_enum::<PromptTemplateKind>(&at, "kind", &e.kind)?;
        nonempty(&at, "name", &e.name)?;
        template::check(&e.body).map_err(|err| invalid(&format!("{at}: body"), err.to_string()))?;
        let existing = templates
            .iter()
            .find(|r| r.data.project_id.is_none() && r.data.kind == kind && r.data.name == e.name);
        let row = PromptTemplate {
            project_id: None,
            kind,
            name: e.name.clone(),
            body: e.body.clone(),
            is_builtin: existing.is_some_and(|r| r.data.is_builtin),
        };
        let key = format!("{kind} {}", e.name);
        let (id, action) = classify(existing, &row, || {
            PromptTemplateId::from_parts(now, fresh("prompt_template", &key))
        });
        plan.push("template", key, action, Op::Template(id, row));
    }

    let themes = repo::list::<Theme>(conn)?;
    seen.clear();
    for e in &file.themes {
        let at = format!("theme {}", e.name);
        once(&mut seen, &at)?;
        nonempty(&at, "name", &e.name)?;
        let tokens = to_json(&e.tokens);
        if !tokens.is_object() {
            return Err(invalid(&format!("{at}: tokens"), "must be a table".into()));
        }
        let existing = themes.iter().find(|r| r.data.name == e.name);
        let row = Theme {
            name: e.name.clone(),
            base: parse_enum::<ThemeBase>(&at, "base", &e.base)?,
            tokens_json: keep_json(existing.map(|r| r.data.tokens_json.as_str()), &tokens),
            is_builtin: existing.is_some_and(|r| r.data.is_builtin),
        };
        let (id, action) = classify(existing, &row, || {
            ThemeId::from_parts(now, fresh("theme", &e.name))
        });
        plan.push("theme", e.name.clone(), action, Op::Theme(id, row));
    }

    let keys = repo::list::<Keybinding>(conn)?;
    seen.clear();
    for e in &file.keybindings {
        let at = format!("keybinding {} {}", e.context, e.keys);
        once(&mut seen, &at)?;
        let context = parse_enum::<KeyContext>(&at, "context", &e.context)?;
        nonempty(&at, "keys", &e.keys)?;
        nonempty(&at, "command", &e.command)?;
        let existing = keys
            .iter()
            .find(|r| r.data.context == context && r.data.keys == e.keys);
        let row = Keybinding {
            context,
            keys: e.keys.clone(),
            command: e.command.clone(),
            args_json: e.args.as_ref().map(|a| {
                keep_json(
                    existing.and_then(|r| r.data.args_json.as_deref()),
                    &to_json(a),
                )
            }),
            is_builtin: existing.is_some_and(|r| r.data.is_builtin),
            disabled: e.disabled,
        };
        let key = format!("{context} {}", e.keys);
        let (id, action) = classify(existing, &row, || {
            KeybindingId::from_parts(now, fresh("keybinding", &key))
        });
        plan.push("keybinding", key, action, Op::Keybinding(id, row));
    }

    let agents = repo::list::<Agent>(conn)?;
    let mut agent_ids: HashMap<String, AgentId> = agents
        .iter()
        .map(|r| (r.data.code_name.to_string(), r.id))
        .collect();
    seen.clear();
    let mut all: HashMap<AgentId, Agent> = agents.iter().map(|r| (r.id, r.data.clone())).collect();
    let mut bosses = Vec::new();
    for e in &file.agents {
        let at = format!("agent {}", e.code_name);
        once(&mut seen, &at)?;
        let code: CodeName = e
            .code_name
            .parse()
            .map_err(|err| invalid(&format!("{at}: code_name"), format!("{err}")))?;
        let id = agents
            .iter()
            .find(|r| r.data.code_name == code)
            .map_or_else(
                || AgentId::from_parts(now, fresh("agent", &e.code_name)),
                |r| r.id,
            );
        agent_ids.insert(e.code_name.clone(), id);
    }
    for e in &file.agents {
        let at = format!("agent {}", e.code_name);
        let existing = agents
            .iter()
            .find(|r| r.data.code_name.as_str() == e.code_name);
        let cli_adapter_id = *adapter_ids.get(&e.cli_adapter).ok_or_else(|| {
            invalid(
                &format!("{at}: cli_adapter"),
                format!(
                    "names {:?}, which is not in this file or the database",
                    e.cli_adapter
                ),
            )
        })?;
        let reports_to_agent_id = match &e.reports_to {
            None => None,
            Some(boss) if *boss == e.code_name => {
                return Err(invalid(
                    &format!("{at}: reports_to"),
                    "can't be the agent itself".into(),
                ));
            }
            Some(boss) => Some(*agent_ids.get(boss).ok_or_else(|| {
                invalid(
                    &format!("{at}: reports_to"),
                    format!("names {boss:?}, which is not in this file or the database"),
                )
            })?),
        };
        let old = existing.map(|r| &r.data);
        let row = Agent {
            name: e.name.clone(),
            code_name: e
                .code_name
                .parse()
                .map_err(|err| invalid(&format!("{at}: code_name"), format!("{err}")))?,
            role: parse_enum::<AgentRole>(&at, "role", &e.role)?,
            title: e.title.clone(),
            icon: e.icon.clone(),
            color: e.color.clone(),
            status: parse_enum::<AgentStatus>(&at, "status", &e.status)?,
            rank: e.rank,
            reports_to_agent_id,
            capabilities_json: keep_json(
                old.map(|o| o.capabilities_json.as_str()),
                &to_json(&e.capabilities),
            ),
            instructions: e.instructions.clone(),
            permissions_json: keep_json(
                old.map(|o| o.permissions_json.as_str()),
                &to_json(&e.permissions),
            ),
            cli_adapter_id,
            model: e.model.clone(),
            extra_args: e.extra_args.clone(),
            default_worktree_mode: parse_enum::<WorktreeMode>(
                &at,
                "default_worktree_mode",
                &e.default_worktree_mode,
            )?,
            max_concurrent_sessions: e.max_concurrent_sessions,
        };
        crate::agent::check(&at, &row, old)?;
        let id = agent_ids[&e.code_name];
        let new_boss = old.is_none_or(|o| o.reports_to_agent_id != row.reports_to_agent_id);
        bosses.push((at, id, row.reports_to_agent_id, new_boss));
        all.insert(id, row.clone());
        let (id, action) = classify(existing, &row, || id);
        plan.push("agent", e.code_name.clone(), action, Op::Agent(id, row));
    }
    // Loops are checked on the agents as they'll be once the whole file is applied.
    for (at, id, boss, new_boss) in bosses {
        crate::agent::check_reports(&at, id, boss, new_boss, |up| {
            all.get(&up)
                .cloned()
                .ok_or_else(|| invalid(&at, format!("reports to unknown agent {up}")))
        })?;
    }
    Ok(plan)
}

/// Writes `plan` in one transaction and returns how many rows were added or updated. Plan and
/// apply back to back: a plan made before other writes may hit a constraint, which rolls the
/// whole import back.
///
/// # Errors
///
/// [`ConfigError::Db`] when a write is refused; nothing is then written.
pub fn apply(conn: &Connection, plan: &ImportPlan) -> Result<usize, ConfigError> {
    Ok(repo::write(conn, |c| {
        let mut written = 0;
        // New agents go in after the adapters they use and without a manager, so `reports_to`
        // can name any agent; then every agent change is written in full.
        for change in &plan.changes {
            if change.action == Action::Unchanged || matches!(change.op, Op::Agent(..)) {
                continue;
            }
            let add = change.action == Action::Add;
            match &change.op {
                Op::Setting(id, row) => put(c, add, *id, row)?,
                Op::Adapter(id, row) => put(c, add, *id, row)?,
                Op::WorkMode(id, row) => put(c, add, *id, row)?,
                Op::Template(id, row) => put(c, add, *id, row)?,
                Op::Theme(id, row) => put(c, add, *id, row)?,
                Op::Keybinding(id, row) => put(c, add, *id, row)?,
                Op::Agent(..) => continue,
            }
            written += 1;
        }
        for change in &plan.changes {
            if let (Action::Add, Op::Agent(id, row)) = (change.action, &change.op) {
                let mut first = row.clone();
                first.reports_to_agent_id = None;
                repo::insert(c, *id, &first)?;
            }
        }
        for change in &plan.changes {
            if let (Action::Add | Action::Update, Op::Agent(id, row)) = (change.action, &change.op)
            {
                put(c, false, *id, row)?;
                written += 1;
            }
        }
        Ok(written)
    })?)
}

impl ImportPlan {
    fn push(&mut self, section: &'static str, key: String, action: Action, op: Op) {
        self.changes.push(Change {
            section,
            key,
            action,
            op,
        });
    }
}

fn put<T: Row>(conn: &Connection, add: bool, id: T::Id, row: &T) -> Result<(), DbError> {
    if add {
        repo::insert(conn, id, row)?;
    } else {
        repo::update(conn, id, row)?;
    }
    Ok(())
}

fn classify<T: Row + PartialEq>(
    existing: Option<&Record<T>>,
    row: &T,
    new_id: impl FnOnce() -> T::Id,
) -> (T::Id, Action) {
    match existing {
        Some(r) if r.data == *row => (r.id, Action::Unchanged),
        Some(r) => (r.id, Action::Update),
        None => (new_id(), Action::Add),
    }
}

fn invalid(at: &str, problem: String) -> ConfigError {
    ConfigError::Invalid {
        at: at.to_owned(),
        problem,
    }
}

fn once(seen: &mut HashSet<String>, at: &str) -> Result<(), ConfigError> {
    if seen.insert(at.to_owned()) {
        Ok(())
    } else {
        Err(invalid(at, "appears twice in the file".into()))
    }
}

fn nonempty(at: &str, field: &str, value: &str) -> Result<(), ConfigError> {
    if value.trim().is_empty() {
        Err(invalid(&format!("{at}: {field}"), "can't be empty".into()))
    } else {
        Ok(())
    }
}

fn parse_enum<E: StringEnum>(at: &str, field: &str, value: &str) -> Result<E, ConfigError> {
    value.parse().map_err(|_| {
        invalid(
            &format!("{at}: {field}"),
            format!("must be one of {}, got {value:?}", E::VALUES.join(", ")),
        )
    })
}

fn to_toml(json: &str, at: &str) -> Result<toml::Value, ConfigError> {
    let value: Json = serde_json::from_str(json)
        .map_err(|e| invalid(at, format!("holds a value that is not JSON: {e}")))?;
    toml::Value::try_from(value)
        .map_err(|e| invalid(at, format!("holds a value TOML can't write: {e}")))
}

fn to_json(value: &toml::Value) -> Json {
    match value {
        toml::Value::String(s) => Json::String(s.clone()),
        toml::Value::Integer(i) => Json::from(*i),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f).map_or(Json::Null, Json::Number),
        toml::Value::Boolean(b) => Json::Bool(*b),
        toml::Value::Datetime(d) => Json::String(d.to_string()),
        toml::Value::Array(a) => Json::Array(a.iter().map(to_json).collect()),
        toml::Value::Table(t) => {
            Json::Object(t.iter().map(|(k, v)| (k.clone(), to_json(v))).collect())
        }
    }
}

/// The stored text when it already means `new`, so a round trip doesn't rewrite JSON.
fn keep_json(existing: Option<&str>, new: &Json) -> String {
    existing
        .filter(|text| serde_json::from_str::<Json>(text).is_ok_and(|old| old == *new))
        .map_or_else(|| new.to_string(), str::to_owned)
}

/// 128 bits from FNV-1a over the section, key and time, for new rows' ids.
fn fresh_random(section: &str, key: &str, now: UnixMs) -> u128 {
    let stamp = i64::from(now).to_le_bytes();
    let hash = |seed: u64| {
        section
            .bytes()
            .chain([0])
            .chain(key.bytes())
            .chain(stamp)
            .fold(seed, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
    };
    (u128::from(hash(0xcbf2_9ce4_8422_2325)) << 64) | u128::from(hash(0x8422_2325_cbf2_9ce4))
}
