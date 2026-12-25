//! What you do about a task under way: a stuck one asks how it goes on, and you try again, send
//! the work back or cancel it; a plan can wait for you; and a failed merge goes back by itself
//! only so often.

use rusqlite::{Connection, params};
use tako_core::ids::{AgentId, DeliveryRunId, SessionId};
use tako_core::status::ApprovalStatus;
use tako_core::workflow::handoff::START;
use tako_core::workflow::{END, Edge, EdgeKind, Graph, Group, Stage, StageType, WorkflowDoc};
use tako_db::repo;
use tako_db::repo::approval::Approval;

use super::flow::Flow;
use super::stage::{Run, finish, setup_json, start};
use crate::command::{self, Change};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::{asks, control, executor, parent, pipeline};

/// Analyze, Plan, Build, Test, each once.
fn four() -> Run {
    let stages = vec![
        Stage::new("analyze", "Analyze", StageType::Analyze),
        Stage::new("plan", "Plan", StageType::Plan),
        Stage::new("build", "Build", StageType::Build),
        Stage::new("test", "Test", StageType::Test),
    ];
    setup_json(&Flow::sequential(stages).json())
}

/// Runs `f` as one write of yours.
fn write<T>(
    r: &Run,
    f: impl FnOnce(&Connection) -> anyhow::Result<(T, Vec<Change>)>,
) -> anyhow::Result<T> {
    let bus = crate::bus::new(256);
    command::run(&r.f.db, &bus, &command::tests::USER, f)
}

fn one<T: rusqlite::types::FromSql>(r: &Run, sql: &str) -> T {
    r.f.db
        .lock()
        .unwrap()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

/// Runs the stage the track is on and ends it; answers its prompt.
fn play(r: &Run, passed: bool, text: &str) -> String {
    let mut c = r.f.db.lock().unwrap();
    let (_, graph) = executor::track_graph(&c, r.track).unwrap();
    let stage = executor::on_stage(&c, r.track, &graph).unwrap().unwrap();
    let nova: AgentId = r.f.agent;
    let started = start(&mut c, r, &stage.key, nova, "nova@SHOP-1.be").unwrap();
    let session: SessionId = started.session.session().id;
    finish(&mut c, session, passed, text);
    started.prompt
}

fn on(r: &Run) -> String {
    one(
        r,
        "SELECT status || ' ' || ifnull(current_stage_key, '-') || ' ' || progress
         FROM workspace_execution",
    )
}

fn state(r: &Run) -> String {
    one(r, "SELECT lifecycle_state FROM task")
}

/// The task as the Dashboard shows it: its strip and what it says about itself.
fn shown(r: &Run) -> (String, tako_proto::setup::SummaryTask) {
    let c = r.f.db.lock().unwrap();
    let mut s = crate::commands::dashboard::summary(&c).unwrap();
    let t = s.tasks.remove(0);
    let strip = t.tracks[0]
        .stages
        .iter()
        .map(|s| format!("{}:{}", s.key, s.state))
        .collect::<Vec<_>>()
        .join(" ");
    (strip, t)
}

fn asks_now(r: &Run) -> Vec<String> {
    write(r, |c| asks::pass(c, now())).unwrap();
    let c = r.f.db.lock().unwrap();
    crate::approvals::list(&c, false)
        .unwrap()
        .into_iter()
        .map(|a| format!("{}: {}", a.approval_type, a.title))
        .collect()
}

/// Decides the task's one pending approval.
fn decide(r: &Run, to: ApprovalStatus, note: Option<&str>) -> anyhow::Result<()> {
    write(r, |c| {
        let id: String = c.query_row(
            "SELECT id FROM approval WHERE status = 'pending'",
            [],
            |row| row.get(0),
        )?;
        let id = id.parse()?;
        let mut a = repo::get::<Approval>(c, id)?.unwrap();
        a.data.status = to;
        a.data.decision_note = note.map(str::to_owned);
        repo::update(c, id, &a.data)?;
        Ok(((), asks::decided(c, id, &a.data, now())?.1))
    })
}

/// Everything passed: the run is closed and its delivery is waiting to start.
fn delivered(r: &Run) -> DeliveryRunId {
    write(r, |c| parent::pass(c, now())).unwrap();
    one::<String>(r, "SELECT id FROM delivery_run ORDER BY rowid DESC LIMIT 1")
        .parse()
        .unwrap()
}

#[test]
fn a_stuck_task_asks_and_a_retry_gives_the_stage_its_tries_back() {
    let r = four();
    play(&r, true, "read it");
    play(&r, true, "the plan");
    play(&r, false, "the build tool is missing\nsee the log");
    assert_eq!(
        (on(&r), state(&r)),
        ("blocked build 50".into(), "blocked".into())
    );
    assert_eq!(asks_now(&r), ["problem: SHOP-1 is stuck: build failed"]);
    assert_eq!(asks_now(&r).len(), 1, "asked once");
    let (strip, t) = shown(&r);
    assert_eq!(strip, "analyze:done plan:done build:failed test:todo");
    assert_eq!(t.asks.as_deref(), Some("problem"));
    assert_eq!(t.why.as_deref(), Some("SHOP-1 is stuck: build failed"));

    decide(&r, ApprovalStatus::Approved, None).unwrap();
    assert_eq!(
        (on(&r), state(&r)),
        ("running build 50".into(), "in_progress".into())
    );
    assert!(asks_now(&r).is_empty());
    // Its earlier failure doesn't count any more: it fails once more before it is stuck again.
    play(&r, true, "built");
    assert_eq!(on(&r), "running test 75");
    // Trying again what isn't stuck is refused.
    assert!(write(&r, |c| control::retry(c, "shop-1", None, now())).is_err());
}

/// Another active agent, `iris`.
fn iris(r: &Run) {
    r.f.db
        .lock()
        .unwrap()
        .execute(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id,
                                default_worktree_mode)
             SELECT ?1, 'Iris', 'iris', 'developer', 9, cli_adapter_id, 'shared'
             FROM agent WHERE id = ?2",
            params![
                AgentId::from_parts(now(), random_u128()).to_string(),
                r.f.agent.to_string()
            ],
        )
        .unwrap();
}

