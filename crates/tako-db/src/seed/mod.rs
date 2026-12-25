//! Built-in rows: the CLI adapters, prompt templates, themes, keybindings, global settings, task
//! types and workflow templates a new database starts with.
//!
//! The data lives in `crates/tako-db/seed/*.toml` and is compiled in. [`seed_builtins`] adds
//! every built-in that is missing, and brings a built-in still exactly as an earlier release
//! shipped it up to date (see `SUPERSEDED`); edited rows are left alone. It runs on every start
//! and after every upgrade, and running it twice changes nothing. A row counts as present by its
//! natural key (an adapter's code, a template's kind and name, a theme's name, a
//! binding's context and keys, a setting's key), so a row the user made under the same key wins.
//! [`reset`] puts one built-in back to its shipped version.
//!
//! Built-ins get fixed ids derived from their natural key, so every install has the same ids.

pub mod agents;
mod data;
pub mod flow;

use rusqlite::{Connection, OptionalExtension, ToSql};
use tako_core::UnixMs;
use tako_core::ids::{
    CliAdapterId, KeybindingId, PromptTemplateId, SettingId, TaskTypeId, ThemeId,
    WorkflowDefinitionId,
};
use tako_core::status::{KeyContext, PromptTemplateKind, SettingScope};

use crate::DbError;
use crate::repo::cli_adapter::CliAdapter;
use crate::repo::keybinding::Keybinding;
use crate::repo::prompt_template::PromptTemplate;
use crate::repo::setting::Setting;
use crate::repo::task_type::TaskType;
use crate::repo::theme::Theme;
use crate::repo::workflow::WorkflowDefinition;
use crate::repo::{self, Column};

/// The setting that names the keybinding preset the keybinding rows hold.
pub const KEY_PRESET_SETTING: &str = "keys.preset";

/// Every template variable the built-in prompt templates use. Step 1.7's registry declares these
/// (and may add more); a test checks the templates use no others.
pub const TEMPLATE_VARIABLES: &[&str] = &[
    "agent.instructions",
    "agent.name",
    "agent.role",
    "approval.question",
    "message.from",
    "message.priority",
    "project.name",
    "project.workspaces",
    "session.handle",
    "session.unread_messages",
    "task.acceptance_criteria",
    "task.brief",
    "task.changes",
    "task.checks",
    "task.definition_of_done",
    "task.description",
    "task.goal",
    "task.key",
    "task.pinned_notes",
    "task.risks",
    "task.status",
    "task.title",
    "team.previous",
    "workspace.name",
    "workspace.path",
];

