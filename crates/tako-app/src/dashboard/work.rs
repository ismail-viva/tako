//! The Dashboard's agent time and tokens: the last seven local days by day, and today by hour
//! against yesterday, from one `usage.report` cut into hours. Pure.

use jiff::ToSpan as _;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use tako_proto::usage::{Report, ReportParams, Totals};

use super::model::day;
use crate::usage::model::{Tab, duration, measure, percent, tokens};

const HOUR: i64 = 3_600_000;
/// The most hours the tokens tile shows.
const HOURS_SHOWN: usize = 12;

/// What the Dashboard shows of the last week's work in one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Work {
    /// Each of the last seven days, today last.
    pub(crate) days: [Totals; 7],
    /// The days' names, `Today` last.
    pub(crate) names: [String; 7],
    /// Tokens in each hour of today so far, the last twelve at most.
    pub(crate) hours: Vec<i64>,
    /// Tokens yesterday until this time of day.
    pub(crate) yesterday: i64,
}

fn start_of(d: Date, tz: &TimeZone) -> Option<i64> {
    let z = d.to_zoned(tz.clone()).ok()?;
    Some(z.timestamp().as_millisecond())
}

/// What to ask takod at `now`: from midnight six days ago until the end of this hour, by hour.
pub(crate) fn params(now: i64, tz: &TimeZone) -> Option<ReportParams> {
    let from = start_of(day(now, tz)?.checked_sub(6.days()).ok()?, tz)?;
    let hours = (now - from).div_euclid(HOUR) + 1;
    Some(ReportParams {
        from,
        to: from + hours * HOUR,
        bucket_ms: HOUR,
        detail: false,
    })
}

/// The names of the last seven days, `Today` last.
pub(crate) fn names(now: i64, tz: &TimeZone) -> [String; 7] {
    std::array::from_fn(|i| {
        if i == 6 {
            return "Today".into();
        }
        let ago = 6 - i64::try_from(i).unwrap_or(0);
        day(now, tz)
            .and_then(|d| d.checked_sub(ago.days()).ok())
            .map(|d| d.strftime("%a").to_string())
            .unwrap_or_default()
    })
}

/// The report's hours as [`Work`] at `now`, for `project` by name (all of them when `None`).
pub(crate) fn build(r: &Report, project: Option<&str>, now: i64, tz: &TimeZone) -> Work {
    let mut out = Work {
        names: names(now, tz),
        ..Work::default()
    };
    let midnight = |ago: i64| {
        day(now, tz)
            .and_then(|d| d.checked_sub(ago.days()).ok())
            .and_then(|d| start_of(d, tz))
            .unwrap_or(now)
    };
    let starts: [i64; 7] = std::array::from_fn(|i| midnight(6 - i64::try_from(i).unwrap_or(6)));
    let (yesterday, today) = (starts[5], starts[6]);
    let so_far = now - today;
    let this_hour = usize::try_from(so_far / HOUR).unwrap_or(0);
    let mut hours = vec![0; this_hour + 1];
    let kept = r
        .sessions
        .iter()
        .filter(|s| project.is_none_or(|p| s.project == p));
    for b in kept.flat_map(|s| &s.buckets) {
        let at = r.params.from + i64::from(b.at) * r.params.bucket_ms;
        if let Some(i) = starts.iter().rposition(|start| at >= *start) {
            out.days[i].add(&b.totals);
        }
        if at >= today {
            let h = usize::try_from((at - today) / HOUR).unwrap_or(0);
            if let Some(h) = hours.get_mut(h) {
                *h += b.totals.tokens;
            }
        } else if at >= yesterday {
            // The hour that this time of day falls in counts by its share.
            let part = (so_far - (at - yesterday)).clamp(0, HOUR);
            out.yesterday += b.totals.tokens * part / HOUR;
        }
    }
    out.hours = hours.split_off(hours.len().saturating_sub(HOURS_SHOWN));
    out
}

impl Work {
    /// Tokens so far today.
    pub(crate) fn today(&self) -> i64 {
        self.days[6].tokens
    }

    /// Today's tokens against yesterday's until this time of day.
    pub(crate) fn against_yesterday(&self) -> String {
        let (now, then) = (self.today(), self.yesterday);
        if then == 0 {
            return if now == 0 {
                "None yet today".into()
            } else {
                "None by this time yesterday".into()
            };
        }
        match percent(now - then, then) {
            0 => "Same as yesterday by now".into(),
            p if p < 0 => format!("{}% under yesterday by now", -p),
            p => format!("{p}% over yesterday by now"),
        }
    }

