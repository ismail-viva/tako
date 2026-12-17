//! Transcripts (step 3.4): each live session's CLI transcript copied into `transcript_entry`,
//! and the `transcript.*` methods Watch mode, `tako log` and Usage read them with.
//!
//! A [`Tail`] belongs to one session actor. It finds the file from the adapter's locator
//! ([`tako_adapters::transcript::locate`]), watches its folder with `notify` and also looks every
//! [`POLL_EVERY`] in case an event is missed, and stores what the parser makes of the bytes after
//! `transcript_offset`, moving the offset in the same write. Offsets:
//!
//! - claude_jsonl, codex_jsonl: bytes read, up to the last whole line.
//! - gemini_json: messages stored. The CLI rewrites one document, so the last message is stored
//!   only once the file has been still for [`SETTLE`] (or the session ends), since it may still
//!   be growing.
//! - pty_only: unused; [`Tail::cut`] stores the terminal's new text each time the CLI goes idle.
//!
//! Every write goes through the single writer ([`command::run`]); each batch is announced on the
//! bus as a [`Stored`] for subscribers of the `transcript` topic.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context as _, Result};
use notify::Watcher as _;
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_adapters::Adapter;
use tako_adapters::transcript::locate::{self, Place};
use tako_adapters::transcript::{Cutter, Entry, LINE_LIMIT, Parser, gemini};
use tako_core::UnixMs;
use tako_core::ids::{SessionId, TranscriptEntryId};
use tako_core::status::{TranscriptFormat, TranscriptKind};
use tako_db::repo::{self, Record, session::AgentSession, transcript};
use tako_proto::methods::Method as _;
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::transcript::{
    Item, QueryParams, QueryResult, SessionInfo, Stored, TranscriptQuery, TranscriptUsage,
    UsageItem,
};
use tracing::{debug, warn};

use super::lifecycle;
use crate::bus::{Bus, Event};
use crate::command::{self, Actor};
use crate::lifecycle::{now, random_u128};

/// How often a transcript is read with no file event, and a missing one looked for.
pub(crate) const POLL_EVERY: Duration = Duration::from_secs(2);
/// How long a gemini document must be still before its last message is stored.
pub(crate) const SETTLE: Duration = Duration::from_secs(2);
/// Bytes read per look at a JSON lines transcript, raised for a longer line.
const CHUNK: usize = 1024 * 1024;
/// Largest gemini document read.
const DOCUMENT_LIMIT: u64 = 64 * 1024 * 1024;
/// Non-blank lines at the bottom of a pty_only screen taken as the prompt, not output.
/// How far before a session's start its transcript file may have changed (clock and write lag).
const START_SLACK: Duration = Duration::from_secs(5);

const DAEMON: Actor = Actor::daemon();

/// One session's transcript reader.
pub(crate) struct Tail {
    id: SessionId,
    format: TranscriptFormat,
    locator: Option<String>,
    /// Cut from the terminal (an adapter with no transcript file).
    pty_only: bool,
    cwd: PathBuf,
    since: SystemTime,
    path: Option<PathBuf>,
    offset: u64,
    next_seq: u32,
    parser: Parser,
    cutter: Cutter,
    changed: Arc<AtomicBool>,
    watcher: Option<notify::RecommendedWatcher>,
    next_look: Instant,
    /// A gemini document's size and time when all of it was stored.
    seen: Option<(u64, SystemTime)>,
}

impl Tail {
    /// A reader for session `id`, picking up where its row says. Sessions with no adapter (tests)
    /// read nothing.
    pub(crate) fn open(
        conn: &Connection,
        id: SessionId,
        adapter: Option<&Adapter>,
    ) -> Result<Self> {
        let row =
            repo::get::<AgentSession>(conn, id)?.with_context(|| format!("no session {id}"))?;
        // No adapter (tests): nothing to read.
        let (format, locator) = adapter.map_or((TranscriptFormat::PtyOnly, None), |a| {
            (a.transcript_format, a.transcript_locator.clone())
        });
        let pty_only = adapter.is_some() && format == TranscriptFormat::PtyOnly;
        let started = unix(row.created_at);
        let mut tail = Self {
            id,
            format,
            locator,
            pty_only,
            cwd: PathBuf::from(&row.data.worktree_path),
            since: started.checked_sub(START_SLACK).unwrap_or(started),
            path: row.data.transcript_path.as_ref().map(PathBuf::from),
            offset: u64::try_from(row.data.transcript_offset).unwrap_or(0),
            next_seq: transcript::next_seq(conn, id)?,
            parser: Parser::new(format),
            cutter: Cutter::new(),
            changed: Arc::new(AtomicBool::new(false)),
            watcher: None,
            next_look: Instant::now(),
            seen: None,
        };
        if let Some(path) = tail.path.clone() {
            tail.watch(&path);
        }
        Ok(tail)
    }

