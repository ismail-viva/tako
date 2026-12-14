//! Agent identity and permissions (step 4.1). An agent proves itself with `TAKO_TOKEN`: the
//! daemon finds the open session whose stored hash matches, on every request, so a closed
//! session stops working at once and a cleared conversation (a new tab sharing the token) keeps
//! working with a stale `TAKO_SESSION_ID`. What the agent may do comes from its row's
//! `permissions_json`; every agent command calls [`Identity::require`] for its flag.

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::Value;
use tako_proto::agent::{TaskRef, Teammate, WhoParams, WhoamiResult};
use tako_proto::rpc::{ErrorCode, ErrorObject};
use tako_proto::token;

/// A permission flag from `permissions_json`. A missing flag is off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Permission {
    Merge,
    Approve,
    Assign,
    SpawnAgents,
    MessageUser,
    CreateTask,
}

impl Permission {
    pub(crate) const ALL: [Self; 6] = [
        Self::Merge,
        Self::Approve,
        Self::Assign,
        Self::SpawnAgents,
        Self::MessageUser,
        Self::CreateTask,
    ];

    /// Its key in `permissions_json`.
    pub(crate) const fn key(self) -> &'static str {
        match self {
            Self::Merge => "may_merge",
            Self::Approve => "may_approve",
            Self::Assign => "may_assign",
            Self::SpawnAgents => "may_spawn_agents",
            Self::MessageUser => "may_message_user",
            Self::CreateTask => "may_create_task",
        }
    }
}

/// The flags that are on. Anything that isn't `true` (missing, false, the wrong type, a row
/// that doesn't parse) is off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Permissions {
    on: Vec<Permission>,
}

impl Permissions {
    pub(crate) fn parse(json: &str) -> Self {
        let value: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        Self {
            on: Permission::ALL
                .into_iter()
                .filter(|p| value.get(p.key()) == Some(&Value::Bool(true)))
                .collect(),
        }
    }

    pub(crate) fn has(&self, p: Permission) -> bool {
        self.on.contains(&p)
    }
}

/// The calling agent, read fresh for each request.
#[derive(Debug, Clone)]
pub(crate) struct Identity {
    pub(crate) session_id: String,
    pub(crate) agent_id: String,
    pub(crate) project_id: String,
    pub(crate) task_id: Option<String>,
    /// The session's assignment, if it has one.
    pub(crate) assignment_id: Option<String>,
    /// Shared by every tab of the session (a clear keeps it).
    pub(crate) token_hash: String,
    whoami: WhoamiResult,
    permissions: Permissions,
}

impl Identity {
    /// Refuses with [`ErrorCode::NotPermitted`] unless the flag is on.
    pub(crate) fn require(&self, p: Permission) -> Result<(), ErrorObject> {
        if self.permissions.has(p) {
            Ok(())
        } else {
            Err(ErrorObject::new(
                ErrorCode::NotPermitted,
                format!("not permitted: {} needs {}", self.whoami.handle, p.key()),
            ))
        }
    }

    /// The handle, like `nova@SHOP-42.be`.
    pub(crate) fn handle(&self) -> &str {
        &self.whoami.handle
    }

    /// Whether the agent's role is planner.
    pub(crate) fn is_planner(&self) -> bool {
        self.whoami.agent_role == "planner"
    }

    /// The task, or [`ErrorCode::NotAssigned`] for a session with none (such as the planner's).
    pub(crate) fn task(&self) -> Result<&str, ErrorObject> {
        self.task_id.as_deref().ok_or_else(|| {
            ErrorObject::new(
                ErrorCode::NotAssigned,
                format!("not assigned: {} has no task", self.whoami.handle),
            )
        })
    }
}

/// The open session that `token` proves, or `None`.
///
/// # Errors
///
/// A database error.
pub(crate) fn identify(conn: &Connection, token: &str) -> rusqlite::Result<Option<Identity>> {
    let hash = token::hash(token);
    let row = conn
        .query_row(
            "SELECT s.id, s.token_hash, s.agent_id, s.project_id, s.task_id, s.handle,
                    s.worktree_mode, a.name, a.code_name, a.role, a.permissions_json,
                    p.key_prefix, t.key, t.title, t.status, w.name, twa.role, twa.is_lead,
                    s.assignment_id
             FROM agent_session s
             JOIN agent a ON a.id = s.agent_id
             JOIN project p ON p.id = s.project_id
             LEFT JOIN task t ON t.id = s.task_id
             LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
             LEFT JOIN workspace w ON w.id = tw.workspace_id
             LEFT JOIN task_workspace_agent twa ON twa.id = s.assignment_id
             WHERE s.token_hash = ?1 AND s.closed_at IS NULL
             ORDER BY s.seq DESC LIMIT 1",
            params![hash],
            |r| {
                let stored: String = r.get(1)?;
                let task = match (r.get::<_, Option<String>>(12)?, r.get(13)?, r.get(14)?) {
                    (Some(key), Some(title), Some(status)) => Some(TaskRef { key, title, status }),
                    _ => None,
                };
                let permissions = Permissions::parse(&r.get::<_, String>(10)?);
                Ok((
                    stored.clone(),
                    Identity {
                        session_id: r.get(0)?,
                        agent_id: r.get(2)?,
                        project_id: r.get(3)?,
                        task_id: r.get(4)?,
                        assignment_id: r.get(18)?,
                        token_hash: stored.clone(),
                        whoami: WhoamiResult {
                            handle: r.get(5)?,
                            session_id: r.get(0)?,
                            worktree_mode: r.get(6)?,
                            agent: r.get(7)?,
                            code_name: r.get(8)?,
                            agent_role: r.get(9)?,
                            project: r.get(11)?,
                            task,
                            workspace: r.get(15)?,
                            role: r.get(16)?,
                            lead: r.get::<_, Option<bool>>(17)?.unwrap_or(false),
                            permissions: permissions.on.iter().map(|p| p.key().into()).collect(),
                        },
                        permissions,
                    },
                ))
            },
        )
        .optional()?;
    // The lookup is by hash; the constant-time check is belt and braces.
    Ok(row.and_then(|(stored, id)| token::verify(token, &stored).then_some(id)))
}

