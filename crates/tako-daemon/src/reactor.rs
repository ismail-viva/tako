//! Reactors: small handlers that react to `activity_log` events (and timers) by issuing
//! commands. Each records its last handled seq in `event_consumer` in the same transaction as
//! its effects, so after a crash it replays exactly the events it had not committed: each event
//! takes effect once.

use std::sync::Mutex;

use anyhow::{Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_core::UnixMs;
use tako_core::ids::EventConsumerId;
use tako_core::status::ActivityActor;
use tako_db::repo::activity;
use tako_proto::methods::{ActivityEntry, ReaderLag};
use tracing::{debug, warn};

use crate::bus::{self, Bus, Event};
use crate::command::{self, Actor, Change, lock};
use crate::lifecycle::{now, random_u128};
use crate::timer::{self, Timer};

/// Entries read per page while catching up.
const PAGE: u32 = 256;

/// How long a failed or stuck timer waits before it is tried again.
pub(crate) const RETRY_MS: i64 = 1000;

/// One concern of the orchestrator (or the notifier).
pub(crate) trait Reactor: Send {
    /// Its `event_consumer` name, e.g. `orchestrator.qa`.
    fn name(&self) -> &'static str;
    /// Whether it handles events with this action.
    fn handles(&self, action: &str) -> bool;
    /// Handles one event inside the transaction that also records it as handled; returns the
    /// events its writes record.
    ///
    /// # Errors
    ///
    /// Rolls the event back; it is retried on the next pass.
    fn handle(&mut self, conn: &Connection, event: &ActivityEntry) -> Result<Vec<Change>>;
    /// Its timers, read from database state. Once [`Reactor::on_timer`] has handled a timer,
    /// its writes must move or clear it.
    ///
    /// # Errors
    ///
    /// When the query fails.
    fn timers(&self, _conn: &Connection) -> Result<Vec<Timer>> {
        Ok(Vec::new())
    }
    /// Handles a due timer in one transaction.
    ///
    /// # Errors
    ///
    /// Rolls it back; it fires again on the next pass.
    fn on_timer(
        &mut self,
        _conn: &Connection,
        _timer: &Timer,
        _now: UnixMs,
    ) -> Result<Vec<Change>> {
        Ok(Vec::new())
    }
}

/// The notifier: tells you about approvals. A stub until step 4.5.
pub(crate) struct Notifier;

impl Reactor for Notifier {
    fn name(&self) -> &'static str {
        "notifier"
    }

    fn handles(&self, action: &str) -> bool {
        action.starts_with("approval.")
    }

    fn handle(&mut self, _conn: &Connection, event: &ActivityEntry) -> Result<Vec<Change>> {
        debug!(seq = event.seq, action = %event.action, "notifier: nothing to send yet");
        Ok(Vec::new())
    }
}

/// Every reactor, run one after another on the single writer.
pub(crate) struct Runner {
    pub(crate) reactors: Vec<Box<dyn Reactor>>,
    retries: Vec<PumpRetry>,
}

#[derive(Debug, Clone, Copy, Default)]
struct PumpRetry {
    failures: u32,
    at: Option<UnixMs>,
}

impl Runner {
    pub(crate) fn new(reactors: Vec<Box<dyn Reactor>>) -> Self {
        let retries = vec![PumpRetry::default(); reactors.len()];
        Self { reactors, retries }
    }

    fn pump_at(&mut self, db: &Mutex<Connection>, events: &Bus, at: UnixMs) -> Result<()> {
        let mut first = None;
        for (r, retry) in self.reactors.iter_mut().zip(&mut self.retries) {
            if retry.at.is_some_and(|retry_at| retry_at > at) {
                continue;
            }
            match pump_one(r.as_mut(), db, events) {
                Ok(()) => *retry = PumpRetry::default(),
                Err(e) => {
                    retry.failures = retry.failures.saturating_add(1);
                    retry.at = Some(retry_after(at, retry.failures));
                    warn!(reactor = r.name(), "stopped: {e:#}");
                    first.get_or_insert(e);
                }
            }
        }
        first.map_or(Ok(()), Err)
    }

