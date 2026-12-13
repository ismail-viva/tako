//! Unique socket paths for test daemons.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A socket path no other test in any process uses: a Unix socket file on
/// macOS and Linux, a named pipe (`\\.\pipe\...`) on Windows.
///
/// On Unix the path stays under the 104-byte limit macOS puts on socket
/// paths, and the socket file is removed on drop. Nothing is created until
/// a server binds to it.
#[derive(Debug)]
pub struct SocketPath {
    path: PathBuf,
}

/// Longest Unix socket path we hand out; macOS allows 104 bytes with the
/// terminating NUL, Linux 108.
#[cfg(unix)]
const MAX_UNIX_SOCKET_PATH: usize = 100;

impl SocketPath {
    /// Makes a new unique path.
    pub fn new() -> Self {
        Self {
            path: platform_path(&unique_name()),
        }
    }

    /// The path to bind or connect to.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Default for SocketPath {
    fn default() -> Self {
        Self::new()
    }
}

impl AsRef<Path> for SocketPath {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Drop for SocketPath {
    fn drop(&mut self) {
        #[cfg(unix)]
        let _ = std::fs::remove_file(&self.path);
    }
}

/// `tako-<pid>-<counter>-<time>`: unique across processes and calls.
fn unique_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.subsec_nanos());
    format!(
        "tako-{}-{}-{nanos:x}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    )
}

#[cfg(unix)]
fn platform_path(name: &str) -> PathBuf {
    let file = format!("{name}.sock");
    let in_temp = std::env::temp_dir().join(&file);
    if in_temp.as_os_str().len() <= MAX_UNIX_SOCKET_PATH {
        in_temp
    } else {
        // A long TMPDIR (common on macOS) would overflow the limit.
        Path::new("/tmp").join(file)
    }
}

#[cfg(windows)]
fn platform_path(name: &str) -> PathBuf {
    PathBuf::from(format!(r"\\.\pipe\{name}"))
}

#[cfg(test)]
mod tests {
    use super::SocketPath;

    #[test]
    fn paths_are_unique() {
        let paths: Vec<SocketPath> = (0..50).map(|_| SocketPath::new()).collect();
        let mut seen: Vec<_> = paths.iter().map(|p| p.path().to_path_buf()).collect();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), 50);
    }

    #[cfg(unix)]
    #[test]
    fn unix_paths_fit_the_socket_limit_and_can_be_bound() {
        use std::os::unix::net::UnixListener;
        let socket = SocketPath::new();
        assert!(socket.path().as_os_str().len() <= super::MAX_UNIX_SOCKET_PATH);
        assert!(socket.path().extension().is_some_and(|ext| ext == "sock"));
        let listener = UnixListener::bind(socket.path()).unwrap();
        assert!(socket.path().exists());
        let path = socket.path().to_path_buf();
        drop(listener);
        drop(socket);
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_are_named_pipes() {
        let socket = SocketPath::new();
        assert!(
            socket
                .path()
                .to_string_lossy()
                .starts_with(r"\\.\pipe\tako-")
        );
    }
}
