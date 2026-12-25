//! The workflow engine on graphs per profile: a run keeps the profile it started on and its
//! sessions take their agent's model for it; a group's stages run in one session with a
//! Continue note between them; and the message rule decides who an agent may ask.

use rusqlite::{Connection, params};
use tako_core::ids::{AgentId, AssignmentId, SessionId};
use tako_core::workflow::handoff::START;
use tako_core::workflow::{
    Condition, END, Edge, EdgeKind, FailureAction, Graph, Group, Profile, Stage, StageType,
    WorkflowDoc,
};
use tako_db::repo::{self, execution::AgentHandoff, session::AgentSession};

use super::super::scope::Scoped;
use super::stage::{Run, finish, pasted, session_for, setup_json, start};
use crate::lifecycle::{now, random_u128};
use crate::messaging::rule;
use crate::orchestrator::{brief, executor};

fn staged(key: &str, name: &str, kind: StageType, role: &str) -> Stage {
    let mut s = Stage::new(key, name, kind);
    s.role = Some(role.to_owned());
    s
}

fn setup(doc: &WorkflowDoc) -> Run {
    doc.validate().unwrap();
    setup_json(&doc.to_json().unwrap())
}

/// Assigns `agent` on the run's workspace and answers the assignment.
fn assign(c: &Connection, r: &Run, agent: AgentId, role: &str, lead: bool) -> AssignmentId {
    let id = AssignmentId::from_parts(now(), random_u128());
    c.execute(
        "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id.to_string(),
            r.tw.to_string(),
            agent.to_string(),
            role,
            lead
        ],
    )
    .unwrap();
    id
}

/// Build → Test on Balanced; Build alone on Economy.
fn two_profiles() -> WorkflowDoc {
    let build = || staged("build", "Build", StageType::Build, "developer");
    let mut doc = WorkflowDoc::new(Graph::sequential(vec![
        build(),
        staged("test", "Test", StageType::Test, "tester"),
    ]));
    doc.set(Profile::Economy, Some(Graph::sequential(vec![build()])));
    doc
}

