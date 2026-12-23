//! Session actors: each live session is one tokio task that owns its [`Pty`] (and with it the
//! terminal parser) and a transcript reader (step 3.4). The task watches for the program's exit,
//! saves the screen periodically and types the messages that wait for the session: its prompt
//! first, once the CLI is idle. The [`Registry`] holds every actor and does what clients ask: start, input,
//! resize, stop, heartbeats in batches and the shutdown that marks sessions interrupted.
//!
//! Step 3.3: a session started through its agent's CLI adapter ([`Registry::open`],
//! [`Registry::resume`]) also watches its screen. Once output settles the adapter's patterns
//! move it to idle, to waiting_approval (with a permission approval row) or close it on a
//! cleared conversation and open the next tab on the same process; the capture strategy reads
//! the CLI's session id as it appears.
//!
//! Locks: the actor map is never held while the database is locked, so the failure watch (which
//! asks [`Registry::has_process`] under the database lock) can't deadlock with it.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use rusqlite::Connection;
use serde_json::json;
use tako_adapters::detect::Seen;
use tako_adapters::render::var;
use tako_adapters::{Adapter, Detection, Which};
use tako_core::UnixMs;
use tako_core::ids::{ApprovalId, DeliveryId, SessionId};
use tako_core::machine::delivery::DeliveryEvent;
use tako_core::machine::session::SessionEvent;
use tako_core::status::{
    ApprovalStatus, ApprovalType, EntityType, MessageKind, ResumeStrategy, SessionStatus,
    StatusChangeActor, StopReason,
};
use tako_db::repo::{self, agent::Agent, approval::Approval, session::AgentSession};
use tako_pty::{Pty, SpawnSpec};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use super::launch;
use super::lifecycle::{self, Beat, NewSession, Step};
use super::shell::Shells;
use super::transcript::Tail;
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::{now, random_u128};
use crate::messaging::{deliver, lanes, send};

/// How often a live session's screen is saved when it changed.
pub(crate) const SNAPSHOT_EVERY: Duration = Duration::from_secs(30);
/// How often an actor looks at its screen and its messages.
const DELIVERY_TICK: Duration = Duration::from_millis(200);

/// How often a quiet session looks for messages to type (one with new output looks every
/// [`DELIVERY_TICK`]); keeps idle sessions off the database.
const QUIET_LOOK: Duration = Duration::from_secs(1);
/// How long output must be quiet before the adapter's patterns read the screen: an agent at
/// work keeps printing (a spinner, a timer), so a settled screen is one waiting for someone.
const SETTLE: Duration = Duration::from_millis(800);
/// How long after a paste Enter follows: a CLI that is still taking the paste in would read an
/// Enter sent with it as one more line of text.
const ENTER_AFTER: Duration = Duration::from_millis(150);
/// How long the paste may still sit in the CLI's input box before Enter is pressed again.
const ENTER_AGAIN: Duration = Duration::from_millis(1500);
/// How often Enter is pressed for one paste, at most.
const MAX_ENTERS: u32 = 4;
/// Scrollback for sessions started through an adapter.
const SCROLLBACK: usize = 10_000;
/// Screen lines kept as a permission approval's body.
const PROMPT_CONTEXT: usize = 12;
/// How long an exited program's last output may take to arrive.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// How to run a session's program.
#[derive(Debug, Clone)]
pub(crate) struct Launch {
    /// Program and arguments (never a shell).
    pub(crate) argv: Vec<OsString>,
    /// Extra environment. Every `TAKO_*` variable is set (empty when not given here), so none
    /// leaks in from the daemon's own environment; `TAKO_SOCKET`, `TAKO_SESSION_ID` and
    /// `TAKO_TOKEN` always come from the registry.
    pub(crate) env: Vec<(OsString, OsString)>,
    /// Working directory.
    pub(crate) cwd: PathBuf,
    /// Lines of scrollback.
    pub(crate) scrollback: usize,
    /// The agent's CLI adapter: its patterns watch the screen. `None` runs a bare program.
    pub(crate) adapter: Option<Arc<Adapter>>,
}

/// One live session as the registry sees it.
#[derive(Clone)]
struct Handle {
    pty: Arc<Pty>,
    adapter: Option<Arc<Adapter>>,
}

/// The daemon's sessions.
pub(crate) struct Registry {
    db: Arc<Mutex<Connection>>,
    events: Bus,
    actors: Mutex<HashMap<SessionId, Handle>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    snapshot_every: Duration,
    socket: String,
    shells: Arc<Shells>,
}

/// What [`Registry::attach`] found.
pub(crate) enum Attached {
    /// A live session: its screen now and its damage stream.
    Live {
        status: SessionStatus,
        screen: tako_pty::Screen,
        updates: tokio::sync::broadcast::Receiver<Arc<tako_pty::Update>>,
    },
    /// A session with no process: its last saved screen, if any.
    Stored {
        status: SessionStatus,
        screen: Option<tako_pty::Screen>,
    },
}

