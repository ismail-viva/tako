//! Runs one program in a pseudo-terminal (portable-pty: a Unix PTY, ConPTY on
//! Windows) and keeps its screen in a [`Grid`].
//!
//! A reader thread feeds the grid and, while clients are attached, sends a
//! damage [`Update`] after each read. A waiter thread records the exit.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};
use tokio::sync::{broadcast, watch};

use crate::PtyError;
use crate::grid::Grid;
use crate::snapshot::{Screen, Update};

/// Updates a client may fall behind by before it is told it lagged (and
/// should [`Pty::attach`] again for a fresh screen).
const UPDATE_BUFFER: usize = 256;
/// Read buffer for program output.
const READ_BUFFER: usize = 64 * 1024;

/// What to run and how.
#[derive(Clone, Debug)]
pub struct SpawnSpec {
    /// Program and arguments, run directly (never through a shell).
    pub argv: Vec<OsString>,
    /// Variables added to (or replacing) the inherited environment. `TERM`
    /// defaults to `xterm-256color` and `COLORTERM` to `truecolor`.
    pub env: Vec<(OsString, OsString)>,
    /// Working directory.
    pub cwd: PathBuf,
    /// Columns.
    pub cols: u16,
    /// Visible lines.
    pub rows: u16,
    /// Lines of scrollback (the `terminal.scrollback` setting).
    pub scrollback: usize,
}

/// How the program ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Exit {
    /// Exit code (1 when a signal ended it).
    pub code: u32,
    /// The signal that ended it, on Unix.
    pub signal: Option<String>,
}

impl Exit {
    /// Exit code 0 and no signal.
    pub fn success(&self) -> bool {
        self.code == 0 && self.signal.is_none()
    }
}

/// State the reader thread shares with the handle.
struct Shared {
    grid: Mutex<Grid>,
    writer: Mutex<Box<dyn Write + Send>>,
    updates: broadcast::Sender<Arc<Update>>,
    started: Instant,
    /// Milliseconds after `started` of the last output; 0 for none yet.
    last_output_ms: AtomicU64,
    bytes_read: AtomicU64,
}

impl Shared {
    fn grid(&self) -> MutexGuard<'_, Grid> {
        self.grid.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, bytes: &[u8]) -> Result<(), PtyError> {
        let mut writer = self.writer.lock().unwrap_or_else(PoisonError::into_inner);
        writer.write_all(bytes)?;
        writer.flush()?;
        Ok(())
    }
}

/// A running program in a PTY. Dropping it kills the program.
pub struct Pty {
    shared: Arc<Shared>,
    master: Mutex<Box<dyn MasterPty + Send>>,
    killer: Mutex<Box<dyn ChildKiller + Send + Sync>>,
    pid: Option<u32>,
    exit: watch::Receiver<Option<Exit>>,
    output_done: watch::Receiver<bool>,
}

impl Pty {
    /// Starts `spec.argv` in a new PTY.
    pub fn spawn(spec: SpawnSpec) -> Result<Self, PtyError> {
        let program = spec
            .argv
            .first()
            .ok_or(PtyError::EmptyArgv)?
            .to_string_lossy()
            .into_owned();
        let grid = Grid::new(spec.cols, spec.rows, spec.scrollback);
        let size = PtySize {
            rows: grid.rows(),
            cols: grid.cols(),
            pixel_width: 0,
            pixel_height: 0,
        };
        let pair = native_pty_system()
            .openpty(size)
            .map_err(|err| PtyError::Open(format!("{err:#}")))?;

        let mut command = CommandBuilder::from_argv(spec.argv);
        command.env("TERM", "xterm-256color");
        command.env("COLORTERM", "truecolor");
        for (key, value) in spec.env {
            command.env(key, value);
        }
        command.cwd(spec.cwd);
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|err| PtyError::Spawn {
                program,
                reason: format!("{err:#}"),
            })?;
        // The child holds the only slave handle now, so the reader sees end
        // of file once it (and anything it started) closes the terminal.
        drop(pair.slave);

        let reader = pair.master.try_clone_reader().map_err(open_err)?;
        let writer = pair.master.take_writer().map_err(open_err)?;
        let shared = Arc::new(Shared {
            grid: Mutex::new(grid),
            writer: Mutex::new(writer),
            updates: broadcast::channel(UPDATE_BUFFER).0,
            started: Instant::now(),
            last_output_ms: AtomicU64::new(0),
            bytes_read: AtomicU64::new(0),
        });

        let pid = child.process_id();
        let killer = child.clone_killer();
        let (exit_tx, exit) = watch::channel(None);
        let (done_tx, output_done) = watch::channel(false);

        std::thread::Builder::new()
            .name("pty-wait".into())
            .spawn(move || {
                let exit = match child.wait() {
                    Ok(status) => Exit {
                        code: status.exit_code(),
                        signal: status.signal().map(str::to_owned),
                    },
                    Err(_) => Exit {
                        code: 1,
                        signal: None,
                    },
                };
                exit_tx.send_replace(Some(exit));
            })?;

        let reader_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("pty-read".into())
            .spawn(move || read_loop(reader, &reader_shared, &done_tx))?;

