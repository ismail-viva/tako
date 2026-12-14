//! The command layer: each command validates, changes rows and appends its events to
//! `activity_log` in one transaction (a transactional outbox); after commit the events go on the
//! bus. Statuses change only through tako-core's state machines.

use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::{Result, anyhow};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{Value, json};
use tako_core::ids::{ActivityLogId, ProjectId, TaskId};
use tako_core::machine::{self, Guards, task::TaskEvent};
use tako_core::status::{ActivityActor, EntityType, TaskStatus};
use tako_db::repo::{
    self,
    activity::{self, ActivityLog},
    task::Task,
};
use tracing::warn;

use crate::bus::{self, Bus, Event};
use crate::lifecycle::{now, random_u128};

/// Who issued a command.
#[derive(Debug, Clone)]
pub(crate) struct Actor {
    pub(crate) kind: ActivityActor,
    pub(crate) id: Option<String>,
}

impl Actor {
    /// The daemon itself.
    pub(crate) const fn daemon() -> Self {
        Self {
            kind: ActivityActor::Daemon,
            id: None,
        }
    }
}

/// One event a command records.
#[derive(Debug, Clone)]
pub(crate) struct Change {
    pub(crate) project_id: Option<ProjectId>,
    pub(crate) entity_type: EntityType,
    pub(crate) entity_id: String,
    /// e.g. `task.status_changed`.
    pub(crate) action: &'static str,
    /// Before and after values.
    pub(crate) data: Option<Value>,
}

/// Locks the single writer. A panic while it was held poisons the mutex, but the connection is
/// still good once any transaction the panic left open is rolled back, so one panic doesn't
/// wedge every later command, heartbeat and shutdown.
pub(crate) fn lock(db: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|poisoned| {
        db.clear_poison();
        let conn = poisoned.into_inner();
        if !conn.is_autocommit() {
            warn!("rolling back a transaction left open by a panic");
            if let Err(e) = conn.execute_batch("ROLLBACK") {
                warn!("rollback failed: {e}");
            }
        }
        conn
    })
}

/// Runs `command` in one `BEGIN IMMEDIATE` transaction on the single writer, appends its changes
/// to `activity_log`, commits, then publishes them. When anything fails, nothing is written and
/// nothing is published.
///
/// # Errors
///
/// What `command` returned, or a database error.
pub(crate) fn run<T>(
    db: &Mutex<Connection>,
    events: &Bus,
    actor: &Actor,
    command: impl FnOnce(&Connection) -> Result<(T, Vec<Change>)>,
) -> Result<T> {
    let mut conn = lock(db);
    // Dropping the transaction on any early return rolls it back.
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (value, changes) = command(&tx)?;
    let mut entries = Vec::with_capacity(changes.len());
    for c in changes {
        let id = ActivityLogId::from_parts(now(), random_u128());
        let record = activity::append(&tx, id, |seq| ActivityLog {
            seq,
            project_id: c.project_id,
            entity_type: c.entity_type,
            entity_id: c.entity_id,
            actor_type: actor.kind,
            actor_id: actor.id.clone(),
            action: c.action.to_owned(),
            data_json: c.data.map(|d| d.to_string()),
        })?;
        entries.push(bus::entry(&record));
    }
    tx.commit()?;
    // Still under the lock, so events reach the bus in seq order.
    for e in entries {
        let _receivers = events.send(Event::Activity(Arc::new(e)));
    }
    Ok(value)
}

