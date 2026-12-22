//! `archive.set`: archives a project, agent, task, task type, workflow, agent CLI or prompt
//! template, or brings it back.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::TaskId;
use tako_core::machine::lifecycle::LifecycleEvent;
use tako_core::status::{EntityType, TransitionActor};
use tako_proto::setup::{ArchiveSetParams, IdParams};

use super::{agent, flow, project};
use crate::command::Change;
use crate::lifecycle::now;
use crate::orchestrator::parent::move_task;

pub(super) fn set(c: &Connection, p: &ArchiveSetParams) -> Result<(Value, Vec<Change>)> {
    let id = IdParams { id: p.id.clone() };
    // `table` reaches the SQL below only as one of these literals.
    let (table, entity, action) = match (p.table.as_str(), p.archived) {
        ("task", _) => return task(c, p),
        ("project", true) => return project::archive(c, id),
        ("agent", true) => return agent::retire(c, id),
        ("task_type", true) => return flow::type_archive(c, &id),
        ("project", false) => ("project", EntityType::Project, "project.unarchived"),
        ("agent", false) => ("agent", EntityType::Agent, "agent.unarchived"),
        ("task_type", false) => ("task_type", EntityType::Setting, "task_type.unarchived"),
        ("workflow_definition", true) => (
            "workflow_definition",
            EntityType::Setting,
            "workflow.archived",
        ),
        ("workflow_definition", false) => (
            "workflow_definition",
            EntityType::Setting,
            "workflow.unarchived",
        ),
        ("cli_adapter", true) => ("cli_adapter", EntityType::Setting, "cli_adapter.archived"),
        ("cli_adapter", false) => ("cli_adapter", EntityType::Setting, "cli_adapter.unarchived"),
        ("prompt_template", true) => ("prompt_template", EntityType::Setting, "template.archived"),
        ("prompt_template", false) => (
            "prompt_template",
            EntityType::Setting,
            "template.unarchived",
        ),
        (other, _) => bail!("{other:?} can't be archived"),
    };
    let is_archived = if table == "agent" {
        "status = 'retired'"
    } else {
        "archived_at IS NOT NULL"
    };
    let (name, was): (String, bool) = c
        .query_row(
            &format!("SELECT name, {is_archived} FROM {table} WHERE id = ?1"),
            [&p.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no {} {}", table.replace('_', " "), p.id))?;
    if was == p.archived {
        bail!("{name} is {} archived", if was { "already" } else { "not" });
    }
    if table == "agent" {
        c.execute("UPDATE agent SET status = 'active' WHERE id = ?1", [&p.id])?;
    } else {
        if table == "workflow_definition" && p.archived {
            let builtin: bool = c.query_row(
                "SELECT is_builtin FROM workflow_definition WHERE id = ?1",
                [&p.id],
                |r| r.get(0),
            )?;
            if builtin {
                bail!("{name} is a built-in template; it can't be archived");
            }
        }
        c.execute(
            &format!("UPDATE {table} SET archived_at = ?2 WHERE id = ?1"),
            params![p.id, p.archived.then(|| i64::from(now()))],
        )?;
    }
    let row = json!({ "id": p.id, "name": name, "archived": p.archived });
    let change = Change {
        project_id: None,
        entity_type: entity,
        entity_id: p.id.clone(),
        action,
        data: Some(row.clone()),
    };
    Ok((row, vec![change]))
}

fn task(c: &Connection, p: &ArchiveSetParams) -> Result<(Value, Vec<Change>)> {
    let (id, key, done, state): (String, String, bool, String) = c
        .query_row(
            "SELECT id, key, completed_at IS NOT NULL, lifecycle_state FROM task
             WHERE id = ?1 OR key = ?1",
            [&p.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no task {}", p.id))?;
    let (event, reason) = match (p.archived, done) {
        (true, _) => (LifecycleEvent::Archive, "archived"),
        (false, true) => (LifecycleEvent::UnarchiveDone, "un-archived"),
        (false, false) => (LifecycleEvent::Unarchive, "un-archived"),
    };
    let task: TaskId = id.parse()?;
    let Some(change) = move_task(c, task, event, TransitionActor::Human, reason, now())? else {
        bail!(
            "{key} is {}; it can't be {reason} from there",
            state.replace('_', " ")
        );
    };
    let row = json!({ "id": id, "name": key, "archived": p.archived });
    Ok((row, vec![change]))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn set_to(c: &Connection, table: &str, id: &str, archived: bool) -> Result<Vec<Change>> {
        let p = ArchiveSetParams {
            table: table.into(),
            id: id.into(),
            archived,
        };
        set(c, &p).map(|(_, changes)| changes)
    }

    #[test]
    fn every_kind_archives_and_comes_back_once() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        tako_db::seed::seed_builtins(&c).unwrap();
        c.execute_batch(
            "INSERT INTO workflow_definition (id, scope, scope_id, name)
               VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAV', 'global', '', 'Mine');
             INSERT INTO task_type (id, code, name, icon, color)
               VALUES ('01ARZ3NDEKTSV4RRFFQ69G5FAW', 'mine', 'Mine', 'bug', '#ff0000');",
        )
        .unwrap();
        for table in [
            "project",
            "agent",
            "task_type",
            "workflow_definition",
            "cli_adapter",
            "prompt_template",
        ] {
            let own = if matches!(table, "task_type" | "workflow_definition") {
                "WHERE is_builtin = 0"
            } else {
                ""
            };
            let id: String = c
                .query_row(&format!("SELECT id FROM {table} {own} LIMIT 1"), [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(
                set_to(&c, table, &id, false).is_err(),
                "{table}: not archived"
            );
            assert_eq!(set_to(&c, table, &id, true).unwrap().len(), 1, "{table}");
            assert_eq!(set_to(&c, table, &id, false).unwrap().len(), 1, "{table}");
            assert!(
                set_to(&c, table, &id, false).is_err(),
                "{table}: back already"
            );
        }
        for table in ["task_type", "workflow_definition"] {
            let id: String = c
                .query_row(
                    &format!("SELECT id FROM {table} WHERE is_builtin = 1 LIMIT 1"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(set_to(&c, table, &id, true).is_err(), "built-in {table}");
        }
        assert!(set_to(&c, "setting", "x", true).is_err());
    }

    #[test]
    fn a_task_comes_back_to_backlog_or_to_done() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let id = f.task.to_string();
        let state = || -> String {
            c.query_row(
                "SELECT lifecycle_state FROM task WHERE id = ?1",
                [&id],
                |r| r.get(0),
            )
            .unwrap()
        };
        c.execute("UPDATE task SET lifecycle_state = 'in_progress'", [])
            .unwrap();
        assert!(set_to(&c, "task", &id, true).is_err(), "agents are on it");
        for (from, completed, back) in [("ready", None, "backlog"), ("done", Some(5), "done")] {
            c.execute(
                "UPDATE task SET lifecycle_state = ?1, completed_at = ?2",
                params![from, completed],
            )
            .unwrap();
            set_to(&c, "task", &id, true).unwrap();
            assert_eq!(state(), "archived");
            set_to(&c, "task", &id, false).unwrap();
            assert_eq!(state(), back);
        }
    }
}
