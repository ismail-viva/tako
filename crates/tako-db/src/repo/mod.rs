//! Insert, get, list and update for each table.
//!
//! Each table has a data struct with its own columns (no id or timestamps) that implements
//! [`Row`]; [`Record`] adds the id and the timestamps the database keeps. The functions here are
//! generic over [`Row`], so every table gets the same four operations:
//!
//! ```no_run
//! # fn demo(conn: &rusqlite::Connection, id: tako_core::ids::ThemeId) -> Result<(), tako_db::DbError> {
//! use tako_db::repo::{self, theme::Theme};
//! let theme: Option<tako_db::Record<Theme>> = repo::get(conn, id)?;
//! # Ok(()) }
//! ```

use std::error::Error as StdError;
use std::fmt::Display;
use std::str::FromStr;

use rusqlite::types::{Type, Value};
use rusqlite::{Connection, OptionalExtension, Row as SqlRow, params_from_iter};
use tako_core::{CodeName, KeyPrefix, RoleCode, ShortCode, TaskKey, UnixMs, ids, status};

use crate::DbError;

pub mod activity;
pub mod agent;
pub mod approval;
pub mod check_run;
pub mod cli_adapter;
pub mod execution;
pub mod keybinding;
pub mod message;
pub mod project;
pub mod project_role_default;
pub mod prompt_template;
pub mod role;
pub mod session;
pub mod setting;
pub mod task;
pub mod task_flow;
pub mod task_source;
pub mod task_type;
pub mod theme;
pub mod transcript;
pub mod usage;
pub mod work_item;
pub mod workflow;
pub mod workspace;

/// A table's own columns, read and written as one struct.
pub trait Row: Sized {
    /// The table name.
    const TABLE: &'static str;
    /// The columns this struct holds, in the order of [`Row::values`] and [`Row::read`].
    const COLUMNS: &'static [&'static str];
    /// The table's id type.
    type Id: Copy
        + std::fmt::Debug
        + Eq
        + Display
        + FromStr<Err: StdError + Send + Sync + 'static>
        + 'static;

    /// The column values, in [`Row::COLUMNS`] order.
    fn values(&self) -> Vec<Value>;

    /// Reads the columns, in [`Row::COLUMNS`] order, starting at index `at`.
    ///
    /// # Errors
    ///
    /// A conversion error when a stored value doesn't parse.
    fn read(row: &SqlRow<'_>, at: usize) -> rusqlite::Result<Self>;
}

/// One stored row: its id, its columns and the timestamps the database keeps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record<T: Row> {
    /// The primary key.
    pub id: T::Id,
    /// The table's own columns.
    pub data: T,
    /// When the row was inserted.
    pub created_at: UnixMs,
    /// When the row last changed (kept by a trigger).
    pub updated_at: UnixMs,
}

fn select_list<T: Row>() -> String {
    format!("id, {}, created_at, updated_at", T::COLUMNS.join(", "))
}

fn read_record<T: Row>(row: &SqlRow<'_>) -> rusqlite::Result<Record<T>> {
    let n = T::COLUMNS.len();
    Ok(Record {
        id: parsed(row, 0)?,
        data: T::read(row, 1)?,
        created_at: UnixMs::from_millis(row.get(n + 1)?),
        updated_at: UnixMs::from_millis(row.get(n + 2)?),
    })
}

/// Inserts a row with `id` and returns it as stored.
///
/// # Errors
///
/// [`DbError`] when a constraint rejects the row ([`DbError::constraint`] says which).
pub fn insert<T: Row>(conn: &Connection, id: T::Id, data: &T) -> Result<Record<T>, DbError> {
    let columns = T::COLUMNS.join(", ");
    let marks = vec!["?"; T::COLUMNS.len() + 1].join(", ");
    let sql = format!(
        "INSERT INTO {} (id, {columns}) VALUES ({marks}) RETURNING {}",
        T::TABLE,
        select_list::<T>()
    );
    let mut values = vec![Value::Text(id.to_string())];
    values.extend(data.values());
    Ok(conn.query_row(&sql, params_from_iter(values), read_record)?)
}