/// Who has the lead's part of the work now: these stages name no role.
fn lead(r: &Run) -> String {
    one(
        r,
        "SELECT a.code_name FROM task_workspace_agent x JOIN agent a ON a.id = x.agent_id
         WHERE x.role = 'lead' AND x.unassigned_at IS NULL",
    )
}

#[test]
fn another_agent_takes_over_where_a_task_is_stuck() {
    let r = four();
    iris(&r);
    play(&r, true, "read it");
    play(&r, true, "the plan");
    play(&r, false, "it doesn't build");
    asks_now(&r);
    let to = |code: &'static str| write(&r, |c| control::retry(c, "SHOP-1", Some(code), now()));
    assert!(to("nobody").is_err(), "an agent that is there");
    assert_eq!(state(&r), "blocked");
    let done = to("iris").unwrap();
    assert_eq!(
        (&done["agent"], &done["action"]),
        (&"Iris".into(), &"retry".into())
    );
    assert_eq!(
        (on(&r), state(&r)),
        ("running build 50".into(), "in_progress".into())
    );
    assert_eq!(lead(&r), "iris");
    assert!(asks_now(&r).is_empty(), "the question is withdrawn");

    // After a failed delivery the new agent gets the work back, with why it failed.
    play(&r, true, "built");
    play(&r, true, "tested");
    let d = delivered(&r);
    write(&r, |c| {
        pipeline::end_run(c, d, tako_core::status::DeliveryRunStatus::Failed, now())?;
        let change = parent::move_task(
            c,
            r.f.task,
            tako_core::machine::lifecycle::LifecycleEvent::Block,
            tako_core::status::TransitionActor::Scheduler,
            "main moved and the merge conflicts",
            now(),
        )?;
        Ok(((), change.into_iter().collect()))
    })
    .unwrap();
    assert_eq!(state(&r), "blocked");
    to("nova").unwrap();
    assert_eq!(
        (on(&r), state(&r), lead(&r)),
        (
            "running build 50".into(),
            "in_progress".into(),
            "nova".into()
        )
    );
    assert!(play(&r, true, "merged").contains("main moved and the merge conflicts"));
}

#[test]
fn sent_back_work_starts_at_build_with_the_note_and_the_plan() {
    let r = four();
    play(&r, true, "read it");
    play(&r, true, "step 1, step 2");
    play(&r, true, "built");
    play(&r, false, "the export is empty");
    assert_eq!(state(&r), "blocked");
    asks_now(&r);
    assert!(
        write(&r, |c| control::send_back(c, "SHOP-1", " ", now())).is_err(),
        "a note is needed"
    );
    decide(
        &r,
        ApprovalStatus::ChangesRequested,
        Some("Write the header row too"),
    )
    .unwrap();
    assert_eq!(on(&r), "running build 50", "not from Analyze");
    let prompt = play(&r, true, "header added");
    for part in [
        "Stage: Build",
        "What must change:\nWrite the header row too",
        "The plan it was built from:\nstep 1, step 2",
        "SHOP-1:",
    ] {
        assert!(prompt.contains(part), "{part:?} in:\n{prompt}");
    }
    let test = play(&r, true, "all good");
    assert!(
        test.contains("header added") && !test.contains("What must change"),
        "{test}"
    );
    assert_eq!(on(&r), "done - 100");
    let runs: i64 = one(&r, "SELECT count(*) FROM execution_run");
    assert_eq!(runs, 1, "the same run, with its history");
}

