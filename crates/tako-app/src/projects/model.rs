//! The Projects screen's pure parts: the list and detail drawn from takod's setup rows, and the
//! forms (new project, edit project, add workspace, verify command) with their checks.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use tako_core::{KeyPrefix, ShortCode};
use tako_proto::setup::{
    CreateParams, IdParams, SettingSetParams, UpdateParams, WorkspaceAddParams,
};

use tako_proto::setup::{SummarySession, SummaryTask};

use crate::connection::SetupCall;
use crate::store::Setup;

/// The roles a project picks default agents for (the lead is the project's own column).
pub(crate) const ROLES: [(&str, &str); 3] = [
    ("developer", "Developer"),
    ("tester", "Tester"),
    ("reviewer", "Reviewer"),
];

/// The agents that write a project's tasks: the setting that names one, its label and the
/// built-in agent used when it is empty.
pub(crate) const WRITERS: [(&str, &str, &str); 2] = [
    ("task.writer", "Writes tasks", "writer"),
    ("task.analyst", "Asks about goals", "analyst"),
];

/// The agent rows after the lead's.
pub(crate) const ROWS: usize = ROLES.len() + WRITERS.len();

/// The workspace colours the cards offer (takod hands them out in this order too).
pub(crate) const WS_COLOURS: [&str; 8] = [
    "#3fcad8", "#c892ff", "#34d158", "#ffa424", "#64aeff", "#ff6259", "#f4769f", "#8e8e96",
];

/// What `verify.command` is when nothing sets it (tako-config's default): Tako finds it in the
/// repository.
pub(crate) const DEFAULT_VERIFY: &str = "";

/// What `automation.max_parallel_tasks` is when nothing sets it.
const DEFAULT_PARALLEL: u32 = 2;

fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn live(v: &Value) -> bool {
    v.get("archived_at").is_none_or(Value::is_null)
}

/// A project in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ListRow {
    /// Its id.
    pub(crate) id: String,
    /// Its name.
    pub(crate) name: String,
    /// Its key prefix.
    pub(crate) key: String,
    /// How many workspaces it has.
    pub(crate) workspaces: usize,
    /// Archived.
    pub(crate) archived: bool,
}

/// The projects in takod's order; archived ones only when asked for.
pub(crate) fn list(setup: &Setup, archived: bool) -> Vec<ListRow> {
    setup
        .projects
        .iter()
        .filter(|p| archived || live(p))
        .map(|p| {
            let id = text(p, "id");
            ListRow {
                workspaces: setup
                    .workspaces
                    .iter()
                    .filter(|w| text(w, "project_id") == id && text(w, "status") != "archived")
                    .count(),
                name: text(p, "name"),
                key: text(p, "key_prefix"),
                archived: !live(p),
                id,
            }
        })
        .collect()
}

/// Where a project's work stands: its tasks, each counted once, and its agents at work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    /// Waiting for your answer or approval.
    pub(crate) you: usize,
    /// Being worked on.
    pub(crate) running: usize,
    /// Blocked.
    pub(crate) blocked: usize,
    /// Ready, waiting for a slot.
    pub(crate) queued: usize,
    /// Not planned yet (the Inbox and the Backlog).
    pub(crate) backlog: usize,
    /// Done.
    pub(crate) done: usize,
    /// Agent sessions working now (an idle one isn't).
    pub(crate) agents: usize,
}

impl Progress {
    /// Every task counted.
    pub(crate) fn total(&self) -> usize {
        self.you + self.running + self.blocked + self.queued + self.backlog + self.done
    }
}

/// `project`'s progress, from the board and the dashboard's sessions.
pub(crate) fn progress(
    project: &str,
    tasks: &[SummaryTask],
    sessions: &[SummarySession],
) -> Progress {
    let mut p = Progress {
        agents: sessions
            .iter()
            .filter(|s| s.project_id == project)
            .filter(|s| matches!(s.status.as_str(), "starting" | "running"))
            .count(),
        ..Progress::default()
    };
    for t in tasks.iter().filter(|t| t.project_id == project) {
        let slot = match t.lifecycle.as_str() {
            "done" => &mut p.done,
            "archived" => continue,
            // What waits for you comes first: nothing else moves it on.
            _ if t.pending > 0 || t.needs_answer => &mut p.you,
            "awaiting_approval" => &mut p.you,
            "in_progress" => &mut p.running,
            "blocked" => &mut p.blocked,
            "ready" => &mut p.queued,
            _ => &mut p.backlog,
        };
        *slot += 1;
    }
    p
}

/// An agent a project can pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AgentPick {
    /// Its id.
    pub(crate) id: String,
    /// Display name.
    pub(crate) name: String,
    /// Its standing role (`developer`).
    pub(crate) role: String,
    /// Its code name (`nova`), as in session handles.
    pub(crate) code: String,
    /// Which built-in agent it is (`writer`), empty for your own.
    pub(crate) builtin: String,
}

/// A workspace card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkspaceCard {
    /// Its id.
    pub(crate) id: String,
    /// Display name.
    pub(crate) name: String,
    /// Short code (`be`).
    pub(crate) short_code: String,
    /// Hex colour.
    pub(crate) color: String,
    /// The main checkout.
    pub(crate) path: String,
    /// The branch tasks start from.
    pub(crate) branch: String,
    /// What must pass before merge.
    pub(crate) verify: String,
    /// Whether the workspace sets its own verify command.
    pub(crate) verify_own: bool,
    /// What the Writer reads.
    pub(crate) about: String,
    /// `active`, `missing` or `archived`.
    pub(crate) status: String,
    /// The flow's per-workspace settings (step 11.7): field, value as shown, and whether the
    /// workspace sets it itself (else it is inherited).
    pub(crate) extra: Vec<(Field, String, bool)>,
    /// Workflows the workspace sets per task type: (type name, workflow name).
    pub(crate) workflows: Vec<(String, String)>,
}

