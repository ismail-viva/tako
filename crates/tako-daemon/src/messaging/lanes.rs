//! The two lanes: which pending copies go into a terminal now, and the text typed for them.
//!
//! Urgent copies sent while the recipient's process runs interrupt it at once (the adapter's
//! interrupt keys, a bracketed paste, Enter). Everything else waits for the idle prompt plus
//! [`QUEUED_QUIET`] of quiet output and goes in as one batch, oldest first; that includes urgent
//! copies sent while the recipient was stopped, which wait for its first idle after resume.
//!
//! Tako's own prompts and nudges are typed whole and without a header; while a prompt waits,
//! nothing interrupts, so an agent always reads its job first.

use std::time::Duration;

use tako_core::UnixMs;
use tako_core::ids::DeliveryId;
use tako_core::status::DeliveryState;

/// Quiet output needed at an idle prompt before the queued lane types.
pub(crate) const QUEUED_QUIET: Duration = Duration::from_millis(1500);
/// A longer body (in characters) is replaced by a pointer to `tako inbox`.
const LONG_CHARS: usize = 1500;
/// A body with more lines is replaced by a pointer to `tako inbox`.
const LONG_LINES: usize = 30;

/// One recipient's copy waiting to be typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pending {
    pub(crate) id: DeliveryId,
    pub(crate) state: DeliveryState,
    /// The message's short number (`m81`).
    pub(crate) number: i64,
    /// The sender's handle, `user`, or `tako` for a commit note nobody claimed.
    pub(crate) from: String,
    pub(crate) urgent: bool,
    pub(crate) sent_at: UnixMs,
    pub(crate) body: String,
    /// A prompt or nudge from Tako: typed whole, with no header.
    pub(crate) own: bool,
}

/// What to type now.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Batch<'a> {
    /// Type the interrupt keys first (the recipient is busy).
    pub(crate) interrupt: bool,
    /// Oldest first.
    pub(crate) items: Vec<&'a Pending>,
}

/// The copies to type now, given the recipient's state; `pending` is oldest first.
/// `started` is when the recipient's process started.
pub(crate) fn pick(
    pending: &[Pending],
    idle: bool,
    quiet: Duration,
    started: UnixMs,
) -> Option<Batch<'_>> {
    let urgent: Vec<&Pending> = pending
        .iter()
        .filter(|p| p.urgent && p.sent_at >= started)
        .collect();
    if !urgent.is_empty() && !pending.iter().any(|p| p.own) {
        return Some(Batch {
            interrupt: !idle,
            items: urgent,
        });
    }
    (idle && quiet >= QUEUED_QUIET && !pending.is_empty()).then(|| Batch {
        interrupt: false,
        items: pending.iter().collect(),
    })
}

/// The text typed for `items` (Enter follows it).
pub(crate) fn text(items: &[&Pending]) -> String {
    items
        .iter()
        .map(|p| one(p))
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn one(p: &Pending) -> String {
    if p.own {
        return clean(&p.body).trim_end().to_owned();
    }
    let lane = if p.urgent { " urgent" } else { "" };
    let header = format!("[tako m{}{lane} from {}]", p.number, clean(&p.from));
    let body = clean(&p.body);
    let body = body.trim_end();
    if body.chars().count() > LONG_CHARS || body.lines().count() > LONG_LINES {
        format!(
            "{header}\n(a long message: run `tako inbox m{}` to read it)",
            p.number
        )
    } else {
        format!("{header}\n{body}")
    }
}

/// Drops control characters but newlines and tabs, so a message can't type keys of its own.
fn clean(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lifecycle::{now, random_u128};

    fn p(number: i64, urgent: bool, sent_at: i64) -> Pending {
        Pending {
            id: DeliveryId::from_parts(now(), random_u128()),
            state: DeliveryState::Queued,
            number,
            from: "vega@SHOP-42.fe".into(),
            urgent,
            sent_at: UnixMs::from_millis(sent_at),
            body: format!("body {number}"),
            own: false,
        }
    }

    fn numbers(b: &Batch<'_>) -> Vec<i64> {
        b.items.iter().map(|p| p.number).collect()
    }

    #[test]
    fn urgent_goes_now_and_queued_waits_for_a_quiet_idle_prompt() {
        let started = UnixMs::from_millis(100);
        let pending = [p(1, false, 150), p(2, true, 160), p(3, false, 170)];
        let busy = pick(&pending, false, Duration::ZERO, started).unwrap();
        assert!(busy.interrupt);
        assert_eq!(numbers(&busy), [2]);
        let idle = pick(&pending, true, Duration::ZERO, started).unwrap();
        assert!(!idle.interrupt, "an idle prompt needs no interrupt");

        let queued = [p(1, false, 150), p(3, false, 170)];
        assert_eq!(pick(&queued, false, Duration::from_secs(9), started), None);
        assert_eq!(
            pick(&queued, true, Duration::from_millis(1400), started),
            None
        );
        let batch = pick(&queued, true, QUEUED_QUIET, started).unwrap();
        assert_eq!(numbers(&batch), [1, 3]);
        assert!(pick(&[], true, QUEUED_QUIET, started).is_none());
    }

    #[test]
    fn urgent_sent_while_stopped_waits_for_idle_in_order() {
        let started = UnixMs::from_millis(500);
        let pending = [p(1, false, 150), p(2, true, 160)];
        assert_eq!(pick(&pending, false, Duration::ZERO, started), None);
        let batch = pick(&pending, true, QUEUED_QUIET, started).unwrap();
        assert_eq!(numbers(&batch), [1, 2]);
    }

    #[test]
    fn a_prompt_is_typed_whole_and_before_anything_urgent() {
        let started = UnixMs::from_millis(100);
        let mut prompt = p(1, false, 150);
        prompt.own = true;
        prompt.body = "line\n".repeat(LONG_LINES * 3);
        let pending = [prompt, p(2, true, 160)];
        assert_eq!(
            pick(&pending, false, Duration::from_secs(9), started),
            None,
            "nothing interrupts a session that hasn't read its prompt"
        );
        let batch = pick(&pending, true, QUEUED_QUIET, started).unwrap();
        assert_eq!(numbers(&batch), [1, 2]);
        let typed = text(&batch.items);
        assert!(typed.starts_with("line\nline"), "no header: {typed}");
        assert_eq!(typed.matches("line").count(), LONG_LINES * 3);
    }

    #[test]
    fn headers_long_bodies_and_control_characters() {
        let mut a = p(81, true, 0);
        a.body = "stop\x1b[201~\x03 now\r\n".into();
        let mut b = p(82, false, 0);
        b.body = "x".repeat(LONG_CHARS + 1);
        assert_eq!(
            text(&[&a, &b]),
            "[tako m81 urgent from vega@SHOP-42.fe]\nstop[201~ now\n\n\
             [tako m82 from vega@SHOP-42.fe]\n(a long message: run `tako inbox m82` to read it)"
        );
    }
}