/// Plan and Build are one group: work that comes back starts at Build and doesn't plan again.
#[test]
fn work_sent_back_into_a_group_skips_the_stages_before_build() {
    let mut graph = Graph {
        stages: vec![
            Stage::new("plan", "Plan", StageType::Plan),
            Stage::new("build", "Build", StageType::Build),
            Stage::new("test", "Test", StageType::Test),
        ],
        groups: vec![Group {
            key: "make".into(),
            name: "Make".into(),
            role: "developer".into(),
            stages: vec!["plan".into(), "build".into()],
        }],
        edges: vec![
            Edge::new(START, "make"),
            Edge {
                kind: EdgeKind::Continue,
                ..Edge::new("plan", "build")
            },
            Edge::new("make", "test"),
            Edge::new("test", END),
        ],
    };
    for s in &mut graph.stages {
        s.role = (s.key == "test").then(|| "tester".to_owned());
    }
    graph.fill_templates();
    let r = setup_json(&WorkflowDoc::new(graph).to_json().unwrap());
    for text in ["plan", "built", "tested"] {
        play(&r, true, text);
    }
    assert_eq!(on(&r), "done - 100");
    delivered(&r);
    write(&r, |c| {
        Ok(((), control::rework(c, r.f.task, "rename it", now())?))
    })
    .unwrap();
    assert_eq!(on(&r), "running build 33");
    assert!(play(&r, true, "renamed").contains("rename it"));
    assert_eq!(
        on(&r),
        "running test 66",
        "the group is done, without a new plan"
    );
    play(&r, true, "tested");
    assert_eq!(on(&r), "done - 100");
}

#[test]
fn a_failed_merge_goes_back_by_itself_only_so_often() {
    let r = four();
    for text in ["read", "plan", "built", "tested"] {
        play(&r, true, text);
    }
    for round in 1..=2 {
        let d = delivered(&r);
        let back = write(&r, |c| {
            pipeline::end_run(c, d, tako_core::status::DeliveryRunStatus::Failed, now())?;
            let out = control::send_back_alone(c, d, r.tw, "main moved: merge it", now())?;
            Ok((out.is_some(), out.unwrap_or_default()))
        })
        .unwrap();
        assert!(back, "round {round}");
        assert_eq!(
            (on(&r), state(&r)),
            ("running build 50".into(), "in_progress".into())
        );
        assert!(play(&r, true, "merged").contains("main moved: merge it"));
        play(&r, true, "tested");
    }
    let d = delivered(&r);
    assert_eq!(shown(&r).1.delivery.unwrap().status, "pending");
    let back = write(&r, |c| {
        Ok((
            control::send_back_alone(c, d, r.tw, "again", now())?.is_some(),
            Vec::new(),
        ))
    })
    .unwrap();
    assert!(!back, "after two rounds it is for you to say");
    // Your own word starts the count over.
    write(&r, |c| {
        Ok(((), control::rework(c, r.f.task, "do it so", now())?))
    })
    .unwrap();
    assert_eq!(one::<i64>(&r, "SELECT send_backs FROM execution_run"), 0);
    assert_eq!(on(&r), "running build 50");
}

#[test]
fn a_plan_waits_for_you_at_every_step_and_goes_back_with_your_note() {
    let r = four();
    write(&r, |c| {
        c.execute("UPDATE task SET autonomy = 'every_step'", [])?;
        Ok(((), Vec::new()))
    })
    .unwrap();
    play(&r, true, "read it");
    play(&r, true, "rewrite everything");
    assert_eq!(on(&r), "waiting build 50");
    assert_eq!(
        asks_now(&r),
        ["plan: Approve the plan for SHOP-1 in Backend?"]
    );
    let (strip, t) = shown(&r);
    assert_eq!(strip, "analyze:done plan:done build:waiting test:todo");
    assert_eq!(
        (t.asks.as_deref(), t.autonomy.as_deref()),
        (Some("plan"), Some("every_step"))
    );
    decide(
        &r,
        ApprovalStatus::ChangesRequested,
        Some("Only the export"),
    )
    .unwrap();
    assert_eq!(on(&r), "running plan 25");
    let prompt = play(&r, true, "touch the export");
    assert!(
        prompt.contains("What must change:\nOnly the export")
            && prompt.contains("The plan as it stands:\nrewrite everything"),
        "{prompt}"
    );
    asks_now(&r);
    decide(&r, ApprovalStatus::Approved, None).unwrap();
    assert_eq!(on(&r), "running build 50");
}

