//! takod, the Tako daemon: commands, outbox, event bus, reactors and sessions.
//!
//! Step 2.1: the process and its lifecycle. takod runs once per user (an exclusive lock),
//! records each start in `daemon_instance`, heartbeats there, and on SIGINT, SIGTERM or Ctrl-C
//! (and on Windows a console close or system shutdown) records a clean stop. A start after a
//! daemon that never recorded its stop is reported as a crash.
//!
//! Once ready it prints one line to stdout: `ready pid=<pid> instance=<id> previous=<none |
//! clean:<id> | crash:<id>> socket=<address>` (the address runs to the end of the line). With `--exit-on-stdin-close` it also stops cleanly when stdin
//! closes, so a supervisor (or a test) can stop it on every OS without signals.
//!
//! Step 2.2: before "ready" it listens for JSON-RPC clients on its socket (see `rpc`), and
//! stops listening (removing the socket) on the way out.

mod approvals;
mod auth;
mod bus;
mod checks;
mod command;
mod commands;
mod detect;
mod lifecycle;
mod messaging;
mod notifier;
mod orchestrator;
mod prune;
mod reactor;
mod rpc;
mod session;
mod timer;

use std::io::{Read as _, Write as _};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result};
use tako_config::lookup::{self, Context};
use tracing::{error, info, warn};
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

use crate::lifecycle::{Identity, LockError, Previous};
use tako_client::launch::{EXIT_EARLIER_DATABASE, EXIT_LOCKED};
use tako_client::paths::Paths;
use tako_db::DbError;

/// Daily log files kept.
const LOG_FILES_KEPT: usize = 14;

/// Name and version of this binary, for `--version` style output.
fn banner() -> String {
    format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION"))
}

fn main() -> ExitCode {
    let mut exit_on_stdin_close = false;
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--version" | "-V" => {
                println!("{}", banner());
                return ExitCode::SUCCESS;
            }
            "--exit-on-stdin-close" => exit_on_stdin_close = true,
            other => {
                eprintln!("takod: unknown argument {other:?}");
                return ExitCode::from(2);
            }
        }
    }
    match run(exit_on_stdin_close) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            if let Some(lock) = e.downcast_ref::<LockError>() {
                eprintln!("takod: {lock}");
                return ExitCode::from(EXIT_LOCKED);
            }
            error!("takod failed: {e:#}");
            eprintln!("takod: {e:#}");
            match e.downcast_ref::<DbError>() {
                Some(DbError::EarlierBuild { .. }) => ExitCode::from(EXIT_EARLIER_DATABASE),
                _ => ExitCode::FAILURE,
            }
        }
    }
}