/// Moves a task through its state machine. Run it inside [`run`].
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the first task commands arrive in step 4.3")
)]
///
/// # Errors
///
/// When the task doesn't exist, the machine refuses the move, or the write fails.
pub(crate) fn transition_task(
    conn: &Connection,
    id: TaskId,
    event: TaskEvent,
    guards: &Guards,
) -> Result<(TaskStatus, Vec<Change>)> {
    let mut task = repo::get::<Task>(conn, id)?.ok_or_else(|| anyhow!("no task {id}"))?;
    let from = task.data.status;
    let to = machine::task::transition(from, event, guards).inspect_err(|e| {
        warn!(task = %id, "refused: {e}");
    })?;
    task.data.status = to;
    repo::update(conn, id, &task.data)?;
    let change = Change {
        project_id: Some(task.data.project_id),
        entity_type: EntityType::Task,
        entity_id: id.to_string(),
        action: "task.status_changed",
        data: Some(
            json!({ "event": event.as_str(), "from": from.to_string(), "to": to.to_string() }),
        ),
    };
    Ok((to, vec![change]))
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::collections::BTreeSet;

    use tako_core::status::ProjectStatus;
    use tako_db::repo::project::Project;
    use tako_proto::methods::topics;
    use tako_proto::methods::{ActivityFilter, ActivitySinceParams, EventParams, SubscriptionId};
    use tokio::sync::mpsc;

    use super::*;

    pub(crate) const USER: Actor = Actor {
        kind: ActivityActor::User,
        id: None,
    };

    pub(crate) struct Fx {
        _dir: tempfile::TempDir,
        pub(crate) db: Mutex<Connection>,
        pub(crate) project: ProjectId,
        pub(crate) task: TaskId,
    }

    pub(crate) fn fx() -> Fx {
        let dir = tempfile::tempdir().unwrap();
        let conn = tako_db::open(&dir.path().join("t.db")).unwrap();
        tako_db::seed::seed_builtins(&conn).unwrap();
        let project = ProjectId::from_parts(now(), random_u128());
        repo::insert(
            &conn,
            project,
            &Project {
                name: "Shop".into(),
                key_prefix: "SHOP".parse().unwrap(),
                description: None,
                status: ProjectStatus::Backlog,
                lead_agent_id: None,
                next_task_no: 1,
                archived_at: None,
            },
        )
        .unwrap();
        let mode: String = conn
            .query_row("SELECT id FROM work_mode LIMIT 1", [], |r| r.get(0))
            .unwrap();
        let task = TaskId::from_parts(now(), random_u128());
        repo::task::insert(&conn, task, project, |key| Task {
            project_id: project,
            key,
            title: "Export CSV".into(),
            description: None,
            goal: None,
            scope: None,
            acceptance_criteria: None,
            definition_of_done: None,
            risks: None,
            status: TaskStatus::Backlog,
            blocked_reason: None,
            priority: 2,
            work_mode_id: mode.parse().unwrap(),
            lead_agent_id: None,
            branch_name: "tako/shop-1".into(),
            iteration: 1,
            parent_task_id: None,
            created_by_agent_id: None,
            queued_at: None,
            due_at: None,
            started_at: None,
            completed_at: None,
        })
        .unwrap();
        Fx {
            _dir: dir,
            db: Mutex::new(conn),
            project,
            task,
        }
    }

    fn count(db: &Mutex<Connection>, table: &str) -> i64 {
        db.lock()
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    fn status(f: &Fx) -> TaskStatus {
        repo::get::<Task>(&f.db.lock().unwrap(), f.task)
            .unwrap()
            .unwrap()
            .data
            .status
    }

    /// A command that records one event about the task.
    pub(crate) fn note(f: &Fx) -> impl FnOnce(&Connection) -> Result<((), Vec<Change>)> {
        let (project, task) = (f.project, f.task);
        move |_| {
            Ok((
                (),
                vec![Change {
                    project_id: Some(project),
                    entity_type: EntityType::Task,
                    entity_id: task.to_string(),
                    action: "task.noted",
                    data: None,
                }],
            ))
        }
    }

    #[test]
    fn a_transition_commits_its_row_and_event() {
        let f = fx();
        let bus = bus::new(16);
        let mut rx = bus.subscribe();
        let to = run(&f.db, &bus, &USER, |c| {
            transition_task(c, f.task, TaskEvent::Queue, &Guards::default())
        })
        .unwrap();
        assert_eq!(to, TaskStatus::Todo);
        assert_eq!(status(&f), TaskStatus::Todo);
        let Ok(Event::Activity(e)) = rx.try_recv() else {
            panic!("no event")
        };
        assert_eq!((e.seq, e.action.as_str()), (1, "task.status_changed"));
        assert_eq!(e.project_id, Some(f.project.to_string()));
        assert!(e.data_json.as_deref().unwrap().contains(r#""to":"todo""#));
    }

    #[test]
    fn a_failed_command_leaves_no_rows_and_no_event() {
        let f = fx();
        let bus = bus::new(16);
        let mut rx = bus.subscribe();
        // The machine refuses: backlog can't start.
        let refused = run(&f.db, &bus, &USER, |c| {
            transition_task(c, f.task, TaskEvent::Start, &Guards::default())
        });
        assert!(refused.unwrap_err().to_string().contains("cannot move"));
        // The command wrote rows, then failed after its own validation.
        let failed: Result<()> = run(&f.db, &bus, &USER, |c| {
            let (_, changes) = transition_task(c, f.task, TaskEvent::Queue, &Guards::default())?;
            assert_eq!(changes.len(), 1);
            Err(anyhow!("validation failed after the write"))
        });
        assert!(failed.is_err());
        assert_eq!(status(&f), TaskStatus::Backlog);
        assert_eq!(count(&f.db, "activity_log"), 0);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn subscribers_see_events_in_seq_order() {
        let f = Arc::new(fx());
        let bus = bus::new(1024);
        let mut rx = bus.subscribe();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    for _ in 0..25 {
                        run(&f.db, &bus, &USER, note(&f)).unwrap();
                    }
                });
            }
        });
        let seqs: Vec<i64> = std::iter::from_fn(|| match rx.try_recv() {
            Ok(Event::Activity(e)) => Some(e.seq),
            _ => None,
        })
        .collect();
        assert_eq!(seqs, (1..=100).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn a_lagging_subscriber_recovers_with_since() {
        let f = fx();
        let bus = bus::new(4);
        let rx = bus.subscribe();
        // 20 commits before the subscriber reads anything: it falls 16 behind.
        for _ in 0..20 {
            run(&f.db, &bus, &USER, note(&f)).unwrap();
        }
        let filter = ActivityFilter {
            project_id: Some(f.project.to_string()),
            ..Default::default()
        };
        let (out, mut inbox) = mpsc::channel(64);
        let forward = tokio::spawn(bus::forward(
            rx,
            SubscriptionId(1),
            topics::ACTIVITY,
            filter.clone(),
            out,
            || true,
        ));
        drop(bus);
        let mut seen = BTreeSet::new();
        let mut last = 0;
        while let Some(bytes) = inbox.recv().await {
            let note: Value = serde_json::from_slice(&bytes).unwrap();
            let p: EventParams = serde_json::from_value(note["params"].clone()).unwrap();
            if p.data.get("lagged").is_some() {
                // Resync the way a client does: page through activity.since from the last seq.
                loop {
                    let page = bus::since(
                        &f.db.lock().unwrap(),
                        &ActivitySinceParams {
                            after: last,
                            limit: Some(7),
                            filter: filter.clone(),
                        },
                    )
                    .unwrap();
                    for e in page.entries {
                        assert!(seen.insert(e.seq));
                    }
                    if page.until == last {
                        break;
                    }
                    last = page.until;
                }
                continue;
            }
            let seq = p.data["seq"].as_i64().unwrap();
            if seq > last {
                assert!(seen.insert(seq));
                last = seq;
            }
        }
        forward.await.unwrap();
        assert_eq!(seen, (1..=20).collect::<BTreeSet<_>>());
    }

    #[test]
    fn filters_pick_by_project_and_entity() {
        let f = fx();
        let bus = bus::new(16);
        run(&f.db, &bus, &USER, note(&f)).unwrap();
        let since = |filter| {
            bus::since(
                &f.db.lock().unwrap(),
                &ActivitySinceParams {
                    after: 0,
                    limit: None,
                    filter,
                },
            )
            .unwrap()
            .entries
            .len()
        };
        let mine = ActivityFilter {
            entity_type: Some("task".into()),
            entity_id: Some(f.task.to_string()),
            ..Default::default()
        };
        let other = ActivityFilter {
            project_id: Some("01H000000000000000000000AA".into()),
            ..Default::default()
        };
        assert_eq!((since(mine), since(other)), (1, 0));
    }
}