/// The row with `id`, if there is one.
///
/// # Errors
///
/// [`DbError`] when the query fails or a stored value doesn't parse.
pub fn get<T: Row>(conn: &Connection, id: T::Id) -> Result<Option<Record<T>>, DbError> {
    let sql = format!(
        "SELECT {} FROM {} WHERE id = ?1",
        select_list::<T>(),
        T::TABLE
    );
    Ok(conn
        .prepare_cached(&sql)?
        .query_row([id.to_string()], read_record)
        .optional()?)
}

/// Every row, in insert order.
///
/// # Errors
///
/// [`DbError`] when the query fails or a stored value doesn't parse.
pub fn list<T: Row>(conn: &Connection) -> Result<Vec<Record<T>>, DbError> {
    list_where(conn, "1 = 1", &[])
}

/// The rows where `column` equals `value`, in insert order.
///
/// # Errors
///
/// [`DbError::UnknownColumn`] when `column` is not one of the table's columns (it is put into the
/// SQL, so only known names are allowed); otherwise as [`list`].
pub fn list_by<T: Row>(
    conn: &Connection,
    column: &str,
    value: &impl Column,
) -> Result<Vec<Record<T>>, DbError> {
    if !T::COLUMNS.contains(&column) {
        return Err(DbError::UnknownColumn {
            table: T::TABLE,
            column: column.to_owned(),
        });
    }
    list_where(conn, &format!("{column} = ?1"), &[value.to_value()])
}

fn list_where<T: Row>(
    conn: &Connection,
    condition: &str,
    values: &[Value],
) -> Result<Vec<Record<T>>, DbError> {
    let sql = format!(
        "SELECT {} FROM {} WHERE {condition} ORDER BY rowid",
        select_list::<T>(),
        T::TABLE
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(values), read_record)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Replaces every column of the row with `id` and returns it as stored, or `None` when there is
/// no such row. `updated_at` moves forward.
///
/// # Errors
///
/// [`DbError`] when a constraint rejects the change.
pub fn update<T: Row>(
    conn: &Connection,
    id: T::Id,
    data: &T,
) -> Result<Option<Record<T>>, DbError> {
    let assignments: Vec<String> = T::COLUMNS
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c} = ?{}", i + 2))
        .collect();
    let sql = format!(
        "UPDATE {} SET {} WHERE id = ?1",
        T::TABLE,
        assignments.join(", ")
    );
    let mut values = vec![Value::Text(id.to_string())];
    values.extend(data.values());
    if conn.execute(&sql, params_from_iter(values))? == 0 {
        return Ok(None);
    }
    get(conn, id)
}

/// A Rust value stored in one column.
pub trait Column: Sized {
    /// The stored value.
    fn to_value(&self) -> Value;

