//! `transcript_entry`, with a full-text index over summary and body.
//!
//! Bodies are stored zstd-compressed, so the FTS5 index (`transcript_fts`, contentless, keyed by
//! the entry's rowid) can't read them from the table: [`insert`] writes the entry and its index
//! row together. Entries are append-only; deleting one (also by cascade) removes its index row.

use rusqlite::{Connection, params};
use tako_core::UnixMs;
use tako_core::ids::{SessionId, TranscriptEntryId};
use tako_core::status::TranscriptKind;

use super::{Record, Row, read_record, select_list, table_row, write};
use crate::{DbError, blob};

/// Maximum number of entries returned by a full-text search.
pub const SEARCH_LIMIT: i64 = 1000;

table_row! {
    /// One line of a session's conversation, as Watch mode shows it.
    TranscriptEntry = "transcript_entry", id TranscriptEntryId {
        /// The session.
        session_id: SessionId,
        /// Order within the session.
        seq: u32,
        /// Time in the CLI.
        ts: UnixMs,
        /// What kind of entry.
        kind: TranscriptKind,
        /// One line, shown when folded.
        summary: String,
        /// Full content, zstd ([`crate::blob`]).
        body_zstd: Option<Vec<u8>>,
        /// The tool, for tool calls and results.
        tool_name: Option<String>,
        /// The file a tool touched.
        file_path: Option<String>,
        /// Tokens used, when the CLI reports them.
        tokens: Option<i64>,
    }
}

/// A new entry with its body as plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEntry<'a> {
    /// The session.
    pub session_id: SessionId,
    /// Order within the session.
    pub seq: u32,
    /// Time in the CLI.
    pub ts: UnixMs,
    /// What kind of entry.
    pub kind: TranscriptKind,
    /// One line, shown when folded.
    pub summary: &'a str,
    /// Full content.
    pub body: Option<&'a str>,
    /// The tool.
    pub tool_name: Option<&'a str>,
    /// The file.
    pub file_path: Option<&'a str>,
    /// Tokens used.
    pub tokens: Option<i64>,
}

/// Stores an entry (body compressed) and indexes its summary and body, in one write.
///
/// # Errors
///
/// [`DbError`] when a constraint rejects the entry or compression fails.
pub fn insert(
    conn: &Connection,
    id: TranscriptEntryId,
    entry: &NewEntry<'_>,
) -> Result<Record<TranscriptEntry>, DbError> {
    let data = TranscriptEntry {
        session_id: entry.session_id,
        seq: entry.seq,
        ts: entry.ts,
        kind: entry.kind,
        summary: entry.summary.to_owned(),
        body_zstd: entry.body.map(blob::compress_str).transpose()?,
        tool_name: entry.tool_name.map(str::to_owned),
        file_path: entry.file_path.map(str::to_owned),
        tokens: entry.tokens,
    };
    write(conn, |conn| {
        let record = super::insert(conn, id, &data)?;
        conn.execute(
            "INSERT INTO transcript_fts (rowid, summary, body) \
             SELECT rowid, ?2, ?3 FROM transcript_entry WHERE id = ?1",
            params![id.to_string(), entry.summary, entry.body.unwrap_or("")],
        )?;
        Ok(record)
    })
}

/// The entry's body as text, if it has one.
///
/// # Errors
///
/// [`DbError::Blob`] or [`DbError::NotUtf8`] when the stored body is damaged.
pub fn body(entry: &TranscriptEntry) -> Result<Option<String>, DbError> {
    entry
        .body_zstd
        .as_deref()
        .map(blob::decompress_str)
        .transpose()
}

/// Up to [`SEARCH_LIMIT`] entries whose summary or body match the FTS5 `query`, oldest first,
/// optionally in one session only.
///
/// # Errors
///
/// [`DbError::Sqlite`] when `query` isn't valid FTS5 syntax or the query fails.
pub fn search(
    conn: &Connection,
    session_id: Option<SessionId>,
    query: &str,
) -> Result<Vec<Record<TranscriptEntry>>, DbError> {
    let columns: Vec<String> = select_list::<TranscriptEntry>()
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect();
    let sql = format!(
        "SELECT {} FROM transcript_fts f JOIN {} e ON e.rowid = f.rowid \
         WHERE transcript_fts MATCH ?1 AND (?2 IS NULL OR e.session_id = ?2) \
         ORDER BY e.rowid LIMIT ?3",
        columns.join(", "),
        TranscriptEntry::TABLE
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        params![query, session_id.map(|s| s.to_string()), SEARCH_LIMIT],
        read_record,
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
