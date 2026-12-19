//! Step 10.9: sources. A recorded GitHub issues fixture imports only the open issue with the
//! source's label, as a workflow task in the source's initial state; a re-sync adds nothing and
//! an edited title updates the same task; at Done the issue gets a comment with the merge
//! commits and is closed, once. Manual tasks belong to the manual source.

use std::sync::Mutex;

use rusqlite::{Connection, params};
use tako_core::ids::{TaskSourceId, TaskWorkspaceId, WorkspaceId};
use tako_core::status::LifecycleState;
use tako_db::repo::task_flow;

use super::fx;
use crate::command::{self, Actor};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::sources::{self, GitHub, Item};

const FIXTURE: &str = include_str!("fixtures/github_issues.json");

/// GitHub from the recorded fixture; remembers what it closed.
struct Recorded {
    items: Vec<Item>,
    closed: Mutex<Vec<(String, String, String)>>,
}

impl GitHub for Recorded {
    fn issues(&self, _repo: &str, since: Option<&str>) -> anyhow::Result<Vec<Item>> {
        Ok(self
            .items
            .iter()
            .filter(|i| since.is_none_or(|s| i.updated_at.as_str() >= s))
            .cloned()
            .collect())
    }
    fn close(&self, repo: &str, number: &str, comment: &str) -> anyhow::Result<()> {
        self.closed
            .lock()
            .unwrap()
            .push((repo.into(), number.into(), comment.into()));
        Ok(())
    }
}

fn github_source(conn: &Connection, project: &str) -> TaskSourceId {
    let id = TaskSourceId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO task_source (id, project_id, kind, name, config_json, filters_json,
             initial_state, default_priority)
         VALUES (?1, ?2, 'github', 'Shop issues', '{\"repo\": \"acme/shop\"}',
                 '{\"labels\": [\"tako\"]}', 'inbox', 1)",
        params![id.to_string(), project],
    )
    .unwrap();
    id
}

fn import(conn: &mut Connection, source: TaskSourceId, items: &[Item]) -> (usize, usize) {
    let tx = conn.transaction().unwrap();
    let (n, _) = sources::import(&tx, source, items, now()).unwrap();
    tx.commit().unwrap();
    n
}

fn tasks(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM task", [], |r| r.get(0))
        .unwrap()
}

#[test]
fn the_fixture_imports_once_and_resyncs_without_duplicates() {
    let f = fx();
    let mut conn = f.db.lock().unwrap();
    let source = github_source(&conn, &f.project.to_string());
    let items = sources::parse_issues(FIXTURE).unwrap();
    assert_eq!(items.len(), 4);
    assert!(items[1].is_pr && !items[3].open && items[2].body.is_empty());
    let before = tasks(&conn);

    assert_eq!(
        import(&mut conn, source, &items),
        (1, 0),
        "only #12 passes the filters"
    );
    assert_eq!(tasks(&conn), before + 1);
    let (task, title, priority, cursor): (String, String, u32, String) = conn
        .query_row(
            "SELECT t.id, t.title, t.priority, s.sync_cursor FROM task t
             JOIN task_external_ref r ON r.task_id = t.id
             JOIN task_source s ON s.id = r.source_id WHERE r.external_id = '12'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(title, "Add login with email and password");
    assert_eq!(priority, 1, "the source's default priority");
    assert_eq!(cursor, "2026-12-18T12:00:00Z");
    let flow = task_flow::flow(&conn, task.parse().unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(flow.lifecycle_state, LifecycleState::Inbox);
    assert_eq!(flow.source_id, Some(source));
    let engine: String = conn
        .query_row("SELECT engine FROM task WHERE id = ?1", [&task], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(engine, "workflow");

    // The same answer again: nothing new.
    assert_eq!(import(&mut conn, source, &items), (0, 0));
    // The issue was retitled: the same task follows.
    let mut edited = items.clone();
    edited[0].title = "Add login with email or passkey".into();
    edited[0].updated_at = "2026-12-19T08:00:00Z".into();
    assert_eq!(import(&mut conn, source, &edited), (0, 1));
    assert_eq!(tasks(&conn), before + 1);
    let title: String = conn
        .query_row("SELECT title FROM task WHERE id = ?1", [&task], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(title, "Add login with email or passkey");
}

#[test]
fn a_done_task_closes_its_issue_once() {
    let f = fx();
    let gh = Recorded {
        items: sources::parse_issues(FIXTURE).unwrap(),
        closed: Mutex::new(Vec::new()),
    };
    let task = {
        let mut conn = f.db.lock().unwrap();
        let source = github_source(&conn, &f.project.to_string());
        let items = gh.issues("acme/shop", None).unwrap();
        import(&mut conn, source, &items);
        let task: String = conn
            .query_row(
                "SELECT task_id FROM task_external_ref WHERE external_id = '12'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let ws = WorkspaceId::from_parts(now(), random_u128());
        conn.execute(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
             default_branch) VALUES (?1, ?2, 'Backend', 'be', '#123456', 'x', '/r/be', 'main')",
            params![ws.to_string(), f.project.to_string()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
             worktree_mode, status, merge_commit) VALUES (?1, ?2, ?3, 'b', 'abc', 'own', \
             'merged', 'f00d')",
            params![
                TaskWorkspaceId::from_parts(now(), random_u128()).to_string(),
                task,
                ws.to_string()
            ],
        )
        .unwrap();
        assert!(
            sources::write_backs(&conn).unwrap().is_empty(),
            "not Done yet"
        );
        conn.execute(
            "UPDATE task SET lifecycle_state = 'done' WHERE id = ?1",
            [&task],
        )
        .unwrap();
        task
    };
    let db = &f.db;
    let bus = crate::bus::new(16);
    for _ in 0..2 {
        let backs = sources::write_backs(&db.lock().unwrap()).unwrap();
        for w in backs {
            gh.close(&w.repo, &w.number, &w.comment).unwrap();
            command::run(db, &bus, &Actor::daemon(), |_| sources::written_back(&w)).unwrap();
        }
    }
    let closed = gh.closed.lock().unwrap();
    assert_eq!(closed.len(), 1, "written back once");
    let (repo, number, comment) = &closed[0];
    assert_eq!((repo.as_str(), number.as_str()), ("acme/shop", "12"));
    assert!(comment.contains("Backend: f00d"), "{comment}");
    assert!(!task.is_empty());
}

#[test]
fn a_manual_task_belongs_to_the_manual_source() {
    let f = fx();
    let conn = f.db.lock().unwrap();
    let (row, _) = crate::orchestrator::intake::create(
        &conn,
        tako_proto::setup::TaskCreateParams {
            goal: "Export orders as CSV".into(),
            ..Default::default()
        },
        &[],
    )
    .unwrap();
    let kind: String = conn
        .query_row(
            "SELECT s.kind FROM task t JOIN task_source s ON s.id = t.source_id WHERE t.id = ?1",
            [row["id"].as_str().unwrap()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kind, "manual");
}
