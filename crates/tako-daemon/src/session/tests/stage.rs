//! Step 10.3: the stage executor. A Build then Test run with one agent finishes in one session;
//! a change of agent gets its own session and a handoff; a second start is refused. Step 10.4:
//! retries, fail paths, loop limits, timeouts, reassign, skip and named results.

use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use tako_core::UnixMs;
use tako_core::ids::{
    AgentId, ExecutionRunId, SessionId, TaskWorkspaceId, WorkflowDefinitionId, WorkflowVersionId,
    WorkspaceExecutionId, WorkspaceId,
};
use tako_core::status::{LifecycleState, StageStatus, TrackStatus};
use tako_core::workflow::{Condition, END, Graph, Output, Stage, StageType, WorkflowDoc};
use tako_db::repo::{self, execution::StageExecution, execution::WorkspaceExecution, task_flow};

use super::super::lifecycle::NewSession;
use super::super::scope::Scoped;
use super::flow::{Flow, six_stages, t};
use super::{fx, new_session};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::executor::{self, Finish};
use crate::orchestrator::files;

pub(super) struct Run {
    pub(super) f: super::SessionFx,
    pub(super) rex: AgentId,
    pub(super) tw: TaskWorkspaceId,
    pub(super) track: WorkspaceExecutionId,
}

/// A Build → Test workflow (Test takes Build's output).
fn build_test() -> Flow {
    let mut test = Stage::new("test", "Test", StageType::Test);
    test.inputs = vec!["build".into()];
    test.success_criteria = vec!["the suite passes".into()];
    Flow::sequential(vec![Stage::new("build", "Build", StageType::Build), test])
}

/// A task with one workspace, running a Build → Test workflow.
fn setup() -> Run {
    setup_with(&build_test())
}

/// A task (in progress) with one workspace, running `graph`.
fn setup_with(graph: &Flow) -> Run {
    setup_json(&graph.json())
}

/// A task (in progress) with one workspace, running the stored workflow `json`.
pub(super) fn setup_json(json: &str) -> Run {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let rex = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) SELECT ?1, 'Rex', 'rex', 'tester', 2, cli_adapter_id, 'shared' \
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
         worktree_mode) VALUES (?1, ?2, ?3, 'b', 'abc', 'shared')",
        params![tw.to_string(), f.task.to_string(), ws.to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE task SET lifecycle_state = 'in_progress' WHERE id = ?1",
        [f.task.to_string()],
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

pub(super) fn session_for(r: &Run, agent: AgentId, handle: &str) -> NewSession {
    let mut new = new_session(&r.f);
    new.task_workspace_id = Some(r.tw);
    new.agent_id = agent;
    new.handle = handle.into();
    new
}

pub(super) fn start(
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
        false,
        now(),
    )?;
    assert!(changes.iter().any(|c| c.action == "stage.started"));
    tx.commit()?;
    Ok(started)
}

