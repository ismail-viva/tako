//! Step 10.2: stage sessions are scoped by task + workspace + agent (the spec's five rules), and
//! two stages racing for one scope end up in one session.

use std::sync::{Arc, Barrier};

use rusqlite::{Connection, TransactionBehavior, params};
use tako_core::ids::{AgentId, TaskId, TaskWorkspaceId, WorkspaceId};
use tako_core::status::SessionStatus;
use tako_db::repo::task::{self, Task};

use super::super::lifecycle::NewSession;
use super::super::scope::{self, Scoped};
use super::{fx, new_session};
use crate::lifecycle::{now, random_u128};

struct Two {
    f: super::SessionFx,
    rex: AgentId,
    other_task: TaskId,
    /// [task][workspace]: Backend and Frontend of the fixture's task, then Backend of a second
    /// task.
    tws: [[TaskWorkspaceId; 2]; 2],
}

fn setup() -> Two {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let rex = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) SELECT ?1, 'Rex', 'rex', 'reviewer', 2, cli_adapter_id, 'shared' \
         FROM agent WHERE id = ?2",
        params![rex.to_string(), f.agent.to_string()],
    )
    .unwrap();
    let ws = [
        WorkspaceId::from_parts(now(), random_u128()),
        WorkspaceId::from_parts(now(), random_u128()),
    ];
    for (w, code) in ws.iter().zip(["be", "fe"]) {
        conn.execute(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
             default_branch) VALUES (?1, ?2, ?3, ?3, '#123456', 'x', ?4, 'main')",
            params![
                w.to_string(),
                f.project.to_string(),
                code,
                format!("/r/{code}")
            ],
        )
        .unwrap();
    }
    let base = tako_db::repo::get::<Task>(&conn, f.task)
        .unwrap()
        .unwrap()
        .data;
    let other_task = task::insert(
        &conn,
        TaskId::from_parts(now(), random_u128()),
        f.project,
        |key| Task {
            branch_name: format!("tako/{key}"),
            key,
            ..base.clone()
        },
    )
    .unwrap()
    .id;
    let tw = |task: TaskId, w: WorkspaceId| {
        let id = TaskWorkspaceId::from_parts(now(), random_u128());
        conn.execute(
            "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
             worktree_mode) VALUES (?1, ?2, ?3, 'b', 'abc', 'shared')",
            params![id.to_string(), task.to_string(), w.to_string()],
        )
        .unwrap();
        id
    };
    let tws = [
        [tw(f.task, ws[0]), tw(f.task, ws[1])],
        [tw(other_task, ws[0]), tw(other_task, ws[1])],
    ];
    drop(conn);
    Two {
        f,
        rex,
        other_task,
        tws,
    }
}

fn stage_session(
    t: &Two,
    task: TaskId,
    tw: TaskWorkspaceId,
    agent: AgentId,
    handle: &str,
) -> NewSession {
    let mut new = new_session(&t.f);
    new.task_id = Some(task);
    new.task_workspace_id = Some(tw);
    new.agent_id = agent;
    new.handle = handle.into();
    new
}

/// Runs one stage's lookup in its own write transaction and answers the session id and whether
/// it was created.
fn stage(conn: &mut Connection, new: &NewSession) -> (tako_core::ids::SessionId, bool) {
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let scoped = scope::lookup_or_create(&tx, new, now()).unwrap();
    let out = (
        scoped.session().id,
        matches!(scoped, Scoped::Created { .. }),
    );
    tx.commit().unwrap();
    out
}

