//! Usage's dates and numbers: the date ranges in the local calendar, and how tokens, times and
//! dollars read. What the page adds up is in [`super::page`].

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _, Zoned};
use tako_proto::usage::{ReportParams, Totals};

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

/// What the dashboard's chart measures.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Tab {
    /// Tokens the CLIs reported.
    #[default]
    Tokens,
    /// Agent working time: running, waiting for you, idle.
    Time,
}

/// A date range to pick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Range {
    /// Since midnight, by hour.
    Today,
    /// The last hour, by 5 minutes.
    Hour,
    /// The last 12 hours, by hour.
    Hours12,
    /// The last 24 hours, by 2 hours.
    Hours24,
    /// The last 7 days, by day.
    #[default]
    Week,
    /// The last 30 days, by 2 days.
    Month,
    /// From one day to another, by day (or by more, to stay readable).
    Custom,
}

/// A bucket's label under its bar, and in full.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Label {
    /// Under the bar: `Thu`, `15`, `:05`.
    pub(crate) short: String,
    /// In its details: `Thu 24 Dec, 15:00`.
    pub(crate) long: String,
}

/// The most bars a range of your own is cut into.
const CUSTOM_BARS: i64 = 31;

/// The days a range of your own starts with: the last two weeks.
pub(crate) fn two_weeks(now: i64, tz: &TimeZone) -> (Date, Date) {
    let today = Timestamp::from_millisecond(now)
        .unwrap_or_default()
        .to_zoned(tz.clone())
        .date();
    (today.saturating_sub(13.days()), today)
}

impl Range {
    /// Every range, in chip order.
    pub(crate) const ALL: [Self; 7] = [
        Self::Today,
        Self::Hour,
        Self::Hours12,
        Self::Hours24,
        Self::Week,
        Self::Month,
        Self::Custom,
    ];

    /// Its label in the control.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Hour => "1h",
            Self::Hours12 => "12h",
            Self::Hours24 => "24h",
            Self::Week => "1w",
            Self::Month => "1m",
            Self::Custom => "Custom",
        }
    }

    /// The range in words, for the subtitle and the chart.
    pub(crate) fn words(self) -> &'static str {
        match self {
            Self::Today => "Since midnight",
            Self::Hour => "Last hour",
            Self::Hours12 => "Last 12 hours",
            Self::Hours24 => "Last 24 hours",
            Self::Week => "Last 7 days",
            Self::Month => "Last 30 days",
            Self::Custom => "By day",
        }
    }

    /// The range before it, which it is compared with.
    pub(crate) fn before(self) -> &'static str {
        match self {
            Self::Today => "yesterday",
            Self::Hour => "the hour before",
            Self::Hours12 => "the 12 hours before",
            Self::Hours24 => "the 24 hours before",
            Self::Week => "the 7 days before",
            Self::Month => "the 30 days before",
            Self::Custom => "the period before",
        }
    }

    /// The next (or previous) range, wrapping.
    pub(crate) fn step(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|r| *r == self).unwrap_or(4);
        let n = Self::ALL.len() as isize;
        Self::ALL[(at as isize + by).rem_euclid(n) as usize]
    }

    /// The params to ask for at `now`, in `tz`, with each bucket's label. `days` are the first
    /// and the last day of [`Self::Custom`].
    pub(crate) fn window(
        self,
        now: i64,
        tz: &TimeZone,
        days: Option<(Date, Date)>,
    ) -> (ReportParams, Vec<Label>) {
        let zoned = |ms: i64| Timestamp::from_millisecond(ms).map(|t| t.to_zoned(tz.clone()));
        let midnight = zoned(now)
            .and_then(|z| z.start_of_day())
            .map_or(now - now.rem_euclid(DAY), |z| {
                z.timestamp().as_millisecond()
            });
        let up = |step: i64| now - now.rem_euclid(step) + step;
        let (from, to, bucket_ms) = match self {
            Self::Today => (midnight, up(HOUR).max(midnight + HOUR), HOUR),
            Self::Hour => (up(5 * MIN) - HOUR, up(5 * MIN), 5 * MIN),
            Self::Hours12 => (up(HOUR) - 12 * HOUR, up(HOUR), HOUR),
            Self::Hours24 => (up(HOUR) - 24 * HOUR, up(HOUR), 2 * HOUR),
            Self::Week => (midnight - 6 * DAY, midnight + DAY, DAY),
            Self::Month => (midnight - 29 * DAY, midnight + DAY, 2 * DAY),
            Self::Custom => {
                let (first, last) = days.unwrap_or_else(|| two_weeks(now, tz));
                let from = first
                    .to_zoned(tz.clone())
                    .map_or(midnight - 13 * DAY, |z| z.timestamp().as_millisecond());
                let n = i64::from((last - first).get_days()).max(0) + 1;
                let step = (n + CUSTOM_BARS - 1) / CUSTOM_BARS;
                let bars = (n + step - 1) / step;
                (from, from + bars * step * DAY, step * DAY)
            }
        };
        let n = (to - from) / bucket_ms;
        let labels = (0..n)
            .map(|i| {
                zoned(from + i * bucket_ms)
                    .map_or_else(|_| Label::default(), |z| self.label_at(&z, i, bucket_ms))
            })
            .collect();
        (
            ReportParams {
                from,
                to,
                bucket_ms,
                detail: true,
            },
            labels,
        )
    }

    fn label_at(self, z: &Zoned, i: i64, step: i64) -> Label {
        let short = match self {
            Self::Today | Self::Hours12 | Self::Hours24 => z.hour().to_string(),
            Self::Hour => format!(":{:02}", z.minute()),
            Self::Week => z.strftime("%a").to_string(),
            Self::Month | Self::Custom if i == 0 || i64::from(z.day()) <= step / DAY => {
                format!("{} {}", z.strftime("%b"), z.day())
            }
            Self::Month | Self::Custom => z.day().to_string(),
        };
        let long = if step < DAY {
            z.strftime("%a %-d %b, %H:%M")
        } else {
            z.strftime("%a %-d %b")
        };
        Label {
            short,
            long: long.to_string(),
        }
    }
}