/// `agent.whoami`.
pub(crate) fn whoami(me: &Identity) -> WhoamiResult {
    me.whoami.clone()
}

/// `agent.who`: every assignment on the caller's task, with each one's latest session.
///
/// # Errors
///
/// [`ErrorCode::NotAssigned`] without a task; a database error as [`ErrorCode::Internal`].
pub(crate) fn who(
    conn: &Connection,
    me: &Identity,
    p: WhoParams,
) -> Result<Vec<Teammate>, ErrorObject> {
    let task = me.task()?;
    let internal = |e: rusqlite::Error| ErrorObject::new(ErrorCode::Internal, e.to_string());
    let mut stmt = conn
        .prepare(
            "SELECT a.code_name, a.name, w.name, twa.role, twa.is_lead,
                    twa.unassigned_at IS NULL, a.id,
                    (SELECT s.handle FROM agent_session s WHERE s.assignment_id = twa.id
                     ORDER BY s.seq DESC LIMIT 1),
                    (SELECT s.status FROM agent_session s WHERE s.assignment_id = twa.id
                     ORDER BY s.seq DESC LIMIT 1)
             FROM task_workspace_agent twa
             JOIN task_workspace tw ON tw.id = twa.task_workspace_id
             JOIN workspace w ON w.id = tw.workspace_id
             JOIN agent a ON a.id = twa.agent_id
             WHERE tw.task_id = ?1 AND (?2 OR twa.unassigned_at IS NULL)
             ORDER BY twa.is_lead DESC, w.name, a.code_name",
        )
        .map_err(internal)?;
    let rows = stmt
        .query_map(params![task, p.all], |r| {
            Ok(Teammate {
                code_name: r.get(0)?,
                agent: r.get(1)?,
                workspace: r.get(2)?,
                role: r.get(3)?,
                lead: r.get(4)?,
                assigned: r.get(5)?,
                me: r.get::<_, String>(6)? == me.agent_id,
                handle: r.get(7)?,
                status: r.get(8)?,
            })
        })
        .map_err(internal)?;
    rows.collect::<Result<_, _>>().map_err(internal)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn me(json: &str) -> Identity {
        Identity {
            session_id: "s".into(),
            agent_id: "a".into(),
            project_id: "p".into(),
            task_id: None,
            assignment_id: None,
            token_hash: "h".into(),
            whoami: WhoamiResult {
                handle: "nova@SHOP-1".into(),
                session_id: "s".into(),
                agent: "Nova".into(),
                code_name: "nova".into(),
                agent_role: "developer".into(),
                project: "SHOP".into(),
                task: None,
                workspace: None,
                worktree_mode: "own".into(),
                role: None,
                lead: false,
                permissions: vec![],
            },
            permissions: Permissions::parse(json),
        }
    }

    #[test]
    fn each_permission_is_denied_unless_true() {
        for p in Permission::ALL {
            for off in [
                "{}".to_owned(),
                format!(r#"{{"{}": false}}"#, p.key()),
                format!(r#"{{"{}": "true"}}"#, p.key()),
                format!(r#"{{"{}": 1}}"#, p.key()),
                "not json".to_owned(),
            ] {
                let err = me(&off).require(p).unwrap_err();
                assert_eq!(err.kind(), Some(ErrorCode::NotPermitted), "{off}");
                assert!(err.message.contains(p.key()));
            }
            let on = me(&format!(r#"{{"{}": true}}"#, p.key()));
            assert!(on.require(p).is_ok());
            // One flag grants nothing else.
            for other in Permission::ALL.into_iter().filter(|o| *o != p) {
                assert!(on.require(other).is_err());
            }
        }
        assert_eq!(
            me("{}").task().unwrap_err().kind(),
            Some(ErrorCode::NotAssigned)
        );
    }
}