/// One built-in, named by its natural key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin<'a> {
    /// A CLI adapter by code.
    CliAdapter(&'a str),
    /// A global prompt template by kind and name.
    PromptTemplate(PromptTemplateKind, &'a str),
    /// A theme by name.
    Theme(&'a str),
    /// A keybinding of the active preset by context and keys.
    Keybinding(KeyContext, &'a str),
    /// A global setting by key.
    Setting(&'a str),
}

/// Adds every missing built-in, in one write, and returns how many rows it added. Existing rows,
/// edited or not, are left as they are. Keybindings come from the preset that
/// [`KEY_PRESET_SETTING`] names (`vim` when it is unset or unknown).
///
/// # Errors
///
/// [`DbError::Seed`] when a bundled file doesn't parse (a build bug the tests catch), or a
/// database error.
pub fn seed_builtins(conn: &Connection) -> Result<usize, DbError> {
    seed_with(conn, SUPERSEDED)
}

/// A built-in row as an earlier release shipped it: table, natural key ([`Seeded::key_text`])
/// and [`shipped_hash`].
type Shipped = (&'static str, &'static str, u64);

/// Every built-in row an earlier release shipped and a later seed file changed. When you change
/// a seeded row, add the old row's entry here, so installs that never edited it get the new
/// version at their next start; a row the user edited matches no shipped version and is kept.
const SUPERSEDED: &[Shipped] = &[
    // Step 6.2: text colours raised to WCAG AA contrast (the app's contrast check).
    ("theme", "tako-dark", 7300177041877345172),
    ("theme", "tako-light", 7543190704146637298),
    ("theme", "tokyo-night", 12689715809325023719),
    ("theme", "tokyo-storm", 15321848276021889861),
    ("theme", "tokyo-day", 11100829949489995900),
    ("theme", "catppuccin-mocha", 16172092203852233456),
    ("theme", "catppuccin-macchiato", 18202323532321339216),
    ("theme", "catppuccin-latte", 11964981685441450299),
    ("theme", "dracula", 4722020976025275930),
    ("theme", "nord", 2152014363773811609),
    ("theme", "gruvbox-dark", 10574252510819556224),
    ("theme", "gruvbox-light", 17593848005196715808),
    ("theme", "one-dark", 15226217722756443385),
    ("theme", "rose-pine", 3319085449012675118),
    ("theme", "kanagawa", 5716491981993267563),
    ("theme", "solarized-dark", 9900609946757859047),
    ("theme", "solarized-light", 5785452501287297470),
    ("theme", "github-dark", 16054277751769766427),
    ("theme", "github-light", 12939683336706996660),
    // Work modes left the launch prompt; task types and workflows cover them. This is the shipped
    // body after migration 0015 replaced its work mode lines.
    ("prompt_template", "launch/default", 6311682600730588242),
    // Agents get their whole job typed for them: the launch and recap prompts lost what the
    // stage part of the prompt now says, and the idle patterns match the CLIs' newer input boxes
    // and first-start questions.
    ("prompt_template", "launch/default", 7683351229730962470),
    ("prompt_template", "recap/default", 7495025469339881579),
    // The task left the launch prompt: each stage gets it through its workflow's handoff.
    ("prompt_template", "launch/default", 4084755645944264010),
    // Shorter prompts: every word of them is in every agent's context.
    ("prompt_template", "launch/default", 11949364899642465206),
    ("prompt_template", "recap/default", 16343843144871635064),
    // The workflow decides whom an agent may ask; it used to be anyone on the task.
    (
        "prompt_template",
        "collaboration/default",
        139153053184894646,
    ),
    ("cli_adapter", "claude", 9948504719771329083),
    ("cli_adapter", "codex", 5831082322099122304),
    ("cli_adapter", "gemini", 6638669106119831127),
];

/// A stable hash of a row's column values (FNV-1a over a tagged encoding).
fn shipped_hash<T: repo::Row>(row: &T) -> u64 {
    use rusqlite::types::Value;
    let mut text = String::new();
    for v in row.values() {
        match v {
            Value::Null => text.push('n'),
            Value::Integer(i) => text.push_str(&format!("i{i}")),
            Value::Real(f) => text.push_str(&format!("r{}", f.to_bits())),
            Value::Text(t) => text.push_str(&format!("t{}:{t}", t.len())),
            Value::Blob(b) => text.push_str(&format!("b{}:{b:?}", b.len())),
        }
        text.push(';');
    }
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn seed_with(conn: &Connection, superseded: &[Shipped]) -> Result<usize, DbError> {
    repo::write(conn, |conn| {
        let mut added = 0;
        for row in data::cli_adapters()? {
            added += usize::from(ensure(conn, &row, false, superseded)?);
        }
        for row in data::prompt_templates()? {
            added += usize::from(ensure(conn, &row, false, superseded)?);
        }
        for row in data::themes()? {
            added += usize::from(ensure(conn, &row, false, superseded)?);
        }
        for row in settings()? {
            added += usize::from(ensure(conn, &row, false, superseded)?);
        }
        for row in preset_rows(&active_preset(conn)?)? {
            added += usize::from(ensure(conn, &row, false, superseded)?);
        }
        added += flow::seed(conn, superseded)?;
        added += agents::seed(conn)?;
        Ok(added)
    })
}

/// Puts one built-in back to its shipped version, keeping its id (and adding it again if it was
/// deleted). A keybinding is also turned back on.
///
/// # Errors
///
/// [`DbError::NotBuiltin`] when Tako ships nothing under that key; otherwise as
/// [`seed_builtins`].
pub fn reset(conn: &Connection, builtin: Builtin<'_>) -> Result<(), DbError> {
    repo::write(conn, |conn| {
        let found = match builtin {
            Builtin::CliAdapter(code) => {
                reset_one(conn, data::cli_adapters()?, |r| r.code == code)?
            }
            Builtin::PromptTemplate(kind, name) => {
                reset_one(conn, data::prompt_templates()?, |r| {
                    r.kind == kind && r.name == name
                })?
            }
            Builtin::Theme(name) => reset_one(conn, data::themes()?, |r| r.name == name)?,
            Builtin::Keybinding(context, keys) => {
                let rows = preset_rows(&active_preset(conn)?)?;
                reset_one(conn, rows, |r| r.context == context && r.keys == keys)?
            }
            Builtin::Setting(key) => reset_one(conn, settings()?, |r| r.key == key)?,
        };
        if found {
            Ok(())
        } else {
            Err(DbError::NotBuiltin {
                what: format!("{builtin:?}"),
            })
        }
    })
}

/// The CLI adapters as Tako ships them, so a row can be compared with its built-in.
///
/// # Errors
///
/// As [`seed_builtins`].
pub fn shipped_cli_adapters() -> Result<Vec<CliAdapter>, DbError> {
    data::cli_adapters()
}

/// The prompt templates as Tako ships them, so a row can be compared with its built-in.
///
/// # Errors
///
/// As [`seed_builtins`].
pub fn shipped_prompt_templates() -> Result<Vec<PromptTemplate>, DbError> {
    data::prompt_templates()
}

/// The keybinding presets Tako ships, e.g. `mac` and `vim`.
///
/// # Errors
///
/// As [`seed_builtins`].
pub fn keybinding_presets() -> Result<Vec<String>, DbError> {
    data::keybinding_presets()
}

/// Switches the built-in keybinding rows to `preset`: built-in rows the preset doesn't have are
/// removed, its rows are added or reset, and [`KEY_PRESET_SETTING`] is set. Rows the user made
/// stay, and a user row on the same context and keys keeps its place.
///
/// # Errors
///
/// [`DbError::NotBuiltin`] for an unknown preset; otherwise as [`seed_builtins`].
pub fn apply_keybinding_preset(conn: &Connection, preset: &str) -> Result<(), DbError> {
    let Some(rows) = data::keybindings(preset)? else {
        return Err(DbError::NotBuiltin {
            what: format!("keybinding preset {preset}"),
        });
    };
    repo::write(conn, |conn| {
        let wanted: Vec<(String, String)> = rows
            .iter()
            .map(|r| (r.context.to_string(), r.keys.clone()))
            .collect();
        let mut stmt =
            conn.prepare("SELECT id, context, keys FROM keybinding WHERE is_builtin = 1")?;
        let stale: Vec<String> = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter(|(_, context, keys)| !wanted.iter().any(|(c, k)| c == context && k == keys))
            .map(|(id, _, _)| id)
            .collect();
        for id in stale {
            conn.execute("DELETE FROM keybinding WHERE id = ?1", [id])?;
        }
        for row in &rows {
            ensure(conn, row, true, &[])?;
        }
        let value = serde_json::Value::String(preset.to_owned()).to_string();
        let setting = setting_row(KEY_PRESET_SETTING, value);
        ensure(conn, &setting, true, &[])?;
        Ok(())
    })
}

// ---------- internals ----------

/// A table that has built-ins: how to find a row by its natural key, and its fixed id.
trait Seeded: repo::Row {
    /// `WHERE` clause and values that find this row's natural key.
    fn natural_key(&self) -> (&'static str, Vec<Box<dyn ToSql + '_>>);
    /// The natural key as text, for the fixed id.
    fn key_text(&self) -> String;
    /// The id type built from creation time and random bits.
    fn fixed_id(random: u128) -> Self::Id;
    /// Whether an existing row may be overwritten by a reset (a user row with the same key
    /// isn't, where the table marks built-ins).
    const BUILTIN_COLUMN: bool;
}

/// Adds `row` when nothing holds its natural key, or with `overwrite` replaces the built-in that
/// does. Without `overwrite`, a built-in still exactly as an earlier release shipped it (listed
/// in `superseded`) is brought up to date. Returns whether it wrote. A user row on the key, or
/// an edited built-in, stays as it is.
fn ensure<T: Seeded>(
    conn: &Connection,
    row: &T,
    overwrite: bool,
    superseded: &[Shipped],
) -> Result<bool, DbError>
where
    T::Id: Column,
{
    let (condition, values) = row.natural_key();
    let builtin = if T::BUILTIN_COLUMN {
        " AND is_builtin = 1"
    } else {
        ""
    };
    let sql = format!(
        // A built-in first: a keybinding of yours can hold the same key as one that is off.
        "SELECT id, ({condition}{builtin}) FROM {} WHERE {condition} ORDER BY 2 DESC LIMIT 1",
        T::TABLE
    );
    let params: Vec<&dyn ToSql> = values.iter().map(AsRef::as_ref).collect();
    let existing = conn
        .query_row(&sql, params.as_slice(), |r| {
            Ok((T::Id::read_at(r, 0)?, r.get::<_, bool>(1)?))
        })
        .optional()?;
    match existing {
        None => {
            let id = T::fixed_id(fixed_random(T::TABLE, &row.key_text()));
            repo::insert(conn, id, row)?;
            Ok(true)
        }
        Some((id, true)) if overwrite => Ok(repo::update(conn, id, row)?.is_some()),
        Some((id, true)) => {
            let Some(current) = repo::get::<T>(conn, id)? else {
                return Ok(false);
            };
            let (old, key) = (shipped_hash(&current.data), row.key_text());
            let stale = old != shipped_hash(row)
                && superseded
                    .iter()
                    .any(|&(t, k, h)| t == T::TABLE && k == key && h == old);
            Ok(stale && repo::update(conn, id, row)?.is_some())
        }
        Some(_) => Ok(false),
    }
}

/// Resets the first row matching `pick`; false when the seed has none.
fn reset_one<T: Seeded>(
    conn: &Connection,
    rows: Vec<T>,
    pick: impl Fn(&T) -> bool,
) -> Result<bool, DbError>
where
    T::Id: Column,
{
    let Some(row) = rows.into_iter().find(|r| pick(r)) else {
        return Ok(false);
    };
    ensure(conn, &row, true, &[])?;
    Ok(true)
}

fn settings() -> Result<Vec<Setting>, DbError> {
    Ok(data::settings()?
        .into_iter()
        .map(|(key, value)| setting_row(&key, value))
        .collect())
}

fn setting_row(key: &str, value_json: String) -> Setting {
    Setting {
        scope: SettingScope::Global,
        scope_id: String::new(),
        key: key.to_owned(),
        value_json,
    }
}

/// The preset [`KEY_PRESET_SETTING`] names, or `vim`.
fn active_preset(conn: &Connection) -> Result<String, DbError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT value_json ->> '$' FROM setting
             WHERE scope = 'global' AND scope_id = '' AND key = ?1",
            [KEY_PRESET_SETTING],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    Ok(stored.unwrap_or_else(|| "vim".to_owned()))
}

fn preset_rows(preset: &str) -> Result<Vec<Keybinding>, DbError> {
    match data::keybindings(preset)? {
        Some(rows) => Ok(rows),
        None => Ok(data::keybindings("vim")?.unwrap_or_default()),
    }
}

/// 80 random bits from FNV-1a over the table and natural key.
fn fixed_random(table: &str, key: &str) -> u128 {
    let hash = |seed: u64| {
        table
            .bytes()
            .chain([0])
            .chain(key.bytes())
            .fold(seed, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
    };
    (u128::from(hash(0xcbf2_9ce4_8422_2325)) << 64) | u128::from(hash(0x8422_2325_cbf2_9ce4))
}

/// 2026-12-13, when Tako's built-ins were first seeded: the time part of every fixed id.
const SEED_TIME: UnixMs = UnixMs::from_millis(1_797_120_000_000);

macro_rules! seeded {
    ($row:ty, $id:ty, $builtin:literal, |$r:ident| $where:literal, [$($v:expr),+], $text:expr) => {
        impl Seeded for $row {
            const BUILTIN_COLUMN: bool = $builtin;

            fn natural_key(&self) -> (&'static str, Vec<Box<dyn ToSql + '_>>) {
                let $r = self;
                ($where, vec![$(Box::new($v)),+])
            }

            fn key_text(&self) -> String {
                let $r = self;
                $text
            }

            fn fixed_id(random: u128) -> $id {
                <$id>::from_parts(SEED_TIME, random)
            }
        }
    };
}

seeded!(
    CliAdapter,
    CliAdapterId,
    false,
    |r| "code = ?1",
    [&r.code],
    r.code.clone()
);
seeded!(
    PromptTemplate,
    PromptTemplateId,
    true,
    |r| "project_id IS NULL AND kind = ?1 AND name = ?2",
    [r.kind.as_str(), &r.name],
    format!("{}/{}", r.kind, r.name)
);
seeded!(
    Theme,
    ThemeId,
    true,
    |r| "name = ?1",
    [&r.name],
    r.name.clone()
);
seeded!(
    Keybinding,
    KeybindingId,
    true,
    |r| "context = ?1 AND keys = ?2",
    [r.context.as_str(), &r.keys],
    format!("{}/{}", r.context, r.keys)
);
seeded!(
    WorkflowDefinition,
    WorkflowDefinitionId,
    true,
    |r| "is_builtin = 1 AND template_code = ?1",
    [r.template_code.as_deref().unwrap_or_default()],
    r.template_code.clone().unwrap_or_default()
);
seeded!(
    TaskType,
    TaskTypeId,
    true,
    |r| "project_id IS NULL AND code = ?1",
    [&r.code],
    r.code.clone()
);
seeded!(
    Setting,
    SettingId,
    false,
    |r| "scope = 'global' AND scope_id = '' AND key = ?1",
    [&r.key],
    r.key.clone()
);

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn unedited_old_builtins_get_the_new_version_and_edited_ones_stay() {
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::open(&dir.path().join("t.db")).unwrap();
        seed_builtins(&conn).unwrap();
        let get = |name: &str| {
            repo::list::<Theme>(&conn)
                .unwrap()
                .into_iter()
                .find(|t| t.data.name == name)
                .unwrap()
        };
        // Pretend an earlier release shipped `nord` and `dracula` with other tokens; the user
        // then edited `dracula`.
        conn.execute(
            "UPDATE theme SET tokens_json = '{\"old\":1}' WHERE name IN ('nord', 'dracula')",
            [],
        )
        .unwrap();
        let old_nord = shipped_hash(&get("nord").data);
        let old_dracula = shipped_hash(&get("dracula").data);
        conn.execute(
            "UPDATE theme SET tokens_json = '{\"mine\":1}' WHERE name = 'dracula'",
            [],
        )
        .unwrap();
        let shipped = [
            ("theme", "nord", old_nord),
            ("theme", "dracula", old_dracula),
        ];
        assert_eq!(seed_with(&conn, &shipped).unwrap(), 1);
        assert_ne!(get("nord").data.tokens_json, r#"{"old":1}"#);
        assert_eq!(get("dracula").data.tokens_json, r#"{"mine":1}"#);
        // And running again changes nothing.
        assert_eq!(seed_with(&conn, &shipped).unwrap(), 0);
    }

    /// An install that never edited the collaboration prompt gets the one that says the
    /// workflow decides whom an agent may ask.
    #[test]
    fn an_unedited_collaboration_prompt_is_brought_up_to_date() {
        let new = data::prompt_templates()
            .unwrap()
            .into_iter()
            .find(|t| t.kind == PromptTemplateKind::Collaboration)
            .unwrap();
        let old: String = new
            .body
            .replace(
                " and can always be asked.\n- The workflow decides who else you may ask: `tako who` lists everyone on the task and marks them `can ask` or `reply only`. A refused message names who you may ask instead.\n",
                "; `tako who` lists everyone.\n",
            )
            .replace(
                " A reply is always allowed, and whoever is asked must answer.",
                "",
            );
        let dir = tempfile::tempdir().unwrap();
        let conn = crate::open(&dir.path().join("t.db")).unwrap();
        seed_builtins(&conn).unwrap();
        let set = |body: &str| {
            conn.execute(
                "UPDATE prompt_template SET body = ?1 WHERE kind = 'collaboration'",
                [body],
            )
            .unwrap();
            seed_builtins(&conn).unwrap()
        };
        assert_eq!(set(&old), 1);
        assert_eq!(set("mine"), 0);
        assert_eq!(set(&new.body), 0);
    }
}