    /// A reader that reads nothing.
    pub(crate) fn none(id: SessionId) -> Self {
        Self {
            id,
            format: TranscriptFormat::PtyOnly,
            locator: None,
            pty_only: false,
            cwd: PathBuf::new(),
            since: SystemTime::UNIX_EPOCH,
            path: None,
            offset: 0,
            next_seq: 0,
            parser: Parser::new(TranscriptFormat::PtyOnly),
            cutter: Cutter::new(),
            changed: Arc::new(AtomicBool::new(false)),
            watcher: None,
            next_look: Instant::now(),
            seen: None,
        }
    }

    /// Reads what is new, when a file event came in or [`POLL_EVERY`] passed; `last` reads now
    /// and stores a gemini document's last message too (the session is ending).
    pub(crate) fn poll(&mut self, db: &Mutex<Connection>, events: &Bus, last: bool) -> Result<()> {
        if self.locator.is_none() {
            return Ok(());
        }
        let now = Instant::now();
        let changed = self.changed.swap(false, Ordering::Relaxed);
        if !(changed || last || now >= self.next_look) {
            return Ok(());
        }
        self.next_look = now + POLL_EVERY;
        if self.path.is_none() && !self.locate(db, events)? {
            return Ok(());
        }
        match self.format {
            TranscriptFormat::ClaudeJsonl | TranscriptFormat::CodexJsonl => {
                self.read_lines(db, events)
            }
            TranscriptFormat::GeminiJson => self.read_document(db, events, last),
            TranscriptFormat::PtyOnly => Ok(()),
        }
    }

    /// For pty_only: stores the terminal's text that is new since the last cut.
    pub(crate) fn cut(
        &mut self,
        db: &Mutex<Connection>,
        events: &Bus,
        pty: &tako_pty::Pty,
        detector: Option<&tako_adapters::Detector>,
    ) -> Result<()> {
        if !self.pty_only {
            return Ok(());
        }
        let screen = pty.screen();
        let lines: Vec<String> = screen
            .scrollback
            .iter()
            .chain(&screen.lines)
            .map(tako_pty::Line::text)
            .collect();
        let prompt_at = detector.and_then(|d| d.prompt_at(&lines));
        match self.cutter.cut(&lines, prompt_at) {
            Some(entry) => self.store(db, events, vec![entry], None),
            None => Ok(()),
        }
    }

    /// Looks for the file; stores its path once found.
    fn locate(&mut self, db: &Mutex<Connection>, events: &Bus) -> Result<bool> {
        let (Some(locator), Some(home)) = (self.locator.clone(), dirs::home_dir()) else {
            return Ok(false);
        };
        let (token, taken) = {
            let conn = command::lock(db);
            let token =
                repo::get::<AgentSession>(&conn, self.id)?.and_then(|r| r.data.resume_token);
            (token, taken(&conn, self.id)?)
        };
        let place = Place {
            home: &home,
            cwd: &self.cwd,
            resume_token: token.as_deref(),
        };
        let parts = locate::pattern(&locator, place)?;
        let Some(path) = locate::pick(locate::find(&parts), self.since, &taken) else {
            return Ok(false);
        };
        let text = path.to_string_lossy().into_owned();
        command::run(db, events, &DAEMON, |c| {
            lifecycle::touch(c, self.id, |s| {
                s.transcript_path = Some(text);
                s.transcript_offset = 0;
            })?;
            Ok(((), Vec::new()))
        })?;
        debug!(session = %self.id, "transcript found");
        self.offset = 0;
        self.watch(&path);
        self.path = Some(path);
        Ok(true)
    }

