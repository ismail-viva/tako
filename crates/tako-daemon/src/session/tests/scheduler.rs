//! Step 10.5: the scheduler. Two workflow tasks with two workspaces each run in parallel within
//! the global, agent, track, workspace lock and dependency limits; a second pass starts nothing
//! twice; legacy tasks stay with the old queue.

use rusqlite::{Connection, params};
use tako_core::ids::{
    AgentId, AssignmentId, TaskId, TaskWorkspaceId, WorkflowDefinitionId, WorkflowVersionId,
    WorkspaceId,
};
use tako_core::status::{LifecycleState, StageStatus};
use tako_core::workflow::{ParallelGroup, Stage, StageType, WorkflowGraph};
use tako_db::repo::{self, execution::StageExecution, task::Task, task_flow};

use super::fx;
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::executor::{self, Finish};
use crate::orchestrator::parent;
use crate::orchestrator::scheduler::{self, Pick};

struct Two {
    f: super::SessionFx,
    nova: AgentId,
    tasks: [TaskId; 2],
    /// Per task: backend, frontend.
    tws: [[TaskWorkspaceId; 2]; 2],
}

/// Build (nova) then Test (rex).
fn build_test() -> WorkflowGraph {
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.role = Some("tester".into());
    let mut build = Stage::new("build", "Build", StageType::Build);
    build.role = Some("developer".into());
    WorkflowGraph::sequential(vec![build, test])
}

/// Two Ready workflow tasks, each on Backend and Frontend, Build (nova) then Test (rex).
fn setup() -> Two {
    setup_with(&build_test())
}