/// The workspace sheet's flow settings: field and setting key (takod's schema defaults are all
/// empty text).
pub(crate) const EXTRA: [(Field, &str); 3] = [
    (Field::TargetBranch, "delivery.target_branch"),
    (Field::Health, "delivery.health_command"),
    (Field::Deploy, "delivery.deploy_command"),
];

/// A setting value as the sheet shows it: text, or a list joined with commas.
fn shown(v: &Value) -> String {
    match v {
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// One role's default agents, in the order they are tried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RoleRow {
    /// The role's code.
    pub(crate) role: &'static str,
    /// Its label.
    pub(crate) label: &'static str,
    /// (role default row id, agent id), in `sort` order.
    pub(crate) chosen: Vec<(String, String)>,
    /// The agents the row offers: those with this standing role first, then the rest.
    pub(crate) offered: Vec<AgentPick>,
}

/// Everything the detail shows of one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Detail {
    /// Its id.
    pub(crate) id: String,
    /// Display name.
    pub(crate) name: String,
    /// Archived.
    pub(crate) archived: bool,
    /// Key prefix.
    pub(crate) key: String,
    /// What agents should know.
    pub(crate) description: String,
    /// The lead agent's id.
    pub(crate) lead: Option<String>,
    /// Tasks at once.
    pub(crate) parallel: u32,
    /// Its workspaces that aren't archived.
    pub(crate) workspaces: Vec<WorkspaceCard>,
    /// Active agents, for the lead row.
    pub(crate) agents: Vec<AgentPick>,
    /// The role rows.
    pub(crate) roles: Vec<RoleRow>,
}

impl Detail {
    /// The placeholder the details view shows while a new project is filled in (empty id).
    pub(crate) fn blank() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            archived: false,
            key: String::new(),
            description: String::new(),
            lead: None,
            parallel: 1,
            workspaces: vec![],
            agents: vec![],
            roles: vec![],
        }
    }
}

/// A setting's value at a scope, from its row's `value_json`.
fn setting(setup: &Setup, key: &str, scope: &str, scope_id: Option<&str>) -> Option<Value> {
    setup
        .settings
        .iter()
        .find(|s| {
            // Global rows carry an empty scope id.
            text(s, "key") == key
                && text(s, "scope") == scope
                && (scope_id.is_none() || s.get("scope_id").and_then(Value::as_str) == scope_id)
        })
        .and_then(|s| match s.get("value_json") {
            Some(Value::String(raw)) => serde_json::from_str(raw).ok(),
            other => other.cloned(),
        })
}

/// The detail of project `id`, when it exists.
#[cfg(test)]
pub(crate) fn detail(setup: &Setup, id: &str) -> Option<Detail> {
    detail_with(setup, id, false)
}