    /// Watches the file's folder, so a write is read at the next tick, not the next poll.
    fn watch(&mut self, path: &Path) {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return;
        };
        let (changed, name) = (Arc::clone(&self.changed), name.to_owned());
        let handler = move |event: notify::Result<notify::Event>| {
            if let Ok(e) = event
                && e.paths
                    .iter()
                    .any(|p| p.file_name() == Some(name.as_os_str()))
            {
                changed.store(true, Ordering::Relaxed);
            }
        };
        match notify::recommended_watcher(handler) {
            Ok(mut w) => match w.watch(dir, notify::RecursiveMode::NonRecursive) {
                Ok(()) => self.watcher = Some(w),
                Err(e) => {
                    debug!(session = %self.id, "can't watch the transcript folder, polling: {e}")
                }
            },
            Err(e) => debug!(session = %self.id, "no file watcher, polling: {e}"),
        }
    }

    fn read_lines(&mut self, db: &Mutex<Connection>, events: &Bus) -> Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let Ok(mut file) = File::open(&path) else {
            return Ok(());
        };
        let len = file.metadata()?.len();
        if len < self.offset {
            warn!(session = %self.id, "transcript got shorter; reading on from its end");
            self.offset = len;
            return self.store(db, events, Vec::new(), Some(len));
        }
        let mut want = CHUNK;
        while self.offset < len {
            let mut buf = Vec::new();
            file.seek(SeekFrom::Start(self.offset))?;
            (&mut file).take(want as u64).read_to_end(&mut buf)?;
            let fed = self.parser.feed(&buf);
            if fed.consumed == 0 {
                // A line longer than what was read: read more, up to the line limit.
                if buf.len() == want && want <= LINE_LIMIT {
                    want = (want * 4).min(LINE_LIMIT + 1);
                    continue;
                }
                break;
            }
            let offset = self.offset + fed.consumed as u64;
            self.store(db, events, fed.entries, Some(offset))?;
            if buf.len() < want {
                break;
            }
        }
        Ok(())
    }

    fn read_document(&mut self, db: &Mutex<Connection>, events: &Bus, last: bool) -> Result<()> {
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            return Ok(());
        };
        let modified = meta.modified()?;
        if self.seen == Some((meta.len(), modified)) || meta.len() > DOCUMENT_LIMIT {
            return Ok(());
        }
        let data = std::fs::read(&path)?;
        let Some(groups) = gemini(&data) else {
            return Ok(());
        };
        let still = modified.elapsed().is_ok_and(|e| e >= SETTLE);
        let take = if last || still {
            groups.len()
        } else {
            groups.len().saturating_sub(1)
        };
        let stored = usize::try_from(self.offset).unwrap_or(usize::MAX);
        if take > stored {
            let entries = groups
                .into_iter()
                .take(take)
                .skip(stored)
                .flatten()
                .collect();
            self.store(db, events, entries, Some(take as u64))?;
        }
        if take == stored.max(take) && (last || still) {
            self.seen = Some((meta.len(), modified));
        }
        Ok(())
    }

    /// Stores `entries` and the new offset in one write, then tells the bus.
    fn store(
        &mut self,
        db: &Mutex<Connection>,
        events: &Bus,
        entries: Vec<Entry>,
        offset: Option<u64>,
    ) -> Result<()> {
        if entries.is_empty() && offset == Some(self.offset) {
            return Ok(());
        }
        let (id, first) = (self.id, self.next_seq);
        let stamp = now();
        let last = command::run(db, events, &DAEMON, |c| {
            let mut last = None;
            for (n, e) in entries.iter().enumerate() {
                let entry_id = TranscriptEntryId::from_parts(now(), random_u128());
                let new = transcript::NewEntry {
                    session_id: id,
                    seq: first + u32::try_from(n)?,
                    ts: e.ts.unwrap_or(stamp),
                    kind: e.kind,
                    summary: &e.summary,
                    body: e.body.as_deref(),
                    tool_name: e.tool_name.as_deref(),
                    file_path: e.file_path.as_deref(),
                    tokens: e.tokens,
                };
                transcript::insert(c, entry_id, &new)?;
                last = Some(entry_id);
            }
            if let Some(offset) = offset {
                lifecycle::touch(c, id, |s| {
                    s.transcript_offset = i64::try_from(offset).unwrap_or(i64::MAX)
                })?;
            }
            Ok((last, Vec::new()))
        })?;
        if let Some(offset) = offset {
            self.offset = offset;
        }
        let count = u32::try_from(entries.len()).unwrap_or(u32::MAX);
        self.next_seq = first.saturating_add(count);
        if let Some(last) = last {
            let _ = events.send(Event::Transcript(Arc::new(Stored {
                session: id.to_string(),
                entries: count,
                last: last.to_string(),
            })));
        }
        Ok(())
    }
}

/// A unix time as a system time.
fn unix(at: UnixMs) -> SystemTime {
    let ms = u64::try_from(at.as_millis()).unwrap_or(0);
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
}

