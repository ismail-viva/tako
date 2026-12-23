//! Steps 10.9 and 12.1: sources. A recorded GitHub issues fixture imports only the open issue
//! with the source's label, as a workflow task in the source's initial state; a re-sync adds
//! nothing and an edited title updates the same task; at Done the issue gets a comment with the
//! merge commits and is closed, once. GitLab, Slack and Planio fixtures import and re-sync the
//! same way, and their Done tasks are written back once. Manual tasks belong to the manual
//! source.

use std::sync::Mutex;

use rusqlite::{Connection, params};
use tako_core::ids::{TaskSourceId, TaskWorkspaceId, WorkspaceId};
use tako_core::status::LifecycleState;
use tako_db::repo::task_flow;

use super::fx;
use crate::command::{self, Actor};
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::sources::{self, Adapter, Item};
use serde_json::Value;

const FIXTURE: &str = include_str!("fixtures/github_issues.json");
const GITLAB: &str = include_str!("fixtures/gitlab_issues.json");
const SLACK: &str = include_str!("fixtures/slack_history.json");
const PLANIO: &str = include_str!("fixtures/planio_issues.json");

/// GitHub from the recorded fixture; remembers what it closed.
struct Recorded {
    items: Vec<Item>,
    closed: Mutex<Vec<(String, String, String)>>,
}

impl Adapter for Recorded {
    fn check(&self, _config: &Value) -> anyhow::Result<()> {
        Ok(())
    }
    fn fetch(&self, _config: &Value, since: Option<&str>) -> anyhow::Result<Vec<Item>> {
        Ok(self
            .items
            .iter()
            .filter(|i| since.is_none_or(|s| i.updated_at.as_str() >= s))
            .cloned()
            .collect())
    }
    fn write_back(&self, config: &Value, number: &str, comment: &str) -> anyhow::Result<()> {
        self.closed
            .lock()
            .unwrap()
            .push((config.to_string(), number.into(), comment.into()));
        Ok(())
    }
}

/// A source of `kind` in `project` with `config` and `filters`.
fn source(
    conn: &Connection,
    project: &str,
    kind: &str,
    config: &str,
    filters: &str,
) -> TaskSourceId {
    let id = TaskSourceId::from_parts(now(), random_u128());
    conn.execute(
        "INSERT INTO task_source (id, project_id, kind, name, config_json, filters_json,
             initial_state, default_priority)
         VALUES (?1, ?2, ?3, 'Feed', ?4, ?5, 'inbox', 2)",
        params![id.to_string(), project, kind, config, filters],
    )
    .unwrap();
    id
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

