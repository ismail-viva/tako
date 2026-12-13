//! Time as Unix milliseconds, the one time type stored in the database.
//!
//! Every `*_at` column in the data model is an `int` of Unix milliseconds. tako-core never reads
//! the clock itself (it is pure); the daemon calls [`UnixMs::from_system_time`] with
//! `SystemTime::now()`.

use std::fmt;
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A point in time as milliseconds since the Unix epoch (UTC).
///
/// Negative values are times before 1970; they are valid but should not appear in practice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct UnixMs(i64);

impl UnixMs {
    /// The Unix epoch, 1970-01-01T00:00:00Z.
    pub const EPOCH: Self = Self(0);

    /// Wraps a raw millisecond count, as read from a database column.
    #[must_use]
    pub const fn from_millis(millis: i64) -> Self {
        Self(millis)
    }

    /// The raw millisecond count, as written to a database column.
    #[must_use]
    pub const fn as_millis(self) -> i64 {
        self.0
    }

    /// Converts a [`SystemTime`], saturating at the ends of the `i64` range.
    #[must_use]
    pub fn from_system_time(time: SystemTime) -> Self {
        match time.duration_since(UNIX_EPOCH) {
            Ok(after) => Self(i64::try_from(after.as_millis()).unwrap_or(i64::MAX)),
            Err(before) => Self(
                i64::try_from(before.duration().as_millis())
                    .map(i64::wrapping_neg)
                    .unwrap_or(i64::MIN),
            ),
        }
    }

    /// Converts back to a [`SystemTime`].
    #[must_use]
    pub fn to_system_time(self) -> SystemTime {
        let magnitude = Duration::from_millis(self.0.unsigned_abs());
        if self.0 >= 0 {
            UNIX_EPOCH + magnitude
        } else {
            UNIX_EPOCH - magnitude
        }
    }

    /// This time plus `duration`, or `None` on overflow.
    #[must_use]
    pub fn checked_add(self, duration: Duration) -> Option<Self> {
        let millis = i64::try_from(duration.as_millis()).ok()?;
        self.0.checked_add(millis).map(Self)
    }

    /// This time minus `duration`, or `None` on overflow.
    #[must_use]
    pub fn checked_sub(self, duration: Duration) -> Option<Self> {
        let millis = i64::try_from(duration.as_millis()).ok()?;
        self.0.checked_sub(millis).map(Self)
    }

    /// How long after `earlier` this time is; zero if it is not after it.
    #[must_use]
    pub fn saturating_duration_since(self, earlier: Self) -> Duration {
        let diff = self.0.saturating_sub(earlier.0);
        Duration::from_millis(u64::try_from(diff).unwrap_or(0))
    }
}

impl fmt::Display for UnixMs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The error from parsing a [`UnixMs`] that is not a whole number.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not a unix millisecond timestamp: {0:?}")]
pub struct ParseUnixMsError(String);

impl FromStr for UnixMs {
    type Err = ParseUnixMsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        s.parse::<i64>()
            .map(Self)
            .map_err(|_| ParseUnixMsError(s.to_owned()))
    }
}

impl From<UnixMs> for i64 {
    fn from(time: UnixMs) -> Self {
        time.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millis_round_trip() {
        for millis in [0, 1, -1, 1_797_155_696_789, i64::MAX, i64::MIN] {
            let time = UnixMs::from_millis(millis);
            assert_eq!(time.as_millis(), millis);
            assert_eq!(time.to_string().parse::<UnixMs>(), Ok(time));
        }
    }

    #[test]
    fn system_time_round_trip() {
        for millis in [0, 1_797_155_696_789, -86_400_000] {
            let time = UnixMs::from_millis(millis);
            assert_eq!(UnixMs::from_system_time(time.to_system_time()), time);
        }
    }

    #[test]
    fn system_time_drops_sub_millisecond_part() {
        let time = UNIX_EPOCH + Duration::from_micros(1_500);
        assert_eq!(UnixMs::from_system_time(time), UnixMs::from_millis(1));
    }

    #[test]
    fn arithmetic() {
        let start = UnixMs::from_millis(1_000);
        let later = start.checked_add(Duration::from_secs(2));
        assert_eq!(later, Some(UnixMs::from_millis(3_000)));
        assert_eq!(
            start.checked_sub(Duration::from_secs(1)),
            Some(UnixMs::EPOCH)
        );
        assert_eq!(
            UnixMs::from_millis(i64::MAX).checked_add(Duration::from_millis(1)),
            None
        );
        assert_eq!(
            UnixMs::from_millis(3_000).saturating_duration_since(start),
            Duration::from_secs(2)
        );
        assert_eq!(
            start.saturating_duration_since(UnixMs::from_millis(3_000)),
            Duration::ZERO
        );
    }

    #[test]
    fn rejects_non_numbers() {
        for bad in ["", "1.5", "abc", "1e3", " 1"] {
            assert!(bad.parse::<UnixMs>().is_err(), "{bad:?} parsed");
        }
    }
}
