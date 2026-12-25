//! Step 10.8: intake. For the auth sample ("Add login with email and
//! password") the scripted intake agent picks Backend and Frontend; its proposal is recorded
//! field by field, gives the task its type, criteria, workspaces, agents and workspace order,
//! and routes it (Inbox for review, Backlog with open questions or low confidence, Ready when
//! the source auto-approves). Only the task's intake session may submit.

use std::collections::HashMap;

use rusqlite::{Connection, params};
use tako_core::ids::{AgentId, SessionId, TaskWorkspaceId, WorkspaceId};
use tako_core::status::LifecycleState;
use tako_db::repo::{self, agent::Agent, task::Task, task_flow};
use tako_proto::setup::TaskRewriteParams;
use tako_proto::work::IntakeProposal;

use super::{fx, new_session};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::{intake, scheduler, triage};

/// What the scripted intake agent answers for the auth sample.
const AUTH: &str = r#"{
  "type": "feature",
  "type_reason": "new user-facing capability",
  "workspaces": [
    {"workspace": "be", "reason": "login API and tokens",
     "agents": {"developer": "nova", "tester": "rex"}},
    {"workspace": "fe", "reason": "login screen",
     "agents": {"developer": "nova"}, "depends_on": "be"}
  ],
  "acceptance_criteria": ["users sign in with email and password", "bad passwords are refused"],
  "priority": 1,
  "depends_on": [],
  "open_questions": [],
  "confidence": 85
}"#;

struct Auth {
    f: super::SessionFx,
    intake: SessionId,
}

fn setup() -> Auth {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let pia = AgentId::from_parts(now(), random_u128());
    let rex = AgentId::from_parts(now(), random_u128());
    for (id, name, code, role) in [
        (pia, "Pia", "pia", "planner"),
        (rex, "Rex", "rex", "tester"),
    ] {
        conn.execute(
            "INSERT INTO agent (id, name, code_name, role, rank, cli_adapter_id, \
             default_worktree_mode) SELECT ?1, ?2, ?3, ?4, 2, cli_adapter_id, 'shared' \
             FROM agent WHERE id = ?5",
            params![id.to_string(), name, code, role, f.agent.to_string()],
        )
        .unwrap();
    }
    for (name, short, about) in [
        ("Backend", "be", "API, accounts and tokens"),
        ("Frontend", "fe", "web app screens"),
        ("Docs", "docs", "the user guide"),
    ] {
        conn.execute(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
             default_branch) VALUES (?1, ?2, ?3, ?4, '#123456', ?5, ?6, 'main')",
            params![
                WorkspaceId::from_parts(now(), random_u128()).to_string(),
                f.project.to_string(),
                name,
                short,
                about,
                format!("/r/{short}")
            ],
        )
        .unwrap();
    }
    conn.execute(
        "UPDATE task SET title = 'Add login with email and password',
             lifecycle_state = 'inbox' WHERE id = ?1",
        [f.task.to_string()],
    )
    .unwrap();
    let mut new = new_session(&f);
    new.agent_id = pia;
    new.handle = "pia@SHOP-1".into();
    let (session, _) = crate::session::lifecycle::create(&conn, &new, now()).unwrap();
    drop(conn);
    Auth {
        f,
        intake: session.id,
    }
}

fn bases() -> HashMap<String, String> {
    ["be", "fe", "docs"]
        .iter()
        .map(|s| ((*s).to_owned(), "abc".to_owned()))
        .collect()
}

fn submit(a: &Auth, json: &str) -> anyhow::Result<serde_json::Value> {
    let mut conn = a.f.db.lock().unwrap();
    let p: IntakeProposal = serde_json::from_str(json).unwrap();
    let tx = conn.transaction().unwrap();
    let (out, _) = triage::submit(&tx, a.intake, &p, &bases(), now())?;
    tx.commit().unwrap();
    Ok(out)
}

