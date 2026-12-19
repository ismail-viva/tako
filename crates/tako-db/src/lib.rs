//! Tako storage: SQLite schema, migrations, repositories and seeds.
//!
//! Only the daemon opens the database ([`conn::open`]), through one writer. The schema is a list
//! of forward-only numbered migrations ([`migrate`]); `CHECK` lists for status and kind columns
//! are generated from tako-core's `status::ENUMS`, so the values live in one place. [`repo`]
//! holds insert, get, list and update for each table, and [`seed`] fills a new database with
//! the built-in adapters, work modes, templates, themes, keybindings and settings. [`resolve`]
//! picks the workflow each task workspace runs.

pub mod blob;
pub mod conn;
mod error;
pub mod migrate;
pub mod repo;
pub mod resolve;
pub mod seed;

pub use conn::open;
pub use error::{Constraint, DbError};
pub use repo::Record;
