//! Step 4.3: a scripted planner fills a task through the real `tako` CLI (goal and scope from a
//! file, two workspaces, two assignments, dependent work items), then two developers start,
//! finish and fail their items. The scripts also check the refusals: a second lead, assigning
//! without `may_assign`, shaping by a non-lead, someone else's item, an item whose dependency
//! isn't done, a task outside the project and a note with no task.

use tako_core::ids::{AssignmentId, TaskWorkspaceId};
use tako_testkit::TempRepo;

use super::identity::{Served, second_agent, served};
use super::*;

const PLANNER: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "task", "update", "SHOP-1", "--goal", "Export orders as CSV", "--scope-file", "SCOPE", "--criteria", "a CSV downloads", "--dod", "tests pass", "--risks", "large exports"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "task", "workspace", "add", "be", "--task", "SHOP-1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "task", "workspace", "add", "fe", "--task", "SHOP-1", "--mode", "shared"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "task", "workspace", "add", "be", "--task", "SHOP-1"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "assign", "nova", "--workspace", "be", "--lead", "--task", "SHOP-1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "assign", "kai", "--workspace", "fe", "--task", "SHOP-1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "assign", "kai", "--workspace", "be", "--lead", "--task", "SHOP-1"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "work", "add", "Export endpoint", "--workspace", "be", "--assign", "nova", "--task", "SHOP-1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "add", "Export button", "--workspace", "fe", "--assign", "kai", "--after", "w1", "--task", "SHOP-1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "add", "Review export", "--kind", "review", "--after", "w1", "--after", "w2", "--task", "SHOP-1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "add", "Elsewhere", "--task", "SHOP-9"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "note", "planned"]
expect_code = 5
[[step]]
action = "print"
text = "PLANNED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

const NOVA: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "work", "list", "--mine"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "assign", "kai", "--workspace", "fe", "--role", "tester"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "work", "start", "w2"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "work", "start", "w1"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "status", "writing the endpoint"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "note", "use the csv crate", "--decision"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "done", "w1", "endpoint added"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "done", "w1", "again"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "task", "update", "--risks", "large exports, slow disks"]
expect_code = 0
[[step]]
action = "print"
text = "NOVA HALF"
[[step]]
action = "wait_input"
expect = "go"
[[step]]
action = "run"
argv = ["TAKO", "work", "start", "w3"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "fail", "w3", "button is missing"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "done", "my part is finished"]
expect_code = 0
[[step]]
action = "print"
text = "NOVA FINISHED"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

const KAI: &str = r#"
[[step]]
action = "run"
argv = ["TAKO", "task", "update", "--goal", "something else"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "work", "add", "Extra"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "work", "start", "w3"]
expect_code = 1
[[step]]
action = "run"
argv = ["TAKO", "work", "start", "w2"]
expect_code = 0
[[step]]
action = "run"
argv = ["TAKO", "work", "done", "w2", "button added"]
expect_code = 0
[[step]]
action = "print"
text = "KAI DONE"
[[step]]
action = "idle"
[[step]]
action = "wait_input"
"#;

fn add_workspace(s: &Served, name: &str, repo: &TempRepo) {
    let conn = command::lock(&s.live.db);
    conn.execute(
        "INSERT INTO workspace
           (id, project_id, name, short_code, color, description, path, default_branch)
         VALUES (?1, ?2, ?3, ?3, '#112233', '', ?4, 'main')",
        rusqlite::params![
            tako_core::ids::WorkspaceId::from_parts(now(), random_u128()).to_string(),
            s.live.f.project.to_string(),
            name,
            repo.path().display().to_string()
        ],
    )
    .unwrap();
}