/// Transcript files other sessions already read.
fn taken(conn: &Connection, id: SessionId) -> Result<Vec<PathBuf>> {
    let mut stmt = conn.prepare(
        "SELECT transcript_path FROM agent_session WHERE transcript_path IS NOT NULL AND id <> ?1",
    )?;
    let rows = stmt.query_map(params![id.to_string()], |r| r.get::<_, String>(0))?;
    Ok(rows
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .map(PathBuf::from)
        .collect())
}

/// Answers `usage.report`: tokens and working time per session, by bucket.
pub(crate) fn usage(
    db: &Mutex<Connection>,
    params: tako_proto::usage::ReportParams,
) -> Result<serde_json::Value, ErrorObject> {
    use tako_proto::usage::{Bucket, MAX_BUCKETS, Report, SessionUsage, Totals};
    let bad = |m: &str| Err(ErrorObject::new(ErrorCode::InvalidParams, m.to_owned()));
    if params.to <= params.from {
        return bad("to must be after from");
    }
    if params.bucket_ms < 1
        || (params.to - params.from + params.bucket_ms - 1) / params.bucket_ms > MAX_BUCKETS
    {
        return bad("bucket_ms must cut the range into 1 to 400 buckets");
    }
    let window = tako_db::repo::usage::Window {
        from: params.from,
        to: params.to,
        bucket_ms: params.bucket_ms,
        now: crate::lifecycle::now().as_millis(),
    };
    let rows = {
        let conn = command::lock(db);
        tako_db::repo::usage::report(&conn, window)
            .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))?
    };
    let totals = |t: &tako_db::repo::usage::Totals| Totals {
        tokens: t.tokens,
        entries: t.entries,
        running_ms: t.running_ms,
        waiting_ms: t.waiting_ms,
        idle_ms: t.idle_ms,
    };
    let sessions = rows
        .into_iter()
        .map(|r| SessionUsage {
            totals: totals(&r.totals),
            buckets: r
                .buckets
                .iter()
                .map(|(at, t)| Bucket {
                    at: *at,
                    totals: totals(t),
                })
                .collect(),
            session: r.session,
            handle: r.handle,
            project: r.project,
            task: r.task,
            agent: r.agent,
            cli: r.cli,
        })
        .collect();
    serde_json::to_value(Report { params, sessions })
        .map_err(|e| ErrorObject::new(ErrorCode::Internal, e.to_string()))
}

/// Answers `transcript.query` and `transcript.usage`.
pub(crate) fn call(
    db: &Mutex<Connection>,
    method: &str,
    params: &QueryParams,
) -> Result<serde_json::Value, ErrorObject> {
    let conn = command::lock(db);
    let internal = |e: &dyn std::fmt::Display| ErrorObject::new(ErrorCode::Internal, e.to_string());
    let sessions = sessions(&conn, params)?;
    let value = if method == TranscriptUsage::NAME {
        let ids: Vec<SessionId> = match &sessions {
            Some(s) => s.iter().map(|r| r.id).collect(),
            None => all_sessions(&conn).map_err(|e| internal(&e))?,
        };
        let usage = transcript::usage(&conn, &ids).map_err(|e| internal(&e))?;
        let items: Vec<UsageItem> = usage
            .into_iter()
            .map(|u| UsageItem {
                session: u.session_id.to_string(),
                handle: repo::get::<AgentSession>(&conn, u.session_id)
                    .ok()
                    .flatten()
                    .map(|r| r.data.handle)
                    .unwrap_or_default(),
                entries: u.entries,
                tokens: u.tokens,
            })
            .collect();
        serde_json::to_value(items)
    } else if method == TranscriptQuery::NAME {
        let filter = filter(params, sessions.as_deref())?;
        let rows = transcript::query(&conn, &filter).map_err(|e| {
            if filter.search.is_some() {
                ErrorObject::new(ErrorCode::InvalidParams, format!("bad search: {e}"))
            } else {
                internal(&e)
            }
        })?;
        let entries = rows
            .iter()
            .map(|r| item(r, params.bodies))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| internal(&e))?;
        let sessions = sessions
            .unwrap_or_default()
            .into_iter()
            .map(|r| SessionInfo {
                id: r.id.to_string(),
                handle: r.data.handle,
                seq: r.data.seq,
                status: r.data.status.to_string(),
            })
            .collect();
        serde_json::to_value(QueryResult { entries, sessions })
    } else {
        return Err(ErrorObject::new(
            ErrorCode::MethodNotFound,
            format!("no method {method}"),
        ));
    };
    value.map_err(|e| internal(&e))
}