/// As [`detail`], with the archived workspaces too when `archived`.
pub(crate) fn detail_with(setup: &Setup, id: &str, archived: bool) -> Option<Detail> {
    let p = setup.projects.iter().find(|p| text(p, "id") == id)?;
    let everyone: Vec<AgentPick> = setup
        .agents
        .iter()
        .filter(|a| text(a, "status") != "retired")
        .map(|a| AgentPick {
            id: text(a, "id"),
            name: text(a, "name"),
            role: text(a, "role"),
            code: text(a, "code_name"),
            builtin: text(a, "builtin"),
        })
        .collect();
    // The Writer and the Analyst only write tasks.
    let (writers, mut agents): (Vec<AgentPick>, Vec<AgentPick>) = everyone
        .into_iter()
        .partition(|a| matches!(a.builtin.as_str(), "writer" | "analyst"));
    // The lead row offers planners first.
    agents.sort_by_key(|a| a.role != "planner");
    let parallel = setting(setup, "automation.max_parallel_tasks", "project", Some(id))
        .or_else(|| setting(setup, "automation.max_parallel_tasks", "global", None))
        .and_then(|v| v.as_u64())
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(DEFAULT_PARALLEL);
    let global_verify = setting(setup, "verify.command", "global", None)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| DEFAULT_VERIFY.to_owned());
    let workspaces = setup
        .workspaces
        .iter()
        .filter(|w| text(w, "project_id") == id)
        .filter(|w| archived || text(w, "status") != "archived")
        .map(|w| {
            let wid = text(w, "id");
            let own = setting(setup, "verify.command", "workspace", Some(&wid))
                .and_then(|v| v.as_str().map(str::to_owned));
            let extra = EXTRA
                .iter()
                .map(|(field, key)| {
                    let mine = setting(setup, key, "workspace", Some(&wid));
                    let value = mine
                        .clone()
                        .or_else(|| setting(setup, key, "project", Some(id)))
                        .or_else(|| setting(setup, key, "global", None))
                        .unwrap_or(Value::Null);
                    (*field, shown(&value), mine.is_some())
                })
                .collect();
            let workflows = setup
                .mappings
                .iter()
                .filter(|m| text(m, "level") == "workspace" && text(m, "scope_id") == wid)
                .map(|m| {
                    let name_of = |rows: &[Value], id: String| {
                        rows.iter()
                            .find(|r| text(r, "id") == id)
                            .map_or_else(|| "?".to_owned(), |r| text(r, "name"))
                    };
                    (
                        name_of(&setup.task_types, text(m, "task_type_id")),
                        name_of(&setup.workflows, text(m, "workflow_definition_id")),
                    )
                })
                .collect();
            WorkspaceCard {
                name: text(w, "name"),
                short_code: text(w, "short_code"),
                color: text(w, "color"),
                path: text(w, "path"),
                branch: text(w, "default_branch"),
                verify_own: own.is_some(),
                verify: own.unwrap_or_else(|| global_verify.clone()),
                about: text(w, "description"),
                status: text(w, "status"),
                extra,
                workflows,
                id: wid,
            }
        })
        .collect();
    let mut roles: Vec<RoleRow> = ROLES
        .iter()
        .map(|&(role, label)| {
            let mut rows: Vec<&Value> = setup
                .role_defaults
                .iter()
                .filter(|r| {
                    text(r, "project_id") == id
                        && text(r, "role") == role
                        && r.get("workspace_id").is_none_or(Value::is_null)
                })
                .collect();
            rows.sort_by_key(|r| r.get("sort").and_then(Value::as_i64).unwrap_or_default());
            let mut offered: Vec<AgentPick> =
                agents.iter().filter(|a| a.role == role).cloned().collect();
            offered.extend(agents.iter().filter(|a| a.role != role).cloned());
            RoleRow {
                role,
                label,
                chosen: rows
                    .iter()
                    .map(|r| (text(r, "id"), text(r, "agent_id")))
                    .collect(),
                offered,
            }
        })
        .collect();
    roles.extend(WRITERS.iter().map(|&(key, label, builtin)| {
        let named = setting(setup, key, "project", Some(id))
            .or_else(|| setting(setup, key, "global", None))
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let mut offered: Vec<AgentPick> = writers
            .iter()
            .chain(agents.iter())
            .filter(|a| a.builtin == builtin || !matches!(a.builtin.as_str(), "writer" | "analyst"))
            .cloned()
            .collect();
        offered.sort_by_key(|a| a.builtin != builtin);
        let chosen = offered
            .iter()
            .find(|a| a.code == named)
            .or_else(|| offered.iter().find(|a| a.builtin == builtin))
            .map(|a| (key.to_owned(), a.id.clone()))
            .into_iter()
            .collect();
        RoleRow {
            role: key,
            label,
            chosen,
            offered,
        }
    }));
    Some(Detail {
        archived: !live(p),
        id: id.to_owned(),
        name: text(p, "name"),
        key: text(p, "key_prefix"),
        description: text(p, "description"),
        lead: p
            .get("lead_agent_id")
            .and_then(Value::as_str)
            .map(str::to_owned),
        parallel,
        workspaces,
        agents,
        roles,
    })
}

/// A role chip's click: adds the agent last in the order, or takes it out.
pub(crate) fn toggle_role(detail: &Detail, role: usize, agent: &str) -> Option<SetupCall> {
    let row = detail.roles.get(role)?;
    if let Some((key, _, builtin)) = WRITERS.iter().find(|(key, _, _)| *key == row.role) {
        // One agent writes; picking the built-in one clears the setting.
        let a = row.offered.iter().find(|a| a.id == agent)?;
        let code = if a.builtin == *builtin {
            ""
        } else {
            a.code.as_str()
        };
        return Some(SetupCall::SetSetting(SettingSetParams {
            key: (*key).to_owned(),
            scope: "project".into(),
            scope_id: Some(detail.id.clone()),
            value: json!(code),
        }));
    }
    if let Some((row_id, _)) = row.chosen.iter().find(|(_, a)| a == agent) {
        return Some(SetupCall::RemoveRole(IdParams { id: row_id.clone() }));
    }
    let mut fields = Map::new();
    fields.insert("project_id".into(), json!(detail.id));
    fields.insert("role".into(), json!(row.role));
    fields.insert("agent_id".into(), json!(agent));
    fields.insert("sort".into(), json!(row.chosen.len()));
    Some(SetupCall::SetRole(CreateParams { fields }))
}

/// A project field change (`lead_agent_id`, `max_parallel_tasks`).
pub(crate) fn update(id: &str, key: &str, value: Value) -> SetupCall {
    let mut fields = Map::new();
    fields.insert(key.into(), value);
    SetupCall::UpdateProject(UpdateParams {
        id: id.to_owned(),
        fields,
    })
}

/// A form field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// Project name.
    Name,
    /// Project key prefix.
    KeyPrefix,
    /// Project description.
    Description,
    /// The workspace's checkout.
    Path,
    /// The workspace's name.
    WorkspaceName,
    /// The workspace's short code.
    ShortCode,
    /// The branch tasks start from.
    Branch,
    /// The verify command.
    Verify,
    /// What the Writer reads about the workspace.
    About,
    /// The branch tasks merge into.
    TargetBranch,
    /// The health check after merging.
    Health,
    /// The deploy command.
    Deploy,
}

