//! Builds a session's [`Launch`] from the database through its agent's CLI adapter: the argv
//! (no shell), the `TAKO_*` environment and, for a session that writes a task, its prompt. A
//! stage's prompt is sent when the stage starts ([`crate::orchestrator::brief`]).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow};
use rusqlite::{Connection, OptionalExtension as _, params};
use tako_adapters::render::{AgentArgs, Env};
use tako_adapters::{Adapter, Which};
use tako_core::ids::SessionId;
use tako_db::repo::agent::Agent;
use tako_db::repo::cli_adapter::CliAdapter;
use tako_db::repo::project::Project;
use tako_db::repo::session::AgentSession;
use tako_db::repo::task::{Task, TaskNote, TaskWorkspace};
use tako_db::repo::workspace::Workspace;
use tako_db::repo::{self, Record};

use super::actor::Launch;

/// A launch, ready to spawn.
pub(crate) struct Prepared {
    pub(crate) launch: Launch,
    /// Which command it runs.
    pub(crate) which: Which,
    /// What a fresh session that writes a task is asked for ([`crate::orchestrator::triage`]).
    pub(crate) prompt: Option<String>,
}

fn need<T: tako_db::repo::Row>(conn: &Connection, id: T::Id, what: &str) -> Result<Record<T>> {
    repo::get::<T>(conn, id)?.ok_or_else(|| anyhow!("no {what} {id}"))
}

/// The agent's compiled adapter.
pub(crate) fn adapter(conn: &Connection, agent: &Agent) -> Result<Arc<Adapter>> {
    let row = need::<CliAdapter>(conn, agent.cli_adapter_id, "cli adapter")?;
    let adapter =
        Adapter::new(&row.data).with_context(|| format!("cli adapter {}", row.data.code))?;
    Ok(Arc::new(adapter))
}

/// Builds the launch for `session`. `resuming` is a relaunch of a session that ran before.
pub(crate) fn prepare(
    conn: &Connection,
    session: &AgentSession,
    resuming: bool,
    scrollback: usize,
) -> Result<Prepared> {
    let agent = need::<Agent>(conn, session.agent_id, "agent")?.data;
    let adapter = adapter(conn, &agent)?;
    let args = AgentArgs {
        // Picked when the session was created, so a resume keeps the conversation's model.
        model: session.model.clone(),
        extra_args: agent.extra_args.clone(),
    };
    let command = adapter
        .command(session.resume_token.as_deref(), resuming, &args)
        .with_context(|| format!("rendering {}'s command", adapter.code))?;
    let task = session
        .task_id
        .map(|id| need::<Task>(conn, id, "task"))
        .transpose()?;
    let workspace = match session.task_workspace_id {
        Some(id) => {
            let tw = need::<TaskWorkspace>(conn, id, "task workspace")?.data;
            Some(need::<Workspace>(conn, tw.workspace_id, "workspace")?.data)
        }
        None => None,
    };
    let env = Env {
        handle: session.handle.clone(),
        agent: agent.code_name.to_string(),
        task: task
            .as_ref()
            .map(|t| t.data.key.to_string())
            .unwrap_or_default(),
        workspace: workspace
            .as_ref()
            .map(|w| w.short_code.to_string())
            .unwrap_or_default(),
        worktree_mode: session.worktree_mode.to_string(),
    };
    // A session on a task with no workspace writes that task (the Writer or the Analyst).
    let writes = session.assignment_id.is_none() && session.task_workspace_id.is_none();
    let fresh = !(resuming || command.which == Which::Resume);
    let prompt = match &task {
        Some(task) if writes && fresh => {
            Some(crate::orchestrator::triage::prompt(conn, task, &agent)?)
        }
        _ => None,
    };
    Ok(Prepared {
        launch: Launch {
            argv: command.argv.into_iter().map(OsString::from).collect(),
            env: env
                .vars()
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
            cwd: PathBuf::from(&session.worktree_path),
            scrollback,
            adapter: Some(adapter),
        },
        which: command.which,
        prompt,
    })
}

/// The `launch` template rendered for a stage's session: who the agent is, where it works, its
/// task and its rules.
///
/// # Errors
///
/// When a row or the template is missing, or the template doesn't render.
pub(crate) fn intro(conn: &Connection, session: &AgentSession) -> Result<String> {
    let task = session
        .task_id
        .ok_or_else(|| anyhow!("{} has no task", session.handle))?;
    let agent = need::<Agent>(conn, session.agent_id, "agent")?.data;
    let task = need::<Task>(conn, task, "task")?;
    let workspace = match session.task_workspace_id {
        Some(id) => {
            let tw = need::<TaskWorkspace>(conn, id, "task workspace")?.data;
            Some(need::<Workspace>(conn, tw.workspace_id, "workspace")?.data)
        }
        None => None,
    };
    render_template(
        conn,
        "launch",
        session,
        &agent,
        &task,
        workspace.as_ref(),
        &[],
    )
}

/// The `collaboration` template rendered for a stage's session: how it asks and answers the
/// other agents. `previous` is who it asks first.
///
/// # Errors
///
/// As [`intro`].
pub(crate) fn collaboration(
    conn: &Connection,
    session: &AgentSession,
    previous: &str,
) -> Result<String> {
    let task = session
        .task_id
        .ok_or_else(|| anyhow!("{} has no task", session.handle))?;
    let agent = need::<Agent>(conn, session.agent_id, "agent")?.data;
    let task = need::<Task>(conn, task, "task")?;
    render_template(
        conn,
        "collaboration",
        session,
        &agent,
        &task,
        None,
        &[("team.previous", previous.to_owned())],
    )
}