/// The sessions `params` names, oldest first: none when it names none (every session).
fn sessions(
    conn: &Connection,
    params: &QueryParams,
) -> Result<Option<Vec<Record<AgentSession>>>, ErrorObject> {
    let bad = |m: String| ErrorObject::new(ErrorCode::InvalidParams, m);
    let unknown = |m: String| ErrorObject::new(ErrorCode::UnknownHandle, m);
    let internal = |e: &dyn std::fmt::Display| ErrorObject::new(ErrorCode::Internal, e.to_string());
    if let Some(s) = &params.session {
        let id: SessionId = s
            .parse()
            .map_err(|_| bad(format!("bad session id {s:?}")))?;
        let row = repo::get::<AgentSession>(conn, id)
            .map_err(|e| internal(&e))?
            .ok_or_else(|| unknown(format!("no session {s}")))?;
        return Ok(Some(vec![row]));
    }
    let Some(task) = &params.task else {
        if params.agent.is_some() {
            return Err(bad("--agent needs a task".into()));
        }
        return Ok(None);
    };
    let task_id: String = conn
        .query_row(
            "SELECT id FROM task WHERE key = ?1 OR id = ?1",
            params![task],
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| internal(&e))?
        .ok_or_else(|| unknown(format!("no task {task}")))?;
    let agent_id: Option<String> = match &params.agent {
        Some(a) => Some(
            conn.query_row(
                "SELECT id FROM agent WHERE code_name = ?1",
                params![a],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| internal(&e))?
            .ok_or_else(|| unknown(format!("no agent {a}")))?,
        ),
        None => None,
    };
    let mut stmt = conn
        .prepare(
            "SELECT id FROM agent_session WHERE task_id = ?1 AND (?2 IS NULL OR agent_id = ?2) \
             ORDER BY created_at, seq",
        )
        .map_err(|e| internal(&e))?;
    let ids = stmt
        .query_map(params![task_id, agent_id], |r| r.get::<_, String>(0))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<String>>>)
        .map_err(|e| internal(&e))?;
    let mut rows = Vec::new();
    for id in ids {
        let id: SessionId = id
            .parse()
            .map_err(|_| internal(&"bad session id in the database"))?;
        if let Some(r) = repo::get::<AgentSession>(conn, id).map_err(|e| internal(&e))? {
            rows.push(r);
        }
    }
    Ok(Some(rows))
}

fn all_sessions(conn: &Connection) -> Result<Vec<SessionId>> {
    let mut stmt = conn.prepare("SELECT id FROM agent_session ORDER BY created_at")?;
    let ids = stmt.query_map([], |r| r.get::<_, String>(0))?;
    ids.map(|id| Ok(id?.parse::<SessionId>()?)).collect()
}

fn filter(
    params: &QueryParams,
    sessions: Option<&[Record<AgentSession>]>,
) -> Result<transcript::Filter, ErrorObject> {
    let bad = |m: String| ErrorObject::new(ErrorCode::InvalidParams, m);
    let kinds = params
        .kinds
        .iter()
        .map(|k| {
            k.parse::<TranscriptKind>()
                .map_err(|_| bad(format!("no kind {k:?}")))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let after = params
        .after
        .as_deref()
        .map(|a| {
            a.parse::<TranscriptEntryId>()
                .map_err(|_| bad(format!("bad entry id {a:?}")))
        })
        .transpose()?;
    let sessions = match sessions {
        // A task with no sessions yet matches nothing.
        Some([]) => {
            return Ok(transcript::Filter {
                sessions: vec![SessionId::from_parts(UnixMs::EPOCH, 0)],
                ..Default::default()
            });
        }
        Some(s) => s.iter().map(|r| r.id).collect(),
        None => Vec::new(),
    };
    Ok(transcript::Filter {
        sessions,
        kinds,
        tool: params.tool.clone(),
        path: params.path.clone(),
        search: params.search.clone().filter(|s| !s.trim().is_empty()),
        after,
        limit: params.limit.map(i64::from),
    })
}

fn item(r: &Record<transcript::TranscriptEntry>, bodies: bool) -> Result<Item, tako_db::DbError> {
    let e = &r.data;
    Ok(Item {
        id: r.id.to_string(),
        session: e.session_id.to_string(),
        seq: e.seq,
        ts: e.ts.as_millis(),
        kind: e.kind.to_string(),
        summary: e.summary.clone(),
        body: if bodies { transcript::body(e)? } else { None },
        tool_name: e.tool_name.clone(),
        file_path: e.file_path.clone(),
        tokens: e.tokens,
    })
}
