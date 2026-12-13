//! Timers: stall checks, heartbeats and retries are scheduled events, not polling loops. Each
//! reactor derives its timers from database state ([`crate::reactor::Reactor::timers`]), so they
//! are rebuilt at every start; the driver sleeps until the earliest one.

use tako_core::UnixMs;

/// One scheduled wake-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Timer {
    /// What it is for, e.g. a session id; the reactor reads it back in `on_timer`.
    pub(crate) key: String,
    /// When it is due.
    pub(crate) at: UnixMs,
}

/// The timers due at `now`, earliest first.
pub(crate) fn due(timers: &[Timer], now: UnixMs) -> Vec<Timer> {
    let mut due: Vec<Timer> = timers.iter().filter(|t| t.at <= now).cloned().collect();
    due.sort_by_key(|t| t.at);
    due
}

/// When the earliest timer is due.
pub(crate) fn next(timers: &[Timer]) -> Option<UnixMs> {
    timers.iter().map(|t| t.at).min()
}

/// The earliest of some optional times.
pub(crate) fn earliest(times: impl IntoIterator<Item = Option<UnixMs>>) -> Option<UnixMs> {
    times.into_iter().flatten().min()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn due_timers_come_earliest_first_and_future_ones_wait() {
        let t = |key: &str, ms| Timer {
            key: key.into(),
            at: UnixMs::from_millis(ms),
        };
        let timers = [t("c", 30), t("a", 10), t("b", 20)];
        let keys: Vec<_> = due(&timers, UnixMs::from_millis(20))
            .into_iter()
            .map(|t| t.key)
            .collect();
        assert_eq!(keys, ["a", "b"]);
        assert_eq!(next(&timers), Some(UnixMs::from_millis(10)));
        assert_eq!(
            earliest([None, Some(UnixMs::from_millis(5))]),
            Some(UnixMs::from_millis(5))
        );
    }
}