    /// The chart's headline and the line under it.
    pub(crate) fn headline(&self, tab: Tab) -> (String, String) {
        let mut all = Totals::default();
        for d in &self.days {
            all.add(d);
        }
        if measure(&all, tab) == 0 {
            return match tab {
                Tab::Time => (
                    "No agent time yet".into(),
                    "It shows once agents work.".into(),
                ),
                Tab::Tokens => ("No tokens yet".into(), "They show once agents work.".into()),
            };
        }
        match tab {
            Tab::Time => (
                format!("{} of agent work", hours(all.running_ms)),
                if all.waiting_ms < 60_000 {
                    "None of it spent waiting for you".into()
                } else {
                    format!("{} more spent waiting for you", hours(all.waiting_ms))
                },
            ),
            Tab::Tokens => {
                let best = (0..7).max_by_key(|&i| self.days[i].tokens).unwrap_or(6);
                (
                    format!("{} tokens", tokens(all.tokens)),
                    format!(
                        "Most {}, with {}",
                        if best == 6 {
                            "today".to_owned()
                        } else {
                            format!("on {}", self.names[best])
                        },
                        tokens(self.days[best].tokens)
                    ),
                )
            }
        }
    }
}

/// Agent time with whole hours short: `38h`, `6h 55m`, `40m`.
pub(crate) fn hours(ms: i64) -> String {
    let long = duration(ms);
    long.strip_suffix(" 00m")
        .map_or(long.clone(), str::to_owned)
}

#[cfg(test)]
pub(crate) mod tests {
    use tako_proto::usage::{Bucket, SessionUsage};

    use super::*;

    const MIN: i64 = 60_000;
    const DAY: i64 = 24 * HOUR;
    /// A Wednesday at 14:30 UTC (2026-12-23).
    pub(crate) const NOW: i64 = 1_798_036_200_000;

    /// One session of Shop: 100 tokens an hour from yesterday at 10 until now, an hour of
    /// running and half an hour of waiting in each, plus 50 tokens six days ago.
    pub(crate) fn report(now: i64) -> Report {
        let params = params(now, &TimeZone::UTC).unwrap();
        let last = (params.to - params.from) / HOUR - 1;
        let first = last - 14 - 14;
        let totals = Totals {
            tokens: 100,
            entries: 1,
            running_ms: HOUR,
            waiting_ms: 30 * MIN,
            idle_ms: 0,
        };
        let mut buckets = vec![Bucket {
            at: 3,
            totals: Totals {
                tokens: 50,
                ..Totals::default()
            },
        }];
        buckets.extend((first..=last).map(|h| Bucket {
            at: u32::try_from(h).unwrap(),
            totals,
        }));
        Report {
            params,
            sessions: vec![SessionUsage {
                session: "s1".into(),
                handle: "nova@SHOP-2.be".into(),
                project: "Shop".into(),
                workspace: Some("Backend".into()),
                task: Some("SHOP-2".into()),
                agent: "Nova".into(),
                cli: "claude".into(),
                totals: Totals::default(),
                buckets,
                models: Vec::new(),
            }],
            runs: Vec::new(),
            prices: Vec::new(),
            before: tako_proto::usage::Before::default(),
        }
    }

    #[test]
    fn the_range_is_seven_local_days_by_hour() {
        let p = params(NOW, &TimeZone::UTC).unwrap();
        assert_eq!(p.from % DAY, 0);
        assert_eq!((p.to - p.from) / HOUR, 6 * 24 + 15);
        assert!((p.to - p.from) / HOUR <= tako_proto::usage::MAX_BUCKETS);
        let dhaka = TimeZone::fixed(jiff::tz::offset(6));
        let p = params(NOW, &dhaka).unwrap();
        assert_eq!((p.from + 6 * HOUR) % DAY, 0);
        assert_eq!((p.to - p.from) / HOUR, 6 * 24 + 21);
        let names = names(NOW, &TimeZone::UTC);
        assert_eq!(names, ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Today"]);
    }

    #[test]
    fn hours_add_up_to_days_and_today() {
        let w = build(&report(NOW), Some("Shop"), NOW, &TimeZone::UTC);
        let tokens: Vec<_> = w.days.iter().map(|d| d.tokens).collect();
        assert_eq!(tokens, [50, 0, 0, 0, 0, 1_400, 1_500]);
        assert_eq!(w.hours, vec![100; 12]);
        assert_eq!(w.today(), 1_500);
        assert_eq!(w.yesterday, 450, "10:00 to 14:30");
        assert_eq!(w.against_yesterday(), "233% over yesterday by now");
        assert_eq!(
            w.headline(Tab::Time),
            (
                "29h of agent work".into(),
                "14h 30m more spent waiting for you".into()
            )
        );
        assert_eq!(
            w.headline(Tab::Tokens),
            ("3.0k tokens".into(), "Most today, with 1.5k".into())
        );
        let other = build(&report(NOW), Some("Blog"), NOW, &TimeZone::UTC);
        assert_eq!(other.days, [Totals::default(); 7]);
        assert_eq!(other.against_yesterday(), "None yet today");
        assert_eq!(other.headline(Tab::Time).0, "No agent time yet");
    }

    #[test]
    fn whole_hours_read_short() {
        assert_eq!(hours(38 * HOUR), "38h");
        assert_eq!(hours(6 * HOUR + 55 * MIN), "6h 55m");
        assert_eq!(hours(0), "0m");
    }
}
