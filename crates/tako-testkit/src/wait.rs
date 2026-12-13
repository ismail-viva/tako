//! Polling waits with timeouts.

use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

use crate::{Result, TestkitError};

/// A timeout long enough for a busy CI runner, before [`scaled`].
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// How often waits check their condition.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// Stretches a timeout by the whole number in `TAKO_TEST_TIMEOUT_SCALE`
/// (default 1), for slow machines. Values below 1 or not a number count as 1.
pub fn scaled(timeout: Duration) -> Duration {
    let factor = std::env::var("TAKO_TEST_TIMEOUT_SCALE")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .filter(|factor| *factor >= 1)
        .unwrap_or(1);
    timeout.saturating_mul(factor)
}

/// Polls `condition` until it returns true, or fails with
/// [`TestkitError::Timeout`] naming `what` after `timeout` (passed through
/// [`scaled`]). The condition is always checked at least once.
pub fn wait_for(what: &str, timeout: Duration, mut condition: impl FnMut() -> bool) -> Result<()> {
    wait_for_some(what, timeout, || condition().then_some(()))
}

/// Polls `probe` until it returns `Some`, and returns that value, or fails
/// with [`TestkitError::Timeout`] naming `what` after `timeout` (passed
/// through [`scaled`]). The probe is always called at least once.
pub fn wait_for_some<T>(
    what: &str,
    timeout: Duration,
    mut probe: impl FnMut() -> Option<T>,
) -> Result<T> {
    let timeout = scaled(timeout);
    let started = Instant::now();
    loop {
        if let Some(value) = probe() {
            return Ok(value);
        }
        if started.elapsed() >= timeout {
            return Err(TestkitError::Timeout {
                what: what.to_owned(),
                after: timeout,
            });
        }
        thread::sleep(POLL_INTERVAL);
    }
}

/// Waits until `path` exists and is a file, and returns its contents.
pub fn wait_for_file(path: &Path, timeout: Duration) -> Result<String> {
    wait_for_some(&format!("{} to exist", path.display()), timeout, || {
        std::fs::read_to_string(path).ok()
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    use super::{wait_for, wait_for_file, wait_for_some};
    use crate::{TestkitError, temp_dir};

    #[test]
    fn wait_for_returns_once_the_condition_holds() {
        let calls = Cell::new(0);
        wait_for("three calls", Duration::from_secs(5), || {
            calls.set(calls.get() + 1);
            calls.get() == 3
        })
        .unwrap();
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn wait_for_times_out_with_a_named_error() {
        let started = Instant::now();
        let err = wait_for("never", Duration::from_millis(50), || false).unwrap_err();
        assert!(started.elapsed() >= Duration::from_millis(50));
        match err {
            TestkitError::Timeout { what, .. } => assert_eq!(what, "never"),
            other => panic!("unexpected error {other}"),
        }
    }

    #[test]
    fn a_zero_timeout_still_checks_once() {
        assert_eq!(wait_for_some("now", Duration::ZERO, || Some(7)).unwrap(), 7);
    }

    #[test]
    fn wait_for_file_returns_its_contents() {
        let dir = temp_dir().unwrap();
        let path = dir.path().join("late.txt");
        let writer = {
            let path = path.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                std::fs::write(path, "here").unwrap();
            })
        };
        assert_eq!(
            wait_for_file(&path, Duration::from_secs(5)).unwrap(),
            "here"
        );
        writer.join().unwrap();
    }
}
