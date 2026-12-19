//! Step 10.1: workflow resolution, one task workspace at a time, through every level; task
//! overrides are private copies that never touch shared rows.

#![allow(clippy::unwrap_used, clippy::expect_used, missing_docs)]

use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{Connection, params};
use tako_core::ids::{
    ProjectId, TaskId, TaskSourceId, TaskTypeId, TaskWorkspaceId, WorkModeId, WorkflowDefinitionId,
    WorkflowMappingId, WorkflowVersionId, WorkspaceId,
};
use tako_core::status::{
    ProjectStatus, ResolutionLevel, TaskStatus, WorkflowMappingLevel, WorkflowScope,
    WorkflowVersionStatus,
};
use tako_core::workflow::templates;
use tako_core::{TaskKey, UnixMs};
use tako_db::repo::project::Project;
use tako_db::repo::task::{self, Task};
use tako_db::repo::workflow::{WorkflowDefinition, WorkflowMapping, WorkflowVersion};
use tako_db::repo::{self};
use tako_db::resolve::{self, Resolved};
use tako_db::seed::{self, flow};

static NEXT: AtomicU64 = AtomicU64::new(1);

macro_rules! new_id {
    ($ty:ty) => {
        <$ty>::from_parts(
            UnixMs::from_millis(1_800_000_000_000),
            u128::from(NEXT.fetch_add(1, Ordering::Relaxed)),
        )
    };
}

struct F {
    _dir: tempfile::TempDir,
    c: Connection,
    project: ProjectId,
    workspaces: [WorkspaceId; 2],
    task: TaskId,
    tws: [TaskWorkspaceId; 2],
    feature: TaskTypeId,
    source: TaskSourceId,
}