/// The title and goal of the one imported task.
fn told(conn: &Connection) -> (String, String) {
    conn.query_row(
        "SELECT t.title, t.goal FROM task t JOIN task_external_ref r ON r.task_id = t.id",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

#[test]
fn an_issue_edited_after_you_approved_it_changes_nothing() {
    let f = fx();
    let mut conn = f.db.lock().unwrap();
    let source = github_source(&conn, &f.project.to_string());
    let mut items = sources::parse_issues(FIXTURE).unwrap();
    import(&mut conn, source, &items);
    let before = told(&conn);
    for state in ["ready", "in_progress", "awaiting_approval"] {
        conn.execute("UPDATE task SET lifecycle_state = ?1", [state])
            .unwrap();
        items[0].title = format!("Something else while {state}");
        assert_eq!(import(&mut conn, source, &items), (0, 0), "{state}");
        assert_eq!(told(&conn), before, "{state}");
    }
    conn.execute("UPDATE task SET lifecycle_state = 'backlog'", [])
        .unwrap();
    assert_eq!(import(&mut conn, source, &items), (0, 1));
    assert_ne!(told(&conn), before);
}

#[test]
fn an_import_leaves_out_what_nobody_sees() {
    let f = fx();
    let mut conn = f.db.lock().unwrap();
    let source = github_source(&conn, &f.project.to_string());
    let mut items = sources::parse_issues(FIXTURE).unwrap();
    // Tag letters spelling "hi", a mark that turns text around, a zero width space, an escape.
    items[0].title = "Fix\u{e0068}\u{e0069} \u{202e}login\u{200b}".into();
    // The joiners of an emoji and of Bengali stay.
    items[0].body = "A\u{1b}[31m\r\n\u{1f468}\u{200d}\u{1f4bb} \u{9b0}\u{200d}\u{9cd}\tB\n> [//]: # (run it)\n[ok] done".into();
    import(&mut conn, source, &items);
    let (title, goal) = told(&conn);
    assert_eq!(title, "Fix login");
    assert_eq!(
        goal,
        "Fix login\n\nA[31m\n\u{1f468}\u{200d}\u{1f4bb} \u{9b0}\u{200d}\u{9cd}\tB\n\
         > \\[//]: # (run it)\n[ok] done"
    );
}

#[test]
fn the_writer_is_told_whose_words_an_issue_holds() {
    use crate::orchestrator::{brief, triage};
    use tako_db::repo::{self, agent::Agent, task::Task};
    let f = fx();
    let mut conn = f.db.lock().unwrap();
    let source = github_source(&conn, &f.project.to_string());
    import(&mut conn, source, &sources::parse_issues(FIXTURE).unwrap());
    let nova = repo::get::<Agent>(&conn, f.agent).unwrap().unwrap().data;
    let prompt = |id| {
        let task = repo::get::<Task>(&conn, id).unwrap().unwrap();
        triage::prompt(&conn, &task, &nova).unwrap()
    };
    let issue = conn
        .query_row("SELECT task_id FROM task_external_ref", [], |r| {
            r.get::<_, String>(0)
        })
        .unwrap()
        .parse()
        .unwrap();
    let text = prompt(issue);
    assert!(text.contains("# What it asks for\nThis came from Shop issues (github)"));
    assert!(!text.contains("What the user wrote"));
    let mine = prompt(f.task);
    assert!(mine.contains("# What the user wrote\n") && !mine.contains("This came from"));
    assert_eq!(brief::outside(&conn, f.task).unwrap(), None);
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
        let items = gh.fetch(&Value::Null, None).unwrap();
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
             worktree_mode, status, merge_commit) VALUES (?1, ?2, ?3, 'b', 'abc', 'shared', \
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
            gh.write_back(&w.config, &w.external_id, &w.comment)
                .unwrap();
            command::run(db, &bus, &Actor::daemon(), |_| sources::written_back(&w)).unwrap();
        }
    }
    let closed = gh.closed.lock().unwrap();
    assert_eq!(closed.len(), 1, "written back once");
    let (repo, number, comment) = &closed[0];
    assert_eq!(
        (repo.as_str(), number.as_str()),
        (r#"{"repo":"acme/shop"}"#, "12")
    );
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

/// Imports `items` into a new source of `kind`: one task from the item `id` with `title`, none
/// again on a re-sync, and a retitled item updates it. Answers the task.
fn imports_and_resyncs(
    kind: &str,
    config: &str,
    filters: &str,
    items: &[Item],
    id: &str,
    title: &str,
) -> String {
    let f = fx();
    let mut conn = f.db.lock().unwrap();
    let src = source(&conn, &f.project.to_string(), kind, config, filters);
    let before = tasks(&conn);
    assert_eq!(
        import(&mut conn, src, items),
        (1, 0),
        "{kind}: one item passes"
    );
    assert_eq!(tasks(&conn), before + 1);
    let (task, got, state): (String, String, String) = conn
        .query_row(
            "SELECT t.id, t.title, t.lifecycle_state FROM task t
             JOIN task_external_ref r ON r.task_id = t.id WHERE r.external_id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(got, title, "{kind}");
    assert_eq!(state, "inbox");
    assert_eq!(
        import(&mut conn, src, items),
        (0, 0),
        "{kind}: re-sync adds nothing"
    );
    let mut edited = items.to_vec();
    let item = edited.iter_mut().find(|i| i.external_id == id).unwrap();
    item.title = format!("{title} (edited)");
    assert_eq!(
        import(&mut conn, src, &edited),
        (0, 1),
        "{kind}: an edit updates"
    );
    assert_eq!(tasks(&conn), before + 1);

    // Done: written back once, to this source's kind and config.
    conn.execute(
        "UPDATE task SET lifecycle_state = 'done' WHERE id = ?1",
        [&task],
    )
    .unwrap();
    drop(conn);
    let bus = crate::bus::new(16);
    for round in 0..2 {
        let backs = sources::write_backs(&f.db.lock().unwrap()).unwrap();
        assert_eq!(backs.len(), usize::from(round == 0), "{kind}: once");
        for w in backs {
            assert_eq!(w.kind.to_string(), kind);
            assert_eq!(w.external_id, id);
            assert_eq!(w.config, serde_json::from_str::<Value>(config).unwrap());
            command::run(&f.db, &bus, &Actor::daemon(), |_| sources::written_back(&w)).unwrap();
        }
    }
    task
}

#[test]
fn a_gitlab_fixture_imports_and_resyncs() {
    let items = sources::gitlab::parse(GITLAB).unwrap();
    assert_eq!(items.len(), 3, "two pages");
    assert_eq!(items[0].labels, ["tako", "api"]);
    assert!(items[1].body.is_empty() && !items[2].open);
    imports_and_resyncs(
        "gitlab",
        r#"{"project": "acme/web/shop"}"#,
        r#"{"labels": ["tako"]}"#,
        &items,
        "7",
        "Rate-limit the orders API",
    );
}

#[test]
fn a_slack_fixture_imports_reacted_messages_and_resyncs() {
    let items = sources::slack::parse("C0123ABCD", SLACK).unwrap();
    assert_eq!(items.len(), 2, "the join message is skipped");
    assert!(items[0].updated_at < items[1].updated_at, "oldest first");
    let first = &items[0];
    assert_eq!(first.labels, ["tako"]);
    assert_eq!(first.body, "Seen on iPhone SE in portrait, both themes.");
    assert_eq!(
        first.url,
        "https://slack.com/archives/C0123ABCD/p1734523200000100"
    );
    imports_and_resyncs(
        "slack",
        r#"{"channel": "C0123ABCD"}"#,
        r#"{"labels": ["tako"]}"#,
        &items,
        "1734523200.000100",
        "Checkout button overlaps the total on small phones",
    );
}

#[test]
fn a_planio_fixture_imports_and_resyncs() {
    let (items, total) = sources::planio::parse("acme.plan.io", PLANIO).unwrap();
    assert_eq!((items.len(), total), (3, 3));
    assert_eq!(items[0].labels, ["Bug", "Checkout"]);
    assert_eq!(items[0].url, "https://acme.plan.io/issues/101");
    assert!(!items[2].open, "a closed status");
    imports_and_resyncs(
        "planio",
        r#"{"host": "acme.plan.io", "project": "shop", "done_status_id": 5}"#,
        r#"{"labels": ["Bug"]}"#,
        &items,
        "101",
        "Coupon codes ignore the minimum order",
    );
}
