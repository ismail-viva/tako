//! Tako PTY host and terminal grid (build step 3.1).
//!
//! [`Pty::spawn`] runs a program from an argv list (never through a shell)
//! in a pseudo-terminal and parses its output into a [`Grid`]: resize, input,
//! bracketed paste, output-quiet tracking, zstd screen snapshots and a damage
//! stream for attached clients.

mod grid;
mod host;
mod snapshot;

pub use grid::Grid;
pub use host::{Exit, Pty, SpawnSpec};
pub use snapshot::{Color, Cursor, Line, MAX_HISTORY, Modes, Mouse, Screen, Span, Style, Update};

/// What can go wrong running a program in a PTY.
#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    /// The argv list was empty.
    #[error("no program to run")]
    EmptyArgv,
    /// The system would not open a PTY.
    #[error("open a PTY: {0}")]
    Open(String),
    /// The program could not be started.
    #[error("start {program}: {reason}")]
    Spawn {
        /// argv\[0\].
        program: String,
        /// Why.
        reason: String,
    },
    /// The PTY would not resize.
    #[error("resize the PTY: {0}")]
    Resize(String),
    /// Reading or writing the PTY, or starting a thread, failed.
    #[error("PTY I/O: {0}")]
    Io(#[from] std::io::Error),
    /// A snapshot could not be written or read.
    #[error("terminal snapshot: {0}")]
    Snapshot(String),
}