impl Field {
    /// The label beside it.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Name | Self::WorkspaceName => "Name",
            Self::KeyPrefix => "Key prefix",
            Self::Description => "Description",
            Self::Path => "Path",
            Self::ShortCode => "Short code",
            Self::Branch => "Branch",
            Self::Verify => "Verify",
            Self::About => "About",
            Self::TargetBranch => "Merges into",
            Self::Health => "Health check",
            Self::Deploy => "Deploy",
        }
    }

    /// The placeholder while empty.
    pub(crate) const fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "Shop",
            Self::KeyPrefix => "SHOP",
            Self::Description => "What agents should know about this project",
            Self::Path => "Full path to a git checkout, like ~/code/shop-api",
            Self::WorkspaceName => "From the folder name, like Backend",
            Self::ShortCode => "From the name, like be",
            Self::Branch => "The repo's default branch",
            Self::Verify => "Command that must pass before merge, like cargo test",
            Self::About => "The Writer reads this to pick workspaces",
            Self::TargetBranch => "Empty: the branch above",
            Self::Health => "None, e.g. ./scripts/smoke",
            Self::Deploy => "None, e.g. ./scripts/deploy",
        }
    }

    /// Whether the field shows in a code font.
    pub(crate) const fn mono(self) -> bool {
        matches!(
            self,
            Self::KeyPrefix
                | Self::Path
                | Self::ShortCode
                | Self::Branch
                | Self::Verify
                | Self::TargetBranch
                | Self::Health
                | Self::Deploy
        )
    }
}

/// Which form is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormKind {
    /// A new project.
    NewProject,
    /// A project's name and description.
    EditProject {
        /// The project.
        id: String,
    },
    /// A workspace for a project.
    AddWorkspace {
        /// The project.
        project_id: String,
        /// Its name, for the title.
        project: String,
    },
    /// A workspace's verify command.
    Workspace {
        /// The workspace.
        id: String,
        /// Its short code, for the title.
        code: String,
        /// The fields as they were, so only changes are sent.
        before: Vec<(Field, String)>,
    },
}

/// A field the form refused, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    /// The field.
    pub(crate) field: Field,
    /// Why.
    pub(crate) message: String,
}

/// An open form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// Which form.
    pub(crate) kind: FormKind,
    /// Its fields and their text.
    pub(crate) fields: Vec<(Field, String)>,
    /// What they held when the form opened.
    pub(crate) was: Vec<(Field, String)>,
    /// The focused field's index.
    pub(crate) focus: usize,
    /// The caret and selection in the focused text field.
    pub(crate) caret: crate::textedit::Caret,
    /// Why takod or the checks refused it.
    pub(crate) error: Option<Invalid>,
    /// Waiting for takod.
    pub(crate) submitting: bool,
}

impl Form {
    /// A new project form.
    pub(crate) fn new_project() -> Self {
        Self::with(
            FormKind::NewProject,
            &[Field::Name, Field::KeyPrefix, Field::Description],
        )
    }

    /// A form for a project's name and description.
    pub(crate) fn edit_project(d: &Detail) -> Self {
        let mut f = Self::with(
            FormKind::EditProject { id: d.id.clone() },
            &[Field::Name, Field::Description],
        );
        f.fields[0].1.clone_from(&d.name);
        f.fields[1].1.clone_from(&d.description);
        f
    }

    /// An add workspace form for `d`.
    pub(crate) fn add_workspace(d: &Detail) -> Self {
        Self::with(
            FormKind::AddWorkspace {
                project_id: d.id.clone(),
                project: d.name.clone(),
            },
            &[
                Field::Path,
                Field::WorkspaceName,
                Field::ShortCode,
                Field::Branch,
                Field::Verify,
                Field::About,
            ],
        )
    }

    /// The workspace sheet's form for `w`, focused on `focus`.
    pub(crate) fn workspace(w: &WorkspaceCard, focus: Field) -> Self {
        let mut fields = vec![
            (Field::Branch, w.branch.clone()),
            (Field::Verify, w.verify.clone()),
            (Field::About, w.about.clone()),
            (Field::WorkspaceName, w.name.clone()),
        ];
        for (field, value, _) in &w.extra {
            fields.push((*field, value.clone()));
        }
        let mut f = Self {
            kind: FormKind::Workspace {
                id: w.id.clone(),
                code: w.short_code.clone(),
                before: fields.clone(),
            },
            fields,
            was: Vec::new(),
            focus: 0,
            caret: crate::textedit::Caret::default(),
            error: None,
            submitting: false,
        };
        f.focus_on(focus);
        f
    }

    fn with(kind: FormKind, fields: &[Field]) -> Self {
        Self {
            kind,
            fields: fields.iter().map(|f| (*f, String::new())).collect(),
            was: Vec::new(),
            focus: 0,
            caret: crate::textedit::Caret::default(),
            error: None,
            submitting: false,
        }
    }

    /// Notes what the form opens with, for [`Self::changed`].
    pub(crate) fn opened(mut self) -> Self {
        self.was.clone_from(&self.fields);
        self
    }

    /// Whether closing it would lose something you put in.
    pub(crate) fn changed(&self) -> bool {
        self.fields != self.was
    }

    /// The focused field.
    pub(crate) fn focused(&self) -> Field {
        self.fields.get(self.focus).map_or(Field::Name, |f| f.0)
    }

    /// A field's text.
    pub(crate) fn get(&self, field: Field) -> &str {
        self.fields
            .iter()
            .find(|f| f.0 == field)
            .map_or("", |f| f.1.as_str())
    }

