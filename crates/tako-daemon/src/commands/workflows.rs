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
use tako_core::workflow::{Condition, DOC_FORMAT, END, Graph, Profile, WorkflowDoc, WorkflowGraph};
use tako_proto::setup::{
    DryRun, IdParams, WorkflowDryRunParams, WorkflowDuplicateParams, WorkflowSaveParams,
    WorkflowVersionView, WorkflowView,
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

/// Whether stored graph JSON is a format 2 document (a graph per profile).
fn is_doc(json: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Probe {
        format: u32,
    }
    serde_json::from_str::<Probe>(json).is_ok_and(|p| p.format == DOC_FORMAT)
}

/// The names of the workflows whose draft or current version has a graph `pick` says yes to,
/// in any profile. Archived workflows and versions no new run uses don't count.
///
/// # Errors
///
/// A database error. A graph that doesn't parse names nothing.
pub(crate) fn naming(c: &Connection, pick: impl Fn(&Graph) -> bool) -> Result<Vec<String>> {
    let mut stmt = c.prepare(
        "SELECT DISTINCT d.name, v.graph_json FROM workflow_version v
         JOIN workflow_definition d ON d.id = v.definition_id
         WHERE d.archived_at IS NULL AND (v.status = 'draft' OR v.id = d.current_version_id)
         ORDER BY d.name",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut names: Vec<String> = Vec::new();
    for (name, json) in rows {
        let Ok(doc) = WorkflowDoc::from_json(&json) else {
            continue;
        };
        let hit = Profile::ALL
            .into_iter()
            .filter_map(|p| doc.own(p))
            .any(&pick);
        if hit && !names.contains(&name) {
            names.push(name);
        }
    }
    Ok(names)
}

/// What stops `doc` being published: tako-core's rules for each of its graphs, then the ones
/// that need the database: every role and every stage type of your own it names exists and
/// isn't archived. Empty when it can be published.
///
/// # Errors
///
/// A database error.
pub(crate) fn doc_problems(c: &Connection, doc: &WorkflowDoc) -> Result<Vec<String>> {
    let mut out: Vec<String> = doc.problems().iter().map(ToString::to_string).collect();
    for profile in Profile::ALL {
        let Some(g) = doc.own(profile) else {
            continue;
        };
        for role in g.roles() {
            if tako_core::workflow::doc::is_role(role) && !tako_db::repo::role::is_live(c, role)? {
                out.push(format!(
                    "{} graph: there is no role {role:?}; add it in Roles or pick another",
                    profile.title()
                ));
            }
        }
        for kind in g.kinds() {
            if !tako_db::repo::role::stage_type_is_live(c, kind)? {
                out.push(format!(
                    "{} graph: there is no stage type {kind:?}; add it in Stage types or pick another",
                    profile.title()
                ));
            }
        }
    }
    Ok(out)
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
    view.doc = serde_json::to_value(WorkflowDoc::from_json(&graph)?)?;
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
    // A format 2 document is stored as one; a format 1 graph stays as it is and is read as a
    // document with one graph for every profile.
    let json = if p.graph.get("format").and_then(Value::as_u64) == Some(u64::from(DOC_FORMAT)) {
        let doc: WorkflowDoc = serde_json::from_value(p.graph.clone())
            .map_err(|e| anyhow!("that isn't a workflow: {e}"))?;
        doc.to_json()?
    } else {
        let graph: WorkflowGraph = serde_json::from_value(p.graph.clone())
            .map_err(|e| anyhow!("that isn't a workflow: {e}"))?;
        graph.to_json()?
    };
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
    if is_doc(&json) {
        let problems = doc_problems(c, &WorkflowDoc::from_json(&json)?)?;
        if let Some(first) = problems.first() {
            let more = match problems.len() - 1 {
                0 => String::new(),
                n => format!(" (and {n} more)"),
            };
            bail!("{name} can't be published: {first}{more}");
        }
        // The orchestrator still walks format 1 graphs; step 3 of the workflow plan teaches
        // it format 2 and takes this out.
        bail!("{name} has a graph per profile, which this version of Tako can't run yet");
    }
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

/// Walks `g` from `start` with every node passing, at most 40 nodes.
fn walk_doc(g: &Graph, start: Option<&str>, out: &mut Vec<String>) {
    let mut node = start;
    while let Some(n) = node.filter(|n| *n != END) {
        if out.len() >= 40 {
            out.push("… (stops after 40 stages)".to_owned());
            return;
        }
        out.push(g.node_name(n));
        node = g.next(n, &Condition::Pass).map(|e| e.to.as_str());
    }
    out.push("Done".to_owned());
}

/// The dry run of one profile's graph of a format 2 document.
fn dry_run_doc(g: &Graph, problems: Vec<String>) -> DryRun {
    let mut out = DryRun {
        problems,
        ..DryRun::default()
    };
    walk_doc(g, g.start(), &mut out.happy);
    let nodes = g.nodes();
    // The first node with a fail edge or retries fails once.
    let failing = nodes.iter().find(|n| {
        g.next(n, &Condition::Fail).is_some() || g.members(n).iter().any(|s| s.max_retries > 0)
    });
    match failing {
        Some(f) => {
            for n in &nodes {
                if n == f {
                    break;
                }
                out.with_failure.push(g.node_name(n));
            }
            out.with_failure.push(format!("{} fails", g.node_name(f)));
            match g.next(f, &Condition::Fail).map(|e| e.to.as_str()) {
                Some(END) => out.with_failure.push("Done".to_owned()),
                Some(to) => walk_doc(g, Some(to), &mut out.with_failure),
                None => walk_doc(g, Some(f), &mut out.with_failure),
            }
        }
        None => {
            if let Some(first) = nodes.first() {
                out.with_failure
                    .push(format!("{} fails", g.node_name(first)));
            }
            out.with_failure
                .push("Blocked: no fail path or retries".to_owned());
        }
    }
    out
}

/// `workflow.dry_run`: the stages a sample task goes through when every stage passes, and
/// when the first stage that can fail does so once. Read only.
///
/// # Errors
///
/// No such definition, or a graph that doesn't parse.
pub(crate) fn dry_run(c: &Connection, p: &WorkflowDryRunParams) -> Result<DryRun> {
    let (json, _) = shown(c, &p.id)?;
    let profile: Profile = match p.profile.as_deref() {
        None | Some("") => Profile::Balanced,
        Some(name) => name
            .parse()
            .map_err(|_| anyhow!("no profile {name:?}: use economy, balanced or performance"))?,
    };
    if is_doc(&json) {
        let doc = WorkflowDoc::from_json(&json)?;
        return Ok(dry_run_doc(doc.graph_for(profile), doc_problems(c, &doc)?));
    }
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