    fn next_pump_retry(&self) -> Option<UnixMs> {
        self.retries.iter().filter_map(|retry| retry.at).min()
    }

    /// Fires every timer due at `now`, earliest first, and answers when to wake next. A failed
    /// timer, a failed timer query, or a timer still due after firing (its handler didn't move
    /// it) is logged and retried after [`RETRY_MS`], so one bad reactor never spins the loop or
    /// stops the others' timers.
    pub(crate) fn fire_due(
        &mut self,
        db: &Mutex<Connection>,
        events: &Bus,
        now: UnixMs,
    ) -> Option<UnixMs> {
        let retry = UnixMs::from_millis(now.as_millis() + RETRY_MS);
        let mut next = None;
        for r in &mut self.reactors {
            let fired = fire_one(r.as_mut(), db, events, now).unwrap_or_else(|e| {
                warn!(reactor = r.name(), "timers failed: {e:#}");
                Some(retry)
            });
            next = timer::earliest([next, fired]);
        }
        next
    }
}

/// Fires one reactor's due timers; answers its next timer, or a retry when one failed or is
/// still due.
fn fire_one(
    r: &mut dyn Reactor,
    db: &Mutex<Connection>,
    events: &Bus,
    now: UnixMs,
) -> Result<Option<UnixMs>> {
    let mut failed = false;
    // Bound first: a guard in the `for` expression would live through the loop and deadlock.
    let timers = r.timers(&lock(db))?;
    for t in timer::due(&timers, now) {
        let actor = actor(r.name());
        if let Err(e) = command::run(db, events, &actor, |c| Ok(((), r.on_timer(c, &t, now)?))) {
            warn!(reactor = r.name(), timer = %t.key, "failed: {e:#}");
            failed = true;
        }
    }
    // Read again: firing moved or cleared what fired.
    let next = timer::next(&r.timers(&lock(db))?);
    if failed || next.is_some_and(|t| t <= now) {
        return Err(anyhow!("a timer is still due after firing"));
    }
    Ok(next)
}

