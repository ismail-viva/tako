//! Forward-only numbered migrations, tracked in SQLite's `user_version`.
//!
//! Migration SQL may use three placeholders, filled in before it runs:
//! - `{{enum table.column}}`: the `CHECK` body for that column from tako-core's `status::ENUMS`
//! - `{{now}}`: the current time in unix ms
//! - `{{updated_at_triggers}}`: one trigger per table the migration creates, keeping
//!   `updated_at` current on every update that doesn't set it

use rusqlite::{Connection, OptionalExtension as _};
use tako_core::status::ENUMS;

use crate::DbError;

/// One schema change. Versions start at 1 and never skip or repeat.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    /// The number stored in `user_version` once applied.
    pub version: u32,
    /// A short name, from the file name.
    pub name: &'static str,
    /// The SQL, with placeholders.
    pub sql: &'static str,
}

/// Every migration, oldest first.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "config",
        sql: include_str!("../migrations/0001_config.sql"),
    },
    Migration {
        version: 2,
        name: "work",
        sql: include_str!("../migrations/0002_work.sql"),
    },
    Migration {
        version: 3,
        name: "sessions",
        sql: include_str!("../migrations/0003_sessions.sql"),
    },
    Migration {
        version: 4,
        name: "task_plan_approval",
        sql: include_str!("../migrations/0004_task_plan_approval.sql"),
    },
    Migration {
        version: 5,
        name: "workspace_path_per_project",
        sql: include_str!("../migrations/0005_workspace_path_per_project.sql"),
    },
    Migration {
        version: 6,
        name: "workflow_config",
        sql: include_str!("../migrations/0006_workflow_config.sql"),
    },
    Migration {
        version: 7,
        name: "task_flow",
        sql: include_str!("../migrations/0007_task_flow.sql"),
    },
    Migration {
        version: 8,
        name: "execution",
        sql: include_str!("../migrations/0008_execution.sql"),
    },
    Migration {
        version: 9,
        name: "task_engine",
        sql: include_str!("../migrations/0009_task_engine.sql"),
    },
    Migration {
        version: 10,
        name: "drop_default_work_mode",
        sql: include_str!("../migrations/0010_drop_default_work_mode.sql"),
    },
    Migration {
        version: 11,
        name: "drop_unused_settings",
        sql: include_str!("../migrations/0011_drop_unused_settings.sql"),
    },
    Migration {
        version: 12,
        name: "retire_legacy_engine",
        sql: include_str!("../migrations/0012_retire_legacy_engine.sql"),
    },
    Migration {
        version: 13,
        name: "stage_approvals",
        sql: include_str!("../migrations/0013_stage_approvals.sql"),
    },
    Migration {
        version: 14,
        name: "drop_own_worktrees",
        sql: include_str!("../migrations/0014_drop_own_worktrees.sql"),
    },
    Migration {
        version: 15,
        name: "drop_status_and_work_modes",
        sql: include_str!("../migrations/0015_drop_status_and_work_modes.sql"),
    },
    Migration {
        version: 16,
        name: "message_kind",
        sql: include_str!("../migrations/0016_message_kind.sql"),
    },
    Migration {
        version: 17,
        name: "builtin_agents_and_project_delivery",
        sql: include_str!("../migrations/0017_builtin_agents_and_project_delivery.sql"),
    },
    Migration {
        version: 18,
        name: "drop_unused_fields",
        sql: include_str!("../migrations/0018_drop_unused_fields.sql"),
    },
    Migration {
        version: 19,
        name: "drop_what_nothing_read",
        sql: include_str!("../migrations/0019_drop_what_nothing_read.sql"),
    },
    Migration {
        version: 20,
        name: "archive_clis_and_templates",
        sql: include_str!("../migrations/0020_archive_clis_and_templates.sql"),
    },
    Migration {
        version: 21,
        name: "move_archive_leader_key",
        sql: include_str!("../migrations/0021_move_archive_leader_key.sql"),
    },
    Migration {
        version: 22,
        name: "builtin_agent_colors",
        sql: include_str!("../migrations/0022_builtin_agent_colors.sql"),
    },
    Migration {
        version: 23,
        name: "stage_received",
        sql: include_str!("../migrations/0023_stage_received.sql"),
    },
    Migration {
        version: 24,
        name: "cli_logo",
        sql: include_str!("../migrations/0024_cli_logo.sql"),
    },
    Migration {
        version: 25,
        name: "collaboration_template",
        sql: include_str!("../migrations/0025_collaboration_template.sql"),
    },
    Migration {
        version: 26,
        name: "stage_files",
        sql: include_str!("../migrations/0026_stage_files.sql"),
    },
    Migration {
        version: 27,
        name: "commits",
        sql: include_str!("../migrations/0027_commits.sql"),
    },
    Migration {
        version: 28,
        name: "keybinding_keys_per_owner",
        sql: include_str!("../migrations/0028_keybinding_keys_per_owner.sql"),
    },
    Migration {
        version: 29,
        name: "token_split",
        sql: include_str!("../migrations/0029_token_split.sql"),
    },
    Migration {
        version: 30,
        name: "watch_keys",
        sql: include_str!("../migrations/0030_watch_keys.sql"),
    },
    Migration {
        version: 31,
        name: "roles_profiles_stage_types",
        sql: include_str!("../migrations/0031_roles_profiles_stage_types.sql"),
    },
    Migration {
        version: 32,
        name: "session_model",
        sql: include_str!("../migrations/0032_session_model.sql"),
    },
    Migration {
        version: 33,
        name: "workflow_key_context",
        sql: include_str!("../migrations/0033_workflow_key_context.sql"),
    },
];

