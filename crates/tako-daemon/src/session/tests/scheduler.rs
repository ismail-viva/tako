//! Step 10.5: the scheduler. Two workflow tasks with two workspaces each run in parallel within
//! the global, agent, track and dependency limits; a second pass starts nothing
//! twice; a project runs at most `automation.max_parallel_tasks` tasks; a Human Approval stage
//! waits for your decision.

use rusqlite::{Connection, params};
use tako_core::ids::{
    AgentId, AssignmentId, TaskId, TaskWorkspaceId, WorkflowDefinitionId, WorkflowVersionId,
    WorkspaceId,
};
use tako_core::status::{LifecycleState, StageStatus, WorktreeMode};
use tako_core::workflow::{ExecutionMode, Stage, StageType};
use tako_db::repo::{self, execution::StageExecution, task::Task, task_flow};

use super::format1::Format1;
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
fn build_test() -> Format1 {
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.role = Some("tester".into());
    let mut build = Stage::new("build", "Build", StageType::Build);
    build.role = Some("developer".into());
    Format1::sequential(vec![build, test])
}

/// Two Ready workflow tasks, each on Backend and Frontend, Build (nova) then Test (rex).
fn setup() -> Two {
    setup_with(&build_test())
}

/// Two Ready workflow tasks, each on Backend and Frontend, running `graph`.
fn setup_with(graph: &Format1) -> Two {
    setup_json(&graph.json())
}

/// Two Ready workflow tasks, each on Backend and Frontend, running the stored workflow `json`.
fn setup_json(json: &str) -> Two {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let nova = f.agent;
    let rex = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) SELECT ?1, 'Rex', 'rex', 'tester', 2, cli_adapter_id, 'shared' \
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
        params![version.to_string(), def.to_string(), json],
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
            "UPDATE task SET lifecycle_state = 'ready' WHERE id = ?1",
            [task.to_string()],
        )
        .unwrap();
        for (j, ws) in wss.iter().enumerate() {
            let tw = TaskWorkspaceId::from_parts(now(), random_u128());
            conn.execute(
                "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
                 worktree_mode, workflow_override_id) VALUES (?1, ?2, ?3, 'b', 'abc', 'shared', ?4)",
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
        let (claimed, _) = scheduler::claim(&tx, p, &new, false, now()).unwrap();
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
    assert!(!scheduler::claim(&tx, p, &new, false, now()).unwrap().0);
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

/// Each task has its own worktree per workspace (`KEY/<ws>`), so two tasks on one workspace run
/// at once; agents on one track share it, one stage at a time.
#[test]
fn two_tasks_on_one_workspace_run_in_their_own_task_worktrees() {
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
    assert_eq!(picks.len(), 4, "both tasks' Backend and Frontend start");
    assert!(picks.iter().all(|p| p.mode == WorktreeMode::Shared));
    let paths: std::collections::HashSet<String> = picks
        .iter()
        .map(|p| format!("{}/{}", p.task_key, p.short))
        .collect();
    assert_eq!(paths.len(), 4);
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
            "UPDATE task SET lifecycle_state = 'backlog' WHERE id = '{}'",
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
    let t = setup_with(&Format1::sequential(vec![build, test, validate]));
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task SET lifecycle_state = 'backlog' WHERE id = '{}'",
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
    graph.parallel.push(serde_json::json!({
        "key": "work", "name": "Work", "stages": ["build", "docs"],
    }));
    let t = setup_with(&graph);
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task SET lifecycle_state = 'backlog' WHERE id = '{}';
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

/// With Test and Validate in one last group (Generic's Balanced graph), Validate still waits for
/// the other workspace, which counts as there once its own Test has passed.
#[test]
fn the_integration_stage_waits_at_the_end_of_a_group_too() {
    let doc = tako_core::workflow::templates::by_code("generic")
        .unwrap()
        .doc();
    let t = setup_json(&doc.to_json().unwrap());
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE task SET lifecycle_state = 'backlog' WHERE id = '{}'",
            t.tasks[1]
        ),
    );
    for stage in ["analyze", "build"] {
        assert!(pass(&mut conn).iter().all(|p| p.stage == stage), "{stage}");
        pass_running(&mut conn);
    }
    assert_eq!(pass(&mut conn).len(), 2);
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
    assert!(pass(&mut conn).is_empty(), "Backend's Validate waits");
    assert_eq!(pass_running(&mut conn), ["test"]);
    let both = pass(&mut conn);
    assert_eq!(both.len(), 2);
    assert!(both.iter().all(|p| p.stage == "validate"));
}

