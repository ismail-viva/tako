//! The Inbox screen's read and moves (step 11.2): one workflow task's intake decisions and
//! workspaces for the review card, and your decision on it (approve to Ready, send to Backlog,
//! reject to Archived), each through the lifecycle table with a transition row.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::{TaskId, TaskWorkspaceId};
use tako_core::machine::lifecycle::LifecycleEvent;
use tako_core::status::TransitionActor;
use tako_proto::setup::{
    IdParams, IntakeDecisionView, IntakeView, IntakeWorkspace, TaskMoveParams,
};

use crate::command::Change;
use crate::lifecycle::now;
use crate::orchestrator::parent::move_task;

/// The task's id, key, engine and lifecycle, by id or key.
fn find(c: &Connection, id: &str) -> Result<(String, String, String, String)> {
    c.query_row(
        "SELECT id, key, engine, lifecycle_state FROM task WHERE id = ?1 OR key = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()?
    .ok_or_else(|| anyhow!("no task {id}"))
}

/// The review card's read.
pub(crate) fn intake(c: &Connection, p: &IdParams) -> Result<IntakeView> {
    let (id, ..) = find(c, &p.id)?;
    let mut view = c.query_row(
        "SELECT t.id, t.key, t.title, t.description, t.lifecycle_state, t.needs_answer, s.name,
           (SELECT e.url FROM task_external_ref e WHERE e.task_id = t.id LIMIT 1)
         FROM task t LEFT JOIN task_source s ON s.id = t.source_id WHERE t.id = ?1",
        [&id],
        |r| {
            Ok(IntakeView {
                id: r.get(0)?,
                key: r.get(1)?,
                title: r.get(2)?,
                description: r.get(3)?,
                lifecycle: r.get(4)?,
                needs_answer: r.get(5)?,
                source: r.get(6)?,
                source_url: r.get(7)?,
                ..IntakeView::default()
            })
        },
    )?;
    let mut stmt = c.prepare(
        "SELECT d.field, w.short_code, d.value_json, d.reason, d.confidence, d.decided_by
         FROM intake_decision d
           LEFT JOIN task_workspace tw ON tw.id = d.task_workspace_id
           LEFT JOIN workspace w ON w.id = tw.workspace_id
         WHERE d.task_id = ?1 ORDER BY d.created_at, d.rowid",
    )?;
    view.decisions = stmt
        .query_map([&id], |r| {
            Ok(IntakeDecisionView {
                field: r.get(0)?,
                workspace: r.get(1)?,
                value: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(Value::Null),
                reason: r.get(3)?,
                confidence: r.get(4)?,
                decided_by: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut stmt = c.prepare(
        "SELECT tw.id, w.short_code, w.name, tw.recommended_by,
           (SELECT w2.short_code FROM task_workspace d2 JOIN workspace w2 ON w2.id = d2.workspace_id
            WHERE d2.id = tw.depends_on_task_workspace_id)
         FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         WHERE tw.task_id = ?1 ORDER BY tw.rowid",
    )?;
    let rows: Vec<(String, IntakeWorkspace)> = stmt
        .query_map([&id], |r| {
            Ok((
                r.get(0)?,
                IntakeWorkspace {
                    code: r.get(1)?,
                    name: r.get(2)?,
                    recommended_by: r.get(3)?,
                    depends_on: r.get(4)?,
                    ..IntakeWorkspace::default()
                },
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    for (tw, mut w) in rows {
        let tw: TaskWorkspaceId = tw.parse()?;
        if let Some(r) = tako_db::resolve::resolve(c, tw)? {
            w.workflow = c
                .query_row(
                    "SELECT d.name || ' v' || v.version FROM workflow_version v
                       JOIN workflow_definition d ON d.id = v.definition_id WHERE v.id = ?1",
                    [r.version_id.to_string()],
                    |row| row.get(0),
                )
                .optional()?;
            w.level = Some(r.level.as_str().to_owned());
        }
        view.workspaces.push(w);
    }
    view.moved_by_rule = c
        .query_row(
            "SELECT ifnull(reason, event) FROM task_transition
             WHERE task_id = ?1 AND actor_kind = 'rule' AND from_state = 'inbox'
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
            [&id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(view)
}

/// Your decision on a workflow task in Inbox or Backlog.
pub(crate) fn move_to(c: &Connection, p: &TaskMoveParams) -> Result<(Value, Vec<Change>)> {
    let (id, key, engine, from) = find(c, &p.id)?;
    if engine != "workflow" {
        bail!("{key} isn't on the workflow engine; its status moves it");
    }
    let event = match p.action.as_str() {
        "approve" => LifecycleEvent::Approve,
        "backlog" => match from.as_str() {
            "ready" => LifecycleEvent::Defer,
            _ => LifecycleEvent::Triage,
        },
        "reject" => LifecycleEvent::Reject,
        other => bail!("unknown move {other:?}: use approve, backlog or reject"),
    };
    let reason = p.reason.clone().unwrap_or_else(|| p.action.clone());
    let task: TaskId = id.parse()?;
    let Some(change) = move_task(c, task, event, TransitionActor::Human, &reason, now())? else {
        bail!("{key} can't {} from {}", p.action, from.replace('_', " "));
    };
    if event == LifecycleEvent::Approve {
        // Your approval answers the open questions.
        c.execute(
            "UPDATE task SET needs_answer = 0 WHERE id = ?1",
            params![id],
        )?;
    }
    let to: String = c.query_row(
        "SELECT lifecycle_state FROM task WHERE id = ?1",
        [&id],
        |r| r.get(0),
    )?;
    Ok((json!({ "key": key, "lifecycle": to }), vec![change]))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn setup(c: &Connection, t: &str) {
        let p: String = c
            .query_row("SELECT project_id FROM task WHERE id = ?1", [t], |r| {
                r.get(0)
            })
            .unwrap();
        c.execute_batch(&format!(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, default_branch)
               VALUES ('01HZZZZZZZZZZZZZZZZZZZZZW1', '{p}', 'Backend', 'BE', '#336699', 'APIs', '/tmp/be', 'main'),
                      ('01HZZZZZZZZZZZZZZZZZZZZZW2', '{p}', 'Frontend', 'FE', '#993366', 'UI', '/tmp/fe', 'main');
             INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, worktree_mode, recommended_by)
               VALUES ('01HZZZZZZZZZZZZZZZZZZZZZT1', '{t}', '01HZZZZZZZZZZZZZZZZZZZZZW1', 'b', 'c', 'shared', 'ai'),
                      ('01HZZZZZZZZZZZZZZZZZZZZZT2', '{t}', '01HZZZZZZZZZZZZZZZZZZZZZW2', 'b', 'c', 'shared', 'ai');
             UPDATE task_workspace SET depends_on_task_workspace_id = '01HZZZZZZZZZZZZZZZZZZZZZT1'
               WHERE id = '01HZZZZZZZZZZZZZZZZZZZZZT2';
             UPDATE task SET engine = 'workflow', lifecycle_state = 'inbox',
               task_type_id = (SELECT id FROM task_type WHERE code = 'feature' AND project_id IS NULL)
               WHERE id = '{t}';
             INSERT INTO intake_decision (id, task_id, task_workspace_id, field, value_json, reason, confidence, decided_by)
               VALUES ('I1', '{t}', NULL, 'type', '\"feature\"', 'new login flow', 85, 'agent'),
                      ('I2', '{t}', '01HZZZZZZZZZZZZZZZZZZZZZT1', 'workspace', '\"BE\"', 'auth API', 85, 'agent'),
                      ('I3', '{t}', NULL, 'open_questions', '[\"Which providers?\"]', NULL, 85, 'agent');"
        ))
        .unwrap();
    }

    #[test]
    fn the_review_card_reads_decisions_and_workspaces() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let t = f.task.to_string();
        setup(&c, &t);
        let v = intake(
            &c,
            &IdParams {
                id: "SHOP-1".into(),
            },
        )
        .unwrap();
        assert_eq!(v.lifecycle, "inbox");
        let fields: Vec<_> = v
            .decisions
            .iter()
            .map(|d| (d.field.as_str(), d.workspace.as_deref()))
            .collect();
        assert_eq!(
            fields,
            [
                ("type", None),
                ("workspace", Some("BE")),
                ("open_questions", None)
            ]
        );
        assert_eq!(v.decisions[1].reason.as_deref(), Some("auth API"));
        assert_eq!(v.decisions[2].value, json!(["Which providers?"]));
        let ws: Vec<_> = v
            .workspaces
            .iter()
            .map(|w| {
                (
                    w.code.as_str(),
                    w.depends_on.as_deref(),
                    w.recommended_by.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            ws,
            [("BE", None, Some("ai")), ("FE", Some("BE"), Some("ai"))]
        );
        assert!(
            v.workspaces
                .iter()
                .all(|w| w.workflow.is_some() && w.level.is_some())
        );
        assert!(v.moved_by_rule.is_none());
    }

    #[test]
    fn your_moves_go_through_the_lifecycle_table() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let t = f.task.to_string();
        setup(&c, &t);
        let mv = |action: &str| {
            move_to(
                &c,
                &TaskMoveParams {
                    id: "SHOP-1".into(),
                    action: action.into(),
                    reason: None,
                },
            )
        };
        let (v, ch) = mv("backlog").unwrap();
        assert_eq!(v["lifecycle"], "backlog");
        assert_eq!(ch.len(), 1);
        c.execute("UPDATE task SET needs_answer = 1", []).unwrap();
        assert_eq!(mv("approve").unwrap().0["lifecycle"], "ready");
        let needs: bool = c
            .query_row(
                "SELECT needs_answer FROM task WHERE key = 'SHOP-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!needs, "approving answers the questions");
        assert_eq!(
            mv("backlog").unwrap().0["lifecycle"],
            "backlog",
            "Ready defers"
        );
        let (v, _) = move_to(
            &c,
            &TaskMoveParams {
                id: "SHOP-1".into(),
                action: "reject".into(),
                reason: Some("duplicate".into()),
            },
        )
        .unwrap();
        assert_eq!(v["lifecycle"], "archived");
        let (actor, reason): (String, String) = c
            .query_row(
                "SELECT actor_kind, reason FROM task_transition WHERE to_state = 'archived'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((actor.as_str(), reason.as_str()), ("human", "duplicate"));
        assert!(mv("approve").is_err(), "archived is the end");
        assert!(mv("sideways").is_err());
        c.execute("UPDATE task SET engine = 'legacy'", []).unwrap();
        assert!(mv("approve").is_err());
    }
}