fn fixture() -> F {
    let dir = tempfile::tempdir().unwrap();
    let c = tako_db::open(&dir.path().join("tako.db")).unwrap();
    seed::seed_builtins(&c).unwrap();
    let project = repo::insert(
        &c,
        new_id!(ProjectId),
        &Project {
            name: "Shop".to_owned(),
            key_prefix: "SHOP".parse().unwrap(),
            description: None,
            status: ProjectStatus::Backlog,
            lead_agent_id: None,
            next_task_no: 1,
            archived_at: None,
        },
    )
    .unwrap()
    .id;
    let workspaces = [new_id!(WorkspaceId), new_id!(WorkspaceId)];
    for (ws, code) in workspaces.iter().zip(["be", "fe"]) {
        c.execute(
            "INSERT INTO workspace (id, project_id, name, short_code, color, description, path, \
             default_branch) VALUES (?1, ?2, ?3, ?3, '#123456', 'x', ?4, 'main')",
            params![
                ws.to_string(),
                project.to_string(),
                code,
                format!("/r/{code}")
            ],
        )
        .unwrap();
    }
    let mode: WorkModeId = c
        .query_row(
            "SELECT id FROM work_mode WHERE project_id IS NULL AND code = 'standard'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
        .parse()
        .unwrap();
    let task = task::insert(&c, new_id!(TaskId), project, |key: TaskKey| Task {
        project_id: project,
        branch_name: format!("tako/{key}"),
        key,
        title: "Auth".to_owned(),
        description: None,
        goal: None,
        scope: None,
        acceptance_criteria: None,
        definition_of_done: None,
        risks: None,
        status: TaskStatus::Backlog,
        blocked_reason: None,
        priority: 2,
        work_mode_id: mode,
        lead_agent_id: None,
        iteration: 1,
        parent_task_id: None,
        created_by_agent_id: None,
        queued_at: None,
        due_at: None,
        started_at: None,
        completed_at: None,
        plan_approval: None,
    })
    .unwrap()
    .id;
    let tws = [new_id!(TaskWorkspaceId), new_id!(TaskWorkspaceId)];
    for (tw, ws) in tws.iter().zip(workspaces) {
        c.execute(
            "INSERT INTO task_workspace (id, task_id, workspace_id, branch, base_commit, \
             worktree_mode) VALUES (?1, ?2, ?3, 'b', 'abc', 'own')",
            params![tw.to_string(), task.to_string(), ws.to_string()],
        )
        .unwrap();
    }
    let feature: TaskTypeId = c
        .query_row(
            "SELECT id FROM task_type WHERE project_id IS NULL AND code = 'feature'",
            [],
            |r| r.get::<_, String>(0),
        )
        .unwrap()
        .parse()
        .unwrap();
    let source = tako_db::repo::task_source::manual(&c, project)
        .unwrap()
        .unwrap()
        .id;
    c.execute(
        "UPDATE task SET source_id = ?1 WHERE id = ?2",
        [source.to_string(), task.to_string()],
    )
    .unwrap();
    F {
        _dir: dir,
        c,
        project,
        workspaces,
        task,
        tws,
        feature,
        source,
    }
}

/// A definition with one version, published or still a draft.
fn workflow(
    c: &Connection,
    name: &str,
    published: bool,
) -> (WorkflowDefinitionId, WorkflowVersionId) {
    let def = repo::insert(
        c,
        new_id!(WorkflowDefinitionId),
        &WorkflowDefinition {
            scope: WorkflowScope::Global,
            scope_id: String::new(),
            name: name.to_owned(),
            description: String::new(),
            template_code: None,
            current_version_id: None,
            is_builtin: false,
            archived_at: None,
        },
    )
    .unwrap()
    .id;
    let version = repo::insert(
        c,
        new_id!(WorkflowVersionId),
        &WorkflowVersion {
            definition_id: def,
            version: 1,
            status: if published {
                WorkflowVersionStatus::Published
            } else {
                WorkflowVersionStatus::Draft
            },
            graph_json: templates::quick().to_json().unwrap(),
            published_at: published.then_some(UnixMs::from_millis(1)),
        },
    )
    .unwrap()
    .id;
    c.execute(
        "UPDATE workflow_definition SET current_version_id = ?1 WHERE id = ?2",
        [version.to_string(), def.to_string()],
    )
    .unwrap();
    (def, version)
}

fn map(
    c: &Connection,
    level: WorkflowMappingLevel,
    scope: String,
    ty: TaskTypeId,
    def: WorkflowDefinitionId,
) {
    repo::insert(
        c,
        new_id!(WorkflowMappingId),
        &WorkflowMapping {
            level,
            scope_id: scope,
            task_type_id: ty,
            workflow_definition_id: def,
        },
    )
    .unwrap();
}

fn set_type(f: &F, ty: Option<TaskTypeId>) {
    f.c.execute(
        "UPDATE task SET task_type_id = ?1 WHERE id = ?2",
        params![ty.map(|t| t.to_string()), f.task.to_string()],
    )
    .unwrap();
}

fn got(f: &F, tw: usize) -> Resolved {
    resolve::resolve(&f.c, f.tws[tw]).unwrap().unwrap()
}

fn level(f: &F, tw: usize) -> (ResolutionLevel, WorkflowDefinitionId) {
    let r = got(f, tw);
    (r.level, r.definition_id)
}

#[test]
fn every_level_wins_over_the_ones_below_it() {
    let f = fixture();
    let c = &f.c;
    // No type: only the source default, the override and the fallback can apply.
    set_type(&f, None);
    assert_eq!(
        level(&f, 0),
        (
            ResolutionLevel::Fallback,
            flow::definition_id(templates::GENERIC)
        )
    );
    assert_eq!(got(&f, 0).version_id, flow::version_id(templates::GENERIC));

    // 6: the type's global default (Feature → Standard).
    set_type(&f, Some(f.feature));
    assert_eq!(
        level(&f, 0),
        (ResolutionLevel::Global, flow::definition_id("standard"))
    );

    // 5: the project's default for the type.
    let (project_def, _) = workflow(c, "Project", true);
    map(
        c,
        WorkflowMappingLevel::Project,
        f.project.to_string(),
        f.feature,
        project_def,
    );
    assert_eq!(level(&f, 0), (ResolutionLevel::Project, project_def));

    // 4: the workspace's own default, for Backend only.
    let (ws_def, _) = workflow(c, "Backend default", true);
    map(
        c,
        WorkflowMappingLevel::Workspace,
        f.workspaces[0].to_string(),
        f.feature,
        ws_def,
    );
    assert_eq!(level(&f, 0), (ResolutionLevel::Workspace, ws_def));
    // Frontend resolves on its own and still gets the project's.
    assert_eq!(level(&f, 1), (ResolutionLevel::Project, project_def));

    // 3: the project's mapping for Backend and the type.
    let (pw_def, _) = workflow(c, "Project for Backend", true);
    map(
        c,
        WorkflowMappingLevel::ProjectWorkspace,
        f.workspaces[0].to_string(),
        f.feature,
        pw_def,
    );
    assert_eq!(level(&f, 0), (ResolutionLevel::ProjectWorkspace, pw_def));

    // 2: the source's default workflow, then its mapping for the type.
    let (source_default, _) = workflow(c, "Source default", true);
    c.execute(
        "UPDATE task_source SET default_workflow_id = ?1 WHERE id = ?2",
        [source_default.to_string(), f.source.to_string()],
    )
    .unwrap();
    assert_eq!(level(&f, 0), (ResolutionLevel::Source, source_default));
    assert_eq!(level(&f, 1), (ResolutionLevel::Source, source_default));
    let (source_typed, _) = workflow(c, "Source for features", true);
    map(
        c,
        WorkflowMappingLevel::Source,
        f.source.to_string(),
        f.feature,
        source_typed,
    );
    assert_eq!(level(&f, 0), (ResolutionLevel::Source, source_typed));

    // 1: the task's own override for Backend; Frontend keeps the source's.
    let (task_def, _) = workflow(c, "Just this task", true);
    c.execute(
        "UPDATE task_workspace SET workflow_override_id = ?1 WHERE id = ?2",
        [task_def.to_string(), f.tws[0].to_string()],
    )
    .unwrap();
    assert_eq!(level(&f, 0), (ResolutionLevel::Task, task_def));
    assert_eq!(level(&f, 1), (ResolutionLevel::Source, source_typed));

    // Without a type, the typed levels drop out but the override and source default stay.
    set_type(&f, None);
    assert_eq!(level(&f, 0), (ResolutionLevel::Task, task_def));
    assert_eq!(level(&f, 1), (ResolutionLevel::Source, source_default));
}

#[test]
fn unusable_workflows_are_skipped() {
    let f = fixture();
    let c = &f.c;
    set_type(&f, Some(f.feature));
    // A draft-only workflow at the project level is passed over.
    let (draft, _) = workflow(c, "Draft", false);
    map(
        c,
        WorkflowMappingLevel::Project,
        f.project.to_string(),
        f.feature,
        draft,
    );
    assert_eq!(level(&f, 0).0, ResolutionLevel::Global);
    // So is an archived one at the workspace level.
    let (archived, _) = workflow(c, "Old", true);
    map(
        c,
        WorkflowMappingLevel::Workspace,
        f.workspaces[0].to_string(),
        f.feature,
        archived,
    );
    c.execute(
        "UPDATE workflow_definition SET archived_at = 1 WHERE id = ?1",
        [archived.to_string()],
    )
    .unwrap();
    assert_eq!(level(&f, 0).0, ResolutionLevel::Global);
    // A retired current version is not used for new runs either.
    let (retired, version) = workflow(c, "Retired", true);
    map(
        c,
        WorkflowMappingLevel::ProjectWorkspace,
        f.workspaces[0].to_string(),
        f.feature,
        retired,
    );
    assert_eq!(level(&f, 0), (ResolutionLevel::ProjectWorkspace, retired));
    c.execute(
        "UPDATE workflow_version SET status = 'retired' WHERE id = ?1",
        [version.to_string()],
    )
    .unwrap();
    assert_eq!(level(&f, 0).0, ResolutionLevel::Global);
    // A missing task workspace resolves to nothing.
    assert_eq!(resolve::resolve(c, new_id!(TaskWorkspaceId)).unwrap(), None);
}

/// Every shared workflow row, as text, to compare before and after.
fn shared_rows(c: &Connection) -> Vec<String> {
    let mut stmt = c
        .prepare(
            "SELECT d.id || d.scope || d.name || ifnull(d.current_version_id, '') || \
             d.updated_at || '|' || ifnull(group_concat(v.id || v.status || v.graph_json || \
             v.updated_at), '') FROM workflow_definition d \
             LEFT JOIN workflow_version v ON v.definition_id = d.id \
             WHERE d.scope <> 'task' GROUP BY d.id ORDER BY d.id",
        )
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn task_overrides_never_touch_shared_rows() {
    let f = fixture();
    let c = &f.c;
    set_type(&f, Some(f.feature));
    let before = shared_rows(c);
    let shared = got(&f, 0);
    assert_eq!(shared.level, ResolutionLevel::Global);

    let mut graph = templates::standard();
    graph.stages.retain(|s| s.key != "validate");
    let json = graph.to_json().unwrap();
    let ids = (new_id!(WorkflowDefinitionId), new_id!(WorkflowVersionId));
    let private = resolve::override_for_task(
        c,
        f.tws[0],
        &json,
        "Auth, Backend",
        ids,
        UnixMs::from_millis(5),
    )
    .unwrap();
    assert_eq!(private, ids.0);
    let r = got(&f, 0);
    assert_eq!(
        (r.level, r.definition_id, r.version_id),
        (ResolutionLevel::Task, ids.0, ids.1)
    );
    // Frontend and the shared definition are as they were.
    assert_eq!(got(&f, 1), shared);
    assert_eq!(shared_rows(c), before);

    // A second edit adds version 2 to the same private definition.
    let v2 = new_id!(WorkflowVersionId);
    let again = resolve::override_for_task(
        c,
        f.tws[0],
        &templates::tdd().to_json().unwrap(),
        "ignored",
        (new_id!(WorkflowDefinitionId), v2),
        UnixMs::from_millis(6),
    )
    .unwrap();
    assert_eq!(again, ids.0);
    let latest: tako_db::Record<WorkflowVersion> = repo::get(c, v2).unwrap().unwrap();
    assert_eq!(latest.data.version, 2);
    assert_eq!(latest.data.definition_id, ids.0);
    assert_eq!(got(&f, 0).version_id, v2);
    // Version 1 is still there, unchanged, for any run that snapshotted it.
    let first: tako_db::Record<WorkflowVersion> = repo::get(c, ids.1).unwrap().unwrap();
    assert_eq!(first.data.graph_json, json);

    // An override pointing at a shared definition is copied, not edited.
    c.execute(
        "UPDATE task_workspace SET workflow_override_id = ?1 WHERE id = ?2",
        [flow::definition_id("tdd").to_string(), f.tws[1].to_string()],
    )
    .unwrap();
    let copy_ids = (new_id!(WorkflowDefinitionId), new_id!(WorkflowVersionId));
    let copy = resolve::override_for_task(
        c,
        f.tws[1],
        &json,
        "Auth, Frontend",
        copy_ids,
        UnixMs::from_millis(7),
    )
    .unwrap();
    assert_eq!(copy, copy_ids.0);
    assert_eq!(shared_rows(c), before);

    // Reset: the Override chip's Backspace goes back to the inherited level.
    assert!(resolve::clear_override(c, f.tws[0]).unwrap());
    assert_eq!(got(&f, 0), shared);
}