fn one(conn: &Connection, sql: &str) -> String {
    conn.query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn intake_picks_backend_and_frontend_for_the_auth_sample() {
    let a = setup();
    {
        let conn = a.f.db.lock().unwrap();
        let task = repo::get::<Task>(&conn, a.f.task).unwrap().unwrap();
        let pia: String = conn
            .query_row(
                "SELECT agent_id FROM agent_session WHERE id = ?1",
                [a.intake.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        let pia = repo::get::<tako_db::repo::agent::Agent>(&conn, pia.parse().unwrap())
            .unwrap()
            .unwrap();
        let prompt = triage::prompt(&conn, &task, &pia.data).unwrap();
        for needle in [
            "Add login with email and password",
            "- be: Backend: /r/be: API, accounts and tokens",
            "- fe: Frontend: /r/fe: web app screens",
            "- feature:",
            "tako intake submit -",
            "\"confidence\"",
        ] {
            assert!(prompt.contains(needle), "prompt has {needle:?}:\n{prompt}");
        }
    }

    every_step(&a);
    let out = submit(&a, AUTH).unwrap();
    assert_eq!(out["route"], "inbox", "you review it");
    assert_eq!(out["workspaces"], serde_json::json!(["be", "fe"]));

    let conn = a.f.db.lock().unwrap();
    let picked = one(
        &conn,
        "SELECT group_concat(w.short_code || ':' || ifnull(dep.short_code, '-') || ':' ||
                tw.recommended_by, ' ')
         FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         LEFT JOIN task_workspace d ON d.id = tw.depends_on_task_workspace_id
         LEFT JOIN workspace dep ON dep.id = d.workspace_id ORDER BY tw.rowid",
    );
    assert_eq!(picked, "be:-:ai fe:be:ai");
    let staff = one(
        &conn,
        "SELECT group_concat(w.short_code || ':' || a.code_name || ':' || twa.role || ':' ||
                twa.is_lead, ' ')
         FROM task_workspace_agent twa JOIN agent a ON a.id = twa.agent_id
         JOIN task_workspace tw ON tw.id = twa.task_workspace_id
         JOIN workspace w ON w.id = tw.workspace_id ORDER BY twa.rowid",
    );
    assert_eq!(
        staff,
        "be:nova:developer:0 be:rex:tester:0 fe:nova:developer:0"
    );
    let fields = one(
        &conn,
        "SELECT group_concat(field || '@' || confidence || ':' || decided_by, ' ')
         FROM intake_decision ORDER BY rowid",
    );
    assert_eq!(
        fields,
        "type@85:agent priority@85:agent acceptance_criteria@85:agent workspace@85:agent \
         agent@85:agent agent@85:agent workspace@85:agent agent@85:agent depends_on@85:agent"
    );
    let flow = task_flow::flow(&conn, a.f.task).unwrap().unwrap();
    assert!(flow.task_type_id.is_some());
    assert_eq!(flow.lifecycle_state, LifecycleState::Inbox);
    let task = repo::get::<Task>(&conn, a.f.task).unwrap().unwrap().data;
    assert_eq!(task.priority, 1);
    assert_eq!(
        task.acceptance_criteria.as_deref(),
        Some("- users sign in with email and password\n- bad passwords are refused")
    );

    // Once you approve it, the scheduler opens a run with both workspaces on the feature
    // type's default workflow.
    conn.execute(
        "UPDATE task SET lifecycle_state = 'ready' WHERE id = ?1",
        [a.f.task.to_string()],
    )
    .unwrap();
    let (opened, _) = scheduler::open_runs(&conn, now()).unwrap();
    assert_eq!(opened, [a.f.task]);
    assert_eq!(
        one(
            &conn,
            "SELECT count(*) || ':' || min(resolved_from) FROM workspace_execution"
        ),
        "2:global"
    );
}

/// Every written task is yours to start.
fn every_step(a: &Auth) {
    a.f.db
        .lock()
        .unwrap()
        .execute("UPDATE task SET autonomy = 'every_step'", [])
        .unwrap();
}

/// The pending approvals as `type title`.
fn asked(a: &Auth) -> Vec<String> {
    let c = a.f.db.lock().unwrap();
    crate::approvals::list(&c, false)
        .unwrap()
        .into_iter()
        .map(|r| format!("{} {}", r.approval_type, r.title))
        .collect()
}

/// A written task starts by itself, unless there is something for you to say: its questions, a
/// source you don't trust, or a level that asks at every step.
#[test]
fn only_questions_strangers_and_every_step_hold_a_written_task() {
    let a = setup();
    let unsure = AUTH.replace(r#""confidence": 85"#, r#""confidence": 40"#);
    assert_eq!(submit(&a, &unsure).unwrap()["route"], "ready");
    assert!(asked(&a).is_empty());

    let a = setup();
    let asks = AUTH.replace(
        r#""open_questions": []"#,
        r#""open_questions": ["Do we need two-factor sign-in?"]"#,
    );
    assert_eq!(submit(&a, &asks).unwrap()["route"], "inbox");
    {
        let conn = a.f.db.lock().unwrap();
        let flow = task_flow::flow(&conn, a.f.task).unwrap().unwrap();
        assert!(flow.needs_answer, "Needs answer");
    }
    assert_eq!(asked(&a).len(), 1);
    assert!(asked(&a)[0].starts_with("task SHOP-1 has questions"));
    // Written again without them, it is no longer asked about.
    assert_eq!(submit(&a, AUTH).unwrap()["route"], "ready");
    assert!(asked(&a).is_empty());

    let a = setup();
    every_step(&a);
    assert_eq!(submit(&a, AUTH).unwrap()["route"], "inbox");
    assert!(asked(&a)[0].starts_with("task Start SHOP-1?"));

    for (policies, review, route) in [
        ("{}", "true", "inbox"),
        (r#"{"auto_approve": true}"#, "true", "ready"),
        ("{}", "false", "ready"),
    ] {
        let a = setup();
        a.f.db
            .lock()
            .unwrap()
            .execute_batch(&format!(
                "UPDATE task SET source_id = (SELECT id FROM task_source s
                                              WHERE s.project_id = task.project_id);
                 UPDATE task_source SET kind = 'github', policies_json = '{policies}';
                 UPDATE setting SET value_json = '{review}' WHERE key = 'automation.review_outside';"
            ))
            .unwrap();
        assert_eq!(
            submit(&a, AUTH).unwrap()["route"],
            route,
            "{policies} {review}"
        );
    }
}

#[test]
fn only_a_good_proposal_from_the_intake_session_is_taken() {
    let a = setup();
    let other = AUTH.replace(r#""workspace": "fe""#, r#""workspace": "mobile""#);
    let err = submit(&a, &other).unwrap_err().to_string();
    assert!(err.contains("no workspace \"mobile\""), "{err}");
    let bad_type = AUTH.replace(r#""type": "feature""#, r#""type": "party""#);
    assert!(submit(&a, &bad_type).is_err());
    let loop_ = AUTH.replace(r#""depends_on": "be""#, r#""depends_on": "fe""#);
    assert!(submit(&a, &loop_).is_err());
    // A developer's session can't submit intake.
    let mut new = new_session(&a.f);
    new.handle = "nova@SHOP-1.be".into();
    let dev = {
        let conn = a.f.db.lock().unwrap();
        let tw = TaskWorkspaceId::from_parts(now(), random_u128());
        conn.execute(
            "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode)
             SELECT ?1, ?2, id, 'b', 'abc', 'shared' FROM workspace WHERE short_code = 'be'",
            params![tw.to_string(), a.f.task.to_string()],
        )
        .unwrap();
        new.task_workspace_id = Some(tw);
        crate::session::lifecycle::create(&conn, &new, now())
            .unwrap()
            .0
            .id
    };
    let b = Auth {
        f: a.f,
        intake: dev,
    };
    let err = submit(&b, AUTH).unwrap_err().to_string();
    assert!(
        err.contains("only the session that writes the task"),
        "{err}"
    );
}

/// What you set yourself stays when the task is written; a reset gives it back to the writer.
#[test]
fn the_writer_keeps_what_you_set() {
    let a = setup();
    let set = |field: &str, workspace: Option<&str>, value: serde_json::Value| {
        let conn = a.f.db.lock().unwrap();
        crate::commands::inbox::configure(
            &conn,
            &tako_proto::setup::TaskConfigureParams {
                id: "SHOP-1".into(),
                field: field.into(),
                value,
                workspace: workspace.map(Into::into),
            },
        )
        .unwrap();
    };
    let state = || {
        one(
            &a.f.db.lock().unwrap(),
            "SELECT t.priority || ' ' || tt.code || ' ' || ifnull(d.name, '-') FROM task t
             JOIN task_type tt ON tt.id = t.task_type_id
             JOIN task_workspace tw ON tw.task_id = t.id JOIN workspace w ON w.id = tw.workspace_id
             LEFT JOIN workflow_definition d ON d.id = tw.workflow_override_id
             WHERE w.short_code = 'be'",
        )
    };
    let auth = AUTH.replacen(
        r#""reason": "login API and tokens","#,
        r#""reason": "login API", "workflow": "TDD","#,
        1,
    );
    every_step(&a);
    submit(&a, &auth).unwrap();
    assert_eq!(state(), "1 feature TDD", "all picked for you");
    set("priority", None, 4.into());
    set("type", None, "chore".into());
    set("workflow", Some("be"), "Debug".into());
    submit(&a, &auth).unwrap();
    assert_eq!(state(), "4 chore Debug");
    set("priority", None, serde_json::Value::Null);
    submit(&a, &auth).unwrap();
    assert_eq!(state(), "1 chore Debug");
}

/// The Writer's words replace yours on the task, yours are kept, and a rewrite works from both:
/// it can drop a workspace, and a goal-mode one asks you first.
#[test]
fn a_written_task_can_be_rewritten() {
    let a = setup();
    let written = AUTH.replacen(
        '{',
        r#"{"title": "Sign in with email and password", "description": "The app has no accounts.",
            "goals": ["People have their own account"], "definition_of_done": ["Tests pass"],
            "risks": ["Password storage"],"#,
        1,
    );
    submit(&a, &written).unwrap();
    let rewrite = |mode: Option<&str>, note: &str| {
        let mut conn = a.f.db.lock().unwrap();
        let tx = conn.transaction().unwrap();
        let out = intake::rewrite(
            &tx,
            &TaskRewriteParams {
                id: "shop-1".into(),
                note: Some(note.into()),
                mode: mode.map(str::to_owned),
            },
        )?;
        tx.commit().unwrap();
        anyhow::Ok(out)
    };
    let task = || {
        let conn = a.f.db.lock().unwrap();
        repo::get::<Task>(&conn, a.f.task).unwrap().unwrap().data
    };
    let t = task();
    assert_eq!(t.title, "Sign in with email and password");
    assert_eq!(t.description.as_deref(), Some("The app has no accounts."));
    assert_eq!(t.goal.as_deref(), Some("- People have their own account"));
    assert_eq!(t.definition_of_done.as_deref(), Some("- Tests pass"));

    // Ready goes back to Backlog, so it can't start half written.
    a.f.db
        .lock()
        .unwrap()
        .execute("UPDATE task SET lifecycle_state = 'ready'", [])
        .unwrap();
    let (out, _) = rewrite(None, "Backend only").unwrap();
    assert_eq!(
        (out.name.as_str(), out.mode.as_str()),
        ("writer", "rewrite")
    );
    let prompt = |note| {
        let conn = a.f.db.lock().unwrap();
        let pia: String = one(&conn, "SELECT id FROM agent WHERE code_name = 'pia'");
        let pia = repo::get::<Agent>(&conn, pia.parse().unwrap())
            .unwrap()
            .unwrap();
        let task = repo::get::<Task>(&conn, a.f.task).unwrap().unwrap();
        triage::prompt_with(&conn, &task, &pia.data, note).unwrap()
    };
    let text = prompt(Some("Backend only"));
    for part in [
        "# What the user first wrote\nAdd login with email and password",
        "# The task as it stands\nSHOP-1: Sign in with email and password",
        "- fe, workflow",
        "# What the user wants now\nBackend only",
    ] {
        assert!(
            text.contains(part) || part == "- fe, workflow" && text.contains("- fe, agents"),
            "{part:?} in:\n{text}"
        );
    }
    assert!(!text.contains("grill-with-docs"));
    {
        let conn = a.f.db.lock().unwrap();
        assert_eq!(one(&conn, "SELECT lifecycle_state FROM task"), "backlog");
    }

    let only_be = r#"{"type": "feature", "type_reason": "x", "priority": 1, "confidence": 90,
        "workspaces": [{"workspace": "be", "reason": "API only", "agents": {"tester": "nova"}}]}"#;
    submit(&a, only_be).unwrap();
    {
        let conn = a.f.db.lock().unwrap();
        assert_eq!(
            one(
                &conn,
                "SELECT group_concat(w.short_code) FROM task_workspace tw
                 JOIN workspace w ON w.id = tw.workspace_id"
            ),
            "be"
        );
        assert_eq!(
            triage::request(&conn, a.f.task).unwrap().as_deref(),
            Some("Add login with email and password")
        );
    }
    assert_eq!(task().title, "Sign in with email and password", "kept");

    rewrite(Some("goal"), "").unwrap();
    assert!(prompt(None).contains("tako approval clarify"));
    assert!(rewrite(Some("party"), "").is_err());

    // Once it runs it can't be rewritten.
    a.f.db
        .lock()
        .unwrap()
        .execute("UPDATE task SET lifecycle_state = 'in_progress'", [])
        .unwrap();
    let err = rewrite(None, "").unwrap_err().to_string();
    assert!(err.contains("has started"), "{err}");
}
