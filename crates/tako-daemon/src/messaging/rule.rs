//! Who a session may message: [`tako_core::workflow::talk`]'s rule, asked for real sessions.
//!
//! [`allow`] keeps the recipients the sender may start a conversation with and refuses when
//! none is left, naming who it may ask instead. A question from an Open stage is wrapped in the
//! stage's Open template ([`wrap`]). A reply never comes here: it is always allowed.

use rusqlite::{Connection, OptionalExtension as _};
use tako_core::ids::SessionId;
use tako_core::workflow::Graph;
use tako_core::workflow::talk::{self, Allowed, Party};
use tako_proto::rpc::{ErrorCode, ErrorObject};

use crate::orchestrator::{brief, executor, team};

fn db(e: impl std::fmt::Display) -> ErrorObject {
    ErrorObject::new(ErrorCode::Internal, e.to_string())
}

/// One side of a message, read from its session.
struct Side {
    task: Option<String>,
    /// Its task workspace.
    workspace: Option<String>,
    stages: Vec<String>,
    lead: bool,
    /// For a refusal and the Open template: agent name, code, role and workspace name.
    name: String,
    code: String,
    role: String,
    place: String,
}

impl Side {
    fn party<'a>(&'a self, stages: &'a [&'a str]) -> Party<'a> {
        Party {
            task: self.task.as_deref(),
            workspace: self.workspace.as_deref(),
            stages,
            lead: self.lead,
        }
    }

    fn stages(&self) -> Vec<&str> {
        self.stages.iter().map(String::as_str).collect()
    }
}

/// Reads `session`'s side. A sender stands for the stage it is running; anyone else, and a
/// sender between stages, for every stage its role runs in its workspace's graph.
fn side(c: &Connection, session: SessionId, sender: bool) -> anyhow::Result<(Side, Option<Graph>)> {
    type Row = (
        Option<String>,
        Option<String>,
        String,
        String,
        String,
        Option<String>,
        bool,
        Option<String>,
    );
    let (task, workspace, agent, name, code, role, is_lead, place): Row = c.query_row(
        "SELECT s.task_id, s.task_workspace_id, s.agent_id, a.name, a.code_name, twa.role,
                ifnull(twa.is_lead, 0), w.name
         FROM agent_session s JOIN agent a ON a.id = s.agent_id
         LEFT JOIN task_workspace_agent twa ON twa.id = s.assignment_id
         LEFT JOIN task_workspace tw ON tw.id = s.task_workspace_id
         LEFT JOIN workspace w ON w.id = tw.workspace_id
         WHERE s.id = ?1",
        [session.to_string()],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
            ))
        },
    )?;
    let graph = match &workspace {
        Some(tw) => brief::graph_of(c, tw)?,
        None => None,
    };
    let mut stages = Vec::new();
    let mut lead = is_lead;
    if let (Some(tw), Some(graph)) = (&workspace, &graph) {
        let running = if sender {
            executor::running_for(c, session)?
        } else {
            None
        };
        let runs = |key: &str| -> anyhow::Result<bool> {
            Ok(team::agent_for(c, tw.parse()?, graph.role_of(key))?
                .is_some_and(|a| a.agent.to_string() == agent))
        };
        match running {
            Some(row) => stages.push(row.data.stage_key),
            None => {
                for s in &graph.stages {
                    if runs(&s.key)? {
                        stages.push(s.key.clone());
                    }
                }
            }
        }
        // A workspace nobody leads is led by whoever runs its first stage.
        let has_lead: bool = c.query_row(
            "SELECT EXISTS (SELECT 1 FROM task_workspace_agent
                            WHERE task_workspace_id = ?1 AND unassigned_at IS NULL
                              AND is_lead = 1)",
            [tw],
            |r| r.get(0),
        )?;
        if !has_lead && let Some(first) = graph.start().and_then(|n| graph.first_stage(n)) {
            lead = runs(&first.key)?;
        }
    }
    Ok((
        Side {
            task,
            workspace,
            stages,
            lead,
            name,
            code,
            role: role.unwrap_or_default(),
            place: place.unwrap_or_default(),
        },
        graph,
    ))
}