    /// Reads the value at `idx`.
    ///
    /// # Errors
    ///
    /// A conversion error when the stored value doesn't fit.
    fn read_at(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<Self>;
}

/// Plain SQLite values.
macro_rules! sql_columns {
    ($($ty:ty),* $(,)?) => {$(
        impl Column for $ty {
            fn to_value(&self) -> Value {
                Value::from(self.clone())
            }

            fn read_at(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<Self> {
                row.get(idx)
            }
        }
    )*};
}

sql_columns!(
    String,
    Option<String>,
    i64,
    Option<i64>,
    u32,
    Option<u32>,
    bool,
    Option<bool>,
    Vec<u8>,
    Option<Vec<u8>>,
);

impl Column for UnixMs {
    fn to_value(&self) -> Value {
        Value::Integer(self.as_millis())
    }

    fn read_at(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<Self> {
        Ok(Self::from_millis(row.get(idx)?))
    }
}

impl Column for Option<UnixMs> {
    fn to_value(&self) -> Value {
        self.map_or(Value::Null, |t| Value::Integer(t.as_millis()))
    }

    fn read_at(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<Self> {
        Ok(row.get::<_, Option<i64>>(idx)?.map(UnixMs::from_millis))
    }
}

/// Types stored as their text form: ids, enums and handles.
macro_rules! text_columns {
    ($($ty:ty),* $(,)?) => {$(
        impl Column for $ty {
            fn to_value(&self) -> Value {
                Value::Text(self.to_string())
            }

            fn read_at(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<Self> {
                parsed(row, idx)
            }
        }

        impl Column for Option<$ty> {
            fn to_value(&self) -> Value {
                self.as_ref().map_or(Value::Null, |v| Value::Text(v.to_string()))
            }

            fn read_at(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<Self> {
                row.get::<_, Option<String>>(idx)?
                    .map(|s| s.parse().map_err(|e| conversion(idx, e)))
                    .transpose()
            }
        }
    )*};
}

text_columns!(
    ids::ProjectId,
    ids::WorkspaceId,
    ids::AgentId,
    ids::CliAdapterId,
    ids::ProjectRoleDefaultId,
    ids::RoleId,
    ids::StageTypeId,
    ids::PromptTemplateId,
    ids::SettingId,
    ids::KeybindingId,
    ids::ThemeId,
    ids::TaskId,
    ids::TaskDependencyId,
    ids::TaskNoteId,
    ids::TaskWorkspaceId,
    ids::AssignmentId,
    ids::WorkItemId,
    ids::WorkItemDependencyId,
    ids::CheckRunId,
    ids::ApprovalId,
    ids::SessionId,
    ids::SessionStatusChangeId,
    ids::TranscriptEntryId,
    ids::TerminalSnapshotId,
    ids::MessageId,
    ids::DeliveryId,
    ids::ActivityLogId,
    ids::DaemonInstanceId,
    ids::EventConsumerId,
    ids::TaskTypeId,
    ids::WorkflowDefinitionId,
    ids::WorkflowVersionId,
    ids::WorkflowMappingId,
    ids::TaskSourceId,
    ids::TaskExternalRefId,
    ids::TaskTransitionId,
    ids::IntakeDecisionId,
    ids::ExecutionRunId,
    ids::WorkspaceExecutionId,
    ids::StageExecutionId,
    ids::StageFileId,
    ids::TaskCommitId,
    ids::CommitFileId,
    ids::UncommittedFileId,
    ids::AgentHandoffId,
    ids::DeliveryRunId,
    ids::DeliveryStepId,
    status::RunStatus,
    status::TrackStatus,
    status::ResolutionLevel,
    status::StageStatus,
    status::FileChangeKind,
    status::DeliveryRunStatus,
    status::DeliveryStepKind,
    status::DeliveryStepStatus,
    status::LifecycleState,
    status::TransitionActor,
    status::DecisionMaker,
    status::Recommender,
    status::TaskSourceKind,
    status::WorkflowScope,
    status::WorkflowVersionStatus,
    status::WorkflowMappingLevel,
    status::WorkspaceStatus,
    status::AgentStatus,
    status::WorktreeMode,
    status::ResumeStrategy,
    status::TranscriptFormat,
    status::PromptTemplateKind,
    status::SettingScope,
    status::KeyContext,
    status::ThemeBase,
    status::TaskNoteKind,
    status::TaskWorkspaceStatus,
    status::UnassignedReason,
    status::WorkItemKind,
    status::WorkItemStatus,
    status::CheckKind,
    status::CheckStatus,
    status::ApprovalType,
    status::ApprovalStatus,
    status::SessionStatus,
    status::StopReason,
    status::CloseReason,
    status::StatusChangeActor,
    status::TranscriptKind,
    status::MessageTarget,
    status::MessagePriority,
    status::MessageKind,
    status::TaskCreateMode,
    status::DeliveryState,
    status::EntityType,
    status::ActivityActor,
    CodeName,
    RoleCode,
    ShortCode,
    KeyPrefix,
    TaskKey,
);

/// Runs `f` as one write: in a new `BEGIN IMMEDIATE` transaction when `conn` has none open (so
/// it holds the write lock from its first read, and concurrent writers wait on the busy timeout
/// instead of failing), or in a savepoint inside the caller's transaction. Everything `f` did is
/// rolled back when it fails.
///
/// # Errors
///
/// What `f` returned, or [`DbError::Sqlite`] when the transaction can't start or commit.
pub fn write<T>(
    conn: &Connection,
    f: impl FnOnce(&Connection) -> Result<T, DbError>,
) -> Result<T, DbError> {
    let (begin, commit, rollback) = if conn.is_autocommit() {
        ("BEGIN IMMEDIATE", "COMMIT", "ROLLBACK")
    } else {
        (
            "SAVEPOINT tako_write",
            "RELEASE tako_write",
            "ROLLBACK TO tako_write; RELEASE tako_write",
        )
    };
    conn.execute_batch(begin)?;
    let done = f(conn).and_then(|value| {
        conn.execute_batch(commit)?;
        Ok(value)
    });
    if done.is_err() {
        // The first error is the one worth reporting; a failed rollback leaves the connection
        // as SQLite left it.
        let _rolled_back = conn.execute_batch(rollback);
    }
    done
}

/// Whether a dependency edge `from -> to` in `table` (rows of `from_column` depending on
/// `to_column`) would close a cycle: true when `from == to` or `to` already depends, directly or
/// through other rows, on `from`.
pub(crate) fn closes_cycle(
    conn: &Connection,
    table: &str,
    from_column: &str,
    to_column: &str,
    from: &str,
    to: &str,
) -> Result<bool, DbError> {
    if from == to {
        return Ok(true);
    }
    let sql = format!(
        "WITH RECURSIVE reach(id) AS ( \
             SELECT ?1 \
             UNION SELECT d.{to_column} FROM {table} d JOIN reach r ON d.{from_column} = r.id \
         ) SELECT EXISTS (SELECT 1 FROM reach WHERE id = ?2)"
    );
    Ok(conn.query_row(&sql, [to, from], |row| row.get(0))?)
}

fn conversion<E: StdError + Send + Sync + 'static>(idx: usize, e: E) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(idx, Type::Text, Box::new(e))
}

/// Reads text and parses it.
fn parsed<V>(row: &SqlRow<'_>, idx: usize) -> rusqlite::Result<V>
where
    V: FromStr<Err: StdError + Send + Sync + 'static>,
{
    let raw: String = row.get(idx)?;
    raw.parse().map_err(|e| conversion(idx, e))
}

/// Declares a table's data struct and its [`Row`] impl. Field names are column names, except
/// where a field gives its column as `field ("column"): Type` (for columns named like Rust
/// keywords, such as `type`).
macro_rules! table_row {
    (@column $field:ident $column:literal) => { $column };
    (@column $field:ident) => { stringify!($field) };
    (
        $(#[$meta:meta])*
        $name:ident = $table:literal, id $id:ty {
            $( $(#[$fmeta:meta])* $field:ident $(($column:literal))?: $ty:ty, )*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $name {
            $( $(#[$fmeta])* pub $field: $ty, )*
        }

        impl $crate::repo::Row for $name {
            const TABLE: &'static str = $table;
            const COLUMNS: &'static [&'static str] =
                &[$( $crate::repo::table_row!(@column $field $($column)?) ),*];
            type Id = $id;

            fn values(&self) -> Vec<rusqlite::types::Value> {
                vec![$( $crate::repo::Column::to_value(&self.$field) ),*]
            }

            #[allow(unused_assignments, reason = "the last column bumps the index")]
            fn read(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Self> {
                let mut idx = at;
                Ok(Self {
                    $( $field: {
                        let value = $crate::repo::Column::read_at(row, idx)?;
                        idx += 1;
                        value
                    }, )*
                })
            }
        }
    };
}

pub(crate) use table_row;
