//! The bundled seed files, parsed into the rows they describe.

use std::collections::BTreeMap;
use std::str::FromStr;

use serde::Deserialize;
use serde_json::{Map, Value as Json};
use tako_core::status::{KeyContext, PromptTemplateKind, ThemeBase};

use crate::DbError;
use crate::repo::cli_adapter::CliAdapter;
use crate::repo::keybinding::Keybinding;
use crate::repo::prompt_template::PromptTemplate;
use crate::repo::theme::Theme;
use crate::repo::work_mode::WorkMode;

pub(super) const CLI_ADAPTERS: &str = "cli_adapters.toml";
pub(super) const WORK_MODES: &str = "work_modes.toml";
pub(super) const PROMPT_TEMPLATES: &str = "prompt_templates.toml";
pub(super) const THEMES: &str = "themes.toml";
pub(super) const KEYBINDINGS: &str = "keybindings.toml";
pub(super) const SETTINGS: &str = "settings.toml";

fn text(file: &'static str) -> &'static str {
    match file {
        CLI_ADAPTERS => include_str!("../../seed/cli_adapters.toml"),
        WORK_MODES => include_str!("../../seed/work_modes.toml"),
        PROMPT_TEMPLATES => include_str!("../../seed/prompt_templates.toml"),
        THEMES => include_str!("../../seed/themes.toml"),
        KEYBINDINGS => include_str!("../../seed/keybindings.toml"),
        _ => include_str!("../../seed/settings.toml"),
    }
}

fn parse<T: for<'de> Deserialize<'de>>(file: &'static str) -> Result<T, DbError> {
    toml::from_str(text(file)).map_err(|e| seed_error(file, e))
}

fn seed_error(file: &'static str, message: impl ToString) -> DbError {
    DbError::Seed {
        file,
        message: message.to_string(),
    }
}

fn enum_value<E: FromStr>(file: &'static str, value: &str) -> Result<E, DbError>
where
    E::Err: ToString,
{
    value.parse().map_err(|e: E::Err| seed_error(file, e))
}

fn json(file: &'static str, value: &impl serde::Serialize) -> Result<String, DbError> {
    serde_json::to_string(value).map_err(|e| seed_error(file, e))
}

// ---------- CLI adapters ----------

#[derive(Deserialize)]
struct AdapterFile {
    adapter: Vec<AdapterSeed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AdapterSeed {
    code: String,
    name: String,
    launch_cmd: String,
    resume_cmd: Option<String>,
    resume_strategy: String,
    resume_pattern: Option<String>,
    idle_pattern: String,
    permission_pattern: Option<String>,
    clear_pattern: Option<String>,
    interrupt_keys: Option<String>,
    transcript_locator: Option<String>,
    transcript_format: String,
}

pub(super) fn cli_adapters() -> Result<Vec<CliAdapter>, DbError> {
    let file: AdapterFile = parse(CLI_ADAPTERS)?;
    file.adapter
        .into_iter()
        .map(|a| {
            Ok(CliAdapter {
                resume_strategy: enum_value(CLI_ADAPTERS, &a.resume_strategy)?,
                transcript_format: enum_value(CLI_ADAPTERS, &a.transcript_format)?,
                code: a.code,
                name: a.name,
                launch_cmd: a.launch_cmd,
                resume_cmd: a.resume_cmd,
                resume_pattern: a.resume_pattern,
                idle_pattern: a.idle_pattern,
                permission_pattern: a.permission_pattern,
                clear_pattern: a.clear_pattern,
                interrupt_keys: a.interrupt_keys,
                transcript_locator: a.transcript_locator,
            })
        })
        .collect()
}

// ---------- work modes ----------

#[derive(Deserialize)]
struct ModeFile {
    mode: Vec<ModeSeed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ModeSeed {
    code: String,
    name: String,
    description: Option<String>,
    instructions: String,
    work_item_order: Option<Vec<String>>,
    plan_approval: Option<bool>,
    required_checks: Option<Vec<String>>,
    allow_code_changes: bool,
    definition_of_done: Option<String>,
}

pub(super) fn work_modes() -> Result<Vec<WorkMode>, DbError> {
    let file: ModeFile = parse(WORK_MODES)?;
    file.mode
        .into_iter()
        .map(|m| {
            Ok(WorkMode {
                project_id: None,
                work_item_order_json: m
                    .work_item_order
                    .map(|o| json(WORK_MODES, &o))
                    .transpose()?,
                required_checks_json: m
                    .required_checks
                    .map(|c| json(WORK_MODES, &c))
                    .transpose()?,
                code: m.code,
                name: m.name,
                description: m.description,
                instructions: m.instructions,
                plan_approval: m.plan_approval,
                allow_code_changes: m.allow_code_changes,
                definition_of_done: m.definition_of_done,
                is_builtin: true,
                archived_at: None,
            })
        })
        .collect()
}

// ---------- prompt templates ----------

#[derive(Deserialize)]
struct TemplateFile {
    template: Vec<TemplateSeed>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TemplateSeed {
    kind: String,
    name: String,
    body: String,
}

pub(super) fn prompt_templates() -> Result<Vec<PromptTemplate>, DbError> {
    let file: TemplateFile = parse(PROMPT_TEMPLATES)?;
    file.template
        .into_iter()
        .map(|t| {
            Ok(PromptTemplate {
                project_id: None,
                kind: enum_value::<PromptTemplateKind>(PROMPT_TEMPLATES, &t.kind)?,
                name: t.name,
                body: t.body,
                is_builtin: true,
            })
        })
        .collect()
}

// ---------- themes ----------

#[derive(Deserialize)]
struct ThemeFile {
    theme: Vec<ThemeSeed>,
    common: Map<String, Json>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeSeed {
    name: String,
    display_name: String,
    family: String,
    base: String,
    colors: BTreeMap<String, String>,
    terminal: Map<String, Json>,
}

/// Each theme's tokens: its display name, family, colours and terminal palette, plus the fonts,
/// sizes and radii every theme shares.
pub(super) fn themes() -> Result<Vec<Theme>, DbError> {
    let file: ThemeFile = parse(THEMES)?;
    file.theme
        .into_iter()
        .map(|t| {
            let mut tokens = file.common.clone();
            tokens.insert("display_name".into(), Json::String(t.display_name));
            tokens.insert("family".into(), Json::String(t.family));
            tokens.insert(
                "colors".into(),
                Json::Object(
                    t.colors
                        .into_iter()
                        .map(|(k, v)| (k, Json::String(v)))
                        .collect(),
                ),
            );
            tokens.insert("terminal".into(), Json::Object(t.terminal));
            Ok(Theme {
                base: enum_value::<ThemeBase>(THEMES, &t.base)?,
                name: t.name,
                tokens_json: json(THEMES, &tokens)?,
                is_builtin: true,
            })
        })
        .collect()
}

// ---------- keybindings ----------

#[derive(Deserialize)]
struct KeyFile {
    common: Vec<KeySeed>,
    preset: BTreeMap<String, Vec<KeySeed>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeySeed {
    context: String,
    keys: String,
    command: String,
    args: Option<toml::Table>,
}

/// The names of the keybinding presets, e.g. `mac` and `vim`.
pub(super) fn keybinding_presets() -> Result<Vec<String>, DbError> {
    let file: KeyFile = parse(KEYBINDINGS)?;
    Ok(file.preset.into_keys().collect())
}

/// The rows of one preset: the shared bindings plus its own, or `None` for an unknown preset.
pub(super) fn keybindings(preset: &str) -> Result<Option<Vec<Keybinding>>, DbError> {
    let mut file: KeyFile = parse(KEYBINDINGS)?;
    let Some(own) = file.preset.remove(preset) else {
        return Ok(None);
    };
    file.common
        .into_iter()
        .chain(own)
        .map(|k| {
            Ok(Keybinding {
                context: enum_value::<KeyContext>(KEYBINDINGS, &k.context)?,
                keys: k.keys,
                command: k.command,
                args_json: k.args.map(|a| json(KEYBINDINGS, &a)).transpose()?,
                is_builtin: true,
                disabled: false,
            })
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

// ---------- settings ----------

#[derive(Deserialize)]
struct SettingFile {
    settings: BTreeMap<String, toml::Value>,
}

/// The global defaults as (key, JSON value) pairs, sorted by key.
pub(super) fn settings() -> Result<Vec<(String, String)>, DbError> {
    let file: SettingFile = parse(SETTINGS)?;
    file.settings
        .into_iter()
        .map(|(key, value)| Ok((key, json(SETTINGS, &value)?)))
        .collect()
}