pub(super) fn finish(conn: &mut Connection, session: SessionId, passed: bool, text: &str) -> Value {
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
pub(super) fn pasted(conn: &Connection, session: SessionId) -> Vec<String> {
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
    for part in [
        "You are Nova (developer, nova@SHOP-1.be) on SHOP-1",
        "# What you receive\nSHOP-1:",
        // Nobody had the work before: the lead is who to ask.
        "# Working with other agents",
        "`tako ask @lead \"question\"`",
        "Stage: Build (Build)",
        "tako stage done",
        "Tako then starts Test",
    ] {
        assert!(
            build.prompt.contains(part),
            "{part:?} in:\n{}",
            build.prompt
        );
    }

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
    assert!(
        test.prompt.contains("From Build (Nova):\nLogin API added"),
        "{}",
        test.prompt
    );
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
    assert!(test.prompt.contains("From Build (Nova):\nLogin API added"));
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

// ---------- handoffs: what each stage receives and passes on ----------

fn finish_with(
    conn: &mut Connection,
    session: SessionId,
    passed: bool,
    text: &str,
    fields: &[(&str, &str)],
) -> anyhow::Result<Value> {
    let tx = conn.transaction()?;
    let f = Finish {
        passed,
        text: text.into(),
        fields: fields
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        ..Finish::default()
    };
    let (answer, _) = executor::finish(&tx, session, &f, now())?;
    tx.commit()?;
    Ok(answer)
}

/// Fills in the task, so a leak of a field into the wrong stage shows.
fn describe(conn: &Connection, r: &Run) {
    conn.execute(
        "UPDATE task SET description = 'DESC', goal = 'GOAL', scope = 'SCOPE', \
         acceptance_criteria = 'CRITERIA', definition_of_done = 'DOD', risks = 'RISKS' \
         WHERE id = ?1",
        [r.f.task.to_string()],
    )
    .unwrap();
}

#[test]
fn each_stage_receives_only_what_its_route_hands_over() {
    let r = setup_with(&six_stages());
    let mut conn = r.f.db.lock().unwrap();
    describe(&conn, &r);
    let mut got = Vec::new();
    for (key, fields) in [
        ("analyze", vec![("files", "src/login.rs")]),
        ("plan", vec![("steps", "1. add the route")]),
        ("build", vec![("how_to_test", "cargo test login")]),
        ("test", vec![("checked", "wrong password")]),
        ("review", vec![]),
        ("validate", vec![]),
    ] {
        let s = start(&mut conn, &r, key, r.f.agent, "nova@SHOP-1.be").unwrap();
        got.push(s.stage.data.received.clone());
        assert!(s.prompt.contains(&s.stage.data.received), "{}", s.prompt);
        let id = s.session.session().id;
        finish_with(&mut conn, id, true, &format!("<{key} said>"), &fields).unwrap();
    }
    let has = |i: usize, yes: &[&str], no: &[&str]| {
        for x in yes {
            assert!(got[i].contains(x), "{i} lacks {x:?}:\n{}", got[i]);
        }
        for x in no {
            assert!(!got[i].contains(x), "{i} has {x:?}:\n{}", got[i]);
        }
    };
    // Only the first stage reads the whole task. Later ones get the goal, the criteria and
    // what the stage before (and the stages they name as inputs) chose to pass on.
    has(0, &["DESC", "SCOPE", "DOD", "RISKS"], &[]);
    has(
        1,
        &["GOAL", "CRITERIA", "<analyze said>", "src/login.rs"],
        &["DESC", "SCOPE", "DOD", "RISKS"],
    );
    has(
        2,
        &[
            "GOAL",
            "CRITERIA",
            "<analyze said>",
            "<plan said>",
            "1. add the route",
        ],
        &["DESC", "SCOPE", "DOD", "RISKS"],
    );
    has(
        3,
        &["GOAL", "CRITERIA", "<build said>", "cargo test login"],
        &[
            "DESC",
            "SCOPE",
            "DOD",
            "RISKS",
            "<analyze said>",
            "<plan said>",
        ],
    );
    has(
        4,
        &[
            "GOAL",
            "CRITERIA",
            "<test said>",
            "The work is on b, since commit abc.",
        ],
        &[
            "DESC",
            "SCOPE",
            "DOD",
            "RISKS",
            "<build said>",
            "<plan said>",
        ],
    );
    has(
        5,
        &["CRITERIA", "DOD", "<review said>"],
        &["DESC", "SCOPE", "RISKS", "<build said>", "<test said>"],
    );
}

#[test]
fn your_own_handoff_is_all_a_stage_gets_and_required_fields_hold_the_stage() {
    let mut g = build_test();
    g.stages[0].passes = Some(vec![Output {
        key: "how_to_test".into(),
        about: "How to check it".into(),
        required: true,
    }]);
    g.templates = vec![(
        "build",
        "test",
        "Check {{task.key}} on {{workspace.branch}}:\n{{prev.how_to_test}}\n\n\
         Links: {{prev.artifacts}}",
    )];
    let r = setup_with(&g);
    let mut conn = r.f.db.lock().unwrap();
    describe(&conn, &r);
    let build = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
    assert!(
        build
            .prompt
            .contains("- `--pass how_to_test=\"...\"` How to check it (required)")
    );
    let id = build.session.session().id;
    let e = finish_with(&mut conn, id, true, "Built", &[]).unwrap_err();
    assert!(e.to_string().contains("--pass how_to_test="), "{e}");
    let e = finish_with(&mut conn, id, true, "Built", &[("nope", "x")]).unwrap_err();
    assert!(e.to_string().contains("doesn't pass on \"nope\""), "{e}");
    // A placeholder in what an agent wrote is only text.
    let said = [("how_to_test", "run {{task.brief}}")];
    finish_with(&mut conn, id, true, "Built", &said).unwrap();
    let test = start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();
    assert_eq!(
        test.stage.data.received,
        "Check SHOP-1 on b:\nrun {{task.brief}}"
    );
    // Another agent had the work before: it is who to ask, and asking moves no stage.
    assert!(
        test.prompt
            .contains("`tako ask nova@SHOP-1.be \"question\"`"),
        "{}",
        test.prompt
    );
    for leak in ["GOAL", "CRITERIA", "Built"] {
        assert!(!test.prompt.contains(leak), "{leak} in:\n{}", test.prompt);
    }
}

#[test]
fn the_fail_path_and_a_retry_say_why() {
    let mut g = fix_loop(2);
    g.stages[2].max_retries = 1;
    let r = setup_with(&g);
    let mut conn = r.f.db.lock().unwrap();
    step(&mut conn, &r, "build", true, "built");
    step(&mut conn, &r, "test", false, "2 tests fail");
    let fix = start(&mut conn, &r, "fix", r.f.agent, "nova@SHOP-1.be").unwrap();
    let why = "Test failed, and that is why you are here:\n2 tests fail";
    assert!(fix.stage.data.received.contains(why), "{}", fix.prompt);
    assert!(!fix.stage.data.received.contains("Your last attempt"));
    finish(&mut conn, fix.session.session().id, false, "no idea");
    // The retry gets what the first try got, and its own reason.
    let fix = start(&mut conn, &r, "fix", r.f.agent, "nova@SHOP-1.be").unwrap();
    let got = &fix.stage.data.received;
    assert!(got.contains(why), "{got}");
    assert!(got.contains("Your last attempt failed:\nno idea"), "{got}");
    finish(&mut conn, fix.session.session().id, true, "fixed");
    let test = start(&mut conn, &r, "test", r.f.agent, "nova@SHOP-1.be").unwrap();
    let got = &test.stage.data.received;
    assert!(got.contains("From Fix (Nova):\nfixed"), "{got}");
    assert!(
        got.contains("Your last attempt failed:\n2 tests fail"),
        "{got}"
    );
}

// ---------- step 10.4: transitions, retries, loops, timeouts, reassign, skip ----------

/// Build → Test, a failed Test goes to Fix, Fix goes back to Test (at most `loops` times).
fn fix_loop(loops: u32) -> Flow {
    let mut fix = Stage::new("fix", "Fix", StageType::Fix);
    fix.optional = true;
    fix.inputs = vec!["test".into()];
    let mut g = Flow::sequential(vec![
        Stage::new("build", "Build", StageType::Build),
        Stage::new("test", "Test", StageType::Test),
        fix,
    ]);
    g.moves = vec![
        t("test", Condition::Pass, END, None),
        t("test", Condition::Fail, "fix", None),
        t("fix", Condition::Pass, "test", Some(loops)),
    ];
    g
}

/// Starts `stage` with nova and finishes it.
fn step(conn: &mut Connection, r: &Run, stage: &str, passed: bool, text: &str) -> Value {
    let s = start(conn, r, stage, r.f.agent, "nova@SHOP-1.be").unwrap();
    finish(conn, s.session.session().id, passed, text)
}

/// Every attempt in the order they were made (ids made in one millisecond don't sort by
/// time, so this goes by rowid).
fn attempts(conn: &Connection, r: &Run) -> Vec<(String, u32, StageStatus)> {
    let mut stmt = conn
        .prepare(
            "SELECT stage_key, attempt, status FROM stage_execution \
             WHERE workspace_execution_id = ?1 ORDER BY rowid",
        )
        .unwrap();
    stmt.query_map([r.track.to_string()], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, u32>(1)?,
            row.get::<_, String>(2)?,
        ))
    })
    .unwrap()
    .map(|x| {
        let (k, n, st) = x.unwrap();
        (k, n, st.parse().unwrap())
    })
    .collect()
}

