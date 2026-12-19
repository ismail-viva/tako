//! Step 10.3: the stage executor. A Build then Test run with one agent finishes in one session;
//! a change of agent gets its own session and a handoff; a second start is refused.

use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::Value;
use tako_core::ids::{
    AgentId, ExecutionRunId, SessionId, TaskWorkspaceId, WorkflowDefinitionId, WorkflowVersionId,
    WorkspaceExecutionId, WorkspaceId,
};
use tako_core::status::{StageStatus, TrackStatus};
use tako_core::workflow::{Stage, StageType, WorkflowGraph};
use tako_db::repo::{self, execution::StageExecution, execution::WorkspaceExecution};

use super::super::lifecycle::NewSession;
use super::super::scope::Scoped;
use super::{fx, new_session};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::executor::{self, Finish};

struct Run {
    f: super::SessionFx,
    rex: AgentId,
    tw: TaskWorkspaceId,
    track: WorkspaceExecutionId,
}

/// A task with one workspace, running a Build → Test workflow (Test takes Build's output).
fn setup() -> Run {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let rex = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) SELECT ?1, 'Rex', 'rex', 'tester', 2, cli_adapter_id, 'own' \
         FROM agent WHERE id = ?2",
        params![rex.to_string(), f.agent.to_string()],
    )
    .unwrap();
    let ws = WorkspaceId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
         default_branch) VALUES (?1, ?2, 'Backend', 'be', '#123456', 'API', '/r/be', 'main')",
        params![ws.to_string(), f.project.to_string()],
    )
    .unwrap();
    let tw = TaskWorkspaceId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
         worktree_mode) VALUES (?1, ?2, ?3, 'b', 'abc', 'own')",
        params![tw.to_string(), f.task.to_string(), ws.to_string()],
    )
    .unwrap();
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.inputs = vec!["build".into()];
    test.success_criteria = vec!["the suite passes".into()];
    let graph =
        WorkflowGraph::sequential(vec![Stage::new("build", "Build", StageType::Build), test]);
    graph.validate().unwrap();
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
    let run = ExecutionRunId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO execution_run (id, task_id, run_no) VALUES (?1, ?2, 1)",
        params![run.to_string(), f.task.to_string()],
    )
    .unwrap();
    let track = WorkspaceExecutionId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO workspace_execution (id, run_id, task_workspace_id, workflow_version_id, \
         resolved_from) VALUES (?1, ?2, ?3, ?4, 'global')",
        params![
            track.to_string(),
            run.to_string(),
            tw.to_string(),
            version.to_string()
        ],
    )
    .unwrap();
    drop(conn);
    Run { f, rex, tw, track }
}

fn session_for(r: &Run, agent: AgentId, handle: &str) -> NewSession {
    let mut new = new_session(&r.f);
    new.task_workspace_id = Some(r.tw);
    new.agent_id = agent;
    new.handle = handle.into();
    new
}

fn start(
    conn: &mut Connection,
    r: &Run,
    stage: &str,
    agent: AgentId,
    handle: &str,
) -> anyhow::Result<executor::Started> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (started, changes) = executor::start(
        &tx,
        r.track,
        stage,
        agent,
        &session_for(r, agent, handle),
        now(),
    )?;
    assert!(changes.iter().any(|c| c.action == "stage.started"));
    tx.commit()?;
    Ok(started)
}

fn finish(conn: &mut Connection, session: SessionId, passed: bool, text: &str) -> Value {
    let tx = conn.transaction().unwrap();
    let f = Finish {
        passed,
        text: text.into(),
        ..Finish::default()
    };
    let (answer, _) = executor::finish(&tx, session, &f, now()).unwrap();
    tx.commit().unwrap();
    answer
}

fn track(conn: &Connection, r: &Run) -> WorkspaceExecution {
    repo::get::<WorkspaceExecution>(conn, r.track)
        .unwrap()
        .unwrap()
        .data
}