/// The running attempts of `t`'s first task, as (workspace, session).
fn sessions(conn: &Connection) -> Vec<(String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT we.task_workspace_id, s.session_id FROM stage_execution s
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             WHERE s.status = 'running' ORDER BY s.rowid",
        )
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn retry(conn: &mut Connection, tw: TaskWorkspaceId, stage: &str) {
    let (track, _, _) = track_of(conn, tw);
    let tx = conn.transaction().unwrap();
    let p = tako_proto::detail::StageActionParams {
        action: "retry".into(),
        track,
        stage: stage.into(),
        agent: None,
        note: None,
    };
    crate::commands::runs::action(&tx, &p).unwrap();
    tx.commit().unwrap();
}

/// The first task alone, on the built-in Generic workflow, up to its last stage in both
/// workspaces.
fn at_validate(max_retries: u32) -> Two {
    let mut doc = tako_core::workflow::templates::by_code("generic")
        .unwrap()
        .doc();
    for s in &mut doc.balanced.stages {
        if s.key == "validate" {
            s.max_retries = max_retries;
        }
    }
    let t = setup_json(&doc.to_json().unwrap());
    {
        let mut conn = t.f.db.lock().unwrap();
        set(
            &conn,
            &format!(
                "UPDATE task SET lifecycle_state = 'backlog' WHERE id = '{}'",
                t.tasks[1]
            ),
        );
        for stage in ["analyze", "build", "test"] {
            assert!(pass(&mut conn).iter().all(|p| p.stage == stage), "{stage}");
            pass_running(&mut conn);
        }
    }
    t
}

#[test]
fn a_stage_of_a_finished_group_can_be_retried() {
    let t = at_validate(0);
    let mut conn = t.f.db.lock().unwrap();
    assert_eq!(pass(&mut conn).len(), 2);
    let (tw, session) = sessions(&conn)[0].clone();
    pass_stage(&mut conn, &session);
    let tw: TaskWorkspaceId = tw.parse().unwrap();
    assert_eq!(track_of(&conn, tw).1, "done");
    let again = |conn: &mut Connection| {
        let picks = pass(conn);
        assert_eq!(picks.len(), 1);
        let (_, session) = sessions(conn)
            .into_iter()
            .find(|(w, _)| *w == tw.to_string())
            .unwrap();
        pass_stage(conn, &session);
        picks[0].stage.clone()
    };
    retry(&mut conn, tw, "validate");
    assert_eq!(again(&mut conn), "validate");
    assert_eq!(track_of(&conn, tw).1, "done");
    // An earlier stage takes the ones after it with it.
    retry(&mut conn, tw, "test");
    assert_eq!(again(&mut conn), "test");
    assert_eq!(again(&mut conn), "validate");
    assert_eq!(track_of(&conn, tw).1, "done");
}

#[test]
fn last_stages_that_fail_together_are_both_tried_again() {
    let t = at_validate(1);
    let mut conn = t.f.db.lock().unwrap();
    assert_eq!(pass(&mut conn).len(), 2);
    for (_, session) in sessions(&conn) {
        let f = Finish {
            text: "the pages don't fit together".into(),
            ..Finish::default()
        };
        let tx = conn.transaction().unwrap();
        executor::finish(&tx, session.parse().unwrap(), &f, now()).unwrap();
        tx.commit().unwrap();
    }
    let both = pass(&mut conn);
    assert_eq!(both.len(), 2, "neither waits for the other");
    assert!(both.iter().all(|p| p.stage == "validate"));
}

#[test]
fn a_track_that_waited_on_an_old_group_goes_on_with_its_stages() {
    let mut graph = Format1::sequential(
        ["build", "fix", "test", "review"]
            .map(|k| Stage::new(k, k, StageType::Custom))
            .to_vec(),
    );
    for (s, role) in graph
        .stages
        .iter_mut()
        .zip(["developer", "developer", "tester", "developer"])
    {
        s.role = Some(role.into());
    }
    graph.parallel.push(serde_json::json!({
        "key": "checks", "name": "Checks", "stages": ["test", "review"],
    }));
    let t = setup_with(&graph);
    let mut conn = t.f.db.lock().unwrap();
    pass(&mut conn);
    pass_running(&mut conn);
    set(
        &conn,
        "UPDATE workspace_execution SET current_stage_key = 'checks'",
    );
    let picks = pass(&mut conn);
    assert!(!picks.is_empty());
    assert!(picks.iter().all(|p| p.stage == "test"), "not fix");
}

/// Build, then a Human Approval stage, then Test.
fn build_approve_test() -> Format1 {
    let mut build = Stage::new("build", "Build", StageType::Build);
    build.role = Some("developer".into());
    let mut gate = Stage::new("approval", "Human Approval", StageType::HumanApproval);
    gate.mode = ExecutionMode::Manual;
    gate.instructions = "Check the screenshots".into();
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.role = Some("tester".into());
    Format1::sequential(vec![build, gate, test])
}

