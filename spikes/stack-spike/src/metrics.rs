//! Latency and frame probes for the spike's `--bench` run.
//!
//! These are the spike's own probes. GPUI's `profiler` feature adds its own
//! draw-duration and input-to-present histograms, which `--bench` prints too.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Inner {
    /// A key press written to the PTY whose echo has not been drawn yet.
    key_sent_at: Option<Instant>,
    /// When the first bytes after that key press were parsed into the grid.
    echo_parsed_at: Option<Instant>,
    /// Key press to PTY echo parsed.
    key_to_echo: Vec<Duration>,
    /// Key press to the end of painting the first frame that shows the echo.
    key_to_frame: Vec<Duration>,
    /// List key (action handler) to the end of painting the next frame.
    list_key_to_frame: Vec<Duration>,
    /// While streaming: when each terminal frame finished painting.
    stream_frames: Vec<Instant>,
    streaming: bool,
    stream_bytes: usize,
    last_bytes_at: Option<Instant>,
}

/// Shared probe state. Cheap to clone.
#[derive(Clone, Default)]
pub(crate) struct Metrics(Arc<Mutex<Inner>>);

impl Metrics {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A poisoned probe lock only loses measurements; keep going.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A key press was written to the PTY.
    pub(crate) fn key_sent(&self, at: Instant) {
        let mut inner = self.lock();
        if inner.key_sent_at.is_none() {
            inner.key_sent_at = Some(at);
            inner.echo_parsed_at = None;
        }
    }

    /// The reader parsed `count` bytes into the grid.
    pub(crate) fn bytes_parsed(&self, count: usize, at: Instant) {
        let mut inner = self.lock();
        if inner.key_sent_at.is_some() && inner.echo_parsed_at.is_none() {
            inner.echo_parsed_at = Some(at);
        }
        if inner.streaming {
            inner.stream_bytes += count;
        }
        inner.last_bytes_at = Some(at);
    }

    /// Called while rendering, after the grid snapshot was taken. Returns the
    /// key press whose echo is in that snapshot, if any.
    pub(crate) fn echo_in_snapshot(&self) -> Option<Instant> {
        let inner = self.lock();
        inner.echo_parsed_at.and(inner.key_sent_at)
    }

    /// The terminal pane finished painting a frame (GPUI presents it right
    /// after the draw). `echo_of` is the key press whose echo that frame shows.
    pub(crate) fn frame_presented(&self, at: Instant, echo_of: Option<Instant>) {
        let mut inner = self.lock();
        if let Some(key_at) = echo_of
            && inner.key_sent_at == Some(key_at)
        {
            if let Some(echo_at) = inner.echo_parsed_at {
                inner
                    .key_to_echo
                    .push(echo_at.saturating_duration_since(key_at));
            }
            inner
                .key_to_frame
                .push(at.saturating_duration_since(key_at));
            inner.key_sent_at = None;
            inner.echo_parsed_at = None;
        }
        if inner.streaming {
            inner.stream_frames.push(at);
        }
    }

    /// A list key press was handled at `pressed`, and its frame painted at `shown`.
    pub(crate) fn list_frame(&self, pressed: Instant, shown: Instant) {
        self.lock()
            .list_key_to_frame
            .push(shown.saturating_duration_since(pressed));
    }

    pub(crate) fn set_streaming(&self, streaming: bool) {
        let mut inner = self.lock();
        inner.streaming = streaming;
        if streaming {
            inner.stream_frames.clear();
            inner.stream_bytes = 0;
        }
    }

    /// When the reader last parsed any bytes.
    pub(crate) fn last_bytes_at(&self) -> Option<Instant> {
        self.lock().last_bytes_at
    }

    /// Human-readable report lines, one measurement per line.
    pub(crate) fn report(&self) -> Vec<String> {
        let inner = self.lock();
        let mut lines = vec![
            summary("terminal key to echo parsed", &inner.key_to_echo),
            summary(
                "terminal key to frame painted (echo shown)",
                &inner.key_to_frame,
            ),
            summary("list key to frame painted", &inner.list_key_to_frame),
        ];

        let intervals: Vec<Duration> = inner
            .stream_frames
            .windows(2)
            .map(|pair| pair[1].saturating_duration_since(pair[0]))
            .collect();
        lines.push(summary("stream frame interval", &intervals));
        if intervals.is_empty() {
            lines.push(format!(
                "stream: no frames painted while streaming; the shell printed {} bytes",
                inner.stream_bytes
            ));
        }
        if let (Some(first), Some(last)) = (inner.stream_frames.first(), inner.stream_frames.last())
        {
            let seconds = last.saturating_duration_since(*first).as_secs_f64();
            if seconds > 0.0 {
                let fps = (inner.stream_frames.len().saturating_sub(1)) as f64 / seconds;
                let mb_per_s = inner.stream_bytes as f64 / seconds / 1_000_000.0;
                lines.push(format!(
                    "stream: {} frames in {seconds:.2} s = {fps:.1} fps while parsing {mb_per_s:.1} MB/s ({} bytes)",
                    inner.stream_frames.len(),
                    inner.stream_bytes
                ));
            }
        }
        lines
    }
}

/// "name: n=.. p50=.. p95=.. p99=.. max=.." in milliseconds.
pub(crate) fn summary(name: &str, samples: &[Duration]) -> String {
    if samples.is_empty() {
        return format!("{name}: no samples");
    }
    let mut sorted: Vec<f64> = samples.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    sorted.sort_by(f64::total_cmp);
    let at = |q: f64| {
        let index = ((sorted.len() - 1) as f64 * q).round() as usize;
        sorted[index.min(sorted.len() - 1)]
    };
    format!(
        "{name}: n={} p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
        sorted.len(),
        at(0.50),
        at(0.95),
        at(0.99),
        sorted[sorted.len() - 1]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_reports_percentiles() {
        let samples: Vec<Duration> = (1..=100).map(Duration::from_millis).collect();
        let line = summary("x", &samples);
        assert!(line.starts_with("x: n=100 p50=51.00ms"), "{line}");
        assert!(line.ends_with("max=100.00ms"), "{line}");
    }

    #[test]
    fn key_latency_counts_only_frames_that_show_the_echo() {
        let metrics = Metrics::default();
        let start = Instant::now();
        metrics.key_sent(start);
        // A frame before the echo was parsed records nothing.
        metrics.frame_presented(start + Duration::from_millis(1), metrics.echo_in_snapshot());
        metrics.bytes_parsed(1, start + Duration::from_millis(2));
        let probe = metrics.echo_in_snapshot();
        assert_eq!(probe, Some(start));
        metrics.frame_presented(start + Duration::from_millis(5), probe);
        let report = metrics.report();
        assert!(report[0].contains("n=1 p50=2.00ms"), "{report:?}");
        assert!(report[1].contains("n=1 p50=5.00ms"), "{report:?}");
    }
}