    /// Moves the focus (Tab, Shift-Tab), wrapping.
    pub(crate) fn tab(&mut self, back: bool) {
        let n = self.fields.len();
        self.focus = if back {
            (self.focus + n - 1) % n
        } else {
            (self.focus + 1) % n
        };
        self.caret.reset();
    }

    /// Focuses `field`.
    pub(crate) fn focus_on(&mut self, field: Field) {
        if let Some(i) = self.fields.iter().position(|f| f.0 == field) {
            // A click in the focused field places the caret; only a change of field moves it.
            if self.focus != i {
                self.caret.reset();
            }
            self.focus = i;
        }
    }

    /// Replaces `field`'s text.
    pub(crate) fn set(&mut self, field: Field, text: &str) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.0 == field) {
            f.1 = text.to_owned();
        }
        if self.error.as_ref().is_some_and(|e| e.field == field) {
            self.error = None;
        }
    }

    /// Types into the focused field; key prefixes are upper case, short codes lower case.
    pub(crate) fn type_text(&mut self, typed: &str) {
        let field = self.focused();
        let typed = match field {
            Field::KeyPrefix => typed.to_uppercase(),
            Field::ShortCode => typed.to_lowercase(),
            _ => typed.to_owned(),
        };
        if let Some(f) = self.fields.get_mut(self.focus) {
            self.caret.insert(&mut f.1, &typed, None);
        }
        if self.error.as_ref().is_some_and(|e| e.field == field) {
            self.error = None;
        }
    }

    /// An editing key in the focused text field (the arrows, Home and End, Backspace and
    /// Delete, by word and with Shift, select all): whether it was one.
    pub(crate) fn edit_key(&mut self, ks: &gpui::Keystroke) -> bool {
        let Some(f) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let used = self.caret.key(&mut f.1, ks, false);
        if used == Some(true) {
            self.error = None;
        }
        used.is_some()
    }

    /// A click in the focused text field: the caret goes to byte `at`, and with `extend`
    /// (Shift) the selection reaches there.
    pub(crate) fn place(&mut self, at: usize, extend: bool) {
        if let Some(f) = self.fields.get(self.focus) {
            self.caret.place(&f.1, at, extend);
        }
    }

    /// Checks the form and builds takod's call.
    pub(crate) fn validate(&self) -> Result<SetupCall, Invalid> {
        let get = |f: Field| self.get(f).trim().to_owned();
        let bad = |field: Field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let name = get(Field::Name);
        let description = get(Field::Description);
        match &self.kind {
            FormKind::NewProject => {
                if name.is_empty() {
                    return Err(bad(Field::Name, "A project needs a name."));
                }
                let key = get(Field::KeyPrefix);
                if key.parse::<KeyPrefix>().is_err() {
                    return Err(bad(
                        Field::KeyPrefix,
                        "Use a capital letter, then capitals or digits (at most 10), like SHOP.",
                    ));
                }
                let mut fields = Map::new();
                fields.insert("name".into(), json!(name));
                fields.insert("key_prefix".into(), json!(key));
                if !description.is_empty() {
                    fields.insert("description".into(), json!(description));
                }
                Ok(SetupCall::CreateProject(CreateParams { fields }))
            }
            FormKind::EditProject { id } => {
                if name.is_empty() {
                    return Err(bad(Field::Name, "A project needs a name."));
                }
                let mut fields = Map::new();
                fields.insert("name".into(), json!(name));
                fields.insert("description".into(), json!(description));
                Ok(SetupCall::UpdateProject(UpdateParams {
                    id: id.clone(),
                    fields,
                }))
            }
            FormKind::AddWorkspace { project_id, .. } => {
                let path = check_repo(&get(Field::Path)).map_err(|m| bad(Field::Path, &m))?;
                let code = get(Field::ShortCode);
                if !code.is_empty() && code.parse::<ShortCode>().is_err() {
                    return Err(bad(
                        Field::ShortCode,
                        "Use a lower-case letter, then letters, digits, - or _ (at most 16), like be.",
                    ));
                }
                let branch = get(Field::Branch);
                if !branch.is_empty() && !is_branch_name(&branch) {
                    return Err(bad(Field::Branch, "That isn't a branch name."));
                }
                let mut name = get(Field::WorkspaceName);
                if name.is_empty() {
                    name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                }
                let verify = get(Field::Verify);
                Ok(SetupCall::AddWorkspace(WorkspaceAddParams {
                    project_id: project_id.clone(),
                    path: path.to_string_lossy().into_owned(),
                    name,
                    description: get(Field::About),
                    short_code: (!code.is_empty()).then_some(code),
                    color: None,
                    default_branch: (!branch.is_empty()).then_some(branch),
                    verify_command: (!verify.is_empty()).then_some(verify),
                }))
            }
            FormKind::Workspace { id, before, .. } => self.workspace_call(id, before),
        }
    }
}

