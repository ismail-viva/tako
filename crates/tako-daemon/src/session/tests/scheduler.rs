//! Step 10.5: the scheduler. Two workflow tasks with two workspaces each run in parallel within
//! the global, agent, track, workspace lock and dependency limits; a second pass starts nothing
//! twice; legacy tasks stay with the old queue.

use rusqlite::{Connection, params};
use tako_core::ids::{
    AgentId, AssignmentId, TaskId, TaskWorkspaceId, WorkflowDefinitionId, WorkflowVersionId,
    WorkspaceId,
};
use tako_core::status::{LifecycleState, StageStatus};
use tako_core::workflow::{Stage, StageType, WorkflowGraph};
use tako_db::repo::{self, execution::StageExecution, task::Task, task_flow};

use super::fx;
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::scheduler::{self, Pick};

struct Two {
    f: super::SessionFx,
    nova: AgentId,
    tasks: [TaskId; 2],
    /// Per task: backend, frontend.
    tws: [[TaskWorkspaceId; 2]; 2],
}

/// Two Ready workflow tasks, each on Backend and Frontend, Build (nova) then Test (rex).
fn setup() -> Two {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let nova = f.agent;
    let rex = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) SELECT ?1, 'Rex', 'rex', 'tester', 2, cli_adapter_id, 'own' \
         FROM agent WHERE id = ?2",
        params![rex.to_string(), nova.to_string()],
    )
    .unwrap();
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.role = Some("tester".into());
    let mut build = Stage::new("build", "Build", StageType::Build);
    build.role = Some("developer".into());
    let graph = WorkflowGraph::sequential(vec![build, test]);
    let (def, version) = (
        WorkflowDefinitionId::from_parts(now(), random_u128()),
        WorkflowVersionId::from_parts(now(), random_u128()),
    );
    conn.execute(
        "INSERT INTO workflow_definition (id, scope, scope_id, name) VALUES (?1, 'global', '', 'BT')",
        [def.to_string()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO workflow_version (id, definition_id, version, status, graph_json, \
         published_at) VALUES (?1, ?2, 1, 'published', ?3, 1)",
        params![
            version.to_string(),
            def.to_string(),
            graph.to_json().unwrap()
        ],
    )
    .unwrap();
    conn.execute(
        "UPDATE workflow_definition SET current_version_id = ?2 WHERE id = ?1",
        params![def.to_string(), version.to_string()],
    )
    .unwrap();
    let wss: Vec<WorkspaceId> = [("Backend", "be"), ("Frontend", "fe")]
        .iter()
        .map(|(name, short)| {
            let ws = WorkspaceId::from_parts(now(), random_u128());
            conn.execute(
                "INSERT INTO workspace (id, project_id, name, short_code, color, description, \
                 path, default_branch) VALUES (?1, ?2, ?3, ?4, '#123456', 'x', ?5, 'main')",
                params![
                    ws.to_string(),
                    f.project.to_string(),
                    name,
                    short,
                    format!("/r/{short}")
                ],
            )
            .unwrap();
            ws
        })
        .collect();
    let first = repo::get::<Task>(&conn, f.task).unwrap().unwrap().data;
    let second = TaskId::from_parts(now(), random_u128());
    repo::task::insert(&conn, second, f.project, |key| Task {
        key,
        title: "Second".into(),
        branch_name: "tako/shop-2".into(),
        ..first.clone()
    })
    .unwrap();
    let tasks = [f.task, second];
    let mut tws = [[TaskWorkspaceId::from_parts(now(), 0); 2]; 2];
    for (i, task) in tasks.iter().enumerate() {
        conn.execute(
            "UPDATE task SET engine = 'workflow', lifecycle_state = 'ready' WHERE id = ?1",
            [task.to_string()],
        )
        .unwrap();
        for (j, ws) in wss.iter().enumerate() {
            let tw = TaskWorkspaceId::from_parts(now(), random_u128());
            conn.execute(
                "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
                 worktree_mode, workflow_override_id) VALUES (?1, ?2, ?3, 'b', 'abc', 'own', ?4)",
                params![
                    tw.to_string(),
                    task.to_string(),
                    ws.to_string(),
                    def.to_string()
                ],
            )
            .unwrap();
            for (agent, role, lead) in [(nova, "developer", 1), (rex, "tester", 0)] {
                conn.execute(
                    "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, \
                     is_lead) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        AssignmentId::from_parts(now(), random_u128()).to_string(),
                        tw.to_string(),
                        agent.to_string(),
                        role,
                        lead
                    ],
                )
                .unwrap();
            }
            tws[i][j] = tw;
        }
    }
    drop(conn);
    Two {
        f,
        nova,
        tasks,
        tws,
    }
}

fn set(conn: &Connection, sql: &str) {
    conn.execute_batch(sql).unwrap();
}

fn global(conn: &Connection, key: &str, value: &str) {
    conn.execute(
        "INSERT INTO setting (id, scope, scope_id, key, value_json) VALUES (?1, 'global', '', ?2, ?3)
         ON CONFLICT (scope, scope_id, key) DO UPDATE SET value_json = excluded.value_json",
        params![
            tako_core::ids::SettingId::from_parts(now(), random_u128()).to_string(),
            key,
            value
        ],
    )
    .unwrap();
}

/// Opens runs and claims every pick, each in its own transaction; answers the picks.
fn pass(conn: &mut Connection) -> Vec<Pick> {
    let tx = conn.transaction().unwrap();
    scheduler::open_runs(&tx, now()).unwrap();
    tx.commit().unwrap();
    let picks = scheduler::picks(conn).unwrap();
    for p in &picks {
        let tx = conn.transaction().unwrap();
        let new = scheduler::session_for(p, format!("/tmp/{}", p.short), "b".into());
        let (claimed, _) = scheduler::claim(&tx, p, &new, now()).unwrap();
        assert!(claimed, "{} claimed", p.stage);
        tx.commit().unwrap();
    }
    picks
}

