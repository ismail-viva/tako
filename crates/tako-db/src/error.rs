//! Errors from opening, migrating and querying the database.

use rusqlite::ErrorCode;

/// Something went wrong in the database layer.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    /// SQLite refused or failed a statement.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A migration failed; nothing from it was applied.
    #[error("migration {version} ({name}) failed: {source}")]
    Migration {
        /// The migration's number.
        version: u32,
        /// The migration's name.
        name: &'static str,
        /// What SQLite said.
        source: rusqlite::Error,
    },
    /// A build from before the current schema's first version (0.1.0-rc.1 and earlier) made the
    /// database. Tako never changes or deletes it: that is the user's to do.
    #[error("{path} was made by an earlier build of Tako, which this one can't open")]
    EarlierBuild {
        /// The database file.
        path: String,
    },
    /// The database was written by a newer Tako than this one.
    #[error("database schema version {found} is newer than this Tako knows ({known})")]
    NewerSchema {
        /// The version stored in the file.
        found: u32,
        /// The newest version this build has.
        known: u32,
    },
    /// A migration names a column that has no enum in tako-core.
    #[error("migration {version} has no enum for {column}")]
    UnknownEnumColumn {
        /// The migration's number.
        version: u32,
        /// The `table.column` named in the migration.
        column: String,
    },
    /// SQLite kept another journal mode instead of WAL.
    #[error("the database can't use WAL here (journal mode is {mode})")]
    NotWal {
        /// The mode SQLite kept.
        mode: String,
    },
    /// A migration has a placeholder that isn't closed with `}}`.
    #[error("migration {version} has an unclosed placeholder")]
    UnclosedPlaceholder {
        /// The migration's number.
        version: u32,
    },
    /// A dependency that would make a task wait on itself, directly or through
    /// other dependencies.
    #[error("{table}: {from} depending on {to} would close a cycle")]
    DependencyCycle {
        /// The dependency table.
        table: &'static str,
        /// The row that would wait.
        from: String,
        /// The row it would wait on.
        to: String,
    },
    /// A blob column couldn't be compressed or decompressed.
    #[error("blob {action} failed: {source}")]
    Blob {
        /// `compress` or `decompress`.
        action: &'static str,
        /// What zstd said.
        source: std::io::Error,
    },
    /// Stored text that should be UTF-8 isn't.
    #[error("blob holds text that isn't UTF-8")]
    NotUtf8,
    /// A row the operation needs doesn't exist.
    #[error("{table} {id} doesn't exist")]
    NotFound {
        /// The table.
        table: &'static str,
        /// The id looked for.
        id: String,
    },
    /// A bundled seed file doesn't parse or holds a value the schema rejects.
    #[error("seed file {file}: {message}")]
    Seed {
        /// The file under `crates/tako-db/seed`.
        file: &'static str,
        /// What is wrong.
        message: String,
    },
    /// A reset named something that isn't a built-in.
    #[error("{what} is not a built-in")]
    NotBuiltin {
        /// What was named, e.g. `theme midnight`.
        what: String,
    },
    /// A column name that the table doesn't have.
    #[error("{table} has no column {column}")]
    UnknownColumn {
        /// The table.
        table: &'static str,
        /// The column asked for.
        column: String,
    },
}

/// Which kind of constraint a write broke.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Constraint {
    /// A `UNIQUE` key or unique index.
    Unique,
    /// A `CHECK`, including status and kind value lists.
    Check,
    /// A foreign key (missing parent, or a restricted delete).
    ForeignKey,
    /// A `NOT NULL` column.
    NotNull,
    /// The primary key.
    PrimaryKey,
    /// A value of the wrong type for a STRICT table's column.
    Datatype,
    /// A rule a schema trigger enforces, such as a task key that isn't its project's next key.
    Rule,
}

impl DbError {
    /// The constraint this error broke, if it is a constraint violation.
    #[must_use]
    pub fn constraint(&self) -> Option<Constraint> {
        let Self::Sqlite(rusqlite::Error::SqliteFailure(failure, message)) = self else {
            return None;
        };
        if failure.code != ErrorCode::ConstraintViolation {
            return None;
        }
        match failure.extended_code.get() {
            rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => Some(Constraint::Unique),
            rusqlite::ffi::SQLITE_CONSTRAINT_CHECK => Some(Constraint::Check),
            rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY => Some(Constraint::ForeignKey),
            rusqlite::ffi::SQLITE_CONSTRAINT_NOTNULL => Some(Constraint::NotNull),
            rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY => Some(Constraint::PrimaryKey),
            rusqlite::ffi::SQLITE_CONSTRAINT_DATATYPE => Some(Constraint::Datatype),
            // ON DELETE RESTRICT fails as a trigger, with SQLite's foreign key message.
            rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER
                if message.as_deref() == Some("FOREIGN KEY constraint failed") =>
            {
                Some(Constraint::ForeignKey)
            }
            rusqlite::ffi::SQLITE_CONSTRAINT_TRIGGER => Some(Constraint::Rule),
            _ => None,
        }
    }
}