fn lifecycle_of(conn: &Connection, r: &Run) -> (LifecycleState, Option<LifecycleState>) {
    let f = task_flow::flow(conn, r.f.task).unwrap().unwrap();
    (f.lifecycle_state, f.blocked_from_state)
}

#[test]
fn test_fail_fix_test_passes_on_the_second_attempt_with_history_kept() {
    let r = setup_with(&fix_loop(2));
    let mut conn = r.f.db.lock().unwrap();
    assert_eq!(step(&mut conn, &r, "build", true, "built")["next"], "test");
    assert_eq!(
        step(&mut conn, &r, "test", false, "2 tests fail")["next"],
        "fix"
    );
    let fix = start(&mut conn, &r, "fix", r.f.agent, "nova@SHOP-1.be").unwrap();
    let inputs: Value = serde_json::from_str(&fix.stage.data.inputs_json).unwrap();
    assert!(
        inputs.get("test").is_none(),
        "a failed test has no outputs to pass on"
    );
    assert_eq!(
        finish(&mut conn, fix.session.session().id, true, "fixed")["next"],
        "test"
    );
    let last = step(&mut conn, &r, "test", true, "all pass");
    assert_eq!(
        (last["attempt"].as_u64(), last["next"].as_str()),
        (Some(2), Some("end"))
    );
    assert_eq!(
        attempts(&conn, &r),
        [
            ("build".into(), 1, StageStatus::Passed),
            ("test".into(), 1, StageStatus::Failed),
            ("fix".into(), 1, StageStatus::Passed),
            ("test".into(), 2, StageStatus::Passed),
        ]
    );
    assert_eq!(track(&conn, &r).status, TrackStatus::Done);
    // One run, one session, all of it.
    let runs: i64 = conn
        .query_row("SELECT count(*) FROM execution_run", [], |r| r.get(0))
        .unwrap();
    assert_eq!(runs, 1);
}

#[test]
fn a_used_up_loop_blocks_the_task_from_where_it_was() {
    let r = setup_with(&fix_loop(1));
    let mut conn = r.f.db.lock().unwrap();
    step(&mut conn, &r, "build", true, "built");
    step(&mut conn, &r, "test", false, "fails");
    assert_eq!(step(&mut conn, &r, "fix", true, "fixed")["next"], "test");
    step(&mut conn, &r, "test", false, "still fails");
    let last = step(&mut conn, &r, "fix", true, "fixed again");
    assert_eq!(last["track"], "blocked");
    assert!(last["reason"].as_str().unwrap().contains("limit"));
    assert_eq!(
        lifecycle_of(&conn, &r),
        (LifecycleState::Blocked, Some(LifecycleState::InProgress))
    );
    let rows = task_flow::transitions(&conn, r.f.task).unwrap();
    let block = rows.last().unwrap();
    assert_eq!(block.data.event, "block");
    assert_eq!(block.data.from_state, Some(LifecycleState::InProgress));
}