const DAEMON: Actor = Actor::daemon();

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Registry {
    pub(crate) fn new(db: Arc<Mutex<Connection>>, events: Bus, snapshot_every: Duration) -> Self {
        Self {
            db,
            events,
            actors: Mutex::new(HashMap::new()),
            tasks: Mutex::new(Vec::new()),
            snapshot_every,
            socket: String::new(),
            shells: Arc::default(),
        }
    }

    /// Sets the socket address sessions get as `TAKO_SOCKET`.
    #[must_use]
    pub(crate) fn with_socket(mut self, socket: String) -> Self {
        self.socket = socket;
        self
    }

    /// The database the registry writes through.
    pub(crate) fn db(&self) -> &Mutex<Connection> {
        &self.db
    }

    /// The event bus the registry publishes on.
    pub(crate) fn events(&self) -> &Bus {
        &self.events
    }

    /// Your own shells.
    pub(crate) fn shells(&self) -> &Arc<Shells> {
        &self.shells
    }

    /// The address clients reach takod at.
    pub(crate) fn socket(&self) -> &str {
        &self.socket
    }

    fn handle(&self, id: SessionId) -> Option<Handle> {
        locked(&self.actors).get(&id).cloned()
    }

    fn require(&self, id: SessionId) -> Result<Handle> {
        self.handle(id)
            .ok_or_else(|| anyhow!("session {id} has no running process"))
    }

    /// Whether the daemon holds a running process for the session.
    pub(crate) fn has_process(&self, id: SessionId) -> bool {
        self.handle(id)
            .is_some_and(|h| h.pty.exit_status().is_none())
    }

    /// The session's status.
    pub(crate) fn status(&self, id: SessionId) -> Result<SessionStatus> {
        let conn = command::lock(&self.db);
        Ok(repo::get::<AgentSession>(&conn, id)?
            .ok_or_else(|| anyhow!("no session {id}"))?
            .data
            .status)
    }

    /// Moves the session through the session table.
    ///
    /// # Errors
    ///
    /// When the table has no such move or the write fails.
    pub(crate) fn apply(&self, id: SessionId, step: &Step) -> Result<SessionStatus> {
        command::run(&self.db, &self.events, &DAEMON, |c| {
            lifecycle::transition(c, id, step, now())
        })
    }

    /// Creates a session row and launches its program.
    ///
    /// # Errors
    ///
    /// When the row can't be written or the program can't start (the session is then failed).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "tests start sessions with their own launch")
    )]
    pub(crate) fn start(
        self: &Arc<Self>,
        mut new: NewSession,
        launch: Launch,
    ) -> Result<SessionId> {
        let token = new_token()?;
        new.token_hash = tako_proto::token::hash(&token);
        let (cols, rows) = (new.cols, new.rows);
        let id = command::run(&self.db, &self.events, &DAEMON, |c| {
            let (row, changes) = lifecycle::create(c, &new, now())?;
            Ok((row.id, changes))
        })?;
        self.launch(id, &launch, &token, cols, rows)?;
        Ok(id)
    }

    /// Starts a session with no process again (`attach` from stopped, completed or failed;
    /// `daemon_start` from interrupted) with a fresh token.
    ///
    /// # Errors
    ///
    /// When the table refuses the move or the program can't start.
    pub(crate) fn relaunch(
        self: &Arc<Self>,
        id: SessionId,
        event: SessionEvent,
        launch: &Launch,
    ) -> Result<()> {
        if self.has_process(id) {
            return Err(anyhow!("session {id} is already running"));
        }
        let token = new_token()?;
        let hash = tako_proto::token::hash(&token);
        let reason = if event == SessionEvent::DaemonStart {
            "daemon start"
        } else {
            "you attach"
        };
        let (cols, rows) = command::run(&self.db, &self.events, &DAEMON, |c| {
            let step = Step::new(event, StatusChangeActor::User, reason);
            let (_, changes) = lifecycle::transition(c, id, &step, now())?;
            let mut size = (80, 24);
            lifecycle::touch(c, id, |s| {
                s.token_hash = hash;
                size = (
                    s.cols.and_then(|c| u16::try_from(c).ok()).unwrap_or(80),
                    s.rows.and_then(|r| u16::try_from(r).ok()).unwrap_or(24),
                );
            })?;
            Ok((size, changes))
        })?;
        self.launch(id, launch, &token, cols, rows)
    }

    /// Creates a session for its agent and launches the agent's CLI through its adapter. For the
    /// `flag` strategy Tako picks the CLI's session id first. A session that writes a task gets
    /// its prompt with it, stored like any message and typed once the CLI is first idle.
    ///
    /// # Errors
    ///
    /// When the adapter or a row is missing or bad (nothing is written), or the program can't
    /// start (the session is then failed).
    pub(crate) fn open(self: &Arc<Self>, mut new: NewSession) -> Result<SessionId> {
        let token = new_token()?;
        new.token_hash = tako_proto::token::hash(&token);
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("no OS randomness: {e}"))?;
        let (cols, rows) = (new.cols, new.rows);
        let (id, prepared) = command::run(&self.db, &self.events, &DAEMON, |c| {
            let agent = repo::get::<Agent>(c, new.agent_id)?
                .ok_or_else(|| anyhow!("no agent {}", new.agent_id))?;
            let picks = launch::adapter(c, &agent.data)?.picks_token();
            let (row, mut changes) = lifecycle::create(c, &new, now())?;
            let mut session = row.data;
            if picks {
                let pick = tako_adapters::resume::flag_token(bytes);
                lifecycle::touch(c, row.id, |s| s.resume_token = Some(pick.clone()))?;
                session.resume_token = Some(pick);
            }
            let prepared = launch::prepare(c, &session, false, SCROLLBACK)?;
            if let Some(text) = &prepared.prompt {
                changes.extend(send::prompt(c, row.id, MessageKind::Prompt, text)?);
            }
            Ok(((row.id, prepared), changes))
        })?;
        self.launch(id, &prepared.launch, &token, cols, rows)?;
        Ok(id)
    }

    /// Starts a session with no process again through its adapter: `resume_cmd` with its
    /// resume token when the strategy allows, `launch_cmd` otherwise ([`super::recovery::resume`] adds the recap and the worktree check).
    ///
    /// # Errors
    ///
    /// As [`Registry::relaunch`], or when the adapter or a row is missing or bad.
    pub(crate) fn resume(self: &Arc<Self>, id: SessionId, event: SessionEvent) -> Result<Which> {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes).map_err(|e| anyhow!("no OS randomness: {e}"))?;
        let prepared = {
            let conn = command::lock(&self.db);
            let mut session = repo::get::<AgentSession>(&conn, id)?
                .ok_or_else(|| anyhow!("no session {id}"))?
                .data;
            let agent = repo::get::<Agent>(&conn, session.agent_id)?
                .ok_or_else(|| anyhow!("no agent {}", session.agent_id))?;
            let adapter = launch::adapter(&conn, &agent.data)?;
            // A CLI that never came up, or ended before it wrote a word of its transcript, has
            // no conversation to resume: asking for one makes it exit at once, every time.
            // A transcript is one, however the last start went, for as long as the CLI keeps it.
            let kept = session
                .transcript_path
                .as_deref()
                .map(|p| Path::new(p).is_file());
            let never_began = match kept {
                Some(kept) => !kept,
                None => {
                    session.stop_reason == Some(StopReason::Error)
                        || (adapter.transcript_locator.is_some()
                            // An id the CLI showed itself is a conversation, unless it crashed.
                            && (session.stop_reason == Some(StopReason::Crash)
                                || adapter.picks_token()))
                }
            };
            if never_began {
                session.resume_token = None;
            }
            // A flag session with no id of its own (the conversation was cleared) can't
            // continue: it starts fresh under a new id.
            let fresh = session.resume_token.is_none() && adapter.picks_token();
            if fresh {
                let pick = tako_adapters::resume::flag_token(bytes);
                lifecycle::touch(&conn, id, |s| s.resume_token = Some(pick.clone()))?;
                session.resume_token = Some(pick);
            }
            launch::prepare(&conn, &session, !fresh, SCROLLBACK)?
        };
        self.relaunch(id, event, &prepared.launch)?;
        Ok(prepared.which)
    }

    /// Spawns the program for a session in `starting` and moves it to `running`, or to `failed`
    /// when it can't start.
    fn launch(
        self: &Arc<Self>,
        id: SessionId,
        launch: &Launch,
        token: &str,
        cols: u16,
        rows: u16,
    ) -> Result<()> {
        let mut vars = blanked(std::env::vars_os().map(|(name, _)| name));
        vars.extend(launch.env.iter().cloned());
        vars.insert(var::SOCKET.into(), self.socket.clone().into());
        vars.insert(var::SESSION_ID.into(), id.to_string().into());
        vars.insert(var::TOKEN.into(), token.into());
        let env = vars.into_iter().collect();
        let spec = SpawnSpec {
            argv: launch.argv.clone(),
            env,
            cwd: launch.cwd.clone(),
            cols,
            rows,
            scrollback: launch.scrollback,
        };
        let pty = match Pty::spawn(spec) {
            Ok(pty) => Arc::new(pty),
            Err(e) => {
                let step = Step::new(
                    SessionEvent::Crash,
                    StatusChangeActor::Daemon,
                    "launch error",
                )
                .stop_reason(StopReason::Error);
                if let Err(moved) = self.apply(id, &step) {
                    warn!(session = %id, "can't mark the session failed: {moved:#}");
                }
                return Err(anyhow::Error::new(e).context("launching the session"));
            }
        };
        let pid = pty.pid();
        command::run(&self.db, &self.events, &DAEMON, |c| {
            lifecycle::touch(c, id, |s| s.pid = pid)?;
            let step = Step::new(
                SessionEvent::Launched,
                StatusChangeActor::Daemon,
                "launched",
            );
            lifecycle::transition(c, id, &step, now())
        })?;
        let handle = Handle {
            pty: Arc::clone(&pty),
            adapter: launch.adapter.clone(),
        };
        locked(&self.actors).insert(id, handle.clone());
        let transcript = Tail::open(&command::lock(&self.db), id, handle.adapter.as_deref())
            .unwrap_or_else(|e| {
                warn!(session = %id, "can't read the transcript: {e:#}");
                Tail::none(id)
            });
        let actor = SessionActor {
            id,
            pty,
            transcript,
            registry: Arc::clone(self),
            adapter: handle.adapter,
            seen: Seen::default(),
            looked_at: 0,
            captured: None,
            started: now(),
            typed: None,
        };
        let task = tokio::spawn(actor.run());
        let mut tasks = locked(&self.tasks);
        tasks.retain(|t| !t.is_finished());
        tasks.push(task);
        info!(session = %id, ?pid, "session launched");
        Ok(())
    }

    /// Types `text` into a live session (as a paste when asked); an idle session starts running.
    ///
    /// # Errors
    ///
    /// When the session has no process or the write fails.
    pub(crate) fn input(&self, id: SessionId, text: &str, paste: bool) -> Result<()> {
        let h = self.require(id)?;
        if paste {
            h.pty.paste(text)?;
        } else {
            h.pty.write_input(text.as_bytes())?;
        }
        if self.status(id)? == SessionStatus::WaitingApproval {
            return self.answered_in_terminal(id);
        }
        self.wake(id, StatusChangeActor::User, "input")
    }

    /// Types `keys` into a live session as they are, with no status change: the caller has
    /// already moved the session (an approval decided over RPC), or nobody typed them (a mouse
    /// report).
    ///
    /// # Errors
    ///
    /// When the session has no process or the write fails.
    pub(crate) fn type_keys(&self, id: SessionId, keys: &str) -> Result<()> {
        self.require(id)?.pty.write_input(keys.as_bytes())?;
        Ok(())
    }

    /// You answered a permission prompt by typing into the session: it runs again, and its
    /// pending permission approvals are answered.
    fn answered_in_terminal(&self, id: SessionId) -> Result<()> {
        command::run(&self.db, &self.events, &DAEMON, |c| {
            let step = Step::new(
                SessionEvent::ApprovalAnswered,
                StatusChangeActor::User,
                "you answer in the terminal",
            );
            let (session, mut changes) = lifecycle::transition(c, id, &step, now())?;
            let pending = repo::list_by::<Approval>(c, "session_id", &id)?;
            for mut a in pending.into_iter().filter(|a| {
                a.data.status == ApprovalStatus::Pending
                    && a.data.approval_type == ApprovalType::Permission
            }) {
                a.data.status = ApprovalStatus::Answered;
                a.data.answer = Some("answered in the terminal".into());
                a.data.decided_at = Some(now());
                repo::update(c, a.id, &a.data)?;
                changes.push(Change {
                    project_id: Some(a.data.project_id),
                    entity_type: EntityType::Approval,
                    entity_id: a.id.to_string(),
                    action: "approval.answered",
                    data: Some(json!({ "session": id.to_string() })),
                });
            }
            Ok((session, changes))
        })?;
        Ok(())
    }

    /// The idle prompt settled at the bottom of a running session.
    fn idle_matched(&self, id: SessionId) -> Result<()> {
        if self.status(id)? == SessionStatus::Running {
            let step = Step::new(
                SessionEvent::IdleMatched,
                StatusChangeActor::Daemon,
                "idle_pattern matches",
            );
            self.apply(id, &step)?;
        }
        Ok(())
    }

    /// A running session asks for permission: it waits, with a permission approval for you.
    fn permission_matched(&self, id: SessionId, prompt: &str, context: String) -> Result<()> {
        command::run(&self.db, &self.events, &DAEMON, |c| {
            let s = repo::get::<AgentSession>(c, id)?
                .ok_or_else(|| anyhow!("no session {id}"))?
                .data;
            if s.status != SessionStatus::Running {
                return Ok(((), Vec::new()));
            }
            let step = Step::new(
                SessionEvent::PermissionMatched,
                StatusChangeActor::Daemon,
                "permission_pattern matches",
            );
            let (_, mut changes) = lifecycle::transition(c, id, &step, now())?;
            let approval = ApprovalId::from_parts(now(), random_u128());
            repo::insert(
                c,
                approval,
                &Approval {
                    project_id: s.project_id,
                    task_id: s.task_id,
                    requested_by_agent_id: Some(s.agent_id),
                    approval_type: ApprovalType::Permission,
                    title: format!("{} asks: {prompt}", s.handle),
                    body: Some(context),
                    options_json: None,
                    status: ApprovalStatus::Pending,
                    answer: None,
                    decision_note: None,
                    notified_at: None,
                    decided_at: None,
                    session_id: Some(id),
                },
            )?;
            changes.push(Change {
                project_id: Some(s.project_id),
                entity_type: EntityType::Approval,
                entity_id: approval.to_string(),
                action: "approval.created",
                data: Some(json!({ "type": "permission", "session": id.to_string() })),
            });
            Ok(((), changes))
        })
    }

    /// A running or idle session cleared its conversation: it closes and the next tab (seq + 1)
    /// opens on the same process, keeping its token. Returns the new session, or `None` when the
    /// session wasn't running or idle.
    fn cleared(&self, id: SessionId, pty: &Pty) -> Result<Option<SessionId>> {
        save(&self.db, id, pty)?;
        let next = command::run(&self.db, &self.events, &DAEMON, |c| {
            let s = repo::get::<AgentSession>(c, id)?
                .ok_or_else(|| anyhow!("no session {id}"))?
                .data;
            if !matches!(s.status, SessionStatus::Running | SessionStatus::Idle) {
                return Ok((None, Vec::new()));
            }
            let clear = Step::new(
                SessionEvent::Clear,
                StatusChangeActor::Daemon,
                "clear_pattern matches",
            );
            let (_, mut changes) = lifecycle::transition(c, id, &clear, now())?;
            let size = |v: Option<u32>, d| v.and_then(|v| u16::try_from(v).ok()).unwrap_or(d);
            let new = NewSession {
                assignment_id: s.assignment_id,
                project_id: s.project_id,
                agent_id: s.agent_id,
                task_id: s.task_id,
                task_workspace_id: s.task_workspace_id,
                handle: s.handle.clone(),
                worktree_mode: s.worktree_mode,
                worktree_path: s.worktree_path.clone(),
                branch: s.branch.clone(),
                cols: size(s.cols, 80),
                rows: size(s.rows, 24),
                token_hash: s.token_hash.clone(),
            };
            let (row, created) = lifecycle::create(c, &new, now())?;
            changes.extend(created);
            deliver::follow_clear(c, id, row.id)?;
            // Its stage goes on in the new tab, which hasn't read any of it.
            c.execute(
                "UPDATE stage_execution SET session_id = ?2
                 WHERE session_id = ?1 AND status = 'running'",
                rusqlite::params![id.to_string(), row.id.to_string()],
            )?;
            if let Some(text) = crate::orchestrator::brief::again(c, row.id)? {
                changes.extend(send::prompt(c, row.id, MessageKind::Prompt, &text)?);
            }
            lifecycle::touch(c, row.id, |n| n.pid = s.pid)?;
            let launched = Step::new(
                SessionEvent::Launched,
                StatusChangeActor::Daemon,
                "the CLI keeps running after the clear",
            );
            let (_, moved) = lifecycle::transition(c, row.id, &launched, now())?;
            changes.extend(moved);
            Ok((Some(row.id), changes))
        })?;
        if let Some(next) = next {
            let mut actors = locked(&self.actors);
            if let Some(h) = actors.remove(&id) {
                actors.insert(next, h);
            }
            info!(session = %id, next = %next, "conversation cleared; next tab opened");
        }
        Ok(next)
    }

    /// Stores the CLI's own session id read from its screen.
    fn captured(&self, id: SessionId, token: &str) -> Result<()> {
        let conn = command::lock(&self.db);
        lifecycle::touch(&conn, id, |s| s.resume_token = Some(token.to_owned()))
    }

    /// Moves an idle session to running.
    fn wake(&self, id: SessionId, actor: StatusChangeActor, reason: &str) -> Result<()> {
        if self.status(id)? == SessionStatus::Idle {
            self.apply(id, &Step::new(SessionEvent::Input, actor, reason))?;
        }
        Ok(())
    }

    /// Resizes a live session's terminal and records its size.
    ///
    /// # Errors
    ///
    /// When the session has no process or the resize fails.
    pub(crate) fn resize(&self, id: SessionId, cols: u16, rows: u16) -> Result<()> {
        self.require(id)?.pty.resize(cols, rows)?;
        let conn = command::lock(&self.db);
        lifecycle::touch(&conn, id, |s| {
            s.cols = Some(u32::from(cols));
            s.rows = Some(u32::from(rows));
        })
    }

    /// Attaches: the live screen and its damage stream, or the last saved screen.
    ///
    /// # Errors
    ///
    /// When the session doesn't exist or its snapshot can't be read.
    pub(crate) fn attach(&self, id: SessionId) -> Result<Attached> {
        let status = self.status(id)?;
        if let Some(h) = self.handle(id).filter(|_| lifecycle::is_live(status)) {
            let (screen, updates) = h.pty.attach();
            let conn = command::lock(&self.db);
            lifecycle::touch(&conn, id, |s| s.last_attached_at = Some(now()))?;
            return Ok(Attached::Live {
                status,
                screen,
                updates,
            });
        }
        let conn = command::lock(&self.db);
        Ok(Attached::Stored {
            status,
            screen: lifecycle::load_snapshot(&conn, id)?,
        })
    }

    /// A session's screen with its scrollback: live, or as last saved.
    ///
    /// # Errors
    ///
    /// An unknown session, or a saved screen that can't be read.
    pub(crate) fn screen(&self, id: SessionId) -> Result<Option<tako_pty::Screen>> {
        let status = self.status(id)?;
        if let Some(h) = self.handle(id).filter(|_| lifecycle::is_live(status)) {
            return Ok(Some(h.pty.screen()));
        }
        let conn = command::lock(&self.db);
        lifecycle::load_snapshot(&conn, id)
    }

    /// Saves a live session's screen (on detach, shutdown, exit and periodically).
    ///
    /// # Errors
    ///
    /// When the snapshot can't be made or written.
    pub(crate) fn snapshot(&self, id: SessionId) -> Result<bool> {
        let Some(h) = self.handle(id) else {
            return Ok(false);
        };
        save(&self.db, id, &h.pty)?;
        Ok(true)
    }

    /// Stops a session: you stop it, so it moves to stopped (from starting it fails), its screen
    /// is saved and its program is killed.
    ///
    /// # Errors
    ///
    /// When the table refuses the move.
    pub(crate) fn stop(&self, id: SessionId) -> Result<SessionStatus> {
        let status = self.status(id)?;
        let step = if status == SessionStatus::Starting {
            Step::new(
                SessionEvent::Crash,
                StatusChangeActor::User,
                "stopped while starting",
            )
            .stop_reason(StopReason::User)
        } else {
            Step::new(SessionEvent::Stop, StatusChangeActor::User, "you stop it")
                .stop_reason(StopReason::User)
        };
        let to = self.apply(id, &step)?;
        self.kill(id);
        Ok(to)
    }

    /// Saves the screen and ends a session's process without a status move (the move was made
    /// already). Its actor then sees it is no longer the session's process and records nothing.
    pub(crate) fn kill(&self, id: SessionId) {
        let Some(h) = locked(&self.actors).remove(&id) else {
            return;
        };
        if let Err(e) = save(&self.db, id, &h.pty) {
            warn!(session = %id, "can't save the screen: {e:#}");
        }
        if let Err(e) = h.pty.kill() {
            warn!(session = %id, "kill failed: {e}");
        }
    }

    /// Heartbeats every session with a process, in one batch.
    ///
    /// # Errors
    ///
    /// When the write fails.
    pub(crate) fn beat(&self, at: UnixMs) -> Result<usize> {
        let handles: Vec<(SessionId, Handle)> = locked(&self.actors)
            .iter()
            .map(|(id, h)| (*id, h.clone()))
            .collect();
        let beats: Vec<Beat> = handles
            .iter()
            .filter(|(_, h)| h.pty.exit_status().is_none())
            .map(|(id, h)| Beat {
                id: *id,
                at,
                last_output: (h.pty.bytes_read() > 0).then(|| {
                    let quiet = i64::try_from(h.pty.quiet_for().as_millis()).unwrap_or(i64::MAX);
                    UnixMs::from_millis(at.as_millis().saturating_sub(quiet))
                }),
            })
            .collect();
        lifecycle::heartbeat(&mut command::lock(&self.db), &beats)?;
        Ok(beats.len())
    }

    /// At daemon stop: saves every live screen, marks every live session interrupted and ends
    /// its process.
    ///
    /// # Errors
    ///
    /// When marking the sessions fails.
    pub(crate) async fn shutdown(&self) -> Result<usize> {
        let ids: Vec<SessionId> = locked(&self.actors).keys().copied().collect();
        let moved = command::run(&self.db, &self.events, &DAEMON, |c| {
            lifecycle::interrupt_live(c, "daemon shutdown", StopReason::Shutdown, now())
        })?;
        for id in ids {
            self.kill(id);
        }
        self.shells.stop_in(|_| true);
        let tasks: Vec<JoinHandle<()>> = locked(&self.tasks).drain(..).collect();
        for task in tasks {
            task.abort();
            let _ended = task.await;
        }
        Ok(moved)
    }
}