#[test]
fn a_run_keeps_its_profile_and_its_sessions_take_the_model_for_it() {
    let r = setup(&two_profiles());
    let mut conn = r.f.db.lock().unwrap();
    conn.execute(
        "UPDATE agent SET model = 'mid', model_economy = 'small' WHERE id = ?1",
        [r.f.agent.to_string()],
    )
    .unwrap();
    conn.execute(
        "UPDATE agent SET model = 'mid' WHERE id = ?1",
        [r.rex.to_string()],
    )
    .unwrap();
    conn.execute("UPDATE execution_run SET profile = 'economy'", [])
        .unwrap();
    // The task moving to another profile later changes nothing for the run.
    conn.execute("UPDATE task SET profile = 'performance'", [])
        .unwrap();

    let (_, graph) = executor::track_graph(&conn, r.track).unwrap();
    assert_eq!(graph.stages.len(), 1, "the Economy graph has Build alone");
    let build = start(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be").unwrap();
    let session = build.session.session();
    assert_eq!(session.data.model.as_deref(), Some("small"));
    // No Test on this profile: Build is the last stage.
    assert!(build.prompt.contains("It is the last stage here"));
    assert_eq!(finish(&mut conn, session.id, true, "Built")["next"], END);

    // An agent without a model for the profile runs on its Balanced one.
    let other =
        super::super::lifecycle::create(&conn, &session_for(&r, r.rex, "rex@SHOP-1.be"), now())
            .unwrap()
            .0;
    assert_eq!(other.data.model.as_deref(), Some("mid"));
    // Launching uses what the session holds, also after the agent's models change.
    conn.execute("UPDATE agent SET model_economy = 'other'", [])
        .unwrap();
    let again = repo::get::<AgentSession>(&conn, session.id)
        .unwrap()
        .unwrap();
    assert_eq!(again.data.model.as_deref(), Some("small"));
}

/// Plan and Build grouped for the developer, then Test; a failed Test goes back to the group.
fn grouped() -> WorkflowDoc {
    let mut plan = Stage::new("plan", "Plan", StageType::Plan);
    let mut build = Stage::new("build", "Build", StageType::Build);
    plan.role = None;
    build.role = None;
    let mut graph = Graph {
        stages: vec![
            plan,
            build,
            staged("test", "Test", StageType::Test, "tester"),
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
            Edge {
                kind: EdgeKind::Collaborate,
                ..Edge::new("make", "test")
            },
            Edge {
                on: Condition::Fail,
                max_tries: Some(2),
                ..Edge::new("test", "make")
            },
            Edge::new("test", END),
        ],
    };
    graph.fill_templates();
    WorkflowDoc::new(graph)
}

#[test]
fn a_group_runs_in_one_session_and_a_way_back_starts_it_over() {
    let r = setup(&grouped());
    let nova = r.f.agent;
    let mut conn = r.f.db.lock().unwrap();

    let plan = start(&mut conn, &r, "plan", nova, "nova@SHOP-1.be").unwrap();
    let session = plan.session.session().id;
    assert!(plan.prompt.contains("You are Nova"), "{}", plan.prompt);
    assert!(
        plan.prompt
            .contains("Tako then gives you Build, in this same session"),
        "{}",
        plan.prompt
    );
    // The group isn't done until every stage in it is.
    assert_eq!(finish(&mut conn, session, true, "Planned")["next"], "make");

    let build = start(&mut conn, &r, "build", nova, "nova@SHOP-1.be").unwrap();
    assert!(matches!(build.session, Scoped::Reuse { .. }));
    assert_eq!(build.session.session().id, session);
    // The same session only needs its next step: no introduction, no task again.
    assert!(
        build
            .prompt
            .starts_with("# Your stage\nStage: Build (Build)"),
        "{}",
        build.prompt
    );
    assert!(
        build
            .prompt
            .contains("# Next\nGo on with Build, in this same session."),
        "{}",
        build.prompt
    );
    assert!(!build.prompt.contains("# Working with other agents"));
    assert_eq!(
        build.stage.data.received,
        "Go on with Build, in this same session."
    );
    assert!(build.handoff.is_none());
    assert!(repo::list::<AgentHandoff>(&conn).unwrap().is_empty());
    // Without its conversation the session is told everything, with what the group was given.
    let afresh = brief::again(&conn, session).unwrap().unwrap();
    assert!(
        afresh.contains("You are Nova") && afresh.contains("SHOP-1:"),
        "{afresh}"
    );
    assert!(afresh.contains("Go on with Build"), "{afresh}");
    assert_eq!(finish(&mut conn, session, true, "Built")["next"], "test");

    // Leaving the group is a hand-off; a failed Test sends the work back into it.
    let test = start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();
    assert!(test.handoff.is_some());
    assert!(test.prompt.contains("From Plan + Build"), "{}", test.prompt);
    let rex = test.session.session().id;
    assert_eq!(
        finish(&mut conn, rex, false, "login is broken")["next"],
        "make"
    );

    // The group starts over at its first stage, which reads why it is back.
    let (_, graph) = executor::track_graph(&conn, r.track).unwrap();
    let history = executor::latest(&conn, r.track).unwrap();
    let group = graph.group("make").unwrap();
    assert!(executor::done_in_group(&graph, group, &history).is_empty());
    let plan = start(&mut conn, &r, "plan", nova, "nova@SHOP-1.be").unwrap();
    assert_eq!(plan.stage.data.attempt, 2);
    assert!(
        plan.stage.data.received.contains("login is broken"),
        "{}",
        plan.stage.data.received
    );
    assert_eq!(pasted(&conn, session).len(), 3);

    // The task detail has the run's profile, each edge with its kind (the step inside the
    // group too), the group on its stages with the group's role, and the session's model.
    conn.execute(
        "UPDATE agent_session SET model = 'big' WHERE id = ?1",
        [session.to_string()],
    )
    .unwrap();
    let flow = crate::commands::runs::read(&conn, &r.f.task.to_string()).unwrap();
    assert_eq!(flow.runs[0].profile, "balanced");
    let t = &flow.runs[0].tracks[0];
    let edges: Vec<_> = t
        .edges
        .iter()
        .map(|e| (e.from.as_str(), e.to.as_str(), e.kind.as_str()))
        .collect();
    assert_eq!(
        edges,
        [
            ("plan", "build", "continue"),
            ("make", "test", "collaborate"),
            ("test", "make", "hand_off"),
            ("test", "end", "hand_off"),
        ]
    );
    let stages: Vec<_> = t
        .stages
        .iter()
        .map(|s| (s.key.as_str(), s.group.as_deref(), s.role.as_deref()))
        .collect();
    assert_eq!(
        stages,
        [
            ("plan", Some("make"), Some("developer")),
            ("build", Some("make"), Some("developer")),
            ("test", None, Some("tester")),
        ]
    );
    assert_eq!(t.attempts[0].model.as_deref(), Some("big"));
}

/// `grouped`, changed by `f`.
fn changed(f: impl FnOnce(&mut Graph)) -> Run {
    let mut doc = grouped();
    f(&mut doc.balanced);
    setup(&doc)
}

#[test]
fn a_stage_that_may_be_skipped_keeps_the_rest_of_its_group() {
    let r = changed(|g| {
        g.stages[0].optional = true;
        g.stages[0].on_failure = FailureAction::Skip;
    });
    let nova = r.f.agent;
    let mut conn = r.f.db.lock().unwrap();
    let plan = start(&mut conn, &r, "plan", nova, "nova@SHOP-1.be").unwrap();
    let session = plan.session.session().id;
    // Plan fails and is left out: Build still runs, then the group is done.
    assert_eq!(finish(&mut conn, session, false, "no plan")["next"], "make");
    start(&mut conn, &r, "build", nova, "nova@SHOP-1.be").unwrap();
    assert_eq!(finish(&mut conn, session, true, "Built")["next"], "test");

    // Sent back, and this time you skip Plan yourself.
    let test = start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();
    let rex = test.session.session().id;
    assert_eq!(finish(&mut conn, rex, false, "broken")["next"], "make");
    let (answer, _) = executor::skip(&conn, r.track, "plan", now()).unwrap();
    assert_eq!(answer["next"], "make");
    // Plan didn't say why the group is back, so Build is told.
    let build = start(&mut conn, &r, "build", nova, "nova@SHOP-1.be").unwrap();
    let why = "Test failed, and that is why you are here:\nbroken";
    assert!(build.prompt.contains(why), "{}", build.prompt);
    assert_eq!(finish(&mut conn, session, true, "Built")["next"], "test");
}

#[test]
fn a_new_agent_inside_a_group_is_told_everything() {
    let r = setup(&grouped());
    let mut conn = r.f.db.lock().unwrap();
    let plan = start(&mut conn, &r, "plan", r.f.agent, "nova@SHOP-1.be").unwrap();
    let session = plan.session.session().id;
    finish(&mut conn, session, true, "Two steps: parse, then print");
    // You gave Build to another agent: it never saw the plan's session.
    let build = start(&mut conn, &r, "build", r.rex, "rex@SHOP-1.be").unwrap();
    for part in [
        "You are Rex",
        "SHOP-1:",
        "Two steps: parse, then print",
        "Go on with Build",
        "# Working with other agents",
    ] {
        assert!(build.prompt.contains(part), "{part}: {}", build.prompt);
    }
}

#[test]
fn a_groups_tries_count_the_group_and_not_its_stages() {
    let r = changed(|g| {
        let out = g.edges.iter_mut().find(|e| e.from == "make").unwrap();
        out.max_tries = Some(1);
    });
    let nova = r.f.agent;
    let mut conn = r.f.db.lock().unwrap();
    let run = |conn: &mut Connection| {
        let s = start(conn, &r, "plan", nova, "nova@SHOP-1.be").unwrap();
        let session = s.session.session().id;
        finish(conn, session, true, "Planned");
        start(conn, &r, "build", nova, "nova@SHOP-1.be").unwrap();
        finish(conn, session, true, "Built")
    };
    assert_eq!(run(&mut conn)["next"], "test");
    let test = start(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be").unwrap();
    finish(&mut conn, test.session.session().id, false, "broken");
    assert_eq!(run(&mut conn)["track"], "blocked");
}

#[test]
fn a_group_sent_round_to_its_own_start_runs_again() {
    let again = Condition::Result("again".into());
    let r = changed(|g| {
        g.edges.push(Edge {
            on: again.clone(),
            max_tries: Some(1),
            ..Edge::new("make", "make")
        });
        g.fill_templates();
    });
    let mut conn = r.f.db.lock().unwrap();
    let (_, graph) = executor::track_graph(&conn, r.track).unwrap();
    let group = graph.group("make").unwrap();
    let mut session = None;
    for (stage, result, next) in [
        ("plan", None, "make"),
        ("build", Some("again"), "make"),
        ("plan", None, "make"),
        // Its one more try is used up.
        ("build", Some("again"), "test"),
    ] {
        let history = executor::latest(&conn, r.track).unwrap();
        let done = executor::done_in_group(&graph, group, &history);
        assert_eq!(done.contains(&"plan"), stage == "build", "before {stage}");
        let s = start(&mut conn, &r, stage, r.f.agent, "nova@SHOP-1.be").unwrap();
        let id = *session.get_or_insert(s.session.session().id);
        let f = executor::Finish {
            passed: true,
            text: "Done".into(),
            result: result.map(str::to_owned),
            ..executor::Finish::default()
        };
        let (answer, _) = executor::finish(&conn, id, &f, now()).unwrap();
        assert_eq!(answer["next"], next, "after {stage}");
    }
}

fn handle(c: &Connection, id: SessionId) -> (SessionId, String) {
    let s = repo::get::<AgentSession>(c, id).unwrap().unwrap();
    (id, s.data.handle)
}

/// Starts `stage` in a session bound to `assignment`.
fn start_as(
    conn: &mut Connection,
    r: &Run,
    stage: &str,
    agent: AgentId,
    handle: &str,
    assignment: AssignmentId,
) -> SessionId {
    let tx = conn.transaction().unwrap();
    let mut new = session_for(r, agent, handle);
    new.assignment_id = Some(assignment);
    let (started, _) = executor::start(&tx, r.track, stage, agent, &new, false, now()).unwrap();
    tx.commit().unwrap();
    started.session.session().id
}

#[test]
fn the_workflow_decides_who_an_agent_may_message() {
    // Build hands off to Test, with no Collaborate edge; Nova leads the workspace.
    let mut graph = Graph::sequential(vec![
        staged("build", "Build", StageType::Build, "developer"),
        staged("test", "Test", StageType::Test, "tester"),
        staged("review", "Review", StageType::Review, "reviewer"),
    ]);
    graph.stages[2].open = true;
    graph.stages[2].open_template =
        "{{agent.name}} ({{agent.role}}) asks {{to.agent}} in {{to.workspace}}:\n\n{{question}}\n\n\
         Team:\n{{team.workspace}}"
            .into();
    let r = setup(&WorkflowDoc::new(graph));
    let mut conn = r.f.db.lock().unwrap();
    let kai = AgentId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
         default_worktree_mode) SELECT ?1, 'Kai', 'kai', 'reviewer', 3, cli_adapter_id, 'shared' \
         FROM agent WHERE id = ?2",
        params![kai.to_string(), r.f.agent.to_string()],
    )
    .unwrap();
    let nova_at = assign(&conn, &r, r.f.agent, "developer", true);
    let rex_at = assign(&conn, &r, r.rex, "tester", false);
    let kai_at = assign(&conn, &r, kai, "reviewer", false);

    let nova = start_as(&mut conn, &r, "build", r.f.agent, "nova@SHOP-1.be", nova_at);
    finish(&mut conn, nova, true, "Built");
    let rex = start_as(&mut conn, &r, "test", r.rex, "rex@SHOP-1.be", rex_at);

    // Anyone may ask the lead of their own workspace.
    let (kept, open) = rule::allow(&conn, rex, vec![handle(&conn, nova)]).unwrap();
    assert_eq!((kept.len(), open), (1, false));
    // `tako who` says the same of each teammate with an open session, and nothing of the
    // caller or of one who hasn't started.
    let mate = |code: &str, handle: Option<&str>, me: bool| tako_proto::agent::Teammate {
        code_name: code.into(),
        agent: code.into(),
        handle: handle.map(Into::into),
        workspace: "Backend".into(),
        role: String::new(),
        lead: false,
        status: None,
        assigned: true,
        me,
        can_ask: None,
    };
    let asks = |c: &Connection, me: SessionId, mine: &str, other: &str| {
        let mut team = vec![
            mate("me", Some(mine), true),
            mate("other", Some(other), false),
            mate("kai", None, false),
        ];
        rule::mark(c, &me.to_string(), &mut team).unwrap();
        team.iter().map(|m| m.can_ask).collect::<Vec<_>>()
    };
    assert_eq!(
        asks(&conn, rex, "rex@SHOP-1.be", "nova@SHOP-1.be"),
        [None, Some(true), None]
    );
    assert_eq!(
        asks(&conn, nova, "nova@SHOP-1.be", "rex@SHOP-1.be"),
        [None, Some(false), None]
    );
    // The lead has no edge to the tester: it can't start that conversation, and is told so.
    let e = rule::allow(&conn, nova, vec![handle(&conn, rex)]).unwrap_err();
    assert!(
        e.message
            .contains("the workflow has no way from your stage to that agent"),
        "{}",
        e.message
    );
    assert!(e.message.contains("tako approval clarify"), "{}", e.message);
    finish(&mut conn, rex, true, "Tested");

    // The Open stage asks anyone on the task, and its question is wrapped in its template.
    let kai_s = start_as(&mut conn, &r, "review", kai, "kai@SHOP-1.be", kai_at);
    let to = vec![handle(&conn, rex)];
    let (kept, open) = rule::allow(&conn, kai_s, to).unwrap();
    assert_eq!((kept.len(), open), (1, true));
    let text = rule::wrap(&conn, kai_s, &kept, "Which cases did you run?").unwrap();
    assert_eq!(
        text,
        "Kai (reviewer) asks Rex in Backend:\n\nWhich cases did you run?\n\nTeam:\n\
         - Nova (developer, lead, @nova) in Backend\n- Rex (tester, @rex) in Backend\n\
         - Kai (reviewer, @kai) in Backend"
    );
    // Rex could not have asked Kai; the refusal names who he may ask.
    let e = rule::allow(&conn, rex, vec![handle(&conn, kai_s)]).unwrap_err();
    assert!(
        e.message.contains("You may message: nova@SHOP-1.be (lead)"),
        "{}",
        e.message
    );

    // Nobody messages across tasks, whatever their stage: here a session with no task.
    let mut new = session_for(&r, r.rex, "rex@SHOP");
    new.task_id = None;
    new.task_workspace_id = None;
    let far = super::super::lifecycle::create(&conn, &new, now())
        .unwrap()
        .0;
    let e = rule::allow(&conn, kai_s, vec![(far.id, far.data.handle)]).unwrap_err();
    assert!(
        e.message
            .contains("you can only message agents on your own task"),
        "{}",
        e.message
    );
}