#[test]
fn retries_come_first_then_the_stage_blocks() {
    let mut g = build_test();
    g.stages[0].max_retries = 1;
    let r = setup_with(&g);
    let mut conn = r.f.db.lock().unwrap();
    let first = step(&mut conn, &r, "build", false, "flaky");
    assert_eq!(first["next"], "build", "retry with the same stage");
    let second = step(&mut conn, &r, "build", false, "flaky again");
    assert_eq!(second["attempt"], 2);
    assert_eq!(second["track"], "blocked");
    assert_eq!(lifecycle_of(&conn, &r).0, LifecycleState::Blocked);
}

#[test]
fn timeouts_fail_the_attempt_and_retry() {
    let mut g = build_test();
    g.stages[0].timeout_minutes = Some(1);
    g.stages[0].max_retries = 1;
    let r = setup_with(&g);
    let mut conn = r.f.db.lock().unwrap();
    let s = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
    let deadline = s.stage.data.deadline_at.unwrap();
    let tx = conn.transaction().unwrap();
    assert!(
        executor::expire(&tx, now()).unwrap().0.is_empty(),
        "not yet"
    );
    let later = UnixMs::from_millis(deadline.as_millis() + 1);
    let (answers, changes) = executor::expire(&tx, later).unwrap();
    tx.commit().unwrap();
    assert_eq!(answers.len(), 1);
    assert_eq!(
        (answers[0]["status"].as_str(), answers[0]["next"].as_str()),
        (Some("timed_out"), Some("build"))
    );
    assert!(changes.iter().any(|c| c.action == "stage.timed_out"));
    // The timed-out attempt stays in the history; the retry is attempt 2.
    let again = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
    assert_eq!(again.stage.data.attempt, 2);
}

#[test]
fn reassign_and_skip_move_the_stage_on() {
    let mut fix = Stage::new("lint", "Lint", StageType::Test);
    fix.optional = true;
    let mut g = build_test();
    g.stages.insert(1, fix);
    g.stages[2].inputs.clear();
    let r = setup_with(&g);
    let mut conn = r.f.db.lock().unwrap();
    let s = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
    let tx = conn.transaction().unwrap();
    executor::reassign(&tx, s.stage.id, r.rex, now()).unwrap();
    tx.commit().unwrap();
    assert_eq!(track(&conn, &r).status, TrackStatus::Waiting);
    // Rex takes it over as attempt 2 in his own session.
    let taken = start(&mut conn, &r, "build", r.rex, "rex@SHOP-1.be").unwrap();
    assert_eq!(taken.stage.data.attempt, 2);
    assert_ne!(taken.session.session().id, s.session.session().id);
    finish(&mut conn, taken.session.session().id, true, "built");
    assert_eq!(track(&conn, &r).current_stage_key.as_deref(), Some("lint"));
    // Lint is optional: skip it; Build can't be skipped.
    let tx = conn.transaction().unwrap();
    assert!(executor::skip(&tx, r.track, "build", now()).is_err());
    let (answer, _) = executor::skip(&tx, r.track, "lint", now()).unwrap();
    tx.commit().unwrap();
    assert_eq!(answer["next"], "test");
    assert_eq!(
        attempts(&conn, &r),
        [
            ("build".into(), 1, StageStatus::Cancelled),
            ("build".into(), 2, StageStatus::Passed),
            ("lint".into(), 1, StageStatus::Skipped),
        ]
    );
}

#[test]
fn a_named_result_takes_its_branch() {
    let mut g = Flow::sequential(vec![
        Stage::new("review", "Review", StageType::Review),
        Stage::new("hotfix", "Hotfix", StageType::Fix),
        Stage::new("ship", "Ship", StageType::Validate),
    ]);
    g.moves = vec![
        t(
            "review",
            Condition::Result("needs_fix".into()),
            "hotfix",
            None,
        ),
        t("review", Condition::Pass, "ship", None),
        t("hotfix", Condition::Pass, "ship", None),
    ];
    let r = setup_with(&g);
    let mut conn = r.f.db.lock().unwrap();
    let s = start(&mut conn, &r, "review", r.f.agent, "nova@SHOP-1.be").unwrap();
    let tx = conn.transaction().unwrap();
    let f = Finish {
        passed: true,
        text: "one bug".into(),
        result: Some("needs_fix".into()),
        ..Finish::default()
    };
    let (answer, _) = executor::finish(&tx, s.session.session().id, &f, now()).unwrap();
    tx.commit().unwrap();
    assert_eq!(answer["next"], "hotfix");
}

// ---------- step 11.4: the Run tab's read and stage actions ----------

fn act(conn: &mut Connection, r: &Run, action: &str, stage: &str, agent: Option<&str>) -> Value {
    let tx = conn.transaction().unwrap();
    let p = tako_proto::detail::StageActionParams {
        action: action.into(),
        track: r.track.to_string(),
        stage: stage.into(),
        agent: agent.map(str::to_owned),
        note: None,
    };
    let (answer, _) = crate::commands::runs::action(&tx, &p).unwrap();
    tx.commit().unwrap();
    answer
}