impl Form {
    /// The workspace sheet's save: `workspace.update` for its own columns, then one
    /// `setting.set` per changed setting, as one batch.
    fn workspace_call(&self, id: &str, before: &[(Field, String)]) -> Result<SetupCall, Invalid> {
        let get = |f: Field| self.get(f).trim().to_owned();
        let bad = |field: Field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let was = |f: Field| {
            before
                .iter()
                .find(|(x, _)| *x == f)
                .map_or("", |(_, v)| v.trim())
                .to_owned()
        };
        let changed = |f: Field| get(f) != was(f);
        let name = get(Field::WorkspaceName);
        if name.is_empty() {
            return Err(bad(Field::WorkspaceName, "A workspace needs a name."));
        }
        let branch = get(Field::Branch);
        if !is_branch_name(&branch) {
            return Err(bad(Field::Branch, "That isn't a branch name."));
        }
        let target = get(Field::TargetBranch);
        if !target.is_empty() && !is_branch_name(&target) {
            return Err(bad(Field::TargetBranch, "That isn't a branch name."));
        }
        if get(Field::Verify).is_empty() {
            return Err(bad(
                Field::Verify,
                "Give a command that must pass, like cargo test.",
            ));
        }
        let mut calls = Vec::new();
        let mut row = Map::new();
        for (field, column) in [
            (Field::WorkspaceName, "name"),
            (Field::About, "description"),
            (Field::Branch, "default_branch"),
        ] {
            if changed(field) {
                row.insert(column.into(), json!(get(field)));
            }
        }
        if !row.is_empty() {
            calls.push(SetupCall::UpdateWorkspace(UpdateParams {
                id: id.to_owned(),
                fields: row,
            }));
        }
        let set = |key: &str, value: Value| {
            SetupCall::SetSetting(SettingSetParams {
                key: key.into(),
                scope: "workspace".into(),
                scope_id: Some(id.to_owned()),
                value,
            })
        };
        if changed(Field::Verify) {
            calls.push(set("verify.command", json!(get(Field::Verify))));
        }
        for (field, key) in EXTRA {
            if changed(field) {
                calls.push(set(key, json!(get(field))));
            }
        }
        match calls.len() {
            0 => Err(bad(self.focused(), "Nothing changed yet.")),
            1 => Ok(calls.remove(0)),
            _ => Ok(SetupCall::Batch(calls)),
        }
    }
}

/// `typed` as a full path (a leading `~` is the home folder) to the top of a git checkout, or
/// why it isn't one. Pasted or dropped paths are cleaned first (quotes, `file://`, a trailing
/// slash, `\ ` escapes), and a folder inside a checkout gives the checkout's top.
pub(crate) fn check_repo(typed: &str) -> Result<PathBuf, String> {
    let typed = clean_path(typed);
    if typed.is_empty() {
        return Err("Give the path of the repo's main checkout.".into());
    }
    let path = expand_home(&typed);
    if !path.is_absolute() {
        return Err("Use a full path, like ~/code/shop-api.".into());
    }
    if !path.is_dir() {
        return Err(format!("There's no folder at {}.", path.display()));
    }
    path.ancestors()
        .find(|a| a.join(".git").exists())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            format!(
                "{} isn't in a git repo (no .git in it or above it).",
                path.display()
            )
        })
}

/// A typed, pasted or dropped path without its wrapping: spaces and line breaks at the ends,
/// matching quotes, a `file://` prefix (with `%20` for spaces), shell `\ ` escapes and a
/// trailing slash.
pub(crate) fn clean_path(typed: &str) -> String {
    let mut p = typed.trim();
    for q in ['"', '\''] {
        if p.len() >= 2 && p.starts_with(q) && p.ends_with(q) {
            p = p[1..p.len() - 1].trim();
        }
    }
    let mut p = match p.strip_prefix("file://") {
        Some(rest) => rest.replace("%20", " "),
        None => p.to_owned(),
    };
    if !cfg!(windows) {
        p = p.replace("\\ ", " ");
    }
    while p.len() > 1 && (p.ends_with('/') || p.ends_with('\\')) && !p.ends_with(":\\") {
        p.pop();
    }
    p
}

fn expand_home(typed: &str) -> PathBuf {
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    match typed.strip_prefix('~') {
        Some("") => home().unwrap_or_else(|| PathBuf::from(typed)),
        Some(rest) if rest.starts_with('/') || rest.starts_with('\\') => {
            home().map_or_else(|| PathBuf::from(typed), |h| h.join(&rest[1..]))
        }
        _ => Path::new(typed).to_path_buf(),
    }
}

/// Whether `b` could be a git branch name (git's own rules, roughly).
fn is_branch_name(b: &str) -> bool {
    !b.starts_with('-')
        && !b.starts_with('/')
        && !b.ends_with('/')
        && !b.ends_with(".lock")
        && !b.contains("..")
        && !b.contains("@{")
        && !b
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c))
}

impl crate::keys::TextForm for Form {
    fn type_text(&mut self, text: &str) {
        Form::type_text(self, text);
    }

    fn field_text(&self) -> Option<String> {
        self.fields.get(self.focus).map(|f| self.caret.copied(&f.1))
    }