/// What `tab` measures of `t`: tokens, or all agent time.
pub(crate) fn measure(t: &Totals, tab: Tab) -> i64 {
    match tab {
        Tab::Tokens => t.tokens,
        Tab::Time => t.running_ms + t.waiting_ms + t.idle_ms,
    }
}

/// A round number at least `max`: 1, 2, 2.5 or 5 times a power of ten (2.5 from 25 up).
pub(crate) fn nice_max(max: i64) -> i64 {
    let mut step = 1_i64;
    loop {
        for tenths in [10, 20, 25, 50] {
            if tenths == 25 && step < 10 {
                continue;
            }
            let v = step.saturating_mul(tenths) / 10;
            if v >= max {
                return v.max(1);
            }
        }
        step = step.saturating_mul(10);
    }
}

/// A third of the chart's height, for bars up to `max`: thirds that read as round numbers.
pub(crate) fn axis_step(max: i64, tab: Tab) -> i64 {
    let unit = match tab {
        Tab::Tokens => 1,
        Tab::Time if max > 3 * HOUR => HOUR,
        Tab::Time => MIN,
    };
    nice_max((max + 3 * unit - 1) / (3 * unit)).max(1) * unit
}

/// Tokens in a few characters: `950`, `12.4k`, `3.1M`.
pub(crate) fn tokens(n: i64) -> String {
    let f = n as f64;
    if n < 1_000 {
        n.to_string()
    } else if n < 100_000 {
        format!("{:.1}k", f / 1e3)
    } else if n < 1_000_000 {
        format!("{:.0}k", f / 1e3)
    } else {
        format!("{:.1}M", f / 1e6)
    }
}

/// A duration in a few characters: `0m`, `45m`, `3h 05m`.
pub(crate) fn duration(ms: i64) -> String {
    let mins = ms / MIN;
    if ms > 0 && mins == 0 {
        return "<1m".into();
    }
    if mins < 60 {
        format!("{mins}m")
    } else {
        format!("{}h {:02}m", mins / 60, mins % 60)
    }
}

/// `part` of `whole` as a whole percentage.
pub(crate) fn percent(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        0
    } else {
        ((part as f64) * 100.0 / (whole as f64)).round() as i64
    }
}

/// Millionths of a dollar as dollars and cents: `$12.40`, and `<$0.01` for less than a cent.
pub(crate) fn dollars(micros: i64) -> String {
    let cents = (micros + 5_000) / 10_000;
    if micros > 0 && cents == 0 {
        return "<$0.01".into();
    }
    format!("${}.{:02}", cents / 100, cents % 100)
}