#[test]
fn a_looping_run_shows_attempts_handoffs_and_takes_actions() {
    let r = setup_with(&fix_loop(2));
    let mut conn = r.f.db.lock().unwrap();
    step(&mut conn, &r, "build", true, "built");
    let test = start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();
    assert_eq!(
        finish(&mut conn, test.session.session().id, false, "2 fail")["next"],
        "fix"
    );
    step(&mut conn, &r, "fix", true, "fixed");
    start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();

    let flow = crate::commands::runs::read(&conn, &r.f.task.to_string()).unwrap();
    let t = &flow.runs[0].tracks[0];
    assert_eq!((flow.runs[0].run_no, t.workspace.as_str()), (1, "be"));
    assert_eq!(
        t.stages.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(),
        ["build", "test", "fix"]
    );
    assert!(t.stages[2].optional);
    let edges: Vec<_> = t
        .edges
        .iter()
        .map(|e| {
            (
                e.from.as_str(),
                e.to.as_str(),
                e.on.as_str(),
                e.max_attempts,
            )
        })
        .collect();
    assert_eq!(
        edges,
        [
            ("build", "test", "pass", None),
            ("test", "end", "pass", None),
            ("test", "fix", "fail", None),
            ("fix", "test", "pass", Some(2)),
        ]
    );
    let tries: Vec<_> = t
        .attempts
        .iter()
        .map(|a| (a.stage_key.as_str(), a.attempt, a.status.as_str()))
        .collect();
    assert_eq!(
        tries,
        [
            ("build", 1, "passed"),
            ("test", 1, "failed"),
            ("fix", 1, "passed"),
            ("test", 2, "running")
        ]
    );
    assert_eq!(t.attempts[3].session.as_deref(), Some("rex@SHOP-1.be"));
    assert!(t.handoffs.len() >= 2, "{:?}", t.handoffs);
    assert_eq!(t.handoffs[0].to_agent.as_deref(), Some("Rex"));

    // Retry cancels the running attempt; the track waits for the scheduler on test.
    assert_eq!(act(&mut conn, &r, "retry", "test", None)["action"], "retry");
    assert_eq!(attempts(&conn, &r)[3].2, StageStatus::Cancelled);
    let tr = track(&conn, &r);
    assert_eq!(
        (tr.status, tr.current_stage_key.as_deref()),
        (TrackStatus::Running, Some("test"))
    );
    // Reassign moves the stage's assignment to Nova.
    let code: String = conn
        .query_row(
            "SELECT code_name FROM agent WHERE id = ?1",
            [r.f.agent.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    let answer = act(&mut conn, &r, "reassign", "test", Some(&code));
    assert_eq!(answer["action"], "reassign");
    let on: i64 = conn
        .query_row(
            "SELECT count(*) FROM task_workspace_agent WHERE task_workspace_id = ?1 \
             AND agent_id = ?2 AND unassigned_at IS NULL",
            params![r.tw.to_string(), r.f.agent.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(on, 1);
    // Skip only takes optional stages.
    let tx = conn.transaction().unwrap();
    let p = tako_proto::detail::StageActionParams {
        action: "skip".into(),
        track: r.track.to_string(),
        stage: "build".into(),
        agent: None,
        note: None,
    };
    assert!(crate::commands::runs::action(&tx, &p).is_err());
}

#[test]
fn resume_unblocks_a_used_up_loop() {
    let r = setup_with(&fix_loop(1));
    let mut conn = r.f.db.lock().unwrap();
    step(&mut conn, &r, "build", true, "built");
    step(&mut conn, &r, "test", false, "fails");
    step(&mut conn, &r, "fix", true, "fixed");
    step(&mut conn, &r, "test", false, "still fails");
    assert_eq!(
        step(&mut conn, &r, "fix", true, "again")["track"],
        "blocked"
    );
    assert_eq!(lifecycle_of(&conn, &r).0, LifecycleState::Blocked);

    act(&mut conn, &r, "resume", "", None);
    let tr = track(&conn, &r);
    assert_eq!(
        (tr.status, tr.current_stage_key.as_deref()),
        (TrackStatus::Running, Some("fix"))
    );
    assert_eq!(lifecycle_of(&conn, &r).0, LifecycleState::InProgress);
    let flow = crate::commands::runs::read(&conn, &r.f.task.to_string()).unwrap();
    assert_eq!(flow.transitions[0].event, "unblock_in_progress");
    assert_eq!(flow.transitions[0].actor_kind, "human");
}

// ---------- step 11.5: the workflow builder ----------

#[test]
fn a_published_edit_does_not_change_a_running_task() {
    use crate::commands::workflows;
    use tako_proto::setup::{IdParams, WorkflowDuplicateParams, WorkflowSaveParams};
    let r = setup();
    let mut conn = r.f.db.lock().unwrap();
    let tdd: String = conn
        .query_row(
            "SELECT id FROM workflow_definition WHERE is_builtin = 1 AND name = 'TDD'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let id = |p: &str| IdParams { id: p.to_owned() };
    // Templates are read only.
    let tx = conn.transaction().unwrap();
    let view = workflows::get(&tx, &id(&tdd)).unwrap();
    assert!(view.is_builtin && !view.is_draft);
    assert!(
        workflows::save(
            &tx,
            &WorkflowSaveParams {
                id: tdd.clone(),
                graph: view.doc.clone()
            }
        )
        .is_err()
    );
    // Use template: a global copy with a draft v1, published.
    let (copy, _) = workflows::duplicate(
        &tx,
        &WorkflowDuplicateParams {
            id: tdd.clone(),
            name: "Our TDD".into(),
            scope: "global".into(),
            scope_id: String::new(),
        },
    )
    .unwrap();
    let copy = copy["id"].as_str().unwrap().to_owned();
    assert!(workflows::get(&tx, &id(&copy)).unwrap().is_draft);
    let dry = workflows::dry_run(
        &tx,
        &tako_proto::setup::WorkflowDryRunParams {
            id: copy.clone(),
            profile: None,
            graph: None,
        },
    )
    .unwrap();
    assert!(dry.problems.is_empty(), "{:?}", dry.problems);
    assert_eq!(dry.happy.last().map(String::as_str), Some("Done"));
    // With a graph it runs that one, as an editor has it before it is saved, and stores nothing.
    let stored = workflows::get(&tx, &id(&copy)).unwrap().doc;
    let mut unsaved = WorkflowDoc::from_json(&stored.to_string()).unwrap();
    unsaved.balanced.stages[0].name = "Look first".into();
    unsaved.balanced.stages[0].role = None;
    let other = workflows::dry_run(
        &tx,
        &tako_proto::setup::WorkflowDryRunParams {
            id: copy.clone(),
            profile: None,
            graph: Some(serde_json::to_value(&unsaved).unwrap()),
        },
    )
    .unwrap();
    assert!(!other.problems.is_empty());
    assert_eq!(workflows::get(&tx, &id(&copy)).unwrap().doc, stored);
    assert!(dry.with_failure.iter().any(|s| s.ends_with(" fails")));
    assert_eq!(workflows::publish(&tx, &id(&copy)).unwrap().0["version"], 1);
    let v1: String = tx
        .query_row(
            "SELECT current_version_id FROM workflow_definition WHERE id = ?1",
            [&copy],
            |r| r.get(0),
        )
        .unwrap();
    // A running track snapshots v1.
    tx.execute(
        "UPDATE workspace_execution SET workflow_version_id = ?2 WHERE id = ?1",
        params![r.track.to_string(), v1],
    )
    .unwrap();
    // Edit: keep the first stage alone, publish v2.
    let mut graph = workflows::get(&tx, &id(&copy)).unwrap().doc;
    let mut doc = WorkflowDoc::from_json(&graph.to_string()).unwrap();
    let before = doc.balanced.stages.len();
    doc.balanced = Graph::sequential(vec![doc.balanced.stages[0].clone()]);
    graph["balanced"] = serde_json::to_value(&doc.balanced).unwrap();
    workflows::save(
        &tx,
        &WorkflowSaveParams {
            id: copy.clone(),
            graph,
        },
    )
    .unwrap();
    assert_eq!(workflows::publish(&tx, &id(&copy)).unwrap().0["version"], 2);
    let view = workflows::get(&tx, &id(&copy)).unwrap();
    assert_eq!(view.current_version, Some(2));
    assert_eq!(view.running, 1);
    assert_eq!(view.versions[1].status, "retired");
    // The running track still reads v1's whole graph.
    let (row, g) = executor::track_graph(&tx, r.track).unwrap();
    assert_eq!(row.data.workflow_version_id.to_string(), v1);
    assert_eq!(g.stages.len(), before);
    // A draft can be dropped; publishing needs one.
    assert!(workflows::publish(&tx, &id(&copy)).is_err());
    let g = workflows::get(&tx, &id(&copy)).unwrap().doc;
    workflows::save(
        &tx,
        &WorkflowSaveParams {
            id: copy.clone(),
            graph: g,
        },
    )
    .unwrap();
    workflows::discard(&tx, &id(&copy)).unwrap();
    assert!(!workflows::get(&tx, &id(&copy)).unwrap().is_draft);
}

/// While a stage works its files follow the worktree, and one that ends without saying so keeps
/// what it left.
#[test]
fn a_running_stages_files_follow_its_worktree() {
    let r = setup_with(&fix_loop(2));
    let repo = tako_testkit::TempRepo::new().unwrap();
    let base = repo.head().unwrap();
    let db = &r.f.db;
    {
        let mut conn = db.lock().unwrap();
        start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
        conn.execute(
            "UPDATE agent_session SET worktree_path = ?1",
            [repo.path().display().to_string()],
        )
        .unwrap();
        conn.execute("UPDATE stage_execution SET start_commit = ?1", [&base])
            .unwrap();
    }
    let bus = crate::bus::new(64);
    let files = || -> Vec<(String, String, Option<u32>)> {
        let conn = db.lock().unwrap();
        let flow = crate::commands::runs::read(&conn, &r.f.task.to_string()).unwrap();
        flow.runs[0].tracks[0].attempts[0]
            .files
            .iter()
            .map(|f| (f.path.clone(), f.kind.clone(), f.added))
            .collect()
    };
    let told = || -> i64 {
        let conn = db.lock().unwrap();
        conn.query_row(
            "SELECT count(*) FROM activity_log WHERE action = ?1",
            [files::CHANGED],
            |r| r.get(0),
        )
        .unwrap()
    };
    files::refresh(db, &bus).unwrap();
    assert!(files().is_empty());
    assert_eq!(told(), 0);

    repo.write_file("a.rs", "1\n").unwrap();
    repo.write_file("b.rs", "1\n").unwrap();
    files::refresh(db, &bus).unwrap();
    assert_eq!(files().len(), 2);
    assert_eq!(told(), 1);
    // More lines in a file it already lists: the count moves, without another event.
    repo.write_file("a.rs", "1\n2\n").unwrap();
    files::refresh(db, &bus).unwrap();
    assert_eq!(files()[0], ("a.rs".into(), "added".into(), Some(2)));
    assert_eq!(told(), 1);

    // Its session is lost with b.rs gone again: the last look still counts.
    std::fs::remove_file(repo.path().join("b.rs")).unwrap();
    db.lock()
        .unwrap()
        .execute(
            "UPDATE stage_execution SET status = 'failed', finished_at = ?1",
            [now().as_millis()],
        )
        .unwrap();
    files::refresh(db, &bus).unwrap();
    assert_eq!(files().len(), 1);
    let end: Option<String> = db
        .lock()
        .unwrap()
        .query_row("SELECT end_commit FROM stage_execution", [], |r| r.get(0))
        .unwrap();
    assert_eq!(end, Some(base));
    // Closed: what comes later in the worktree isn't its work.
    repo.write_file("c.rs", "1\n").unwrap();
    files::refresh(db, &bus).unwrap();
    assert_eq!(files().len(), 1);
}

/// The files an attempt changed since its start are kept with it, and so is the stage a check
/// ran in.
#[test]
fn a_stage_keeps_what_it_changed_and_its_checks() {
    let r = setup_with(&fix_loop(2));
    let repo = tako_testkit::TempRepo::new().unwrap();
    let base = tako_git::branch::resolve(repo.path(), "HEAD").unwrap();
    let session = {
        let mut conn = r.f.db.lock().unwrap();
        let build = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
        let id = build.session.session().id;
        conn.execute(
            "UPDATE agent_session SET worktree_path = ?2, token_hash = ?3 WHERE id = ?1",
            params![
                id.to_string(),
                repo.path().display().to_string(),
                tako_proto::token::hash("nova"),
            ],
        )
        .unwrap();
        id
    };
    assert!(
        files::work(&r.f.db, session).files.is_empty(),
        "nothing to compare with yet"
    );
    std::fs::write(repo.path().join("new.rs"), "a\nb\n").unwrap();
    r.f.db
        .lock()
        .unwrap()
        .execute("UPDATE stage_execution SET start_commit = ?1", [&base])
        .unwrap();
    let work = files::work(&r.f.db, session);

    let mut conn = r.f.db.lock().unwrap();
    let tx = conn.transaction().unwrap();
    let me = crate::auth::identify(&tx, "nova").unwrap().unwrap();
    let check = tako_proto::approval::CheckParams {
        kind: "test".into(),
        passed: true,
        summary: "green".into(),
        details: None,
        criteria: Some(json!([{ "criterion": "it works", "met": true }])),
    };
    crate::checks::check(&tx, &me, &check).unwrap();
    let f = Finish {
        passed: true,
        text: "built".into(),
        work,
        ..Finish::default()
    };
    executor::finish(&tx, session, &f, now()).unwrap();
    tx.commit().unwrap();

    let d = crate::commands::detail::detail(
        &conn,
        &tako_proto::detail::TaskRef {
            task: r.f.task.to_string(),
        },
    )
    .unwrap();
    let built = &d.runs[0].tracks[0].attempts[0];
    assert_eq!(built.start_commit.as_ref(), Some(&base));
    assert_eq!(built.end_commit.as_ref(), Some(&base));
    let file = &built.files[0];
    assert_eq!(
        (
            file.path.as_str(),
            file.kind.as_str(),
            file.added,
            file.removed
        ),
        ("new.rs", "added", Some(2), Some(0))
    );
    assert_eq!(d.checks[0].stage.as_ref(), Some(&built.id));
    assert!(d.checks[0].criteria_json.is_some());
}

/// Every commit on the task's branch is kept with the stage that made it, where the branch
/// started, what isn't committed yet, and the commits an amend threw away.
#[test]
fn a_tasks_commits_are_tracked_per_workspace() {
    use crate::orchestrator::commits;

    let r = setup_with(&fix_loop(2));
    let repo = tako_testkit::TempRepo::new().unwrap();
    let main = repo.branch().unwrap();
    let base = repo.head().unwrap();
    let db = &r.f.db;
    let path = repo.path().display().to_string();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE workspace SET path = ?1, default_branch = ?2",
            [&path, &main],
        )
        .unwrap();
        conn.execute(
            "UPDATE task_workspace SET base_commit = ?1, branch = 'work'",
            [&base],
        )
        .unwrap();
    }
    let bus = crate::bus::new(64);
    let read = || {
        let conn = db.lock().unwrap();
        let of = tako_proto::detail::TaskRef {
            task: r.f.task.to_string(),
        };
        crate::commands::detail::detail(&conn, &of).unwrap()
    };
    let told = |action: &str| -> Vec<(String, Option<String>)> {
        read()
            .timeline
            .into_iter()
            .filter(|e| e.action == action)
            .map(|e| (e.actor_type, e.data_json))
            .collect()
    };
    // Before any stage, and before the branch is there: where it will start.
    commits::refresh(db, &bus).unwrap();
    let w = read().workspaces.remove(0);
    assert_eq!(w.base_branch.as_ref(), Some(&main));
    assert!(w.base_subject.is_some() && w.base_author.is_some() && w.base_committed_at.is_some());
    assert!(w.commits.is_empty());

    repo.git(["checkout", "-q", "-b", "work"]).unwrap();
    {
        let mut conn = db.lock().unwrap();
        start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
        conn.execute("UPDATE agent_session SET worktree_path = ?1", [&path])
            .unwrap();
        conn.execute("UPDATE stage_execution SET start_commit = ?1", [&base])
            .unwrap();
    }
    repo.write_file("a.rs", "1\n2\n").unwrap();
    repo.commit_all("Add a\n\nBecause.").unwrap();
    repo.write_file("b.rs", "1\n").unwrap();
    commits::refresh(db, &bus).unwrap();
    let d = read();
    let (w, stage) = (&d.workspaces[0], &d.runs[0].tracks[0].attempts[0]);
    assert_eq!(w.commits.len(), 1);
    let first = w.commits[0].clone();
    assert_eq!(
        (first.subject.as_str(), first.body.as_str()),
        ("Add a", "Because.")
    );
    assert_eq!(first.parents, base);
    assert_eq!(first.stage.as_ref(), Some(&stage.id));
    assert_eq!(
        (first.files[0].path.as_str(), first.files[0].added),
        ("a.rs", Some(2))
    );
    assert_eq!(w.uncommitted[0].path, "b.rs");
    let diff = |sha: Option<&String>, path: &str| {
        crate::commands::detail::commit_diff(
            db,
            &tako_proto::detail::CommitDiffParams {
                workspace: w.id.clone(),
                sha: sha.cloned(),
                path: path.into(),
            },
        )
    };
    assert!(
        diff(Some(&first.sha), "a.rs")
            .unwrap()
            .diff
            .contains("+1\n+2\n")
    );
    assert!(diff(None, "b.rs").unwrap().diff.contains("+1\n"));
    // Only what the task lists.
    assert!(diff(Some(&base), "a.rs").is_err() && diff(None, "../secret").is_err());
    let events = told(commits::COMMITTED);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].0, "agent", "the agent whose stage made it");
    assert!(events[0].1.as_ref().unwrap().contains("Add a"));
    // Nothing new, nothing told.
    commits::refresh(db, &bus).unwrap();
    assert_eq!(told(commits::COMMITTED).len(), 1);

    // b.rs goes into the same commit, and main moves on.
    repo.git(["add", "-A"]).unwrap();
    repo.git(["commit", "-q", "--amend", "--no-edit"]).unwrap();
    repo.git(["checkout", "-q", &main]).unwrap();
    repo.write_file("c.rs", "1\n").unwrap();
    repo.commit_all("Someone else").unwrap();
    repo.git(["checkout", "-q", "work"]).unwrap();
    commits::refresh(db, &bus).unwrap();
    let w = read().workspaces.remove(0);
    assert_eq!(w.commits.len(), 2, "the one that is gone stays listed");
    assert_eq!(w.commits[0].files.len(), 2);
    assert!(w.commits[0].dropped_at.is_none() && w.commits[1].dropped_at.is_some());
    assert_eq!(w.commits[1].replaced_by.as_ref(), Some(&w.commits[0].sha));
    assert!(w.uncommitted.is_empty());
    assert_eq!(w.base_moved, 1);
    assert_eq!(told(commits::COMMITTED).len(), 1, "the same commit again");
    assert!(told(commits::CHANGED).is_empty(), "not for the timeline");

    // Merged: the branch is gone and nothing on it is lost.
    repo.git(["checkout", "-q", &main]).unwrap();
    repo.git(["merge", "-q", "--no-ff", "--no-edit", "work"])
        .unwrap();
    repo.git(["branch", "-D", "work"]).unwrap();
    commits::refresh(db, &bus).unwrap();
    assert!(read().workspaces[0].commits[0].dropped_at.is_none());

    // A task whose commits were never read gets them from its merge.
    db.lock()
        .unwrap()
        .execute_batch(&format!(
            "DELETE FROM task_commit; UPDATE stage_execution SET status = 'passed', finished_at = 1;
             UPDATE task_workspace SET commits_read_at = NULL, merged_at = 1, merge_commit = '{}'",
            repo.head().unwrap()
        ))
        .unwrap();
    commits::refresh(db, &bus).unwrap();
    let w = read().workspaces.remove(0);
    assert_eq!(w.commits.len(), 1);
    assert_eq!(w.commits[0].subject, "Add a");
}
