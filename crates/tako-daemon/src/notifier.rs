//! The notifier reactor (step 4.5): a new approval reaches you only when its kind is in the
//! project's `automation.notify_on` (approval, blocker, clarification), and so does a task that
//! was delivered (done). Notifying
//! stamps `notified_at` and records `approval.notified`, which the app turns into a system
//! notification; an approval left out still waits in the list.

use anyhow::Result;
use rusqlite::Connection;
use serde_json::json;
use tako_config::lookup::{self, Context};
use tako_core::ids::{ApprovalId, ProjectId};
use tako_core::status::{ApprovalStatus, ApprovalType, EntityType};
use tako_db::repo::{self, approval::Approval};
use tako_proto::methods::ActivityEntry;
use tracing::debug;

use crate::command::Change;
use crate::lifecycle::now;
use crate::reactor::Reactor;

/// The `automation.notify_on` kind an approval type counts as.
pub(crate) const fn notify_kind(ty: ApprovalType) -> &'static str {
    match ty {
        ApprovalType::Clarification => "clarification",
        ApprovalType::Blocker | ApprovalType::Problem => "blocker",
        ApprovalType::Work
        | ApprovalType::Merge
        | ApprovalType::Permission
        | ApprovalType::Task
        | ApprovalType::Plan => "approval",
    }
}

/// Whether an approval of type `ty` reaches you, given the `notify_on` list.
pub(crate) fn should_notify(ty: ApprovalType, notify_on: &[String]) -> bool {
    notify_on.iter().any(|k| k == notify_kind(ty))
}

/// The project's `automation.notify_on`.
fn notify_on(c: &Connection, project: ProjectId) -> Result<Vec<String>> {
    let ctx = Context {
        project: Some(project),
        ..Context::default()
    };
    Ok(serde_json::from_value(
        lookup::get(c, "automation.notify_on", ctx)?.value,
    )?)
}

/// Tells you that a task is done, when the project wants that.
fn done(c: &Connection, event: &ActivityEntry) -> Result<Vec<Change>> {
    let (project, key, title): (String, String, String) = c.query_row(
        "SELECT project_id, key, title FROM task WHERE id = ?1",
        [&event.entity_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    let project: ProjectId = project.parse()?;
    if !notify_on(c, project)?.iter().any(|k| k == "done") {
        return Ok(Vec::new());
    }
    Ok(vec![Change {
        project_id: Some(project),
        entity_type: EntityType::Task,
        entity_id: event.entity_id.clone(),
        action: "task.done_notified",
        data: Some(json!({ "key": key, "title": title })),
    }])
}

/// Tells you about new approvals and finished tasks.
pub(crate) struct Notifier;

impl Reactor for Notifier {
    fn name(&self) -> &'static str {
        "notifier"
    }

    fn handles(&self, action: &str) -> bool {
        action.starts_with("approval.") || action == "delivery.done"
    }

    fn handle(&mut self, conn: &Connection, event: &ActivityEntry) -> Result<Vec<Change>> {
        if event.action == "delivery.done" {
            return done(conn, event);
        }
        if event.action != "approval.created" {
            return Ok(Vec::new());
        }
        let id: ApprovalId = event.entity_id.parse()?;
        let Some(mut row) = repo::get::<Approval>(conn, id)? else {
            return Ok(Vec::new());
        };
        if row.data.status != ApprovalStatus::Pending || row.data.notified_at.is_some() {
            return Ok(Vec::new());
        }
        let notify_on = notify_on(conn, row.data.project_id)?;
        let ty = row.data.approval_type;
        if !should_notify(ty, &notify_on) {
            debug!(approval = %id, %ty, "notifier: not in automation.notify_on");
            return Ok(Vec::new());
        }
        row.data.notified_at = Some(now());
        repo::update(conn, id, &row.data)?;
        Ok(vec![Change {
            project_id: Some(row.data.project_id),
            entity_type: EntityType::Approval,
            entity_id: id.to_string(),
            action: "approval.notified",
            data: Some(json!({ "type": ty.to_string(), "title": row.data.title })),
        }])
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn only_kinds_in_notify_on_reach_you() {
        let on = |kinds: &[&str]| -> Vec<String> { kinds.iter().map(|k| (*k).into()).collect() };
        let all = on(&["approval", "blocker", "clarification"]);
        for &ty in ApprovalType::ALL {
            assert!(should_notify(ty, &all), "{ty}");
            assert!(!should_notify(ty, &[]), "{ty}");
        }
        let blockers = on(&["blocker"]);
        assert!(should_notify(ApprovalType::Blocker, &blockers));
        assert!(!should_notify(ApprovalType::Permission, &blockers));
        assert!(!should_notify(ApprovalType::Clarification, &blockers));
        let approvals = on(&["approval"]);
        for ty in [
            ApprovalType::Work,
            ApprovalType::Merge,
            ApprovalType::Permission,
        ] {
            assert!(should_notify(ty, &approvals), "{ty}");
        }
        assert!(!should_notify(ApprovalType::Blocker, &approvals));
    }

    fn approval(c: &Connection, f: &crate::command::tests::Fx, ty: ApprovalType) -> ApprovalId {
        let id = ApprovalId::from_parts(now(), crate::lifecycle::random_u128());
        repo::insert(
            c,
            id,
            &Approval {
                project_id: f.project,
                task_id: Some(f.task),
                requested_by_agent_id: None,
                approval_type: ty,
                title: format!("a {ty}"),
                body: None,
                options_json: None,
                status: ApprovalStatus::Pending,
                answer: None,
                decision_note: None,
                notified_at: None,
                decided_at: None,
                session_id: None,
            },
        )
        .unwrap();
        id
    }

    fn created(id: ApprovalId) -> ActivityEntry {
        ActivityEntry {
            seq: 1,
            id: "a".into(),
            project_id: None,
            entity_type: "approval".into(),
            entity_id: id.to_string(),
            actor_type: "agent".into(),
            actor_id: None,
            action: "approval.created".into(),
            data_json: None,
            created_at: 0,
        }
    }

    #[test]
    fn the_notifier_stamps_only_what_the_project_wants() {
        let f = crate::command::tests::fx();
        let c = f.db.lock().unwrap();
        let mut n = Notifier;
        // The default list takes every kind.
        let permission = approval(&c, &f, ApprovalType::Permission);
        assert_eq!(n.handle(&c, &created(permission)).unwrap().len(), 1);
        c.execute(
            "INSERT INTO setting (id, scope, scope_id, key, value_json)
             VALUES (?1, 'project', ?2, 'automation.notify_on', '[\"blocker\"]')",
            [
                tako_core::ids::SettingId::from_parts(now(), 1).to_string(),
                f.project.to_string(),
            ],
        )
        .unwrap();
        let blocker = approval(&c, &f, ApprovalType::Blocker);
        let question = approval(&c, &f, ApprovalType::Clarification);
        let sent = n.handle(&c, &created(blocker)).unwrap();
        assert_eq!(sent[0].action, "approval.notified");
        assert!(n.handle(&c, &created(question)).unwrap().is_empty());
        // Notified once.
        assert!(n.handle(&c, &created(blocker)).unwrap().is_empty());
        let stamped = |id| {
            repo::get::<Approval>(&c, id)
                .unwrap()
                .unwrap()
                .data
                .notified_at
        };
        assert!(stamped(blocker).is_some());
        assert!(stamped(question).is_none());
        assert!(stamped(permission).is_some());
        assert!(!n.handles("message.sent"));
    }
}
