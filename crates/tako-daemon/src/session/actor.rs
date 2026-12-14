//! Session actors: each live session is one tokio task that owns its [`Pty`] (and with it the
//! terminal parser), a transcript reader stub (step 3.4) and a delivery queue. The task watches
//! for the program's exit, saves the screen periodically and delivers queued lines once the
//! session is idle. The [`Registry`] holds every actor and does what clients ask: start, input,
//! resize, stop, heartbeats in batches and the shutdown that marks sessions interrupted.
//!
//! Locks: the actor map is never held while the database is locked, so the failure watch (which
//! asks [`Registry::has_process`] under the database lock) can't deadlock with it.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use rusqlite::Connection;
use tako_core::UnixMs;
use tako_core::ids::SessionId;
use tako_core::machine::session::SessionEvent;
use tako_core::status::{SessionStatus, StatusChangeActor, StopReason};
use tako_db::repo::{self, session::AgentSession};
use tako_pty::{Pty, SpawnSpec};
use tokio::task::JoinHandle;
use tracing::{info, warn};

use super::lifecycle::{self, Beat, NewSession, Step};
use crate::bus::Bus;
use crate::command::{self, Actor, Change};
use crate::lifecycle::now;

/// How often a live session's screen is saved when it changed.
pub(crate) const SNAPSHOT_EVERY: Duration = Duration::from_secs(30);
/// How often an actor looks at its delivery queue.
const DELIVERY_TICK: Duration = Duration::from_millis(200);
/// How long an exited program's last output may take to arrive.
const OUTPUT_GRACE: Duration = Duration::from_secs(2);

/// How to run a session's program.
#[derive(Debug, Clone)]
pub(crate) struct Launch {
    /// Program and arguments (never a shell).
    pub(crate) argv: Vec<OsString>,
    /// Extra environment; `TAKO_SESSION` and `TAKO_TOKEN` are added.
    pub(crate) env: Vec<(OsString, OsString)>,
    /// Working directory.
    pub(crate) cwd: PathBuf,
    /// Lines of scrollback.
    pub(crate) scrollback: usize,
}

/// One live session as the registry sees it.
#[derive(Clone)]
struct Handle {
    pty: Arc<Pty>,
    queue: Arc<Mutex<VecDeque<String>>>,
}

/// The daemon's sessions.
pub(crate) struct Registry {
    db: Arc<Mutex<Connection>>,
    events: Bus,
    actors: Mutex<HashMap<SessionId, Handle>>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
    snapshot_every: Duration,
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
        }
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
    /// `daemon_start` from interrupted) with a fresh token. Step 3.5 adds the CLI's resume.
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
        let mut env = launch.env.clone();
        env.push(("TAKO_SESSION".into(), id.to_string().into()));
        env.push(("TAKO_TOKEN".into(), token.into()));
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
            queue: Arc::default(),
        };
        locked(&self.actors).insert(id, handle.clone());
        let actor = SessionActor {
            id,
            pty,
            queue: handle.queue,
            transcript: TranscriptStub,
            registry: Arc::clone(self),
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
        self.wake(id, StatusChangeActor::User, "input")
    }

    /// Moves an idle session to running.
    fn wake(&self, id: SessionId, actor: StatusChangeActor, reason: &str) -> Result<()> {
        if self.status(id)? == SessionStatus::Idle {
            self.apply(id, &Step::new(SessionEvent::Input, actor, reason))?;
        }
        Ok(())
    }

    /// Queues a line for delivery once the session is idle.
    ///
    /// # Errors
    ///
    /// When the session has no process.
    pub(crate) fn enqueue(&self, id: SessionId, text: String) -> Result<()> {
        locked(&self.require(id)?.queue).push_back(text);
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
        let tasks: Vec<JoinHandle<()>> = locked(&self.tasks).drain(..).collect();
        for task in tasks {
            task.abort();
            let _ended = task.await;
        }
        Ok(moved)
    }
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

/// Reads the CLI's transcript into `transcript_entry`; step 3.4 fills it in.
struct TranscriptStub;

impl TranscriptStub {
    #[expect(clippy::unused_self, reason = "step 3.4 reads the transcript here")]
    fn poll(&self) {}
}

/// One live session's task.
struct SessionActor {
    id: SessionId,
    pty: Arc<Pty>,
    queue: Arc<Mutex<VecDeque<String>>>,
    transcript: TranscriptStub,
    registry: Arc<Registry>,
}

impl SessionActor {
    async fn run(self) {
        let mut snapshot = tokio::time::interval(self.registry.snapshot_every);
        snapshot.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        snapshot.tick().await;
        let mut deliver = tokio::time::interval(DELIVERY_TICK);
        deliver.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut saved_at = 0;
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
                    self.transcript.poll();
                    if let Err(e) = self.deliver() {
                        warn!(session = %self.id, "delivery failed: {e:#}");
                    }
                }
            }
        };
        let _ = tokio::time::timeout(OUTPUT_GRACE, self.pty.wait_output_done()).await;
        if let Err(e) = self.ended(&exit) {
            warn!(session = %self.id, "recording the exit failed: {e:#}");
        }
    }

    /// Delivers the next queued line once the session is idle.
    fn deliver(&self) -> Result<()> {
        if locked(&self.queue).is_empty() || self.registry.status(self.id)? != SessionStatus::Idle {
            return Ok(());
        }
        let Some(line) = locked(&self.queue).pop_front() else {
            return Ok(());
        };
        self.pty.paste(&line)?;
        self.pty.write_input(b"\r")?;
        self.registry
            .wake(self.id, StatusChangeActor::Daemon, "queued message")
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