        Ok(Self {
            shared,
            master: Mutex::new(pair.master),
            killer: Mutex::new(killer),
            pid,
            exit,
            output_done,
        })
    }

    /// The program's process id, when the platform reports one.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    /// Sends input bytes (keys) to the program.
    pub fn write_input(&self, bytes: &[u8]) -> Result<(), PtyError> {
        self.shared.write(bytes)
    }

    /// Pastes text, bracketed when the program asked for it.
    pub fn paste(&self, text: &str) -> Result<(), PtyError> {
        let bytes = self.shared.grid().paste_bytes(text);
        self.shared.write(&bytes)
    }

    /// Resizes the PTY (the program gets SIGWINCH) and the grid.
    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), PtyError> {
        let mut grid = self.shared.grid();
        grid.resize(cols, rows);
        let size = PtySize {
            rows: grid.rows(),
            cols: grid.cols(),
            pixel_width: 0,
            pixel_height: 0,
        };
        self.master
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .resize(size)
            .map_err(|err| PtyError::Resize(format!("{err:#}")))?;
        if self.shared.updates.receiver_count() > 0 {
            let update = grid.take_update();
            let _ = self.shared.updates.send(Arc::new(update));
        }
        Ok(())
    }

    /// A copy of the screen and scrollback.
    pub fn screen(&self) -> Screen {
        self.shared.grid().screen()
    }

    /// The visible lines as plain text, without copying the scrollback.
    pub fn visible_text(&self) -> Vec<String> {
        self.shared.grid().visible_text()
    }

    /// The screen as a zstd snapshot for `terminal_snapshot.grid_zstd`.
    pub fn snapshot(&self) -> Result<Vec<u8>, PtyError> {
        self.screen().to_zstd()
    }

    /// The current screen and a stream of every change after it, with no gap
    /// between the two. A receiver that lags should attach again.
    pub fn attach(&self) -> (Screen, broadcast::Receiver<Arc<Update>>) {
        let mut grid = self.shared.grid();
        grid.clear_damage();
        (grid.screen(), self.shared.updates.subscribe())
    }

    /// How long the program has printed nothing (since it started, if it
    /// never printed). The queued lane delivers input once this is long enough.
    pub fn quiet_for(&self) -> Duration {
        let last = self.shared.last_output_ms.load(Ordering::Acquire);
        self.shared
            .started
            .elapsed()
            .saturating_sub(Duration::from_millis(last))
    }

    /// Bytes of output read so far.
    pub fn bytes_read(&self) -> u64 {
        self.shared.bytes_read.load(Ordering::Acquire)
    }

    /// How the program ended, once it has.
    pub fn exit_status(&self) -> Option<Exit> {
        self.exit.borrow().clone()
    }

    /// Waits for the program to end.
    pub async fn wait_exit(&self) -> Exit {
        let mut exit = self.exit.clone();
        match exit.wait_for(Option::is_some).await {
            Ok(status) => status.clone().unwrap_or(Exit {
                code: 1,
                signal: None,
            }),
            // The waiter thread always sends before it ends; a closed channel
            // without a value means it could not wait.
            Err(_) => Exit {
                code: 1,
                signal: None,
            },
        }
    }

    /// Waits until all output is read (the terminal closed).
    pub async fn wait_output_done(&self) {
        let mut done = self.output_done.clone();
        let _ = done.wait_for(|done| *done).await;
    }

    /// Kills the program. Killing one that already ended is not an error.
    pub fn kill(&self) -> Result<(), PtyError> {
        if self.exit_status().is_some() {
            return Ok(());
        }
        let result = self
            .killer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .kill();
        // portable-pty 0.9's Windows killer reports TerminateProcess the wrong
        // way round (an error with a stale last-error code when it worked, Ok
        // when it failed), so its answer means nothing there; the waiter
        // thread still records the exit.
        if cfg!(windows) {
            return Ok(());
        }
        match result {
            Ok(()) => Ok(()),
            Err(_) if self.exit_status().is_some() => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

fn read_loop(mut reader: Box<dyn Read + Send>, shared: &Shared, done: &watch::Sender<bool>) {
    let mut buffer = vec![0_u8; READ_BUFFER];
    loop {
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            // EIO on Linux once the child side closes; any other error ends
            // the stream too.
            Err(_) => break,
        };
        let chunk = buffer.get(..read).unwrap_or_default();
        let replies = {
            let mut grid = shared.grid();
            grid.advance(chunk);
            if shared.updates.receiver_count() > 0 {
                let update = grid.take_update();
                let _ = shared.updates.send(Arc::new(update));
            } else {
                grid.clear_damage();
            }
            grid.take_replies()
        };
        let now = u64::try_from(shared.started.elapsed().as_millis())
            .unwrap_or(u64::MAX)
            .max(1);
        shared.last_output_ms.store(now, Ordering::Release);
        shared
            .bytes_read
            .fetch_add(u64::try_from(read).unwrap_or(u64::MAX), Ordering::AcqRel);
        if !replies.is_empty() {
            // The program may have gone; its answer is then not needed.
            let _ = shared.write(&replies);
        }
    }
    done.send_replace(true);
}

fn open_err(err: impl std::fmt::Display) -> PtyError {
    PtyError::Open(err.to_string())
}