#[test]
fn cancel_stops_everything_and_withdraws_what_was_asked() {
    let r = four();
    let session = {
        let mut c = r.f.db.lock().unwrap();
        start(&mut c, &r, "analyze", r.f.agent, "nova@SHOP-1.be")
            .unwrap()
            .session
            .session()
            .id
    };
    write(&r, |c| {
        c.execute(
            "INSERT INTO approval (id, project_id, task_id, type, title)
             SELECT ?1, project_id, id, 'blocker', 'help' FROM task",
            params![tako_core::ids::ApprovalId::from_parts(now(), random_u128()).to_string()],
        )?;
        Ok(((), Vec::new()))
    })
    .unwrap();
    let (_, kill) = write(&r, |c| control::cancel_named(c, "SHOP-1", now())).unwrap();
    assert_eq!(kill, [session]);
    assert_eq!(
        (on(&r), state(&r)),
        ("cancelled analyze 0".into(), "archived".into())
    );
    for (sql, want) in [
        ("SELECT status FROM execution_run", "cancelled"),
        ("SELECT status FROM stage_execution", "cancelled"),
        ("SELECT status FROM approval", "cancelled"),
        ("SELECT status FROM agent_session", "closed"),
    ] {
        assert_eq!(one::<String>(&r, sql), want, "{sql}");
    }
    assert!(write(&r, |c| control::cancel_named(c, "SHOP-1", now())).is_err());
}

/// An agent that reports on the attempt before must not end the one it hasn't been told of.
#[test]
fn a_late_report_does_not_end_the_next_stage() {
    let r = four();
    let session = {
        let mut c = r.f.db.lock().unwrap();
        start(&mut c, &r, "analyze", r.f.agent, "nova@SHOP-1.be")
            .unwrap()
            .session
            .session()
            .id
    };
    r.f.db
        .lock()
        .unwrap()
        .execute(
            "INSERT INTO transcript_entry (id, session_id, seq, ts, kind, summary, tool_name)
             VALUES ('E1', ?1, 1, 5, 'tool_call', 'Bash: cargo test', 'Bash')",
            [session.to_string()],
        )
        .unwrap();
    let (strip, t) = shown(&r);
    assert_eq!(strip, "analyze:running plan:todo build:todo test:todo");
    let track = &t.tracks[0];
    assert_eq!(track.doing, "Running cargo test");
    assert!(track.since.is_some() && !track.agent.is_empty());
    assert_eq!(track.session, Some(session.to_string()));

    // The task page gets the attempt's own steps, newest first: not what came before it.
    {
        let c = r.f.db.lock().unwrap();
        for (seq, kind, summary, tool) in [
            (2, "tool_call", "Edit src/a.rs", Some("Edit")),
            (3, "assistant_text", "The export works.\nMore", None),
            (4, "tool_result", "ok", None),
        ] {
            c.execute(
                "INSERT INTO transcript_entry (id, session_id, seq, ts, kind, summary, tool_name)
                 VALUES (?1, ?2, ?1, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    seq,
                    session.to_string(),
                    i64::from(now()) + i64::from(seq),
                    kind,
                    summary,
                    tool
                ],
            )
            .unwrap();
        }
        let of = tako_proto::detail::TaskRef {
            task: r.f.task.to_string(),
        };
        let d = crate::commands::detail::detail(&c, &of).unwrap();
        let steps = &d.runs[0].tracks[0].attempts[0].steps;
        let said: Vec<_> = steps.iter().map(|s| (&*s.kind, &*s.text)).collect();
        assert_eq!(
            said,
            [("say", "The export works."), ("edit", "Editing src/a.rs")]
        );
    }
    let told = || executor::told(&r.f.db.lock().unwrap(), session);
    assert!(told().is_err(), "its prompt still waits to be typed");
    write(&r, |c| {
        c.execute("UPDATE delivery SET state = 'delivered'", [])?;
        Ok(((), Vec::new()))
    })
    .unwrap();
    told().unwrap();
}