#[test]
fn the_five_session_rules_hold() {
    let t = setup();
    let nova = t.f.agent;
    let [[a_be, a_fe], [b_be, _]] = t.tws;
    let mut conn = t.f.db.lock().unwrap();

    // Task A, Backend: Build and Test with nova share session A; Review with rex gets session B.
    let (build, created) = stage(
        &mut conn,
        &stage_session(&t, t.f.task, a_be, nova, "nova@A.be"),
    );
    assert!(created);
    let (test, created) = stage(
        &mut conn,
        &stage_session(&t, t.f.task, a_be, nova, "nova@A.be"),
    );
    assert_eq!(
        (test, created),
        (build, false),
        "rule 1: same agent, same task and workspace"
    );
    let (review, _) = stage(
        &mut conn,
        &stage_session(&t, t.f.task, a_be, t.rex, "rex@A.be"),
    );
    assert_ne!(
        review, build,
        "rule 2: different agents get different sessions"
    );

    // Task A, Frontend: the same two agents get sessions C and D.
    let (fe_build, _) = stage(
        &mut conn,
        &stage_session(&t, t.f.task, a_fe, nova, "nova@A.fe"),
    );
    let (fe_review, _) = stage(
        &mut conn,
        &stage_session(&t, t.f.task, a_fe, t.rex, "rex@A.fe"),
    );
    assert_ne!(fe_build, build, "rule 3: same agent, other workspace");
    assert_ne!(fe_review, review, "rule 3: same agent, other workspace");

    // Task B, Backend: same agent and workspace, other task.
    let (b_build, _) = stage(
        &mut conn,
        &stage_session(&t, t.other_task, b_be, nova, "nova@B.be"),
    );
    assert!(
        ![build, review, fe_build, fe_review].contains(&b_build),
        "rule 4: other task"
    );

    // Fix goes back to nova on Backend after rex's review: nova's session again.
    let (fix, created) = stage(
        &mut conn,
        &stage_session(&t, t.f.task, a_be, nova, "nova@A.be"),
    );
    assert_eq!(
        (fix, created),
        (build, false),
        "rule 5: returning to an earlier agent"
    );

    let sessions: i64 = conn
        .query_row("SELECT count(*) FROM agent_session", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sessions, 5);
}

#[test]
fn a_crashed_session_is_resumed_and_a_cleared_one_hands_off() {
    let t = setup();
    let nova = t.f.agent;
    let a_be = t.tws[0][0];
    let mut conn = t.f.db.lock().unwrap();
    let new = stage_session(&t, t.f.task, a_be, nova, "nova@A.be");
    let (first, _) = stage(&mut conn, &new);

    // A crash leaves the row failed but not closed: the next stage resumes the same session.
    conn.execute(
        "UPDATE agent_session SET status = 'failed', stop_reason = 'crash' WHERE id = ?1",
        [first.to_string()],
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    match scope::lookup_or_create(&tx, &new, now()).unwrap() {
        Scoped::Reuse { session, resume } => {
            assert_eq!(session.id, first);
            assert_eq!(session.data.status, SessionStatus::Failed);
            assert!(resume);
        }
        other => panic!("expected the crashed session back, got {other:?}"),
    }
    drop(tx);

    // After /clear the session is closed: the next stage starts a new one with a handoff from it.
    conn.execute(
        "UPDATE agent_session SET status = 'closed', closed_at = 1, closed_reason = 'cleared' \
         WHERE id = ?1",
        [first.to_string()],
    )
    .unwrap();
    let tx = conn.transaction().unwrap();
    match scope::lookup_or_create(&tx, &new, now()).unwrap() {
        Scoped::Created {
            session,
            previous,
            changes,
        } => {
            assert_ne!(session.id, first);
            assert_eq!(previous, Some(first));
            assert_eq!(changes[0].action, "session.created");
        }
        other => panic!("expected a new session, got {other:?}"),
    }
}

#[test]
fn a_stage_session_needs_its_scope() {
    let t = setup();
    let conn = t.f.db.lock().unwrap();
    let mut new = new_session(&t.f);
    new.task_workspace_id = None;
    assert!(scope::lookup_or_create(&conn, &new, now()).is_err());
}

#[test]
fn two_parallel_stages_share_one_session() {
    let t = setup();
    let path: String = {
        let conn = t.f.db.lock().unwrap();
        conn.query_row("PRAGMA database_list", [], |r| r.get(2))
            .unwrap()
    };
    let new = stage_session(&t, t.f.task, t.tws[0][0], t.f.agent, "nova@A.be");
    let gate = Arc::new(Barrier::new(2));
    let runs: Vec<_> = (0..2)
        .map(|_| {
            let (path, new, gate) = (path.clone(), new.clone(), Arc::clone(&gate));
            std::thread::spawn(move || {
                let mut conn = tako_db::open(std::path::Path::new(&path)).unwrap();
                gate.wait();
                stage(&mut conn, &new)
            })
        })
        .collect();
    let results: Vec<_> = runs.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results[0].0, results[1].0, "one session for the scope");
    assert_eq!(
        results.iter().filter(|(_, created)| *created).count(),
        1,
        "exactly one stage created it"
    );
}