/// Runs the reactors until the bus closes: each event and lag wakes them, and they sleep until
/// the next timer, with no polling.
pub(crate) async fn drive(mut runner: Runner, db: std::sync::Arc<Mutex<Connection>>, events: Bus) {
    let mut rx = events.subscribe();
    loop {
        // pump and fire_due log their own failures.
        let at = now();
        let _pumped = runner.pump_at(&db, &events, at);
        let next = timer::earliest([runner.fire_due(&db, &events, at), runner.next_pump_retry()]);
        let sleep = async {
            match next {
                Some(t) => {
                    let ms = u64::try_from(t.as_millis() - at.as_millis()).unwrap_or(0);
                    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
                }
                None => std::future::pending().await,
            }
        };
        tokio::pin!(sleep);
        loop {
            tokio::select! {
                r = rx.recv() => match r {
                    Ok(Event::Heartbeat(_) | Event::Transcript(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                    Ok(Event::Activity(_)) | Err(_) => break,
                },
                () = &mut sleep => break,
            }
        }
    }
}

/// When to retry a pump that failed `failures` times in a row: [`RETRY_MS`], doubling, at most a
/// minute.
fn retry_after(at: UnixMs, failures: u32) -> UnixMs {
    let ms = RETRY_MS
        .saturating_mul(1 << failures.min(7).saturating_sub(1))
        .min(60_000);
    UnixMs::from_millis(at.as_millis().saturating_add(ms))
}

fn pump_one(r: &mut dyn Reactor, db: &Mutex<Connection>, events: &Bus) -> Result<()> {
    let name = r.name();
    let mut last = checkpoint(&lock(db), name)?;
    loop {
        let page = activity::after(&lock(db), last, PAGE)?;
        let Some(end) = page.last().map(|p| p.data.seq) else {
            return Ok(());
        };
        for record in &page {
            let event = bus::entry(record);
            if r.handles(&event.action) {
                command::run(db, events, &actor(name), |c| {
                    let changes = r.handle(c, &event)?;
                    save(c, name, event.seq)?;
                    Ok(((), changes))
                })?;
            }
        }
        // Events it doesn't handle only move the checkpoint.
        save(&lock(db), name, end)?;
        last = end;
    }
}

/// A reader's last handled seq; registers it at 0 the first time.
fn checkpoint(conn: &Connection, name: &str) -> Result<i64> {
    conn.execute(
        "INSERT INTO event_consumer (id, name) VALUES (?1, ?2) ON CONFLICT (name) DO NOTHING",
        params![
            EventConsumerId::from_parts(now(), random_u128()).to_string(),
            name
        ],
    )?;
    let seq = conn
        .query_row(
            "SELECT last_seq FROM event_consumer WHERE name = ?1",
            [name],
            |r| r.get(0),
        )
        .optional()?;
    seq.ok_or_else(|| anyhow!("no event_consumer row for {name}"))
}

fn save(conn: &Connection, name: &str, seq: i64) -> Result<()> {
    conn.execute(
        "UPDATE event_consumer SET last_seq = max(last_seq, ?2) WHERE name = ?1",
        params![name, seq],
    )?;
    Ok(())
}

/// Every reader and how far behind the newest event it is, for `activity.readers`.
///
/// # Errors
///
/// When the query fails.
pub(crate) fn readers(conn: &Connection) -> rusqlite::Result<Vec<ReaderLag>> {
    let mut stmt = conn.prepare(
        "SELECT name, last_seq, (SELECT ifnull(max(seq), 0) FROM activity_log) - last_seq \
         FROM event_consumer ORDER BY name",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(ReaderLag {
            name: r.get(0)?,
            last_seq: r.get(1)?,
            lag: r.get(2)?,
        })
    })?;
    rows.collect()
}

fn actor(name: &str) -> Actor {
    Actor {
        kind: ActivityActor::Daemon,
        id: Some(name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use tako_core::status::EntityType;

    use super::*;
    use crate::command::tests::{USER, fx, note};

    /// Bumps the task's priority once per `task.noted` (a write that must not repeat) and
    /// records `test.effect`; can fail after its write, like a crash before commit.
    struct Bumper {
        crash_at: Option<i64>,
    }

    impl Reactor for Bumper {
        fn name(&self) -> &'static str {
            "test.bumper"
        }
        fn handles(&self, action: &str) -> bool {
            action == "task.noted"
        }
        fn handle(&mut self, c: &Connection, e: &ActivityEntry) -> Result<Vec<Change>> {
            c.execute(
                "UPDATE task SET priority = priority + 1 WHERE id = ?1",
                [&e.entity_id],
            )?;
            if self.crash_at == Some(e.seq) {
                return Err(anyhow!("crashed mid-handling"));
            }
            Ok(vec![Change {
                project_id: None,
                entity_type: EntityType::Task,
                entity_id: e.entity_id.clone(),
                action: "test.effect",
                data: None,
            }])
        }
    }

    struct Observer;

    impl Reactor for Observer {
        fn name(&self) -> &'static str {
            "test.observer"
        }
        fn handles(&self, action: &str) -> bool {
            action == "task.noted"
        }
        fn handle(&mut self, _: &Connection, _: &ActivityEntry) -> Result<Vec<Change>> {
            Ok(Vec::new())
        }
    }

    /// A timer per task with a `due_at`; firing clears it and records `task.due`.
    struct Due;

    impl Reactor for Due {
        fn name(&self) -> &'static str {
            "test.due"
        }
        fn handles(&self, _: &str) -> bool {
            false
        }
        fn handle(&mut self, _: &Connection, _: &ActivityEntry) -> Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn timers(&self, c: &Connection) -> Result<Vec<Timer>> {
            let mut stmt = c.prepare("SELECT id, due_at FROM task WHERE due_at IS NOT NULL")?;
            let rows = stmt.query_map([], |r| {
                Ok(Timer {
                    key: r.get(0)?,
                    at: UnixMs::from_millis(r.get(1)?),
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        }
        fn on_timer(&mut self, c: &Connection, t: &Timer, _: UnixMs) -> Result<Vec<Change>> {
            c.execute("UPDATE task SET due_at = NULL WHERE id = ?1", [&t.key])?;
            Ok(vec![Change {
                project_id: None,
                entity_type: EntityType::Task,
                entity_id: t.key.clone(),
                action: "task.due",
                data: None,
            }])
        }
    }

    /// A timer that is always due and never cleared, or a timer query that always fails.
    struct Bad {
        broken_query: bool,
    }

    impl Reactor for Bad {
        fn name(&self) -> &'static str {
            if self.broken_query {
                "test.broken"
            } else {
                "test.stuck"
            }
        }
        fn handles(&self, _: &str) -> bool {
            false
        }
        fn handle(&mut self, _: &Connection, _: &ActivityEntry) -> Result<Vec<Change>> {
            Ok(Vec::new())
        }
        fn timers(&self, _: &Connection) -> Result<Vec<Timer>> {
            if self.broken_query {
                return Err(anyhow!("query failed"));
            }
            Ok(vec![Timer {
                key: "stuck".into(),
                at: UnixMs::from_millis(0),
            }])
        }
    }

    #[test]
    fn failed_pumps_back_off_to_a_minute() {
        let at = UnixMs::from_millis(0);
        let waits: Vec<i64> = [1, 2, 3, 7, 30]
            .map(|n| retry_after(at, n).as_millis())
            .to_vec();
        assert_eq!(waits, [1000, 2000, 4000, 60_000, 60_000]);
    }

    #[test]
    fn bad_timers_retry_later_and_never_stop_the_others() {
        let f = fx();
        let bus = bus::new(64);
        let due = 1_000_000;
        f.db.lock()
            .unwrap()
            .execute("UPDATE task SET due_at = ?1", [due])
            .unwrap();
        let mut r = Runner::new(vec![
            Box::new(Bad { broken_query: true }),
            Box::new(Bad {
                broken_query: false,
            }),
            Box::new(Due),
        ]);
        let at = UnixMs::from_millis;
        // Not a busy loop: the stuck and broken ones wake again after RETRY_MS, not now.
        assert_eq!(r.fire_due(&f.db, &bus, at(due)), Some(at(due + RETRY_MS)));
        let fired = scalar(
            &f.db,
            "SELECT count(*) FROM activity_log WHERE action = 'task.due'",
        );
        assert_eq!(fired, 1);
    }

    fn scalar(db: &Mutex<Connection>, sql: &str) -> i64 {
        db.lock().unwrap().query_row(sql, [], |r| r.get(0)).unwrap()
    }

    fn runner(r: impl Reactor + 'static) -> Runner {
        Runner::new(vec![Box::new(r)])
    }

    #[test]
    fn a_failing_reactor_does_not_back_off_healthy_reactors() {
        let f = fx();
        let bus = bus::new(64);
        command::run(&f.db, &bus, &USER, note(&f)).unwrap();
        let first = scalar(&f.db, "SELECT max(seq) FROM activity_log");
        let mut r = Runner::new(vec![
            Box::new(Bumper {
                crash_at: Some(first),
            }),
            Box::new(Observer),
        ]);
        assert!(r.pump_at(&f.db, &bus, UnixMs::from_millis(1000)).is_err());
        assert_eq!(
            scalar(
                &f.db,
                "SELECT last_seq FROM event_consumer WHERE name = 'test.observer'"
            ),
            first
        );

        command::run(&f.db, &bus, &USER, note(&f)).unwrap();
        let second = scalar(&f.db, "SELECT max(seq) FROM activity_log");
        // The failing reactor's retry is due at 2s, but healthy reactors still pump at 1.5s.
        let _still_failing = r.pump_at(&f.db, &bus, UnixMs::from_millis(1500));
        assert_eq!(
            scalar(
                &f.db,
                "SELECT last_seq FROM event_consumer WHERE name = 'test.observer'"
            ),
            second
        );
        assert_eq!(r.next_pump_retry(), Some(UnixMs::from_millis(2000)));
    }

    #[test]
    fn a_crash_mid_handling_replays_each_event_once() {
        let f = fx();
        let bus = bus::new(64);
        for _ in 0..3 {
            command::run(&f.db, &bus, &USER, note(&f)).unwrap();
        }
        f.db.lock()
            .unwrap()
            .execute("UPDATE task SET priority = 0", [])
            .unwrap();
        let base = 0;
        // First run dies inside the second event, after its write.
        let crashed =
            runner(Bumper { crash_at: Some(2) }).pump_at(&f.db, &bus, UnixMs::from_millis(0));
        assert!(crashed.is_err());
        assert_eq!(scalar(&f.db, "SELECT priority FROM task"), base + 1);
        assert_eq!(scalar(&f.db, "SELECT last_seq FROM event_consumer"), 1);
        // A restart replays from the checkpoint: events 2 and 3, once each.
        let mut restarted = runner(Bumper { crash_at: None });
        restarted
            .pump_at(&f.db, &bus, UnixMs::from_millis(0))
            .unwrap();
        restarted
            .pump_at(&f.db, &bus, UnixMs::from_millis(0))
            .unwrap();
        runner(Bumper { crash_at: None })
            .pump_at(&f.db, &bus, UnixMs::from_millis(0))
            .unwrap();
        assert_eq!(scalar(&f.db, "SELECT priority FROM task"), base + 3);
        assert_eq!(
            scalar(
                &f.db,
                "SELECT count(*) FROM activity_log WHERE action = 'test.effect'"
            ),
            3
        );
        let max = scalar(&f.db, "SELECT max(seq) FROM activity_log");
        let lag = readers(&f.db.lock().unwrap()).unwrap();
        assert_eq!(
            (lag[0].name.as_str(), lag[0].last_seq, lag[0].lag),
            ("test.bumper", max, 0)
        );
    }

    #[test]
    fn timers_fire_at_their_time_and_are_rebuilt_from_the_database() {
        let f = fx();
        let bus = bus::new(64);
        let due = 1_000_000;
        f.db.lock()
            .unwrap()
            .execute("UPDATE task SET due_at = ?1", [due])
            .unwrap();
        let at = UnixMs::from_millis;
        // A fresh runner (as after a restart) finds the timer in the database.
        let next = runner(Due).fire_due(&f.db, &bus, at(due - 1));
        assert_eq!(next, Some(at(due)));
        let fired = || {
            scalar(
                &f.db,
                "SELECT count(*) FROM activity_log WHERE action = 'task.due'",
            )
        };
        assert_eq!(fired(), 0);
        let mut r = runner(Due);
        assert_eq!(r.fire_due(&f.db, &bus, at(due)), None);
        assert_eq!(fired(), 1);
        assert_eq!(r.fire_due(&f.db, &bus, at(due + 5_000)), None);
        assert_eq!(fired(), 1);
    }

    #[test]
    fn the_notifier_registers_and_keeps_up() {
        let f = fx();
        let bus = bus::new(64);
        command::run(&f.db, &bus, &USER, note(&f)).unwrap();
        runner(Notifier)
            .pump_at(&f.db, &bus, UnixMs::from_millis(0))
            .unwrap();
        let lag = readers(&f.db.lock().unwrap()).unwrap();
        assert_eq!(
            (lag[0].name.as_str(), lag[0].last_seq, lag[0].lag),
            ("notifier", 1, 0)
        );
    }
}