    fn clear_field(&mut self) {
        if let Some(f) = self.fields.get_mut(self.focus) {
            self.caret.cut(&mut f.1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form(kind: Form, values: &[(Field, &str)]) -> Form {
        let mut f = kind;
        for (field, v) in values {
            f.focus_on(*field);
            f.type_text(v);
        }
        f
    }

    fn shop() -> Detail {
        Detail {
            archived: false,
            id: "p1".into(),
            name: "Shop".into(),
            key: "SHOP".into(),
            description: String::new(),
            lead: None,
            parallel: 2,
            workspaces: vec![],
            agents: vec![],
            roles: vec![],
        }
    }

    #[test]
    fn progress_counts_each_task_of_the_project_once() {
        let task = |project: &str, lifecycle: &str, pending: u32| SummaryTask {
            project_id: project.into(),
            lifecycle: lifecycle.into(),
            pending,
            ..SummaryTask::default()
        };
        let session = |project: &str, status: &str| SummarySession {
            project_id: project.into(),
            status: status.into(),
            ..SummarySession::default()
        };
        let tasks = [
            task("p1", "in_progress", 0),
            task("p1", "in_progress", 2),
            task("p1", "awaiting_approval", 1),
            task("p1", "blocked", 0),
            task("p1", "ready", 0),
            task("p1", "inbox", 0),
            task("p1", "backlog", 0),
            task("p1", "done", 0),
            task("p1", "archived", 0),
            task("p2", "done", 0),
        ];
        let sessions = [
            session("p1", "running"),
            session("p1", "idle"),
            session("p2", "running"),
        ];
        let p = progress("p1", &tasks, &sessions);
        assert_eq!(
            p,
            Progress {
                you: 2,
                running: 1,
                blocked: 1,
                queued: 1,
                backlog: 2,
                done: 1,
                agents: 1,
            }
        );
        assert_eq!(p.total(), 8);
    }

    #[test]
    fn a_new_project_needs_a_name_and_a_key_prefix() {
        let empty = Form::new_project();
        assert_eq!(empty.validate().unwrap_err().field, Field::Name);
        for bad in ["", "1SHOP", "SHOP-1", "TOOLONGPREFIX"] {
            let f = form(
                Form::new_project(),
                &[(Field::Name, "Shop"), (Field::KeyPrefix, bad)],
            );
            assert_eq!(f.validate().unwrap_err().field, Field::KeyPrefix, "{bad}");
        }
        // Typing a key prefix is upper case.
        let f = form(
            Form::new_project(),
            &[(Field::Name, " Shop "), (Field::KeyPrefix, "shop2")],
        );
        let SetupCall::CreateProject(p) = f.validate().unwrap() else {
            panic!("not a create");
        };
        assert_eq!(p.fields["name"], "Shop");
        assert_eq!(p.fields["key_prefix"], "SHOP2");
        assert!(!p.fields.contains_key("description"));
    }

    #[test]
    fn a_workspace_path_must_be_the_top_of_a_git_repo() {
        let dir = tempfile::tempdir().unwrap();
        let add = |path: &str| form(Form::add_workspace(&shop()), &[(Field::Path, path)]);
        for (path, says) in [
            ("", "Give the path"),
            ("relative/path", "full path"),
            (&*dir.path().join("nope").to_string_lossy(), "no folder"),
            (&*dir.path().to_string_lossy(), "isn't in a git repo"),
        ] {
            let e = add(path).validate().unwrap_err();
            assert_eq!(e.field, Field::Path);
            assert!(e.message.contains(says), "{path}: {}", e.message);
        }
        let repo = dir.path().join("shop-api");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let ok = form(
            Form::add_workspace(&shop()),
            &[
                (Field::Path, &repo.to_string_lossy()),
                (Field::Branch, "main"),
                (Field::Verify, "cargo test"),
                (Field::About, "The API"),
            ],
        );
        let SetupCall::AddWorkspace(p) = ok.validate().unwrap() else {
            panic!("not an add");
        };
        assert_eq!(p.project_id, "p1");
        // The name comes from the folder; short code and colour are takod's.
        assert_eq!(p.name, "shop-api");
        assert_eq!(p.short_code, None);
        assert_eq!(p.default_branch.as_deref(), Some("main"));
        assert_eq!(p.verify_command.as_deref(), Some("cargo test"));
        assert_eq!(p.description, "The API");
    }

    #[test]
    fn pasted_paths_and_folders_inside_a_repo_find_the_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("shop api");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src/bin")).unwrap();
        let shown = repo.to_string_lossy().into_owned();
        for typed in [
            format!("  {shown}/\n"),
            format!("'{shown}'"),
            format!("\"{shown}/src/bin\""),
            format!("file://{}", shown.replace(' ', "%20")),
        ] {
            assert_eq!(check_repo(&typed), Ok(repo.clone()), "{typed:?}");
        }
        if !cfg!(windows) {
            assert_eq!(check_repo(&shown.replace(' ', "\\ ")), Ok(repo.clone()));
        }
        assert_eq!(clean_path("/"), "/");
    }

    #[test]
    fn short_codes_and_branches_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        let try_ws = |extra: (Field, &str)| {
            form(Form::add_workspace(&shop()), &[(Field::Path, &path), extra]).validate()
        };
        // Short codes are lower case as typed, so only the shape can be wrong.
        assert_eq!(
            try_ws((Field::ShortCode, "1be")).unwrap_err().field,
            Field::ShortCode
        );
        let SetupCall::AddWorkspace(p) = try_ws((Field::ShortCode, "BE")).unwrap() else {
            panic!("not an add");
        };
        assert_eq!(p.short_code.as_deref(), Some("be"));
        for bad in ["my branch", "-x", "a..b", "x.lock", "a:b"] {
            assert_eq!(
                try_ws((Field::Branch, bad)).unwrap_err().field,
                Field::Branch,
                "{bad}"
            );
        }
        assert!(try_ws((Field::Branch, "release/1.2")).is_ok());
    }

    #[test]
    fn the_sheet_defaults_match_takods_schema() {
        for (field, key) in EXTRA {
            let def = tako_config::schema::find(key).unwrap();
            assert_eq!(def.default_value(), json!(""), "{field:?}");
        }
    }

    #[test]
    fn the_verify_form_sets_the_workspace_setting() {
        let card = WorkspaceCard {
            id: "w1".into(),
            name: "Backend".into(),
            short_code: "be".into(),
            color: String::new(),
            path: "/x".into(),
            branch: "main".into(),
            verify: "make test".into(),
            verify_own: false,
            about: String::new(),
            status: "active".into(),
            extra: EXTRA
                .iter()
                .map(|(f, _)| (*f, String::new(), false))
                .collect(),
            workflows: Vec::new(),
        };
        let mut f = Form::workspace(&card, Field::Verify);
        assert_eq!(f.focused(), Field::Verify);
        assert_eq!(f.get(Field::Verify), "make test");
        assert_eq!(f.validate().unwrap_err().message, "Nothing changed yet.");
        for _ in 0..9 {
            f.edit_key(&crate::textedit::backspace());
        }
        assert_eq!(f.validate().unwrap_err().field, Field::Verify);
        // Typed out of order: the caret's keys put it right, and a click in the field keeps
        // the caret where it was put.
        f.type_text("test");
        assert!(f.edit_key(&crate::textedit::plain("home")));
        f.type_text("cargo ");
        f.focus_on(Field::Verify);
        f.type_text("x");
        assert_eq!(f.get(Field::Verify), "cargo xtest");
        assert!(f.edit_key(&crate::textedit::backspace()));
        assert!(!f.edit_key(&crate::textedit::plain("tab")));
        assert_eq!(
            f.validate().unwrap(),
            SetupCall::SetSetting(SettingSetParams {
                key: "verify.command".into(),
                scope: "workspace".into(),
                scope_id: Some("w1".into()),
                value: json!("cargo test"),
            })
        );
        // Several changes go as one batch: the row, then each setting.
        f.focus_on(Field::About);
        f.type_text("Orders API");
        f.focus_on(Field::Deploy);
        f.type_text("./ship");
        let SetupCall::Batch(calls) = f.validate().unwrap() else {
            panic!("not a batch");
        };
        assert_eq!(calls.len(), 3);
        assert!(matches!(&calls[0], SetupCall::UpdateWorkspace(p)
            if p.fields["description"] == "Orders API"));
        assert!(matches!(&calls[2], SetupCall::SetSetting(p)
            if p.key == "delivery.deploy_command" && p.value == json!("./ship")));
    }

    fn setup() -> Setup {
        Setup {
            projects: vec![
                json!({"id": "p1", "name": "Shop", "key_prefix": "SHOP",
                       "lead_agent_id": "a2", "description": "Online shop"}),
                json!({"id": "p2", "name": "Old", "key_prefix": "OLD",
                       "archived_at": 5}),
            ],
            workspaces: vec![
                json!({"id": "w1", "project_id": "p1", "name": "Backend", "short_code": "be",
                       "path": "/r/be", "default_branch": "main", "status": "active"}),
                json!({"id": "w2", "project_id": "p1", "name": "Web", "short_code": "fe",
                       "path": "/r/fe", "default_branch": "dev", "status": "active"}),
            ],
            agents: vec![
                json!({"id": "a1", "name": "Nova", "role": "developer", "status": "active"}),
                json!({"id": "a2", "name": "Atlas", "role": "planner", "status": "active"}),
                json!({"id": "a3", "name": "Gone", "role": "tester", "status": "retired"}),
            ],
            role_defaults: vec![
                json!({"id": "r2", "project_id": "p1", "role": "developer", "agent_id": "a2",
                       "sort": 1}),
                json!({"id": "r1", "project_id": "p1", "role": "developer", "agent_id": "a1",
                       "sort": 0}),
            ],
            settings: vec![
                json!({"scope": "project", "scope_id": "p1",
                       "key": "automation.max_parallel_tasks", "value_json": "4"}),
                json!({"scope": "workspace", "scope_id": "w2", "key": "verify.command",
                       "value_json": "\"npm test\""}),
            ],
            cli_adapters: vec![],
            ..Setup::default()
        }
    }

    #[test]
    fn the_detail_reads_the_setup_rows() {
        let s = setup();
        let rows = list(&s, false);
        assert_eq!(rows.len(), 1, "archived projects are left out");
        assert!(list(&s, true)[1].archived);
        assert_eq!(rows[0].workspaces, 2);
        assert!(detail(&s, "p2").unwrap().archived);
        let d = detail(&s, "p1").unwrap();
        assert_eq!(d.parallel, 4);
        assert_eq!(d.lead.as_deref(), Some("a2"));
        assert_eq!(d.agents.len(), 2, "retired agents can't be picked");
        assert_eq!(d.workspaces[0].verify, DEFAULT_VERIFY);
        assert!(!d.workspaces[0].verify_own);
        assert_eq!(d.workspaces[1].verify, "npm test");
        let dev = &d.roles[0];
        assert_eq!(dev.role, "developer");
        assert_eq!(
            dev.chosen,
            vec![("r1".into(), "a1".into()), ("r2".into(), "a2".into())]
        );
        assert_eq!(dev.offered[0].name, "Nova", "developers are offered first");
        // A chosen agent's chip removes it; another adds it last.
        assert_eq!(
            toggle_role(&d, 0, "a1"),
            Some(SetupCall::RemoveRole(IdParams { id: "r1".into() }))
        );
        let Some(SetupCall::SetRole(p)) = toggle_role(&d, 1, "a1") else {
            panic!("not a set");
        };
        assert_eq!(p.fields["role"], "tester");
        assert_eq!(p.fields["sort"], 0);
    }
}
