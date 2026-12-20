//! The workflow builder's calls (step 11.5): read a definition with its versions, save its
//! draft, publish it as an immutable version, drop the draft, copy a definition (Use template,
//! Duplicate) and walk the graph as a sample task would (the dry run).
//!
//! A run snapshots the version it starts on, so publishing never changes a running track.
//! Built-in templates are read only: you edit a copy.

use anyhow::{Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};
use tako_core::ids::{WorkflowDefinitionId, WorkflowVersionId};
use tako_core::status::EntityType;
use tako_core::workflow::{Condition, END, WorkflowGraph};
use tako_proto::setup::{
    DryRun, IdParams, WorkflowDuplicateParams, WorkflowSaveParams, WorkflowVersionView,
    WorkflowView,
};

use crate::command::Change;
use crate::lifecycle::{now, random_u128};

fn change(id: &str, action: &'static str, data: Value) -> Change {
    Change {
        project_id: None,
        entity_type: EntityType::Setting,
        entity_id: id.to_owned(),
        action,
        data: Some(data),
    }
}

/// (name, is_builtin, current version id) of definition `id`.
fn definition(c: &Connection, id: &str) -> Result<(String, bool, Option<String>)> {
    c.query_row(
        "SELECT name, is_builtin, current_version_id FROM workflow_definition WHERE id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()?
    .ok_or_else(|| anyhow!("no workflow {id}"))
}

/// The draft's (id, graph), if any.
fn draft(c: &Connection, id: &str) -> Result<Option<(String, String)>> {
    Ok(c.query_row(
        "SELECT id, graph_json FROM workflow_version WHERE definition_id = ?1 AND status = 'draft'
         ORDER BY version DESC LIMIT 1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?)
}

/// The graph JSON the builder shows: the draft's, else the current version's, else the
/// newest version's.
fn shown(c: &Connection, id: &str) -> Result<(String, bool)> {
    if let Some((_, g)) = draft(c, id)? {
        return Ok((g, true));
    }
    let g: Option<String> = c
        .query_row(
            "SELECT v.graph_json FROM workflow_version v
             LEFT JOIN workflow_definition d ON d.current_version_id = v.id
             WHERE v.definition_id = ?1 ORDER BY d.id IS NULL, v.version DESC LIMIT 1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok((
        g.ok_or_else(|| anyhow!("workflow {id} has no version"))?,
        false,
    ))
}

/// `workflow.get`.
///
/// # Errors
///
/// When there is no such definition, or a read fails.
pub(crate) fn get(c: &Connection, p: &IdParams) -> Result<WorkflowView> {
    let mut view = c
        .query_row(
            "SELECT d.id, d.name, d.description, d.scope, d.scope_id, d.template_code,
               d.is_builtin, (SELECT version FROM workflow_version WHERE id = d.current_version_id)
             FROM workflow_definition d WHERE d.id = ?1",
            [&p.id],
            |r| {
                Ok(WorkflowView {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    scope: r.get(3)?,
                    scope_id: r.get(4)?,
                    template_code: r.get(5)?,
                    is_builtin: r.get(6)?,
                    current_version: r.get(7)?,
                    ..WorkflowView::default()
                })
            },
        )
        .optional()?
        .ok_or_else(|| anyhow!("no workflow {}", p.id))?;
    let mut stmt = c.prepare(
        "SELECT id, version, status, published_at FROM workflow_version
         WHERE definition_id = ?1 ORDER BY version DESC",
    )?;
    view.versions = stmt
        .query_map([&p.id], |r| {
            Ok(WorkflowVersionView {
                id: r.get(0)?,
                version: r.get(1)?,
                status: r.get(2)?,
                published_at: r.get(3)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let (graph, is_draft) = shown(c, &p.id)?;
    view.graph = serde_json::from_str(&graph)?;
    view.is_draft = is_draft;
    view.running = c.query_row(
        "SELECT count(*) FROM workspace_execution we
         JOIN execution_run er ON er.id = we.run_id AND er.status = 'running'
         JOIN workflow_version v ON v.id = we.workflow_version_id
         WHERE v.definition_id = ?1 AND we.status NOT IN ('done', 'failed', 'cancelled')",
        [&p.id],
        |r| r.get(0),
    )?;
    Ok(view)
}

/// `workflow.save`: writes the draft (a new draft version when there is none).
///
/// # Errors
///
/// A built-in template, a graph that isn't a workflow, or a write error.
pub(crate) fn save(c: &Connection, p: &WorkflowSaveParams) -> Result<(Value, Vec<Change>)> {
    let (name, builtin, _) = definition(c, &p.id)?;
    if builtin {
        bail!("{name} is a built-in template; use it to make your own copy");
    }
    let graph: WorkflowGraph = serde_json::from_value(p.graph.clone())
        .map_err(|e| anyhow!("that isn't a workflow: {e}"))?;
    let json = graph.to_json()?;
    let version = match draft(c, &p.id)? {
        Some((vid, _)) => {
            c.execute(
                "UPDATE workflow_version SET graph_json = ?2 WHERE id = ?1",
                params![vid, json],
            )?;
            c.query_row(
                "SELECT version FROM workflow_version WHERE id = ?1",
                [&vid],
                |r| r.get::<_, u32>(0),
            )?
        }
        None => {
            let next: u32 = c.query_row(
                "SELECT ifnull(max(version), 0) + 1 FROM workflow_version WHERE definition_id = ?1",
                [&p.id],
                |r| r.get(0),
            )?;
            c.execute(
                "INSERT INTO workflow_version (id, definition_id, version, status, graph_json)
                 VALUES (?1, ?2, ?3, 'draft', ?4)",
                params![
                    WorkflowVersionId::from_parts(now(), random_u128()).to_string(),
                    p.id,
                    next,
                    json
                ],
            )?;
            next
        }
    };
    let answer = json!({ "id": p.id, "name": name, "version": version, "status": "draft" });
    Ok((
        answer.clone(),
        vec![change(&p.id, "workflow.saved", answer)],
    ))
}

/// `workflow.publish`: the draft becomes the version new runs use; the one before retires.
///
/// # Errors
///
/// No draft, a graph with problems, or a write error.
pub(crate) fn publish(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let (name, _, current) = definition(c, &p.id)?;
    let (vid, json) = draft(c, &p.id)?.ok_or_else(|| anyhow!("{name} has no draft to publish"))?;
    let graph = WorkflowGraph::from_json(&json)?;
    if let Err(e) = graph.validate() {
        bail!("{name} can't be published: {e}");
    }
    let at = i64::from(now());
    c.execute(
        "UPDATE workflow_version SET status = 'published', published_at = ?2 WHERE id = ?1",
        params![vid, at],
    )?;
    if let Some(old) = current {
        c.execute(
            "UPDATE workflow_version SET status = 'retired' WHERE id = ?1 AND status = 'published'",
            [old],
        )?;
    }
    c.execute(
        "UPDATE workflow_definition SET current_version_id = ?2 WHERE id = ?1",
        params![p.id, vid],
    )?;
    let version: u32 = c.query_row(
        "SELECT version FROM workflow_version WHERE id = ?1",
        [&vid],
        |r| r.get(0),
    )?;
    let answer = json!({ "id": p.id, "name": name, "version": version, "status": "published" });
    Ok((
        answer.clone(),
        vec![change(&p.id, "workflow.published", answer)],
    ))
}

/// `workflow.discard`: drops the draft.
///
/// # Errors
///
/// No draft, or a write error.
pub(crate) fn discard(c: &Connection, p: &IdParams) -> Result<(Value, Vec<Change>)> {
    let (name, _, _) = definition(c, &p.id)?;
    let (vid, _) = draft(c, &p.id)?.ok_or_else(|| anyhow!("{name} has no draft"))?;
    c.execute("DELETE FROM workflow_version WHERE id = ?1", [vid])?;
    let answer = json!({ "id": p.id, "name": name });
    Ok((
        answer.clone(),
        vec![change(&p.id, "workflow.discarded", answer)],
    ))
}

/// `workflow.duplicate`: a new global or project definition whose draft is a copy of the
/// source's draft (or current) graph.
///
/// # Errors
///
/// No such source, a bad scope, an empty name, or a write error.
pub(crate) fn duplicate(
    c: &Connection,
    p: &WorkflowDuplicateParams,
) -> Result<(Value, Vec<Change>)> {
    let name = p.name.trim();
    if name.is_empty() {
        bail!("the copy needs a name");
    }
    let scope_id = match p.scope.as_str() {
        "global" => String::new(),
        "project" if !p.scope_id.is_empty() => p.scope_id.clone(),
        "project" => bail!("pick a project for a project workflow"),
        other => bail!("a copy is global or project, not {other:?}"),
    };
    let (description, code, builtin): (String, Option<String>, bool) = c
        .query_row(
            "SELECT description, template_code, is_builtin FROM workflow_definition WHERE id = ?1",
            [&p.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow!("no workflow {}", p.id))?;
    let (graph, _) = shown(c, &p.id)?;
    let id = WorkflowDefinitionId::from_parts(now(), random_u128()).to_string();
    c.execute(
        "INSERT INTO workflow_definition (id, scope, scope_id, name, description, template_code)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![id, p.scope, scope_id, name, description, code],
    )?;
    c.execute(
        "INSERT INTO workflow_version (id, definition_id, version, status, graph_json)
         VALUES (?1, ?2, 1, 'draft', ?3)",
        params![
            WorkflowVersionId::from_parts(now(), random_u128()).to_string(),
            id,
            graph
        ],
    )?;
    let answer = json!({ "id": id, "name": name, "from_template": builtin });
    Ok((
        answer.clone(),
        vec![change(&id, "workflow.created", answer)],
    ))
}

/// How the dry run names a node: a stage's name, or a group's members joined.
fn label(g: &WorkflowGraph, node: &str) -> String {
    if let Some(group) = g.parallel.iter().find(|x| x.key == node) {
        return group
            .stages
            .iter()
            .map(|k| label(g, k))
            .collect::<Vec<_>>()
            .join(" + ");
    }
    g.stages
        .iter()
        .find(|s| s.key == node)
        .map_or_else(|| node.to_owned(), |s| s.name.clone())
}

/// Walks from `start` with every stage passing, at most 40 nodes.
fn walk(g: &WorkflowGraph, start: Option<String>, out: &mut Vec<String>) {
    let mut node = start;
    while let Some(n) = node.filter(|n| n != END) {
        if out.len() >= 40 {
            out.push("… (stops after 40 stages)".to_owned());
            return;
        }
        out.push(label(g, &n));
        node = g.next(&n, &Condition::Pass);
    }
    out.push("Done".to_owned());
}

/// `workflow.dry_run`: the stages a sample task goes through when every stage passes, and
/// when the first stage that can fail does so once. Read only.
///
/// # Errors
///
/// No such definition, or a graph that doesn't parse.
pub(crate) fn dry_run(c: &Connection, p: &IdParams) -> Result<DryRun> {
    let (json, _) = shown(c, &p.id)?;
    let g = WorkflowGraph::from_json(&json)?;
    let problems: Vec<String> = g.problems().iter().map(ToString::to_string).collect();
    let mut out = DryRun {
        problems,
        ..DryRun::default()
    };
    let nodes = g.nodes();
    walk(&g, nodes.first().cloned(), &mut out.happy);
    // The first node with a fail edge or retries fails once.
    let failing = nodes.iter().find(|n| {
        g.next(n, &Condition::Fail).is_some()
            || g.stages.iter().any(|s| &s.key == *n && s.max_retries > 0)
    });
    match failing {
        Some(f) => {
            for n in &nodes {
                if n == f {
                    break;
                }
                out.with_failure.push(label(&g, n));
            }
            out.with_failure.push(format!("{} fails", label(&g, f)));
            match g.next(f, &Condition::Fail) {
                Some(to) if to == END => out.with_failure.push("Done".to_owned()),
                Some(to) => walk(&g, Some(to), &mut out.with_failure),
                None => walk(&g, Some(f.clone()), &mut out.with_failure),
            }
        }
        None => {
            if let Some(first) = nodes.first() {
                out.with_failure.push(format!("{} fails", label(&g, first)));
            }
            out.with_failure
                .push("Blocked: no fail path or retries".to_owned());
        }
    }
    Ok(out)
}