/// Every `TAKO_*` variable an agent must not take over from takod, set to nothing: the ones a
/// session gets of its own ([`var::ALL`]) and whatever else takod was started with (`own`), the
/// tokens of the task sources among them. `TAKO_HOME` only says where Tako keeps its files.
fn blanked(own: impl Iterator<Item = OsString>) -> BTreeMap<OsString, OsString> {
    var::ALL
        .iter()
        .map(|&v| v.into())
        .chain(own.filter(|name| {
            name.to_string_lossy().starts_with("TAKO_")
                && name.to_str() != Some(tako_client::paths::HOME_ENV)
        }))
        .map(|name: OsString| (name, OsString::new()))
        .collect()
}

/// Saves `pty`'s screen as the session's snapshot.
fn save(db: &Mutex<Connection>, id: SessionId, pty: &Pty) -> Result<()> {
    let screen = pty.screen();
    let zstd = screen.to_zstd()?;
    let conn = command::lock(db);
    lifecycle::save_snapshot(&conn, id, screen.cols, screen.rows, zstd, now())
}

fn new_token() -> Result<String> {
    let mut bytes = [0u8; tako_proto::token::TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no OS randomness: {e}"))?;
    Ok(tako_proto::token::encode(&bytes))
}

/// Text pasted into the CLI and not yet known to be sent.
struct Typed {
    /// The copies it holds, until Enter is pressed.
    ids: Vec<DeliveryId>,
    /// Its last line, to find it in the input box.
    tail: String,
    /// The screen just before the paste, to tell the box's own frame from an answer.
    before: Vec<String>,
    /// When it was pasted, then when Enter was last pressed.
    at: Instant,
    /// How often Enter was pressed.
    enters: u32,
}

/// One live session's task.
struct SessionActor {
    id: SessionId,
    pty: Arc<Pty>,
    transcript: Tail,
    registry: Arc<Registry>,
    adapter: Option<Arc<Adapter>>,
    seen: Seen,
    /// Output read when the patterns last looked.
    looked_at: u64,
    /// The CLI's session id as last stored.
    captured: Option<String>,
    /// When this process started: urgent messages sent before it wait for its idle prompt.
    started: UnixMs,
    /// The last paste, while it may still need Enter.
    typed: Option<Typed>,
}

impl SessionActor {
    async fn run(mut self) {
        let mut snapshot = tokio::time::interval(self.registry.snapshot_every);
        snapshot.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        snapshot.tick().await;
        let mut deliver = tokio::time::interval(DELIVERY_TICK);
        deliver.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut saved_at = 0;
        let (mut mail_read, mut mail_at) = (u64::MAX, Instant::now());
        let exit = loop {
            tokio::select! {
                exit = self.pty.wait_exit() => break exit,
                _ = snapshot.tick() => {
                    let read = self.pty.bytes_read();
                    if read != saved_at {
                        saved_at = read;
                        if let Err(e) = save(&self.registry.db, self.id, &self.pty) {
                            warn!(session = %self.id, "periodic snapshot failed: {e:#}");
                        }
                    }
                }
                _ = deliver.tick() => {
                    self.read_transcript(false);
                    if let Err(e) = self.watch() {
                        warn!(session = %self.id, "reading the screen failed: {e:#}");
                    }
                    if let Err(e) = self.press_enter() {
                        warn!(session = %self.id, "submitting a message failed: {e:#}");
                    }
                    let read = self.pty.bytes_read();
                    let due = read != mail_read || mail_at.elapsed() >= QUIET_LOOK;
                    if due && !self.typed.as_ref().is_some_and(|t| t.enters == 0) {
                        (mail_read, mail_at) = (read, Instant::now());
                        if let Err(e) = self.deliver() {
                            warn!(session = %self.id, "delivery failed: {e:#}");
                        }
                    }
                }
            }
        };
        let _ = tokio::time::timeout(OUTPUT_GRACE, self.pty.wait_output_done()).await;
        self.read_transcript(true);
        if let Err(e) = self.ended(&exit) {
            warn!(session = %self.id, "recording the exit failed: {e:#}");
        }
    }

    /// Copies what is new in the CLI's transcript; `last` reads it all now (the conversation or
    /// the process is ending).
    fn read_transcript(&mut self, last: bool) {
        let registry = Arc::clone(&self.registry);
        if let Err(e) = self.transcript.poll(&registry.db, &registry.events, last) {
            warn!(session = %self.id, "reading the transcript failed: {e:#}");
        }
        if last {
            self.cut_transcript();
        }
    }

    /// For CLIs with no transcript file: stores the terminal's new text.
    fn cut_transcript(&mut self) {
        let registry = Arc::clone(&self.registry);
        let detector = self.adapter.as_ref().map(|a| &a.detector);
        if let Err(e) = self
            .transcript
            .cut(&registry.db, &registry.events, &self.pty, detector)
        {
            warn!(session = %self.id, "cutting the transcript failed: {e:#}");
        }
    }

    /// Reads the screen with the adapter's patterns: the session id as soon as it shows, and
    /// idle, permission or clear once output has settled.
    fn watch(&mut self) -> Result<()> {
        let Some(adapter) = self.adapter.clone() else {
            return Ok(());
        };
        let read = self.pty.bytes_read();
        if read == self.looked_at {
            return Ok(());
        }
        let lines = self.pty.visible_text();
        if adapter.strategy == ResumeStrategy::Capture
            && let Some(token) = adapter.detector.capture(&lines)
            && self.captured.as_ref() != Some(&token)
        {
            self.registry.captured(self.id, &token)?;
            self.captured = Some(token);
        }
        if self.pty.quiet_for() < SETTLE {
            return Ok(());
        }
        self.looked_at = read;
        match adapter.detector.look(&lines, &mut self.seen) {
            Some(Detection::Idle) => {
                self.cut_transcript();
                self.registry.idle_matched(self.id)?;
            }
            Some(Detection::Permission { prompt }) => {
                let context: Vec<&str> = lines
                    .iter()
                    .map(|l| l.trim_end())
                    .filter(|l| !l.trim().is_empty())
                    .collect();
                let context = context[context.len().saturating_sub(PROMPT_CONTEXT)..].join("\n");
                self.registry
                    .permission_matched(self.id, &prompt, context)?;
            }
            Some(Detection::Clear) => {
                self.read_transcript(true);
                if let Some(next) = self.registry.cleared(self.id, &self.pty)? {
                    self.id = next;
                    // The cleared conversation's transcript ends here; the next tab reads its own.
                    let tail = Tail::open(&command::lock(&self.registry.db), next, Some(&adapter));
                    match tail {
                        Ok(t) => self.transcript = t,
                        Err(e) => warn!(session = %next, "can't read the transcript: {e:#}"),
                    }
                    // Keep `captured`: the old CLI id is still on screen and must not
                    // become the new tab's resume token. A new id printed later still is.
                    // Look again at once: the next tab may already be at its idle prompt.
                    self.looked_at = 0;
                }
            }
            None => {}
        }
        Ok(())
    }

    /// Submits the last paste: Enter once the CLI has taken it in, and again while the text
    /// still sits in its input box.
    fn press_enter(&mut self) -> Result<()> {
        let Some(typed) = &mut self.typed else {
            return Ok(());
        };
        if typed.enters == 0 {
            if typed.at.elapsed() < ENTER_AFTER {
                return Ok(());
            }
            let sent = self.pty.write_input(b"\r").map_err(anyhow::Error::from);
            let ids = std::mem::take(&mut typed.ids);
            if sent.is_ok() {
                typed.enters = 1;
                typed.at = Instant::now();
            } else {
                self.typed = None;
            }
            self.pasted(&ids, sent.as_ref().err())?;
            sent?;
            return self
                .registry
                .wake(self.id, StatusChangeActor::Daemon, "message delivered");
        }
        if typed.at.elapsed() < ENTER_AGAIN || self.pty.quiet_for() < SETTLE {
            return Ok(());
        }
        let unsent = self.adapter.as_ref().is_some_and(|a| {
            a.detector
                .holds(&typed.before, &self.pty.visible_text(), &typed.tail)
        });
        if unsent && typed.enters < MAX_ENTERS {
            typed.enters += 1;
            typed.at = Instant::now();
            self.pty.write_input(b"\r")?;
        } else {
            self.typed = None;
        }
        Ok(())
    }

    /// Records how typing the copies `ids` went.
    fn pasted(&self, ids: &[DeliveryId], error: Option<&anyhow::Error>) -> Result<()> {
        let (event, error) = match error {
            None => (DeliveryEvent::Pasted, None),
            Some(e) => (DeliveryEvent::Fail, Some(e.to_string())),
        };
        command::run(&self.registry.db, &self.registry.events, &DAEMON, |c| {
            Ok(((), deliver::mark(c, ids, event, error.as_deref())?))
        })
    }

    /// Types this session's pending messages that their lane allows now ([`lanes::pick`]):
    /// urgent ones at once (interrupting a busy agent), the rest in one batch at a quiet idle
    /// prompt. Each copy moves queued, pasting, delivered in the database.
    fn deliver(&mut self) -> Result<()> {
        // One cheap look first: this runs every tick for every live session.
        let (status, any): (String, bool) = command::lock(&self.registry.db)
            .prepare_cached(
                "SELECT s.status, EXISTS (SELECT 1 FROM delivery d
                   WHERE d.recipient_session_id = s.id AND d.state IN ('queued', 'pasting'))
                 FROM agent_session s WHERE s.id = ?1",
            )?
            .query_row([self.id.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let status: SessionStatus = status.parse()?;
        if !any || !matches!(status, SessionStatus::Running | SessionStatus::Idle) {
            return Ok(());
        }
        let pending = deliver::pending(&command::lock(&self.registry.db), self.id)?;
        let Some(batch) = lanes::pick(
            &pending,
            status == SessionStatus::Idle,
            self.pty.quiet_for(),
            self.started,
        ) else {
            return Ok(());
        };
        let ids: Vec<_> = batch.items.iter().map(|p| p.id).collect();
        command::run(&self.registry.db, &self.registry.events, &DAEMON, |c| {
            Ok(((), deliver::mark(c, &ids, DeliveryEvent::Paste, None)?))
        })?;
        let text = lanes::text(&batch.items);
        let before = self.pty.visible_text();
        let typed = (|| {
            if batch.interrupt
                && let Some(keys) = self.adapter.as_ref().map(|a| a.interrupt.as_slice())
                && !keys.is_empty()
            {
                self.pty.write_input(keys)?;
            }
            self.pty.paste(&text)
        })()
        .map_err(anyhow::Error::from);
        if let Err(e) = typed {
            self.pasted(&ids, Some(&e))?;
            return Err(e);
        }
        self.typed = Some(Typed {
            ids,
            tail: text.lines().last().unwrap_or_default().trim().to_owned(),
            before,
            at: Instant::now(),
            enters: 0,
        });
        Ok(())
    }

    /// The program ended on its own: saves its screen and, if the session was still live, moves
    /// it to stopped (a clean exit) or failed. A process that was killed (or replaced by a
    /// relaunch) is no longer in the registry: its session was moved already.
    fn ended(&self, exit: &tako_pty::Exit) -> Result<()> {
        let ours = {
            let mut actors = locked(&self.registry.actors);
            let ours = actors
                .get(&self.id)
                .is_some_and(|h| Arc::ptr_eq(&h.pty, &self.pty));
            if ours {
                actors.remove(&self.id);
            }
            ours
        };
        if !ours {
            return Ok(());
        }
        save(&self.registry.db, self.id, &self.pty).context("saving the last screen")?;
        let status = self.registry.status(self.id)?;
        if !lifecycle::is_live(status) {
            return Ok(());
        }
        let step = if exit.success() {
            Step::new(SessionEvent::Stop, StatusChangeActor::Daemon, "it exits")
                .stop_reason(StopReason::Exited)
        } else {
            let reason = match &exit.signal {
                Some(signal) => format!("crashed ({signal})"),
                None => format!("exited with code {}", exit.code),
            };
            Step {
                event: SessionEvent::Crash,
                actor: StatusChangeActor::Daemon,
                reason: Some(reason),
                stop_reason: Some(StopReason::Crash),
            }
        };
        self.registry.apply(self.id, &step)?;
        Ok(())
    }
}

/// Turns failure timers into `failed` moves: no heartbeat for `after` and no process.
pub(crate) struct FailureWatch {
    pub(crate) registry: Arc<Registry>,
    pub(crate) after: Duration,
}

impl crate::reactor::Reactor for FailureWatch {
    fn name(&self) -> &'static str {
        "session.failure_watch"
    }

    fn handles(&self, _action: &str) -> bool {
        false
    }

    fn handle(
        &mut self,
        _conn: &Connection,
        _event: &tako_proto::methods::ActivityEntry,
    ) -> Result<Vec<Change>> {
        Ok(Vec::new())
    }

    fn timers(&self, conn: &Connection) -> Result<Vec<crate::timer::Timer>> {
        lifecycle::failure_timers(conn, self.after)
    }

    fn on_timer(
        &mut self,
        conn: &Connection,
        timer: &crate::timer::Timer,
        now: UnixMs,
    ) -> Result<Vec<Change>> {
        let id: SessionId = timer.key.parse()?;
        let alive = self.registry.has_process(id);
        match lifecycle::judge(conn, id, now, self.after, alive)? {
            lifecycle::Verdict::Fine => Ok(Vec::new()),
            lifecycle::Verdict::Alive => {
                lifecycle::touch(conn, id, |s| s.last_heartbeat_at = Some(now))?;
                Ok(Vec::new())
            }
            lifecycle::Verdict::Failed => {
                let step = Step::new(
                    SessionEvent::Crash,
                    StatusChangeActor::Daemon,
                    "no heartbeat and no process",
                )
                .stop_reason(StopReason::Crash);
                Ok(lifecycle::transition(conn, id, &step, now)?.1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_agent_gets_none_of_takods_own_variables() {
        let own = ["TAKO_SLACK_TOKEN", "TAKO_TOKEN", "TAKO_HOME", "PATH"];
        let vars = blanked(own.into_iter().map(OsString::from));
        let set = |name: &str| vars.get(std::ffi::OsStr::new(name));
        for name in var::ALL.iter().chain(&["TAKO_SLACK_TOKEN"]) {
            assert_eq!(set(name), Some(&OsString::new()), "{name}");
        }
        assert_eq!((set("TAKO_HOME"), set("PATH")), (None, None));
    }
}