/// The open assignment of the agent `code` on the fixture's task.
fn assignment_of(s: &Served, code: &str) -> (AssignmentId, TaskWorkspaceId) {
    let conn = command::lock(&s.live.db);
    let (a, tw): (String, String) = conn
        .query_row(
            "SELECT twa.id, twa.task_workspace_id FROM task_workspace_agent twa
             JOIN agent a ON a.id = twa.agent_id
             WHERE a.code_name = ?1 AND twa.unassigned_at IS NULL",
            [code],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    (a.parse().unwrap(), tw.parse().unwrap())
}

#[tokio::test]
async fn a_planner_fills_a_task_and_developers_finish_its_work() {
    let s = served();
    let (be, fe) = (TempRepo::new().unwrap(), TempRepo::new().unwrap());
    add_workspace(&s, "be", &be);
    add_workspace(&s, "fe", &fe);
    let kai = second_agent(&s, "kai");
    let orion = second_agent(&s, "orion");
    {
        let conn = command::lock(&s.live.db);
        conn.execute(
            "UPDATE agent SET role = 'planner', permissions_json = '{\"may_assign\": true}'
             WHERE id = ?1",
            [orion.to_string()],
        )
        .unwrap();
    }
    let scope = s.live.dir.path().join("scope.md");
    write_file(&scope, "Orders only.\n").unwrap();
    let script = PLANNER.replace("SCOPE", &scope.display().to_string().replace('\\', "\\\\"));

    // The planner works from the project, with no task of its own.
    let mut new = new_session(&s.live.f);
    new.agent_id = orion;
    new.task_id = None;
    new.handle = "orion@SHOP".into();
    (new.cols, new.rows) = (120, 40);
    let planner = s.registry.start(new, s.launch(&script, false)).unwrap();
    s.screen_has(planner, &["PLANNED"]).await;

    let nova = s.start_as(
        s.live.f.agent,
        "nova@SHOP-1.be",
        assignment_of(&s, "nova"),
        s.launch(NOVA, false),
    );
    s.screen_has(nova, &["w1 [todo] implement be @nova", "NOVA HALF"])
        .await;
    let kai_session = s.start_as(
        kai,
        "kai@SHOP-1.fe",
        assignment_of(&s, "kai"),
        s.launch(KAI, false),
    );
    s.screen_has(kai_session, &["isn't the planner or a lead", "KAI DONE"])
        .await;
    s.registry.input(nova, "go\r", false).unwrap();
    // `tako done` completes the session, so its screen is no longer live: watch its row.
    let deadline = Instant::now() + scaled(WAIT) * 3;
    while s.registry.status(nova).unwrap() != SessionStatus::Completed {
        assert!(Instant::now() < deadline, "nova never completed");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let conn = command::lock(&s.live.db);
    let task: (String, String, String, String, String, String) = conn
        .query_row(
            "SELECT goal, scope, acceptance_criteria, definition_of_done, risks, lead_agent_id
             FROM task WHERE id = ?1",
            [s.live.f.task.to_string()],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .unwrap();
    assert_eq!(
        task,
        (
            "Export orders as CSV".into(),
            "Orders only.".into(),
            "a CSV downloads".into(),
            "tests pass".into(),
            "large exports, slow disks".into(),
            s.live.f.agent.to_string(),
        )
    );
    let workspaces: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT w.name, tw.worktree_mode, tw.base_commit FROM task_workspace tw
             JOIN workspace w ON w.id = tw.workspace_id ORDER BY w.name",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        workspaces,
        vec![
            ("be".into(), "own".into(), be.head().unwrap()),
            ("fe".into(), "shared".into(), fe.head().unwrap()),
        ]
    );
    let items: Vec<(i64, String, Option<String>, Option<String>)> = conn
        .prepare(
            "SELECT wi.rowid, wi.status, a.code_name, wi.result FROM work_item wi
             LEFT JOIN task_workspace_agent twa ON twa.id = wi.assignment_id
             LEFT JOIN agent a ON a.id = twa.agent_id ORDER BY wi.rowid",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(
        items,
        vec![
            (
                1,
                "done".into(),
                Some("nova".into()),
                Some("endpoint added".into())
            ),
            (
                2,
                "done".into(),
                Some("kai".into()),
                Some("button added".into())
            ),
            (
                3,
                "failed".into(),
                Some("nova".into()),
                Some("button is missing".into())
            ),
        ]
    );
    let deps: i64 = conn
        .query_row("SELECT COUNT(*) FROM work_item_dependency", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(deps, 3);
    let note: (String, String) = conn
        .query_row("SELECT kind, body FROM task_note", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(note, ("decision".into(), "use the csv crate".into()));
    let actions: Vec<String> = conn
        .prepare("SELECT action FROM activity_log WHERE actor_type = 'agent' ORDER BY seq")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for action in [
        "task.updated",
        "task.workspace_added",
        "task.agent_assigned",
        "work_item.created",
        "work_item.status_changed",
        "session.status_note",
        "task.note_added",
        "session.done",
    ] {
        assert!(
            actions.iter().any(|a| a == action),
            "{action} in {actions:?}"
        );
    }
    let reason: String = conn
        .query_row(
            "SELECT reason FROM session_status_change WHERE session_id = ?1 AND to_status = 'completed'",
            [nova.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reason, "tako done");
    drop(conn);
    for id in [planner, nova, kai_session] {
        s.registry.kill(id);
    }
}
