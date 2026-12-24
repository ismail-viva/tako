//! `transcript_entry`, with a full-text index over summary and body.
//!
//! Bodies are stored zstd-compressed, so the FTS5 index (`transcript_fts`, contentless, keyed by
//! the entry's rowid) can't read them from the table: [`insert`] writes the entry and its index
//! row together. Entries are append-only; deleting one (also by cascade) removes its index row.

use rusqlite::{Connection, OptionalExtension as _, params};
use tako_core::UnixMs;
use tako_core::ids::{SessionId, TranscriptEntryId};
use tako_core::status::TranscriptKind;
use tako_core::tokens::Split;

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
        /// The model that used them, when the CLI says.
        model: Option<String>,
        /// Of `tokens`: input at the full price. The five kinds are set together or not at all.
        input_tokens: Option<i64>,
        /// Of `tokens`: written to the prompt cache.
        cache_write_tokens: Option<i64>,
        /// Of `cache_write_tokens`: kept for an hour.
        cache_write_long_tokens: Option<i64>,
        /// Of `tokens`: read from the prompt cache.
        cache_read_tokens: Option<i64>,
        /// Of `tokens`: output.
        output_tokens: Option<i64>,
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
    /// The model that used them.
    pub model: Option<&'a str>,
    /// `tokens` by kind.
    pub split: Option<Split>,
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
        model: entry.model.map(str::to_owned),
        input_tokens: entry.split.map(|s| s.input),
        cache_write_tokens: entry.split.map(|s| s.cache_write),
        cache_write_long_tokens: entry.split.map(|s| s.cache_write_long),
        cache_read_tokens: entry.split.map(|s| s.cache_read),
        output_tokens: entry.split.map(|s| s.output),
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

/// What [`query`] keeps. Every field narrows; an empty filter keeps every entry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// Only these sessions (empty: any).
    pub sessions: Vec<SessionId>,
    /// Only these kinds (empty: any).
    pub kinds: Vec<TranscriptKind>,
    /// Only this tool.
    pub tool: Option<String>,
    /// Only files whose path starts with this.
    pub path: Option<String>,
    /// An FTS5 query over summary and body.
    pub search: Option<String>,
    /// Only entries stored after this one (its rowid order), for following.
    pub after: Option<TranscriptEntryId>,
    /// At most this many (capped at [`SEARCH_LIMIT`]).
    pub limit: Option<i64>,
}