fn running(conn: &Connection) -> i64 {
    conn.query_row(
        "SELECT count(*) FROM stage_execution WHERE status = 'running'",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

fn lifecycle(conn: &Connection, task: TaskId) -> LifecycleState {
    task_flow::flow(conn, task)
        .unwrap()
        .unwrap()
        .lifecycle_state
}

#[test]
fn two_tasks_with_two_workspaces_run_in_parallel_within_limits() {
    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE agent SET max_concurrent_sessions = 4 WHERE id = '{}'",
            t.nova
        ),
    );

    let picks = pass(&mut conn);
    assert_eq!(picks.len(), 4, "every track starts Build");
    assert!(
        picks
            .iter()
            .all(|p| p.stage == "build" && p.agent == t.nova)
    );
    assert_eq!(
        picks[0].task, t.tasks[0],
        "higher priority, then older, first"
    );
    assert_eq!(running(&conn), 4);
    for task in t.tasks {
        assert_eq!(lifecycle(&conn, task), LifecycleState::InProgress);
    }
    let sessions: i64 = conn
        .query_row("SELECT count(*) FROM agent_session", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sessions, 4, "one session per task + workspace + agent");

    // One active stage per track: nothing more starts, and nothing starts twice.
    assert!(pass(&mut conn).is_empty());
    let tracks: i64 = conn
        .query_row("SELECT count(*) FROM workspace_execution", [], |r| r.get(0))
        .unwrap();
    assert_eq!(tracks, 4, "one run per task, one track per workspace");

    // A claim that lost the race is refused quietly.
    let p = &picks[0];
    let new = scheduler::session_for(p, "/tmp/be".into(), "b".into());
    let tx = conn.transaction().unwrap();
    assert!(!scheduler::claim(&tx, p, &new, now()).unwrap().0);
    drop(tx);

    // Build passes on one track: its Test goes to rex in a session of its own.
    let session: String = conn
        .query_row(
            "SELECT session_id FROM stage_execution WHERE workspace_execution_id = ?1",
            [p.track.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    let tx = conn.transaction().unwrap();
    let f = crate::orchestrator::executor::Finish {
        passed: true,
        text: "done".into(),
        ..Default::default()
    };
    crate::orchestrator::executor::finish(&tx, session.parse().unwrap(), &f, now()).unwrap();
    tx.commit().unwrap();
    let next = pass(&mut conn);
    assert_eq!(next.len(), 1);
    assert_eq!((next[0].track, next[0].stage.as_str()), (p.track, "test"));
    assert_ne!(next[0].agent, t.nova);
    let stages: Vec<_> = repo::list::<StageExecution>(&conn).unwrap();
    assert_eq!(
        stages
            .iter()
            .filter(|s| s.data.status == StageStatus::Running)
            .count(),
        4
    );
}

#[test]
fn the_global_and_agent_limits_hold() {
    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    // nova may run 3 sessions (the fixture's limit): the fourth Build waits.
    let picks = pass(&mut conn);
    assert_eq!(picks.len(), 3);
    assert!(pass(&mut conn).is_empty());

    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    global(&conn, "automation.max_active_stages", "2");
    assert_eq!(pass(&mut conn).len(), 2);
    assert!(pass(&mut conn).is_empty());
    assert_eq!(running(&conn), 2);
}

#[test]
fn a_shared_worktree_locks_its_workspace_to_one_task() {
    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE agent SET max_concurrent_sessions = 4 WHERE id = '{}';
             UPDATE task_workspace SET worktree_mode = 'shared' WHERE id IN ('{}', '{}');",
            t.nova, t.tws[0][0], t.tws[1][0]
        ),
    );
    let picks = pass(&mut conn);
    assert_eq!(picks.len(), 3, "the second task's Backend waits");
    assert!(!picks.iter().any(|p| p.task_workspace == t.tws[1][0]));
}

#[test]
fn a_workspace_waits_for_the_one_it_depends_on_and_tasks_for_theirs() {
    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task_workspace SET depends_on_task_workspace_id = '{}' WHERE id = '{}';
             INSERT INTO task_dependency (id, task_id, depends_on_task_id) VALUES ('dep', '{}', '{}');",
            t.tws[0][0], t.tws[0][1], t.tasks[1], t.tasks[0]
        ),
    );
    let picks = pass(&mut conn);
    assert_eq!(
        picks.len(),
        1,
        "Frontend waits for Backend, task 2 for task 1"
    );
    assert_eq!(picks[0].task_workspace, t.tws[0][0]);
    assert_eq!(lifecycle(&conn, t.tasks[1]), LifecycleState::Ready);
}

#[test]
fn legacy_tasks_stay_with_the_old_queue() {
    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    set(&conn, "UPDATE task SET engine = 'legacy'");
    assert!(pass(&mut conn).is_empty());
    let runs: i64 = conn
        .query_row("SELECT count(*) FROM execution_run", [], |r| r.get(0))
        .unwrap();
    assert_eq!(runs, 0);
    // The status mirror still follows a legacy task, but not a workflow one.
    set(
        &conn,
        &format!(
            "UPDATE task SET engine = 'workflow', lifecycle_state = 'in_progress' WHERE id = '{}';
             UPDATE task SET status = 'todo' WHERE id = '{}';",
            t.tasks[1], t.tasks[1]
        ),
    );
    assert_eq!(lifecycle(&conn, t.tasks[1]), LifecycleState::InProgress);
}
