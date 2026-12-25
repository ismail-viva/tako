//! A task that hasn't started: its intake decisions and workspaces for the card you review it
//! on, and what you do with it (approve to Ready, put in Backlog, reject to Archived), each
//! through the lifecycle table with a transition row.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::{AssignmentId, IntakeDecisionId};
use tako_core::ids::{TaskId, TaskWorkspaceId};
use tako_core::machine::lifecycle::LifecycleEvent;
use tako_core::status::TransitionActor;
use tako_core::status::{DecisionMaker, EntityType};
use tako_db::repo;
use tako_db::repo::task_flow::IntakeDecision;
use tako_proto::setup::{
    IdParams, IntakeDecisionView, IntakeView, IntakeWorkspace, TaskConfigureParams, TaskMoveParams,
};

use crate::command::Change;
use crate::lifecycle::{now, random_u128};
use crate::orchestrator::parent::move_task;

/// The task's id, key and lifecycle, by id or key.
fn find(c: &Connection, id: &str) -> Result<(String, String, String)> {
    c.query_row(
        "SELECT id, key, lifecycle_state FROM task WHERE id = ?1 OR key = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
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

/// Your decision on a task in Inbox or Backlog.
pub(crate) fn move_to(c: &Connection, p: &TaskMoveParams) -> Result<(Value, Vec<Change>)> {
    let (id, key, from) = find(c, &p.id)?;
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
    let mut changes = vec![change];
    if p.action == "backlog" {
        // Put away until you want it: nothing about it waits for you any more.
        changes.extend(crate::orchestrator::asks::forget_task(c, task, now())?);
    }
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
    Ok((json!({ "key": key, "lifecycle": to }), changes))
}

/// The task workspace of `task` on workspace `code`.
fn task_workspace(c: &Connection, task: &str, code: &str) -> Result<String> {
    c.query_row(
        "SELECT tw.id FROM task_workspace tw JOIN workspace w ON w.id = tw.workspace_id
         WHERE tw.task_id = ?1 AND w.short_code = ?2",
        params![task, code],
        |r| r.get(0),
    )
    .optional()?
    .ok_or_else(|| anyhow!("the task has no workspace {code:?}"))
}

/// The newest decision on `field` (for `tw`), by anyone, and the newest by the intake agent.
fn decisions(
    c: &Connection,
    task: &str,
    tw: Option<&str>,
    field: &str,
) -> Result<(Option<String>, Option<Value>)> {
    let newest: Option<String> = c
        .query_row(
            "SELECT id FROM intake_decision WHERE task_id = ?1 AND field = ?3
               AND task_workspace_id IS ?2 ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![task, tw, field],
            |r| r.get(0),
        )
        .optional()?;
    let ai: Option<String> = c
        .query_row(
            "SELECT value_json FROM intake_decision WHERE task_id = ?1 AND field = ?3
               AND task_workspace_id IS ?2 AND decided_by = 'agent'
             ORDER BY created_at DESC, rowid DESC LIMIT 1",
            params![task, tw, field],
            |r| r.get(0),
        )
        .optional()?;
    Ok((newest, ai.and_then(|v| serde_json::from_str(&v).ok())))
}

/// One change to a task's setup, recorded as your decision over the newest one.
pub(crate) fn configure(c: &Connection, p: &TaskConfigureParams) -> Result<(Value, Vec<Change>)> {
    let (id, key, lifecycle) = find(c, &p.id)?;
    if matches!(lifecycle.as_str(), "done" | "archived") {
        bail!("{key} is {lifecycle}; its setup can't change");
    }
    let at = now();
    let tw = match &p.workspace {
        Some(code) => Some(task_workspace(c, &id, code)?),
        None => None,
    };
    let need_ws = || {
        tw.clone()
            .ok_or_else(|| anyhow!("{} needs a workspace", p.field))
    };
    let (overrides, ai) = decisions(c, &id, tw.as_deref(), &p.field)?;
    // A reset takes intake's value back where there is one.
    let value = if p.value.is_null() {
        ai.clone().unwrap_or(Value::Null)
    } else {
        p.value.clone()
    };
    match p.field.as_str() {
        "type" => {
            if let Some(code) = value.as_str() {
                let n = c.execute(
                    "UPDATE task SET task_type_id = (SELECT tt.id FROM task_type tt
                        WHERE tt.code = ?2 AND (tt.project_id = task.project_id OR tt.project_id IS NULL)
                        ORDER BY tt.project_id IS NULL LIMIT 1)
                     WHERE id = ?1 AND EXISTS (SELECT 1 FROM task_type WHERE code = ?2)",
                    params![id, code],
                )?;
                if n == 0 {
                    bail!("no task type {code:?}");
                }
            }
        }
        "priority" => {
            let n = value.as_i64().unwrap_or(2);
            if !(0..=4).contains(&n) {
                bail!("priority runs from 0 (urgent) to 4");
            }
            c.execute(
                "UPDATE task SET priority = ?2 WHERE id = ?1",
                params![id, n],
            )?;
        }
        "profile" => {
            // Null takes the project's again. A running run keeps the profile it started on.
            let profile = match p.value.as_str() {
                None if p.value.is_null() => None,
                Some(name) => Some(name.parse::<tako_core::workflow::Profile>().map_err(|_| {
                    anyhow!("no profile {name:?}: use economy, balanced or performance")
                })?),
                None => bail!("a profile by name: economy, balanced or performance"),
            };
            c.execute(
                "UPDATE task SET profile = ?2 WHERE id = ?1",
                params![id, profile.map(|p| p.as_str())],
            )?;
        }
        "autonomy" => {
            // Null takes the project's again. It counts from the next question on.
            let level = crate::orchestrator::intake::level_of(p.value.as_str())?;
            if level.is_none() && !p.value.is_null() {
                bail!("a level by name: when_stuck, before_merge or every_step");
            }
            c.execute(
                "UPDATE task SET autonomy = ?2 WHERE id = ?1",
                params![id, level.map(|l| l.as_str())],
            )?;
        }
        "labels" => {
            let labels: Vec<String> = serde_json::from_value(value.clone())
                .map_err(|_| anyhow!("labels are a list of words"))?;
            c.execute(
                "UPDATE task SET labels_json = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(&labels)?],
            )?;
        }
        "workflow" => {
            let tw: TaskWorkspaceId = need_ws()?.parse()?;
            if p.value.is_null() {
                tako_db::resolve::clear_override(c, tw)?;
            } else {
                let name = p
                    .value
                    .as_str()
                    .ok_or_else(|| anyhow!("a workflow by name"))?;
                let def: String = c
                    .query_row(
                        "SELECT d.id FROM workflow_definition d, task t WHERE t.id = ?2
                           AND d.name = ?1 AND d.current_version_id IS NOT NULL
                           AND d.archived_at IS NULL
                           AND (d.scope = 'global' OR (d.scope = 'project' AND d.scope_id = t.project_id))
                         ORDER BY d.scope = 'global' LIMIT 1",
                        params![name, id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .ok_or_else(|| anyhow!("no workflow {name:?}"))?;
                c.execute(
                    "UPDATE task_workspace SET workflow_override_id = ?2 WHERE id = ?1",
                    params![tw.to_string(), def],
                )?;
            }
        }
        "agent" => {
            let tw = need_ws()?;
            let role = p
                .value
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let code = p
                .value
                .get("agent")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let role = crate::orchestrator::team::role(c, role)?;
            let agent: String = c
                .query_row(
                    "SELECT id FROM agent WHERE code_name = ?1 AND status = 'active'",
                    [code],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| anyhow!("no active agent {code:?}"))?;
            c.execute(
                "UPDATE task_workspace_agent SET unassigned_at = ?3, unassigned_reason = 'reassigned'
                 WHERE task_workspace_id = ?1 AND role = ?2 AND unassigned_at IS NULL AND agent_id <> ?4",
                params![tw, role, i64::from(at), agent],
            )?;
            c.execute(
                "INSERT INTO task_workspace_agent (id, task_workspace_id, agent_id, role, is_lead)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (task_workspace_id, agent_id) DO UPDATE SET role = excluded.role,
                   unassigned_at = NULL, unassigned_reason = NULL",
                params![
                    AssignmentId::from_parts(at, random_u128()).to_string(),
                    tw,
                    agent,
                    role,
                    role == tako_core::role::LEAD
                ],
            )?;
        }
        "depends_on" => {
            let tw = need_ws()?;
            let on = match p.value.as_str() {
                Some(code) if Some(code) == p.workspace.as_deref() => {
                    bail!("a workspace can't wait for itself")
                }
                Some(code) => Some(task_workspace(c, &id, code)?),
                None => None,
            };
            c.execute(
                "UPDATE task_workspace SET depends_on_task_workspace_id = ?2 WHERE id = ?1",
                params![tw, on],
            )?;
        }
        other => bail!("{other:?} can't be changed here"),
    }
    repo::insert(
        c,
        IntakeDecisionId::from_parts(at, random_u128()),
        &IntakeDecision {
            task_id: id.parse()?,
            task_workspace_id: tw.as_deref().map(str::parse).transpose()?,
            field: p.field.clone(),
            value_json: p.value.to_string(),
            reason: None,
            confidence: None,
            decided_by: DecisionMaker::Human,
            overrides_id: overrides.as_deref().map(str::parse).transpose()?,
        },
    )?;
    let project: String = c.query_row("SELECT project_id FROM task WHERE id = ?1", [&id], |r| {
        r.get(0)
    })?;
    let change = Change {
        project_id: Some(project.parse()?),
        entity_type: EntityType::Task,
        entity_id: id.clone(),
        action: "task.configured",
        data: Some(json!({ "field": p.field, "workspace": p.workspace, "value": p.value })),
    };
    Ok((json!({ "key": key, "field": p.field }), vec![change]))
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
             UPDATE task SET lifecycle_state = 'inbox',
               task_type_id = (SELECT id FROM task_type WHERE code = 'feature' AND project_id IS NULL)
               WHERE id = '{t}';
             INSERT INTO intake_decision (id, task_id, task_workspace_id, field, value_json, reason, confidence, decided_by)
               VALUES ('01HZZZZZZZZZZZZZZZZZZZZZD1', '{t}', NULL, 'type', '\"feature\"', 'new login flow', 85, 'agent'),
                      ('01HZZZZZZZZZZZZZZZZZZZZZD2', '{t}', '01HZZZZZZZZZZZZZZZZZZZZZT1', 'workspace', '\"BE\"', 'auth API', 85, 'agent'),
                      ('01HZZZZZZZZZZZZZZZZZZZZZD3', '{t}', NULL, 'open_questions', '[\"Which providers?\"]', NULL, 85, 'agent');"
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
        let asked = || -> i64 {
            c.query_row(
                "SELECT count(*) FROM approval WHERE type = 'task' AND status = 'pending'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        crate::orchestrator::asks::task(&c, f.project, f.task, &[], now()).unwrap();
        assert_eq!(asked(), 1);
        let (v, ch) = mv("backlog").unwrap();
        assert_eq!(v["lifecycle"], "backlog");
        assert_eq!((ch.len(), asked()), (2, 0), "it doesn't wait for you there");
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
    }

    #[test]
    fn your_changes_override_intake_and_a_reset_takes_it_back() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let t = f.task.to_string();
        setup(&c, &t);
        let set = |field: &str, ws: Option<&str>, value: Value| {
            configure(
                &c,
                &TaskConfigureParams {
                    id: "SHOP-1".into(),
                    field: field.into(),
                    workspace: ws.map(Into::into),
                    value,
                },
            )
        };
        // Type: yours over the AI's, then back to the AI's.
        set("type", None, json!("bug_fix")).unwrap();
        let ty = |c: &Connection| -> String {
            c.query_row(
                "SELECT tt.code FROM task t JOIN task_type tt ON tt.id = t.task_type_id",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(ty(&c), "bug_fix");
        let (by, overrides): (String, Option<String>) = c
            .query_row(
                "SELECT decided_by, overrides_id FROM intake_decision ORDER BY rowid DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (by.as_str(), overrides.as_deref()),
            ("human", Some("01HZZZZZZZZZZZZZZZZZZZZZD1"))
        );
        set("type", None, Value::Null).unwrap();
        assert_eq!(ty(&c), "feature");
        // Workflow: a task-level pick, then the reset clears the override.
        let v = intake(
            &c,
            &IdParams {
                id: "SHOP-1".into(),
            },
        )
        .unwrap();
        assert_ne!(v.workspaces[0].level.as_deref(), Some("task"));
        let name: String = c
            .query_row(
                "SELECT name FROM workflow_definition WHERE scope = 'global' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        set("workflow", Some("BE"), json!(name)).unwrap();
        let v = intake(
            &c,
            &IdParams {
                id: "SHOP-1".into(),
            },
        )
        .unwrap();
        assert_eq!(v.workspaces[0].level.as_deref(), Some("task"));
        set("workflow", Some("BE"), Value::Null).unwrap();
        let v = intake(
            &c,
            &IdParams {
                id: "SHOP-1".into(),
            },
        )
        .unwrap();
        assert_ne!(v.workspaces[0].level.as_deref(), Some("task"));
        // Priority, labels and the dependency.
        set("priority", None, json!(0)).unwrap();
        assert!(set("priority", None, json!(9)).is_err());
        set("labels", None, json!(["auth", "ui"])).unwrap();
        set("depends_on", Some("BE"), json!("FE")).unwrap();
        assert!(set("depends_on", Some("FE"), json!("FE")).is_err());
        set("depends_on", Some("FE"), Value::Null).unwrap();
        let v = intake(
            &c,
            &IdParams {
                id: "SHOP-1".into(),
            },
        )
        .unwrap();
        assert_eq!(v.workspaces[0].depends_on.as_deref(), Some("FE"));
        assert_eq!(v.workspaces[1].depends_on, None);
        assert!(
            set("workflow", None, json!(name)).is_err(),
            "needs a workspace"
        );
        assert!(set("colour", None, json!("red")).is_err());
    }
}