/// The open sessions on the sender's task it may start a conversation with, as `handle (role)`.
fn reachable(
    c: &Connection,
    me: SessionId,
    from: &Side,
    graph: Option<&Graph>,
) -> anyhow::Result<Vec<String>> {
    let Some(task) = &from.task else {
        return Ok(Vec::new());
    };
    let ids: Vec<String> = c
        .prepare_cached(
            "SELECT id FROM agent_session WHERE task_id = ?1 AND closed_at IS NULL AND id <> ?2
             ORDER BY created_at, seq",
        )?
        .query_map([task.as_str(), me.to_string().as_str()], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for id in ids {
        let id: SessionId = id.parse()?;
        let (to, _) = side(c, id, false)?;
        if talk::may_message(
            graph,
            &from.party(&from.stages()),
            &to.party(&to.stages()),
            false,
        )
        .is_ok()
        {
            let handle: String = c.query_row(
                "SELECT handle FROM agent_session WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )?;
            let what = if to.lead { "lead" } else { to.role.as_str() };
            out.push(format!("{handle} ({what})"));
        }
    }
    Ok(out)
}

/// Says of each of `team` with an open session whether `me` may start a conversation with it
/// (`tako who`). The caller and those without an open session are left unsaid.
///
/// # Errors
///
/// A database error, or a session id that doesn't parse.
pub(crate) fn mark(
    c: &Connection,
    me: &str,
    team: &mut [tako_proto::agent::Teammate],
) -> anyhow::Result<()> {
    let me: SessionId = me.parse()?;
    let (from, graph) = side(c, me, true)?;
    let Some(task) = from.task.clone() else {
        return Ok(());
    };
    let mine = from.stages();
    for mate in team.iter_mut().filter(|m| !m.me) {
        let Some(handle) = &mate.handle else {
            continue;
        };
        let open: Option<String> = c
            .query_row(
                "SELECT id FROM agent_session
                 WHERE task_id = ?1 AND handle = ?2 AND closed_at IS NULL
                 ORDER BY seq DESC LIMIT 1",
                [task.as_str(), handle.as_str()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = open else {
            continue;
        };
        let (to, _) = side(c, id.parse()?, false)?;
        mate.can_ask = Some(
            talk::may_message(
                graph.as_ref(),
                &from.party(&mine),
                &to.party(&to.stages()),
                false,
            )
            .is_ok(),
        );
    }
    Ok(())
}

/// The recipients among `sessions` that `me` may message, and whether any of them is reached
/// only because the sender's stage is Open (its question is then wrapped, see [`wrap`]).
///
/// # Errors
///
/// [`ErrorCode::NotPermitted`] when the rule refuses every recipient: the text says why and
/// whom the sender may ask.
pub(crate) fn allow(
    c: &Connection,
    me: SessionId,
    sessions: Vec<(SessionId, String)>,
) -> Result<(Vec<(SessionId, String)>, bool), ErrorObject> {
    let (from, graph) = side(c, me, true).map_err(db)?;
    let mine = from.stages();
    let (mut kept, mut open, mut why) = (Vec::new(), false, None);
    for (id, handle) in sessions {
        let (to, _) = side(c, id, false).map_err(db)?;
        match talk::may_message(
            graph.as_ref(),
            &from.party(&mine),
            &to.party(&to.stages()),
            false,
        ) {
            Ok(how) => {
                open |= how == Allowed::Open;
                kept.push((id, handle));
            }
            Err(e) => why = Some(e),
        }
    }
    let Some(why) = why.filter(|_| kept.is_empty()) else {
        return Ok((kept, open));
    };
    let can = reachable(c, me, &from, graph.as_ref()).map_err(db)?;
    let ask = if can.is_empty() {
        "Nobody on the task can be asked from your stage right now; `tako approval clarify \
         \"question\"` asks the user."
            .to_owned()
    } else {
        format!(
            "You may message: {}. `tako reply` answers any message you got.",
            can.join(", ")
        )
    };
    Err(ErrorObject::new(
        ErrorCode::NotPermitted,
        format!("not permitted: {why}. {ask}"),
    ))
}

/// `body` as an Open stage's question to `to` reads: wrapped in the stage's Open template. The
/// text as written when `me` runs no Open stage.
///
/// # Errors
///
/// A database error, or a template that doesn't render.
pub(crate) fn wrap(
    c: &Connection,
    me: SessionId,
    to: &[(SessionId, String)],
    body: &str,
) -> anyhow::Result<String> {
    let mut who: [Vec<String>; 4] = Default::default();
    for (id, _) in to {
        let (side, _) = side(c, *id, false)?;
        let role = if side.role.is_empty() && side.lead {
            "lead".to_owned()
        } else {
            side.role
        };
        for (list, value) in
            who.iter_mut()
                .zip([side.name, format!("@{}", side.code), role, side.place])
        {
            if !value.is_empty() && !list.contains(&value) {
                list.push(value);
            }
        }
    }
    let who = who.map(|l| l.join(", "));
    Ok(brief::open_question(c, me, body, &who)?.unwrap_or_else(|| body.to_owned()))
}