/// Entries that pass `filter`, in the order they were stored, at most [`SEARCH_LIMIT`]. With a
/// limit and no `after`, the newest ones are kept (still oldest first).
///
/// # Errors
///
/// [`DbError::Sqlite`] when `search` isn't valid FTS5 syntax or the query fails.
pub fn query(conn: &Connection, filter: &Filter) -> Result<Vec<Record<TranscriptEntry>>, DbError> {
    use rusqlite::types::Value;
    let columns: Vec<String> = select_list::<TranscriptEntry>()
        .split(", ")
        .map(|c| format!("e.{c}"))
        .collect();
    // A search walks the full-text index newest first (FTS5 serves rowid order) and stops at
    // the limit. With sessions named, the walk is held to the rowids their entries span.
    let by_index = filter.search.is_some();
    let order = if by_index { "f.rowid" } else { "e.rowid" };
    let mut sql = if by_index {
        format!(
            "SELECT {} FROM transcript_fts f CROSS JOIN {} e ON e.rowid = f.rowid",
            columns.join(", "),
            TranscriptEntry::TABLE
        )
    } else {
        format!(
            "SELECT {} FROM {} e",
            columns.join(", "),
            TranscriptEntry::TABLE
        )
    };
    let mut wheres = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    let bind = |values: &mut Vec<Value>, v: Value| {
        values.push(v);
        format!("?{}", values.len())
    };
    if let Some(q) = &filter.search {
        let p = bind(&mut values, Value::Text(q.clone()));
        wheres.push(format!("transcript_fts MATCH {p}"));
    }
    let list = |values: &mut Vec<Value>, items: Vec<String>| -> String {
        items
            .into_iter()
            .map(|i| bind(values, Value::Text(i)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !filter.sessions.is_empty() {
        let ids = list(
            &mut values,
            filter.sessions.iter().map(ToString::to_string).collect(),
        );
        wheres.push(format!("e.session_id IN ({ids})"));
        if by_index {
            for (op, edge) in [(">=", "min"), ("<=", "max")] {
                wheres.push(format!(
                    "f.rowid {op} (SELECT {edge}(rowid) FROM {} WHERE session_id IN ({ids}))",
                    TranscriptEntry::TABLE
                ));
            }
        }
    }
    if !filter.kinds.is_empty() {
        let kinds = list(
            &mut values,
            filter.kinds.iter().map(ToString::to_string).collect(),
        );
        wheres.push(format!("e.kind IN ({kinds})"));
    }
    if let Some(tool) = &filter.tool {
        let p = bind(&mut values, Value::Text(tool.clone()));
        wheres.push(format!("e.tool_name = {p}"));
    }
    if let Some(path) = &filter.path {
        // A prefix, with LIKE's wildcards taken literally.
        let escaped = path
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let p = bind(&mut values, Value::Text(format!("{escaped}%")));
        wheres.push(format!("e.file_path LIKE {p} ESCAPE '\\'"));
    }
    if let Some(after) = filter.after {
        let p = bind(&mut values, Value::Text(after.to_string()));
        wheres.push(format!(
            "{order} > (SELECT rowid FROM {} WHERE id = {p})",
            TranscriptEntry::TABLE
        ));
    }
    if !wheres.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&wheres.join(" AND "));
    }
    let limit = filter.limit.unwrap_or(SEARCH_LIMIT).clamp(1, SEARCH_LIMIT);
    let newest = filter.after.is_none();
    sql.push_str(&format!(
        " ORDER BY {order}{}",
        if newest { " DESC" } else { "" }
    ));
    let p = bind(&mut values, Value::Integer(limit));
    sql.push_str(&format!(" LIMIT {p}"));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(values), read_record)?;
    let mut out: Vec<Record<TranscriptEntry>> = rows.collect::<rusqlite::Result<_>>()?;
    if newest {
        out.reverse();
    }
    Ok(out)
}

/// The seq the session's next entry gets.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn next_seq(conn: &Connection, session_id: SessionId) -> Result<u32, DbError> {
    let max: Option<i64> = conn.query_row(
        "SELECT MAX(seq) FROM transcript_entry WHERE session_id = ?1",
        params![session_id.to_string()],
        |r| r.get(0),
    )?;
    Ok(max.map_or(0, |m| u32::try_from(m + 1).unwrap_or(u32::MAX)))
}

/// The model the session's newest entry that names one used.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn last_model(conn: &Connection, session_id: SessionId) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row(
            "SELECT model FROM transcript_entry WHERE session_id = ?1 AND model IS NOT NULL
             ORDER BY seq DESC LIMIT 1",
            params![session_id.to_string()],
            |r| r.get(0),
        )
        .optional()?)
}

/// One session's totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    /// The session.
    pub session_id: SessionId,
    /// Entries stored.
    pub entries: i64,
    /// Tokens the CLI reported, summed.
    pub tokens: i64,
}

/// Entry and token totals for each of `sessions` that has entries.
///
/// # Errors
///
/// [`DbError::Sqlite`] when the query fails.
pub fn usage(conn: &Connection, sessions: &[SessionId]) -> Result<Vec<Usage>, DbError> {
    let mut out = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT COUNT(*), COALESCE(SUM(tokens), 0) FROM transcript_entry WHERE session_id = ?1",
    )?;
    for &session_id in sessions {
        let (entries, tokens): (i64, i64) = stmt
            .query_row(params![session_id.to_string()], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        if entries > 0 {
            out.push(Usage {
                session_id,
                entries,
                tokens,
            });
        }
    }
    Ok(out)
}