fn gates(conn: &mut Connection) -> usize {
    let tx = conn.transaction().unwrap();
    let (n, _) = scheduler::open_gates(&tx, now()).unwrap();
    tx.commit().unwrap();
    n
}

/// (status, title) of the work approvals on `tw`'s gate attempts, oldest first.
fn gate_approvals(conn: &Connection, tw: TaskWorkspaceId) -> Vec<(String, String)> {
    let mut stmt = conn
        .prepare(
            "SELECT a.status, a.title FROM approval a
             JOIN stage_execution s ON s.id = a.stage_execution_id
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             WHERE we.task_workspace_id = ?1 AND a.type = 'work' ORDER BY a.rowid",
        )
        .unwrap();
    stmt.query_map([tw.to_string()], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn track_of(conn: &Connection, tw: TaskWorkspaceId) -> (String, String, String) {
    conn.query_row(
        "SELECT we.id, we.status, ifnull(we.current_stage_key, '') FROM workspace_execution we
         WHERE we.task_workspace_id = ?1",
        [tw.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

fn decide_stage(conn: &mut Connection, tw: TaskWorkspaceId, action: &str) {
    let (track, _, _) = track_of(conn, tw);
    let tx = conn.transaction().unwrap();
    let p = tako_proto::detail::StageActionParams {
        action: action.into(),
        track,
        stage: String::new(),
        agent: None,
        note: Some(format!("{action} from the Run tab")),
    };
    crate::commands::runs::action(&tx, &p).unwrap();
    tx.commit().unwrap();
}

/// A Human Approval stage waits for you with one `work` approval per track; approving it (the
/// Run tab, the CLI, or Needs you) passes the stage and the track goes on, rejecting it fails
/// the stage (here: the task blocks), and an approval nobody waits for is withdrawn.
#[test]
fn a_human_approval_stage_waits_for_your_decision() {
    let t = setup_with(&build_approve_test());
    let mut conn = t.f.db.lock().unwrap();
    set(
        &conn,
        &format!(
            "UPDATE agent SET max_concurrent_sessions = 4 WHERE id = '{}'",
            t.nova
        ),
    );
    assert_eq!(pass(&mut conn).len(), 4, "every Build starts");
    assert_eq!(pass_running(&mut conn).len(), 4);
    assert!(pass(&mut conn).is_empty(), "no agent runs a manual stage");
    assert_eq!(gates(&mut conn), 4);
    assert_eq!(gates(&mut conn), 0, "asked once");
    let [[be1, fe1], [be2, fe2]] = t.tws;
    assert_eq!(
        gate_approvals(&conn, be1),
        [(
            "pending".to_owned(),
            "Approve Human Approval on be of SHOP-1".to_owned()
        )]
    );
    assert_eq!(track_of(&conn, be1).1, "waiting");
    assert!(pass(&mut conn).is_empty(), "the gates hold the tracks");

    // The Run tab (and `tako stage approve`): the stage passes and Test starts.
    decide_stage(&mut conn, be1, "approve");
    assert_eq!(gate_approvals(&conn, be1)[0].0, "approved");
    let (_, status, at) = track_of(&conn, be1);
    assert_eq!((status.as_str(), at.as_str()), ("running", "test"));
    let picks = pass(&mut conn);
    assert_eq!(picks.len(), 1);
    assert_eq!(
        (picks[0].task_workspace, picks[0].stage.as_str()),
        (be1, "test")
    );

    // Needs you: approval.decide writes the decision, then the gate settles in its transaction.
    let id: String = conn
        .query_row(
            "SELECT a.id FROM approval a JOIN stage_execution s ON s.id = a.stage_execution_id
             JOIN workspace_execution we ON we.id = s.workspace_execution_id
             WHERE we.task_workspace_id = ?1",
            [fe1.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    {
        let tx = conn.transaction().unwrap();
        tx.execute(
            "UPDATE approval SET status = 'approved', decided_at = 1 WHERE id = ?1",
            [&id],
        )
        .unwrap();
        crate::orchestrator::gates::decided(
            &tx,
            id.parse().unwrap(),
            tako_core::status::ApprovalStatus::Approved,
            None,
            now(),
        )
        .unwrap();
        tx.commit().unwrap();
    }
    assert_eq!(track_of(&conn, fe1).2, "test");

    // Rejecting fails the stage: no retries and no fail path, so the task blocks.
    decide_stage(&mut conn, be2, "reject");
    assert_eq!(gate_approvals(&conn, be2)[0].0, "rejected");
    assert_eq!(track_of(&conn, be2).1, "blocked");
    assert_eq!(lifecycle(&conn, t.tasks[1]), LifecycleState::Blocked);

    // Retrying a waiting gate cancels its attempt: the old approval is withdrawn and a new one
    // asks again.
    let (track, _, _) = track_of(&conn, fe2);
    {
        let tx = conn.transaction().unwrap();
        let p = tako_proto::detail::StageActionParams {
            action: "retry".into(),
            track,
            stage: "approval".into(),
            agent: None,
            note: None,
        };
        crate::commands::runs::action(&tx, &p).unwrap();
        tx.commit().unwrap();
    }
    set(
        &conn,
        &format!(
            "UPDATE task SET lifecycle_state = 'in_progress' WHERE id = '{}'",
            t.tasks[1]
        ),
    );
    assert_eq!(gates(&mut conn), 1);
    let asked: Vec<String> = gate_approvals(&conn, fe2)
        .into_iter()
        .map(|a| a.0)
        .collect();
    assert_eq!(asked, ["cancelled", "pending"]);
    // A stage that isn't waiting can't be decided.
    let (track, _, _) = track_of(&conn, be1);
    let tx = conn.transaction().unwrap();
    let p = tako_proto::detail::StageActionParams {
        action: "approve".into(),
        track,
        stage: "test".into(),
        agent: None,
        note: None,
    };
    assert!(crate::commands::runs::action(&tx, &p).is_err());
}

/// A task nobody staffed still runs: the first stage goes to the project's own lead, the rest
/// to the active agents of each role.
#[test]
fn the_projects_lead_starts_a_task_nobody_staffed() {
    let mut analyze = Stage::new("analyze", "Analyze", StageType::Analyze);
    analyze.role = Some("planner".into());
    let mut graph = build_test();
    graph.stages.insert(0, analyze);
    let t = setup_with(&Format1::sequential(graph.stages));
    let mut conn = t.f.db.lock().unwrap();
    let boss = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode, max_concurrent_sessions) \
         SELECT ?1, 'Boss', 'boss', 'custom', 9, cli_adapter_id, 'shared', 9 FROM agent \
         WHERE id = ?2",
        params![boss.to_string(), t.nova.to_string()],
    )
    .unwrap();
    set(
        &conn,
        &format!("DELETE FROM task_workspace_agent; UPDATE project SET lead_agent_id = '{boss}';"),
    );
    let picks = pass(&mut conn);
    assert_eq!(picks.len(), 4);
    assert!(
        picks
            .iter()
            .all(|p| p.stage == "analyze" && p.agent == boss)
    );
    pass_running(&mut conn);
    let next = pass(&mut conn);
    assert!(
        next.iter().all(|p| p.stage == "build" && p.agent == t.nova),
        "your own developer goes before the built-in one"
    );
    assert!(!next.is_empty());
}

/// An agent that sits idle with its stage open is reminded, then you are asked; finishing the
/// stage takes the question away.
#[test]
fn an_idle_agent_is_reminded_and_then_you_are_asked() {
    use crate::orchestrator::watch::{MAX_NUDGES, Watch};
    use crate::reactor::Reactor as _;
    use tako_core::UnixMs;

    let t = setup();
    let mut conn = t.f.db.lock().unwrap();
    global(&conn, "automation.max_active_stages", "1");
    pass(&mut conn);
    let mut watch = Watch::default();
    let count =
        |conn: &Connection, sql: &str| -> u32 { conn.query_row(sql, [], |r| r.get(0)).unwrap() };
    let far = UnixMs::from_millis(i64::MAX);
    let session: String = conn
        .query_row("SELECT id FROM agent_session", [], |r| r.get(0))
        .unwrap();
    // Its prompt arrived and it went idle.
    set(
        &conn,
        "UPDATE delivery SET state = 'delivered'; UPDATE agent_session SET status = 'idle';",
    );
    for n in 1..=MAX_NUDGES {
        let timer = watch.timers(&conn).unwrap().remove(0);
        watch.on_timer(&conn, &timer, far).unwrap();
        assert_eq!(
            count(&conn, "SELECT count(*) FROM message WHERE kind = 'nudge'"),
            n
        );
        set(&conn, "UPDATE delivery SET state = 'delivered'");
    }
    let timer = watch.timers(&conn).unwrap().remove(0);
    watch.on_timer(&conn, &timer, far).unwrap();
    let asked = "SELECT count(*) FROM approval WHERE type = 'blocker' AND status = 'pending'";
    assert_eq!(count(&conn, asked), 1);
    assert!(
        watch.timers(&conn).unwrap().is_empty(),
        "it waits for you now"
    );

    pass_stage(&mut conn, &session);
    let event = serde_json::from_value(serde_json::json!({
        "seq": 1, "id": "", "project_id": null, "entity_type": "task", "entity_id": "",
        "action": "stage.passed", "actor_type": "daemon", "actor_id": null, "data_json": null,
        "created_at": 0
    }))
    .unwrap();
    watch.handle(&conn, &event).unwrap();
    assert_eq!(count(&conn, asked), 0);
}