fn run(exit_on_stdin_close: bool) -> Result<()> {
    let paths = Paths::detect()?;
    paths.create()?;
    let _lock = lifecycle::acquire_lock(&paths.lock(), &paths.pid())?;
    // A fresh start: the app may connect again.
    let _absent = std::fs::remove_file(paths.stopped_marker());
    let _log_guard = init_logs(&paths)?;

    let conn = tako_db::open(&paths.db()).context("opening the database")?;
    let seeded = tako_db::seed::seed_builtins(&conn).context("seeding built-ins")?;
    let me = Identity {
        hostname: gethostname::gethostname().to_string_lossy().into_owned(),
        pid: std::process::id(),
        version: env!("CARGO_PKG_VERSION").into(),
        socket: paths.socket.clone(),
    };
    let started = lifecycle::start(&conn, &me, lifecycle::now())?;
    match started.previous {
        Previous::Crash(id) => warn!(previous = %id, "the previous daemon did not stop cleanly"),
        Previous::Clean(_) | Previous::First => {}
    }
    let every = lookup::get(&conn, "session.heartbeat_seconds", Context::default())
        .ok()
        .and_then(|r| r.value.as_u64())
        .unwrap_or(5);
    let failed_after = lookup::get(&conn, "session.failed_after_seconds", Context::default())
        .ok()
        .and_then(|r| r.value.as_u64())
        .unwrap_or(30);
    info!(instance = %started.id, pid = me.pid, seeded, data = %paths.data_dir.display(), "takod started");
    let db = Arc::new(Mutex::new(conn));
    let events = bus::new(bus::CAPACITY);
    // No session has a process yet: any left live (by a crash, or a stop that couldn't record
    // them) is interrupted, and pending permission prompts are stale.
    let crashed = matches!(started.previous, Previous::Crash(_));
    let recovered = command::run(&db, &events, &command::Actor::daemon(), |c| {
        session::recovery::recover(c, crashed, lifecycle::now())
    })?;
    if recovered.interrupted > 0 || recovered.stale > 0 {
        warn!(
            interrupted = recovered.interrupted,
            stale = recovered.stale,
            "recovered sessions left live by the previous daemon"
        );
    }
    let policy = session::recovery::Policy::read(&command::lock(&db));
    let sessions = Arc::new(
        session::actor::Registry::new(
            Arc::clone(&db),
            events.clone(),
            session::actor::SNAPSHOT_EVERY,
        )
        .with_socket(paths.socket.clone()),
    );
    let shared = rpc::Shared {
        db,
        events,
        stop: Arc::default(),
        user_token_hash: write_user_token(&paths.user_token())?.into(),
        sessions: Arc::clone(&sessions),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .enable_io()
        .build()?;
    let reason = runtime.block_on(async {
        // Handlers go in before "ready", so a signal sent right after it is never lost.
        let mut signals = Signals::install()?;
        let stdin = stdin_closed(exit_on_stdin_close);
        let listener = rpc::listen(&paths.socket)?;
        let server = tokio::spawn(rpc::serve(listener, shared.clone()));
        let checking = shared.clone();
        // In the background, so a slow path never holds back "ready".
        drop(tokio::task::spawn_blocking(move || {
            if let Err(e) = commands::workspace::check_paths(&checking.db, &checking.events) {
                warn!("checking workspace paths failed: {e:#}");
            }
        }));
        let reactors = tokio::spawn(reactor::drive(
            reactor::Runner::new(vec![
                Box::new(notifier::Notifier),
                Box::new(messaging::deliver::Escalate {
                    after: messaging::deliver::ESCALATE_AFTER,
                }),
                Box::new(orchestrator::watch::Watch::default()),
                Box::new(session::actor::FailureWatch {
                    registry: Arc::clone(&sessions),
                    after: Duration::from_secs(failed_after.max(1)),
                }),
            ]),
            std::sync::Arc::clone(&shared.db),
            shared.events.clone(),
        ));
        // After "ready", so a slow CLI never holds it back.
        let resuming = policy.on_start.then(|| {
            tokio::spawn(session::recovery::resume_interrupted(
                Arc::clone(&sessions),
                policy,
            ))
        });
        {
            let mut out = std::io::stdout().lock();
            writeln!(
                out,
                "ready pid={} instance={} previous={} socket={}",
                me.pid, started.id, started.previous, paths.socket
            )?;
            out.flush()?;
        }
        let old = shared.clone();
        let pruning = tokio::spawn(async move {
            let mut every = tokio::time::interval(prune::EVERY);
            loop {
                every.tick().await;
                let db = Arc::clone(&old.db);
                if let Err(e) = tokio::task::spawn_blocking(move || prune::run(&db)).await {
                    warn!("prune: {e}");
                }
            }
        });
        let intake = tokio::spawn(orchestrator::intake::run(
            Arc::clone(&sessions),
            shared.events.clone(),
        ));
        // Worktrees go under ~/.tako/wt (step 3.6); with TAKO_HOME, under it.
        let worktrees = std::env::var_os("TAKO_HOME")
            .map(|home| tako_git::worktree::Layout::new(std::path::PathBuf::from(home).join("wt")))
            .or_else(tako_git::worktree::Layout::under_home)
            .unwrap_or_else(|| tako_git::worktree::Layout::new(paths.data_dir.join("wt")));
        let queue = tokio::spawn(orchestrator::queue::run(
            Arc::clone(&sessions),
            shared.events.clone(),
            worktrees,
        ));
        let mut tick = tokio::time::interval(Duration::from_secs(every.max(1)));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        tokio::pin!(stdin);
        let reason = loop {
            tokio::select! {
                () = &mut stdin => break "stdin closed",
                reason = signals.recv() => break reason,
                () = shared.stop.notified() => break "daemon.stop",
                _ = tick.tick() => {
                    let at = lifecycle::now();
                    let beat = lifecycle::heartbeat(&command::lock(&shared.db), started.id, at);
                    if let Err(e) = beat {
                        warn!("heartbeat failed: {e:#}");
                    }
                    if let Err(e) = sessions.beat(at) {
                        warn!("session heartbeats failed: {e:#}");
                    }
                    let _receivers = shared.events.send(bus::Event::Heartbeat(at));
                }
            }
        };
        // Give the `daemon.stop` caller's answer a moment to go out before the connections close.
        if reason == "daemon.stop" {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        // Written before the socket closes, so a client that sees the drop finds it and knows
        // the stop was deliberate (not a crash) and leaves takod stopped.
        if let Err(e) = std::fs::write(paths.stopped_marker(), reason) {
            warn!("can't write the stopped marker: {e}");
        }
        server.abort();
        reactors.abort();
        intake.abort();
        queue.abort();
        pruning.abort();
        if let Some(resuming) = resuming {
            resuming.abort();
            let _stopped = resuming.await;
        }
        match sessions.shutdown().await {
            Ok(0) => {}
            Ok(n) => info!(sessions = n, "marked live sessions interrupted"),
            Err(e) => warn!("marking sessions interrupted failed: {e:#}"),
        }
        let _stopped = server.await;
        let _stopped = reactors.await;
        Ok::<_, anyhow::Error>(reason)
    })?;
    rpc::remove_socket(&paths.socket);
    lifecycle::stop(&command::lock(&shared.db), started.id, lifecycle::now())?;
    info!(instance = %started.id, reason, "takod stopped cleanly");
    Ok(())
}

/// Writes a fresh user token, readable only by the user (the data dir is private too), and
/// answers its hash. A new one each start, so a token copied earlier stops working.
fn write_user_token(path: &std::path::Path) -> Result<String> {
    let mut bytes = [0u8; tako_proto::token::TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no OS randomness: {e}"))?;
    let token = tako_proto::token::encode(&bytes);
    // A new file renamed over the old one: never follows a planted symlink or keeps an old
    // file's looser mode, and clients never read half a token.
    let fresh = path.with_extension("token.new");
    let _stale = std::fs::remove_file(&fresh);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(&fresh)
        .and_then(|mut f| f.write_all(token.as_bytes()))
        .and_then(|()| std::fs::rename(&fresh, path))
        .with_context(|| format!("writing {}", path.display()))?;
    Ok(tako_proto::token::hash(&token))
}

/// Resolves when stdin closes, if asked to watch it; otherwise never.
async fn stdin_closed(watch: bool) {
    if !watch {
        return std::future::pending().await;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut sink = [0u8; 256];
        let mut stdin = std::io::stdin();
        while matches!(stdin.read(&mut sink), Ok(n) if n > 0) {}
        let _closed = tx.send(());
    });
    let _sent = rx.await;
}

/// The OS stop signals, registered up front.
#[cfg(unix)]
struct Signals {
    term: tokio::signal::unix::Signal,
    int: tokio::signal::unix::Signal,
    hup: tokio::signal::unix::Signal,
}

#[cfg(unix)]
impl Signals {
    fn install() -> Result<Self> {
        use tokio::signal::unix::{SignalKind, signal};
        Ok(Self {
            term: signal(SignalKind::terminate())?,
            int: signal(SignalKind::interrupt())?,
            hup: signal(SignalKind::hangup())?,
        })
    }

    async fn recv(&mut self) -> &'static str {
        tokio::select! {
            _ = self.term.recv() => "SIGTERM",
            _ = self.int.recv() => "SIGINT",
            _ = self.hup.recv() => "SIGHUP",
        }
    }
}

/// The OS stop signals, registered up front.
#[cfg(windows)]
struct Signals {
    c: tokio::signal::windows::CtrlC,
    brk: tokio::signal::windows::CtrlBreak,
    close: tokio::signal::windows::CtrlClose,
    shutdown: tokio::signal::windows::CtrlShutdown,
    logoff: tokio::signal::windows::CtrlLogoff,
}

#[cfg(windows)]
impl Signals {
    fn install() -> Result<Self> {
        use tokio::signal::windows;
        Ok(Self {
            c: windows::ctrl_c()?,
            brk: windows::ctrl_break()?,
            close: windows::ctrl_close()?,
            shutdown: windows::ctrl_shutdown()?,
            logoff: windows::ctrl_logoff()?,
        })
    }

    async fn recv(&mut self) -> &'static str {
        tokio::select! {
            _ = self.c.recv() => "Ctrl-C",
            _ = self.brk.recv() => "Ctrl-Break",
            _ = self.close.recv() => "console closed",
            _ = self.shutdown.recv() => "system shutdown",
            _ = self.logoff.recv() => "logoff",
        }
    }
}

/// Logs to stderr and to `takod.<date>.log` in the log dir, rotated daily.
fn init_logs(paths: &Paths) -> Result<tracing_appender::non_blocking::WorkerGuard> {
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix("takod")
        .filename_suffix("log")
        .max_log_files(LOG_FILES_KEPT)
        .build(&paths.log_dir)
        .context("opening the log file")?;
    let (file, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stderr))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(file),
        )
        .with(tracing_subscriber::filter::LevelFilter::INFO)
        .try_init()
        .context("starting logs")?;
    Ok(guard)
}

#[cfg(test)]
mod tests {
    use super::banner;

    #[test]
    fn banner_names_the_binary_and_version() {
        assert_eq!(banner(), concat!("takod ", env!("CARGO_PKG_VERSION")));
    }
}