/// Two Ready workflow tasks, each on Backend and Frontend, running `graph`.
fn setup_with(graph: &WorkflowGraph) -> Two {
    graph.validate().unwrap();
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

/// Opens runs, sums progress and claims every pick, each in its own transaction; answers the
/// picks.
fn pass(conn: &mut Connection) -> Vec<Pick> {
    let tx = conn.transaction().unwrap();
    scheduler::open_runs(&tx, now()).unwrap();
    parent::pass(&tx, now()).unwrap();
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

/// `tako stage done` from `session`.
fn pass_stage(conn: &mut Connection, session: &str) {
    let tx = conn.transaction().unwrap();
    let f = Finish {
        passed: true,
        text: "done".into(),
        ..Finish::default()
    };
    executor::finish(&tx, session.parse().unwrap(), &f, now()).unwrap();
    tx.commit().unwrap();
}

/// Passes every running stage; answers their keys.
fn pass_running(conn: &mut Connection) -> Vec<String> {
    let rows: Vec<(String, String)> = {
        let mut stmt = conn
            .prepare("SELECT session_id, stage_key FROM stage_execution WHERE status = 'running'")
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    for (session, _) in &rows {
        pass_stage(conn, session);
    }
    rows.into_iter().map(|(_, k)| k).collect()
}

fn progress(conn: &Connection, task: TaskId) -> u32 {
    task_flow::flow(conn, task).unwrap().unwrap().progress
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
    pass_stage(&mut conn, &session);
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

/// A task holds one of its project's `automation.max_parallel_tasks` slots while it has a
/// running run; the next Ready task opens its run when one frees up.
#[test]
fn a_project_runs_at_most_max_parallel_tasks_at_once() {
    let t = setup();
    let conn = t.f.db.lock().unwrap();
    global(&conn, "automation.max_parallel_tasks", "1");
    let open = |conn: &Connection| -> Vec<TaskId> { scheduler::open_runs(conn, now()).unwrap().0 };
    assert_eq!(open(&conn), [t.tasks[0]]);
    assert!(open(&conn).is_empty(), "the second task waits for the slot");
    assert_eq!(scheduler::running_tasks(&conn, t.f.project).unwrap(), 1);
    set(
        &conn,
        &format!(
            "UPDATE execution_run SET status = 'succeeded';
             UPDATE task SET lifecycle_state = 'done' WHERE id = '{}';",
            t.tasks[0]
        ),
    );
    assert_eq!(open(&conn), [t.tasks[1]]);
    global(&conn, "automation.max_parallel_tasks", "2");
    assert!(
        open(&conn).is_empty(),
        "nothing else is Ready without a run"
    );
    drop(conn);
}

#[test]
fn a_two_workspace_task_moves_from_ready_through_in_progress_to_delivery() {
    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task SET engine = 'legacy' WHERE id = '{}'",
            t.tasks[1]
        ),
    );
    let task = t.tasks[0];
    assert_eq!(lifecycle(&conn, task), LifecycleState::Ready);

    assert_eq!(pass(&mut conn).len(), 2, "Build on Backend and Frontend");
    assert_eq!(lifecycle(&conn, task), LifecycleState::InProgress);
    assert_eq!(progress(&conn, task), 0);

    assert_eq!(pass_running(&mut conn), ["build", "build"]);
    assert_eq!(pass(&mut conn).len(), 2, "Test on both");
    assert_eq!(progress(&conn, task), 50, "two of four required stages");

    // Backend's Test passes first: the task is still in progress, at 75%.
    let be: String = conn
        .query_row(
            "SELECT s.session_id FROM stage_execution s
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             WHERE s.status = 'running' AND we.task_workspace_id = ?1",
            [t.tws[0][0].to_string()],
            |r| r.get(0),
        )
        .unwrap();
    pass_stage(&mut conn, &be);
    assert!(pass(&mut conn).is_empty());
    assert_eq!(progress(&conn, task), 75);
    let deliveries = |c: &Connection| -> i64 {
        c.query_row("SELECT count(*) FROM delivery_run", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(deliveries(&conn), 0);

    pass_running(&mut conn);
    assert!(pass(&mut conn).is_empty());
    assert_eq!(progress(&conn, task), 100);
    assert_eq!(lifecycle(&conn, task), LifecycleState::InProgress);
    let (status, delivery): (String, String) = conn
        .query_row(
            "SELECT er.status, d.status FROM execution_run er
             JOIN delivery_run d ON d.run_id = er.id WHERE er.task_id = ?1",
            [task.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (status.as_str(), delivery.as_str()),
        ("succeeded", "pending")
    );
    // A succeeded run doesn't open again, and delivery is queued once.
    assert!(pass(&mut conn).is_empty());
    assert_eq!(deliveries(&conn), 1);
}

#[test]
fn the_integration_stage_waits_for_every_workspace() {
    let mut validate = Stage::new("validate", "Integration", StageType::Validate);
    validate.role = Some("tester".into());
    let mut build = Stage::new("build", "Build", StageType::Build);
    build.role = Some("developer".into());
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.role = Some("tester".into());
    let t = setup_with(&WorkflowGraph::sequential(vec![build, test, validate]));
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task SET engine = 'legacy' WHERE id = '{}'",
            t.tasks[1]
        ),
    );
    pass(&mut conn);
    pass_running(&mut conn);
    pass(&mut conn);
    // Backend finishes Test first: its Validate waits for Frontend.
    let be: String = conn
        .query_row(
            "SELECT s.session_id FROM stage_execution s
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             WHERE s.status = 'running' AND we.task_workspace_id = ?1",
            [t.tws[0][0].to_string()],
            |r| r.get(0),
        )
        .unwrap();
    pass_stage(&mut conn, &be);
    assert!(pass(&mut conn).is_empty(), "Backend's integration waits");
    assert_eq!(pass_running(&mut conn), ["test"]);
    let both = pass(&mut conn);
    assert_eq!(both.len(), 2);
    assert!(both.iter().all(|p| p.stage == "validate"));
}

#[test]
fn a_parallel_group_moves_on_only_when_every_member_passed() {
    let mut graph = build_test();
    let mut docs = Stage::new("docs", "Docs", StageType::Build);
    docs.role = Some("developer".into());
    graph.stages.insert(1, docs);
    graph.parallel.push(ParallelGroup {
        key: "work".into(),
        name: "Work".into(),
        stages: vec!["build".into(), "docs".into()],
    });
    let t = setup_with(&graph);
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task SET engine = 'legacy' WHERE id = '{}';
             DELETE FROM task_workspace WHERE id = '{}';",
            t.tasks[1], t.tws[0][1]
        ),
    );
    assert_eq!(pass(&mut conn)[0].stage, "build");
    pass_running(&mut conn);
    let next = pass(&mut conn);
    assert_eq!(
        next[0].stage, "docs",
        "the group waits for its second member"
    );
    pass_running(&mut conn);
    assert_eq!(pass(&mut conn)[0].stage, "test");
}
