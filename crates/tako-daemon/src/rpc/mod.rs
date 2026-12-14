//! The local JSON-RPC server: a Unix socket (mode 0600 in the 0700 runtime dir) or a Windows
//! named pipe that only the current user (and SYSTEM) may open, with remote clients refused.
//!
//! Every connection must start with `hello`: a protocol version check and, for an agent, its
//! session id and token, checked against the session's stored sha-256 in constant time. A bad
//! frame, a non-request before hello, a wrong version or a bad token gets one error response
//! and the connection is closed.

mod conn;

use std::sync::{Arc, Mutex};

use anyhow::{Context as _, Result};
use interprocess::local_socket::tokio::Listener;
use interprocess::local_socket::tokio::prelude::*;
use interprocess::local_socket::{GenericFilePath, ListenerOptions};
use rusqlite::Connection;
use tracing::{info, warn};

/// What every connection shares.
#[derive(Clone)]
pub(crate) struct Shared {
    /// The database: the daemon's single writer.
    pub(crate) db: Arc<Mutex<Connection>>,
    /// Published events, fanned out to subscriptions.
    pub(crate) events: crate::bus::Bus,
    /// `daemon.stop` wakes the main loop; a permit is kept if it isn't waiting yet.
    pub(crate) stop: Arc<tokio::sync::Notify>,
    /// sha-256 of this run's user token, compared in constant time.
    pub(crate) user_token_hash: Arc<str>,
    /// Live sessions.
    pub(crate) sessions: Arc<crate::session::actor::Registry>,
}

/// Creates the listener at `address`. Call with the single-instance lock held: a stale socket
/// file left by a crash is replaced.
///
/// # Errors
///
/// When the socket or pipe can't be created.
pub(crate) fn listen(address: &str) -> Result<Listener> {
    let name = address
        .to_fs_name::<GenericFilePath>()
        .with_context(|| format!("bad socket address {address}"))?;
    let options = ListenerOptions::new()
        .name(name)
        .try_overwrite(true)
        .reclaim_name(true);
    // fchmod before bind, where interprocess supports it (not macOS: there the 0700 runtime
    // dir keeps other users out until the chmod below).
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "openbsd"))]
    let options = {
        use interprocess::os::unix::local_socket::ListenerOptionsExt as _;
        options.mode(0o600)
    };
    #[cfg(windows)]
    let options = {
        use interprocess::os::windows::local_socket::ListenerOptionsExt as _;
        options.security_descriptor(windows_owner_only()?)
    };
    let listener = options
        .create_tokio()
        .with_context(|| format!("can't listen on {address}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        // Belt and braces where the platform ignores the mode before bind.
        std::fs::set_permissions(address, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("can't restrict {address}"))?;
    }
    Ok(listener)
}

/// Only the pipe's owner (the user running takod) and SYSTEM may open it; network logons are
/// denied outright.
#[cfg(windows)]
fn windows_owner_only() -> Result<interprocess::os::windows::security_descriptor::SecurityDescriptor>
{
    use interprocess::os::windows::security_descriptor::SecurityDescriptor;
    let sddl = widestring::U16CString::from_str("D:P(D;;GA;;;NU)(A;;GA;;;OW)(A;;GA;;;SY)")
        .context("security descriptor text")?;
    SecurityDescriptor::deserialize(&sddl).context("building the pipe's security descriptor")
}

/// Removes the socket file on the way out (named pipes vanish on their own).
pub(crate) fn remove_socket(address: &str) {
    #[cfg(unix)]
    if let Err(e) = std::fs::remove_file(address)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        warn!("can't remove the socket {address}: {e}");
    }
    #[cfg(not(unix))]
    let _ = address;
}

/// Accepts connections until the task is dropped.
pub(crate) async fn serve(listener: Listener, shared: Shared) {
    info!("listening for clients");
    loop {
        match listener.accept().await {
            Ok(stream) => {
                tokio::spawn(conn::handle(stream, shared.clone()));
            }
            Err(e) => {
                warn!("accept failed: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
    }
}