/// What a session relaunched without its conversation is told (step 3.5): the recap template,
/// then its running stage's whole prompt, or for a session that writes a task that prompt.
/// `None` for a session with no task, or one whose task is already written: it has nothing to
/// carry on with, and must not start building.
///
/// # Errors
///
/// When a row or the template is missing, or the template doesn't render.
pub(crate) fn recap(conn: &Connection, id: SessionId) -> Result<Option<String>> {
    let session = &need::<AgentSession>(conn, id, "session")?.data;
    let Some(task_id) = session.task_id else {
        return Ok(None);
    };
    let agent = need::<Agent>(conn, session.agent_id, "agent")?.data;
    let task = need::<Task>(conn, task_id, "task")?;
    let writes = session.assignment_id.is_none() && session.task_workspace_id.is_none();
    if writes && crate::orchestrator::triage::written(conn, task_id)? {
        return Ok(None);
    }
    let workspace = match session.task_workspace_id {
        Some(id) => {
            let tw = need::<TaskWorkspace>(conn, id, "task workspace")?.data;
            Some(need::<Workspace>(conn, tw.workspace_id, "workspace")?.data)
        }
        None => None,
    };
    let mut text = render_template(
        conn,
        "recap",
        session,
        &agent,
        &task,
        workspace.as_ref(),
        &[("session.unread_messages", unread(conn, id)?.join("\n"))],
    )?;
    if let Some(job) = crate::orchestrator::brief::again(conn, id)? {
        text = format!("{}\n\n{job}", text.trim_end());
    }
    if writes {
        let job = crate::orchestrator::triage::prompt(conn, &task, &agent)?;
        text = format!("{}\n\n{job}", text.trim_end());
    }
    Ok(Some(text))
}

/// Messages delivered to `session` and not yet read, one line each: who sent it, then the body.
fn unread(conn: &Connection, session: SessionId) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT COALESCE(s.handle, 'you'), m.body FROM delivery d
         JOIN message m ON m.id = d.message_id
         LEFT JOIN agent_session s ON s.id = m.from_session_id
         WHERE d.recipient_session_id = ?1 AND d.read_at IS NULL AND m.kind = 'message'
         ORDER BY m.rowid",
    )?;
    let rows = stmt.query_map([session.to_string()], |r| {
        Ok(format!(
            "{}: {}",
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// A template of `kind` (the project's own before the global one) rendered for this session.
fn render_template(
    conn: &Connection,
    kind: &str,
    session: &AgentSession,
    agent: &Agent,
    task: &Record<Task>,
    workspace: Option<&Workspace>,
    extra: &[(&'static str, String)],
) -> Result<String> {
    let project = need::<Project>(conn, session.project_id, "project")?.data;
    // `template.<kind>` names the active template (agent, project, then global): the
    // project's own row of that name before the global one; the default when none has it.
    let ctx = tako_config::lookup::Context {
        project: Some(session.project_id),
        agent: Some(session.agent_id),
        ..Default::default()
    };
    let active = tako_config::lookup::get(conn, &format!("template.{kind}"), ctx)?
        .value
        .as_str()
        .unwrap_or("default")
        .to_owned();
    let template: String = conn
        .query_row(
            "SELECT body FROM prompt_template
             WHERE kind = ?2 AND (project_id = ?1 OR project_id IS NULL)
             ORDER BY name <> ?3, project_id IS NULL, name <> 'default', rowid LIMIT 1",
            params![session.project_id.to_string(), kind, active],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no {kind} prompt template"))?;
    let workspaces: Vec<String> =
        repo::list_by::<Workspace>(conn, "project_id", &session.project_id)?
            .into_iter()
            .map(|w| format!("{} ({})", w.data.name, w.data.path))
            .collect();
    let pinned: Vec<String> = repo::list_by::<TaskNote>(conn, "task_id", &task.id)?
        .into_iter()
        .filter(|n| n.data.pinned)
        .map(|n| n.data.body)
        .collect();
    let state: String = conn.query_row(
        "SELECT lifecycle_state FROM task WHERE id = ?1",
        [task.id.to_string()],
        |r| r.get(0),
    )?;
    let t = &task.data;
    let opt = |v: &Option<String>| v.clone().unwrap_or_default();
    let mut values: BTreeMap<&str, String> = tako_config::template::VARIABLES
        .iter()
        .map(|&v| (v, String::new()))
        .collect();
    for (k, v) in [
        ("agent.instructions", opt(&agent.instructions)),
        ("agent.name", agent.name.clone()),
        (
            "agent.role",
            crate::orchestrator::brief::role_name(agent.role.as_str()).to_owned(),
        ),
        ("project.name", project.name),
        ("project.workspaces", workspaces.join("\n")),
        ("session.handle", session.handle.clone()),
        ("task.acceptance_criteria", opt(&t.acceptance_criteria)),
        (
            "task.brief",
            crate::orchestrator::brief::task_text(conn, task.id)?,
        ),
        ("task.definition_of_done", opt(&t.definition_of_done)),
        ("task.description", opt(&t.description)),
        ("task.goal", opt(&t.goal)),
        ("task.key", t.key.to_string()),
        ("task.pinned_notes", pinned.join("\n")),
        ("task.risks", opt(&t.risks)),
        ("task.status", state),
        ("task.title", t.title.clone()),
        (
            "workspace.name",
            workspace.map(|w| w.name.clone()).unwrap_or_default(),
        ),
        ("workspace.path", session.worktree_path.clone()),
    ]
    .into_iter()
    .chain(extra.iter().cloned())
    {
        values.insert(k, v);
    }
    Ok(tako_config::template::render(&template, &values)?)
}