/// The current time in unix ms, as SQL.
const NOW_SQL: &str = "CAST(unixepoch('subsec') * 1000 AS INTEGER)";

/// The schema version this build brings a database to.
#[must_use]
pub fn latest_version() -> u32 {
    MIGRATIONS.last().map_or(0, |m| m.version)
}

/// The schema version stored in the database.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the pragma can't be read.
pub fn current_version(conn: &Connection) -> Result<u32, DbError> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Applies every migration newer than the database's version, each in its own transaction.
///
/// # Errors
///
/// [`DbError::NewerSchema`] when the file is newer than this build; [`DbError::Migration`] or
/// [`DbError::UnknownEnumColumn`] when a migration fails (its changes are rolled back).
pub fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    let found = current_version(conn)?;
    let known = latest_version();
    if found > known {
        return Err(DbError::NewerSchema { found, known });
    }
    // Foreign keys go off while migrating, as SQLite's table rebuild needs (a dropped table
    // would otherwise cascade its deletes); each migration checks them before it commits.
    let keys: bool = conn.pragma_query_value(None, "foreign_keys", |row| row.get(0))?;
    conn.pragma_update(None, "foreign_keys", false)?;
    let done = apply(conn, found);
    conn.pragma_update(None, "foreign_keys", keys)?;
    done
}

fn apply(conn: &mut Connection, found: u32) -> Result<(), DbError> {
    for migration in MIGRATIONS.iter().filter(|m| m.version > found) {
        let sql = expand(migration)?;
        let fail = |source| DbError::Migration {
            version: migration.version,
            name: migration.name,
            source,
        };
        let tx = conn.transaction().map_err(fail)?;
        tx.execute_batch(&sql).map_err(fail)?;
        let broken: Option<String> = tx
            .query_row("PRAGMA foreign_key_check", [], |r| r.get(0))
            .optional()
            .map_err(fail)?;
        if let Some(table) = broken {
            return Err(fail(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY),
                Some(format!("a foreign key in {table} breaks")),
            )));
        }
        tx.pragma_update(None, "user_version", migration.version)
            .map_err(fail)?;
        tx.commit().map_err(fail)?;
    }
    Ok(())
}

/// The migration's SQL with every placeholder filled in.
///
/// # Errors
///
/// [`DbError::UnknownEnumColumn`] when `{{enum t.c}}` names a column with no enum.
pub fn expand(migration: &Migration) -> Result<String, DbError> {
    let mut sql = String::with_capacity(migration.sql.len() * 2);
    let mut rest = migration.sql;
    while let Some(start) = rest.find("{{enum ") {
        sql.push_str(&rest[..start]);
        let after = &rest[start + "{{enum ".len()..];
        let end = after.find("}}").ok_or(DbError::UnclosedPlaceholder {
            version: migration.version,
        })?;
        let column = after[..end].trim();
        let info = ENUMS
            .iter()
            .find(|e| e.columns.contains(&column))
            .ok_or_else(|| DbError::UnknownEnumColumn {
                version: migration.version,
                column: column.to_owned(),
            })?;
        let name = column.rsplit('.').next().unwrap_or(column);
        sql.push_str(&info.sql_check(name));
        rest = &after[end + 2..];
    }
    sql.push_str(rest);
    let sql = sql.replace("{{now}}", NOW_SQL);
    let triggers: String = created_tables(&sql)
        .iter()
        .map(|table| updated_at_trigger(table))
        .collect();
    Ok(sql.replace("{{updated_at_triggers}}", &triggers))
}

/// The names of the tables a migration creates, in order. Reads `CREATE TABLE [IF NOT EXISTS]
/// name` at the start of a line, in any case, with the name bare or quoted.
fn created_tables(sql: &str) -> Vec<String> {
    sql.lines()
        .filter_map(|line| {
            let words: Vec<&str> = line.split_whitespace().take(6).collect();
            let upper: Vec<String> = words.iter().map(|w| w.to_ascii_uppercase()).collect();
            if upper.first().map(String::as_str) != Some("CREATE") {
                return None;
            }
            let at = match upper.get(1).map(String::as_str) {
                Some("TABLE") => 2,
                Some("TEMP" | "TEMPORARY") if upper.get(2).map(String::as_str) == Some("TABLE") => {
                    3
                }
                _ => return None,
            };
            let at = if upper.get(at..at + 3) == Some(&["IF".into(), "NOT".into(), "EXISTS".into()])
            {
                at + 3
            } else {
                at
            };
            let name = words.get(at)?.split('(').next()?;
            Some(
                name.trim_matches(|c| matches!(c, '"' | '`' | '[' | ']'))
                    .to_owned(),
            )
        })
        .collect()
}

/// Keeps `updated_at` current: an update that leaves it unchanged sets it to now, and never
/// earlier than one ms after its old value, so every update is visible even within one ms.
fn updated_at_trigger(table: &str) -> String {
    format!(
        "CREATE TRIGGER {table}_updated_at AFTER UPDATE ON {table} FOR EACH ROW \
         WHEN NEW.updated_at = OLD.updated_at BEGIN \
         UPDATE {table} SET updated_at = max({NOW_SQL}, OLD.updated_at + 1) WHERE id = NEW.id; \
         END;\n"
    )
}