/// The prompt messages queued for a session, oldest first.
fn pasted(conn: &Connection, session: SessionId) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT m.body FROM delivery d JOIN message m ON m.id = d.message_id \
             WHERE d.recipient_session_id = ?1 ORDER BY m.rowid",
        )
        .unwrap();
    stmt.query_map([session.to_string()], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn build_then_test_with_one_agent_finishes_in_one_session() {
    let r = setup();
    let nova = r.f.agent;
    let mut conn = r.f.db.lock().unwrap();

    let build = start(&mut conn, &r, "build", nova, "nova@SHOP-1.be").unwrap();
    assert!(matches!(build.session, Scoped::Created { .. }));
    assert_eq!(build.stage.data.attempt, 1);
    let session = build.session.session().id;
    assert_eq!(track(&conn, &r).current_stage_key.as_deref(), Some("build"));
    assert!(build.prompt.starts_with("Stage: Build (Build)"));

    let answer = finish(&mut conn, session, true, "Login API added");
    assert_eq!(answer["next"], "test");
    assert_eq!(track(&conn, &r).progress, 50);

    let test = start(&mut conn, &r, "test", nova, "nova@SHOP-1.be").unwrap();
    assert!(matches!(test.session, Scoped::Reuse { resume: false, .. }));
    assert_eq!(
        test.session.session().id,
        session,
        "same agent, same session"
    );
    assert_eq!(test.handoff, None, "no handoff to yourself");
    let inputs: Value = serde_json::from_str(&test.stage.data.inputs_json).unwrap();
    assert_eq!(inputs["build"]["summary"], "Login API added");
    assert!(test.prompt.contains("From build: Login API added"));
    assert!(test.prompt.contains("- the suite passes"));

    let answer = finish(&mut conn, session, true, "12 tests pass");
    assert_eq!(
        (answer["next"].as_str(), answer["track"].as_str()),
        (Some("end"), Some("done"))
    );
    let t = track(&conn, &r);
    assert_eq!(
        (t.status, t.progress, t.current_stage_key),
        (TrackStatus::Done, 100, None)
    );

    // Both prompts went to the one session, in order.
    let bodies = pasted(&conn, session);
    assert_eq!(bodies.len(), 2);
    assert!(bodies[1].contains("Stage: Test"));
    let sessions: i64 = conn
        .query_row("SELECT count(*) FROM agent_session", [], |r| r.get(0))
        .unwrap();
    assert_eq!(sessions, 1);
}

#[test]
fn another_agent_gets_its_own_session_and_a_handoff() {
    let r = setup();
    let mut conn = r.f.db.lock().unwrap();
    let build = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
    finish(
        &mut conn,
        build.session.session().id,
        true,
        "Login API added",
    );
    let test = start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();
    assert!(matches!(test.session, Scoped::Created { .. }));
    assert_ne!(test.session.session().id, build.session.session().id);
    let handoff = test.handoff.unwrap();
    let summary: String = conn
        .query_row(
            "SELECT summary FROM agent_handoff WHERE id = ?1 AND from_stage_execution_id = ?2 \
             AND to_stage_execution_id = ?3",
            params![
                handoff.to_string(),
                build.stage.id.to_string(),
                test.stage.id.to_string()
            ],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(summary, "Login API added");
    assert!(test.prompt.contains("Handoff from build: Login API added"));
}

#[test]
fn a_started_stage_cannot_start_again_and_a_failure_blocks() {
    let r = setup();
    let nova = r.f.agent;
    let mut conn = r.f.db.lock().unwrap();
    let build = start(&mut conn, &r, "build", nova, "nova@SHOP-1.be").unwrap();
    let again = start(&mut conn, &r, "build", nova, "nova@SHOP-1.be").unwrap_err();
    assert!(again.to_string().contains("already started"), "{again}");
    // A stage the workflow doesn't have, or a session row for another workspace, is refused.
    assert!(start(&mut conn, &r, "deploy", nova, "x").is_err());
    let answer = finish(
        &mut conn,
        build.session.session().id,
        false,
        "compile error",
    );
    assert_eq!(answer["status"], "failed");
    assert_eq!(answer["next"], "");
    let row: StageExecution = repo::get(&conn, build.stage.id).unwrap().unwrap().data;
    assert_eq!(row.status, StageStatus::Failed);
    assert_eq!(row.error.as_deref(), Some("compile error"));
    assert_eq!(track(&conn, &r).status, TrackStatus::Blocked);
    // Nothing is running any more, so a stray done is refused.
    let tx = conn.transaction().unwrap();
    assert!(executor::finish(&tx, build.session.session().id, &Finish::default(), now()).is_err());
}
