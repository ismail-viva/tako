//! Step 11.7's Settings panes: Task types (with the workflow each type uses at every level of
//! the resolution table), Sources (with an import preview) and the text rows of Delivery.
//!
//! Every change is one takod call (`task_type.*`, `source.*`, `workflow_mapping.*`,
//! `setting.set`); archiving a type or a source and removing a mapping ask first.

use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use serde_json::{Map, Value, json};
use tako_proto::setup::{
    CreateParams, IdParams, MappingSetParams, SourcePreviewParams, SourcePreviewResult,
    UpdateParams,
};

use super::model::{Field, Form, FormKind, Invalid, Key, Kind, Scope};
use crate::agents::{mono_pill, pill, setcard, srow};
use crate::app::TakoApp;
use crate::components::button::{Button, ButtonKind};
use crate::components::feedback::StateView;
use crate::components::hsla;
use crate::components::icon::{Icon, type_glyph};
use crate::confirm::{Confirm, ConfirmAction};
use crate::connection::{Request, SetupCall};
use crate::new_task::text_box;
use crate::projects::section_title;
use crate::store::Setup;
use crate::theme::Theme;

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn opt(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn on(v: &Value, k: &str) -> bool {
    match v.get(k) {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() != Some(0),
        _ => false,
    }
}

/// A `*_json` column as JSON (takod sends it as text).
fn json_col(v: &Value, k: &str) -> Value {
    match v.get(k) {
        Some(Value::String(raw)) => serde_json::from_str(raw).unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

/// One task type row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct TypeRow {
    pub(crate) id: String,
    /// Its project for a project row.
    pub(crate) project: Option<String>,
    pub(crate) code: String,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) icon: String,
    pub(crate) color: String,
    /// The global default workflow (the resolution table's global level).
    pub(crate) workflow: Option<String>,
    pub(crate) builtin: bool,
    pub(crate) archived: bool,
}

/// The types Settings lists for `project`: global rows, then that project's own rows; archived
/// ones last.
pub(crate) fn type_rows(setup: &Setup, project: Option<&str>) -> Vec<TypeRow> {
    let mut out: Vec<TypeRow> = setup
        .task_types
        .iter()
        .map(|v| TypeRow {
            id: text(v, "id").to_owned(),
            project: opt(v, "project_id"),
            code: text(v, "code").to_owned(),
            name: text(v, "name").to_owned(),
            description: text(v, "description").to_owned(),
            icon: text(v, "icon").to_owned(),
            color: text(v, "color").to_owned(),
            workflow: opt(v, "default_workflow_id"),
            builtin: on(v, "is_builtin"),
            archived: v.get("archived_at").is_some_and(|a| !a.is_null()),
        })
        .filter(|r| r.project.is_none() || r.project.as_deref() == project)
        .collect();
    out.sort_by_key(|r| (r.archived, r.project.is_some()));
    out
}

/// One task source row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct SourceRow {
    pub(crate) id: String,
    pub(crate) kind: String,
    pub(crate) name: String,
    /// Where it reads: the GitHub repository, GitLab or Planio project, or Slack channel.
    pub(crate) repo: String,
    /// The GitLab or Planio host.
    pub(crate) host: String,
    /// The Slack or Planio token variable.
    pub(crate) token_env: String,
    /// The Planio status a Done issue moves to.
    pub(crate) done_status: Option<i64>,
    /// `config_json` and `filters_json` as stored, for the preview.
    pub(crate) config: Value,
    pub(crate) filters: Value,
    pub(crate) labels: Vec<String>,
    pub(crate) include_prs: bool,
    pub(crate) sync_minutes: i64,
    pub(crate) initial: String,
    pub(crate) default_type: Option<String>,
    pub(crate) workflow: Option<String>,
    pub(crate) priority: Option<i64>,
    pub(crate) auto_approve: bool,
    pub(crate) auto_start: bool,
    pub(crate) detect: bool,
    pub(crate) auto_assign: bool,
    pub(crate) last_synced: Option<i64>,
    pub(crate) archived: bool,
}

/// How often a source syncs when its policies don't say (takod's default).
const SYNC_MINUTES: i64 = 5;

/// A source kind's name in the app.
pub(crate) fn kind_name(kind: &str) -> &'static str {
    match kind {
        "github" => "GitHub",
        "gitlab" => "GitLab",
        "slack" => "Slack",
        "planio" => "Planio",
        _ => "Manual",
    }
}

/// The `config_json` key that says where a source of `kind` reads.
fn where_key(kind: &str) -> &'static str {
    match kind {
        "slack" => "channel",
        "gitlab" | "planio" => "project",
        _ => "repo",
    }
}

/// The token variable takod reads when a source doesn't name one.
pub(crate) fn default_token_env(kind: &str) -> &'static str {
    match kind {
        "planio" => "TAKO_PLANIO_TOKEN",
        _ => "TAKO_SLACK_TOKEN",
    }
}

/// A new source's name.
fn default_name(kind: &str) -> String {
    match kind {
        "slack" => "Slack messages".to_owned(),
        k => format!("{} issues", kind_name(k)),
    }
}

/// `project`'s sources: the manual one first, archived ones last.
pub(crate) fn source_rows(setup: &Setup, project: &str) -> Vec<SourceRow> {
    let mut out: Vec<SourceRow> = setup
        .sources
        .iter()
        .filter(|v| text(v, "project_id") == project)
        .map(|v| {
            let config = json_col(v, "config_json");
            let filters = json_col(v, "filters_json");
            let policies = json_col(v, "policies_json");
            let flag = |k: &str, default: bool| policies[k].as_bool().unwrap_or(default);
            SourceRow {
                id: text(v, "id").to_owned(),
                kind: text(v, "kind").to_owned(),
                name: text(v, "name").to_owned(),
                repo: config[where_key(text(v, "kind"))]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                host: config["host"].as_str().unwrap_or_default().to_owned(),
                token_env: config["token_env"]
                    .as_str()
                    .unwrap_or(default_token_env(text(v, "kind")))
                    .to_owned(),
                done_status: config["done_status_id"].as_i64(),
                labels: filters["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                include_prs: filters["include_prs"].as_bool().unwrap_or(false),
                sync_minutes: policies["sync_minutes"].as_i64().unwrap_or(SYNC_MINUTES),
                initial: text(v, "initial_state").to_owned(),
                default_type: opt(v, "default_type_id"),
                workflow: opt(v, "default_workflow_id"),
                priority: v.get("default_priority").and_then(Value::as_i64),
                auto_approve: flag("auto_approve", false),
                auto_start: flag("auto_start", true),
                detect: flag("detect_workspaces", true),
                auto_assign: flag("auto_assign", true),
                last_synced: v.get("last_synced_at").and_then(Value::as_i64),
                archived: v.get("archived_at").is_some_and(|a| !a.is_null()),
                config,
                filters,
            }
        })
        .collect();
    out.sort_by_key(|r| (r.archived, r.kind != "manual"));
    out
}

/// What to check when a source of `kind` stops syncing.
fn fix_hint(kind: &str, token_env: &str) -> String {
    match kind {
        "gitlab" => "check glab auth status".to_owned(),
        "github" => "check gh auth status".to_owned(),
        _ => format!("check {token_env} is set for takod"),
    }
}

/// A source's connection health in words, and whether it is fine.
pub(crate) fn health(s: &SourceRow, now_ms: i64) -> (String, bool) {
    if s.archived {
        return ("Archived".into(), false);
    }
    if s.kind == "manual" {
        return ("Tasks you write".into(), true);
    }
    match s.last_synced {
        None => ("Not synced yet".into(), false),
        Some(at) => {
            let mins = (now_ms - at).max(0) / 60_000;
            let ok = mins <= s.sync_minutes.saturating_mul(3).max(15);
            let ago = match mins {
                0 => "just now".to_owned(),
                m if m < 60 => format!("{m} min ago"),
                m if m < 60 * 48 => format!("{} h ago", m / 60),
                m => format!("{} days ago", m / (60 * 24)),
            };
            (
                if ok {
                    format!("Synced {ago}")
                } else {
                    format!("Last synced {ago}: {}", fix_hint(&s.kind, &s.token_env))
                },
                ok,
            )
        }
    }
}

/// The workflow definitions a type or a level can use: published and not archived, by name.
pub(crate) fn usable_workflows(setup: &Setup) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = setup
        .workflows
        .iter()
        .filter(|v| v.get("archived_at").is_none_or(Value::is_null))
        .filter(|v| opt(v, "current_version_id").is_some())
        .map(|v| (text(v, "id").to_owned(), text(v, "name").to_owned()))
        .collect();
    out.sort_by_key(|a| a.1.to_lowercase());
    out
}

fn workflow_name(setup: &Setup, id: &str) -> String {
    setup
        .workflows
        .iter()
        .find(|v| text(v, "id") == id)
        .map_or_else(
            || "A removed workflow".to_owned(),
            |v| text(v, "name").to_owned(),
        )
}

/// One level of the resolution table for a type, most specific first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Level {
    /// Unique per type, for the picker.
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) sub: String,
    /// `global` (the type's own default) or a mapping level.
    pub(crate) level: &'static str,
    pub(crate) scope_id: String,
    /// The mapping row, when one is set at this level.
    pub(crate) mapping: Option<String>,
    /// The workflow set here.
    pub(crate) workflow: Option<String>,
}

/// The levels a type's workflow can be set at for `project` (its workspaces and sources),
/// in the order the resolver tries them.
pub(crate) fn levels(setup: &Setup, ty: &TypeRow, project: Option<(&str, &str)>) -> Vec<Level> {
    let mapped = |level: &str, scope: &str| {
        setup.mappings.iter().find(|m| {
            text(m, "level") == level
                && text(m, "scope_id") == scope
                && text(m, "task_type_id") == ty.id
        })
    };
    let row = |key: String, title: String, sub: &str, level: &'static str, scope: &str| {
        let m = mapped(level, scope);
        Level {
            key,
            title,
            sub: sub.to_owned(),
            level,
            scope_id: scope.to_owned(),
            mapping: m.map(|m| text(m, "id").to_owned()),
            workflow: m.and_then(|m| opt(m, "workflow_definition_id")),
        }
    };
    let mut out = Vec::new();
    if let Some((pid, pname)) = project {
        for s in source_rows(setup, pid).iter().filter(|s| !s.archived) {
            out.push(row(
                format!("source:{}", s.id),
                format!("Source · {}", s.name),
                "Items from this source",
                "source",
                &s.id,
            ));
        }
        let workspaces: Vec<&Value> = setup
            .workspaces
            .iter()
            .filter(|w| text(w, "project_id") == pid && text(w, "status") != "archived")
            .collect();
        for w in &workspaces {
            out.push(row(
                format!("pw:{}", text(w, "id")),
                format!("{pname} in {}", text(w, "name")),
                "The project's choice for this workspace",
                "project_workspace",
                text(w, "id"),
            ));
        }
        for w in &workspaces {
            out.push(row(
                format!("ws:{}", text(w, "id")),
                format!("Workspace · {}", text(w, "name")),
                "The workspace's own default",
                "workspace",
                text(w, "id"),
            ));
        }
        out.push(row(
            format!("project:{pid}"),
            format!("Project · {pname}"),
            "Every workspace of the project",
            "project",
            pid,
        ));
    }
    out.push(Level {
        key: "global".into(),
        title: "Global".into(),
        sub: "Everywhere else".into(),
        level: "global",
        scope_id: String::new(),
        mapping: None,
        workflow: ty.workflow.clone(),
    });
    out
}

/// The workflow a type ends up with at the most general level that has one, for the list.
fn fallback_note(setup: &Setup, ty: &TypeRow) -> String {
    ty.workflow
        .as_deref()
        .map_or_else(|| "Generic flow".to_owned(), |id| workflow_name(setup, id))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn yes(b: bool) -> String {
    if b { "yes" } else { "no" }.to_owned()
}

impl Form {
    /// A text setting (`names`: a list, comma separated) at `scope`, starting from `now`.
    pub(crate) fn setting_text(key: &Key, scope: Scope, now: &Value) -> Self {
        let names = key.kind == Kind::Names;
        let value = match now {
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            Value::String(s) => s.clone(),
            _ => String::new(),
        };
        let mut f = Self::blank(
            FormKind::SettingText {
                key: key.key,
                scope,
                names,
            },
            vec![(Field::Value, value)],
        );
        f.focus = 0;
        f
    }

    fn type_fields(ty: &TypeRow) -> Vec<(Field, String)> {
        vec![
            (Field::Name, ty.name.clone()),
            (Field::Code, ty.code.clone()),
            (Field::Description, ty.description.clone()),
            (Field::Icon, ty.icon.clone()),
            (Field::Color, ty.color.clone()),
            (Field::Workflow, ty.workflow.clone().unwrap_or_default()),
        ]
    }

    /// A new type: blank (global), or a copy of `from` for `project` (a project override
    /// keeps the code).
    pub(crate) fn new_type(
        from: Option<&TypeRow>,
        project: Option<String>,
        workflows: &[(String, String)],
    ) -> Self {
        let base = from.cloned().unwrap_or(TypeRow {
            icon: "sparkles".into(),
            color: "#3fcad8".into(),
            ..TypeRow::default()
        });
        let mut f = Self::blank(FormKind::NewType { project }, Self::type_fields(&base));
        f.dynamic = vec![(Field::Workflow, with_none(workflows, "Generic flow"))];
        f
    }

    /// Editing `ty`.
    pub(crate) fn edit_type(ty: &TypeRow, workflows: &[(String, String)]) -> Self {
        let mut f = Self::blank(
            FormKind::EditType { id: ty.id.clone() },
            Self::type_fields(ty),
        );
        f.fields.retain(|(x, _)| *x != Field::Code);
        f.dynamic = vec![(Field::Workflow, with_none(workflows, "Generic flow"))];
        f
    }

    /// `task_type.create` or `.update`.
    pub(super) fn type_call(&self, name: &str) -> Result<SetupCall, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let color = self.get(Field::Color).trim();
        let hex = color.len() == 7
            && color.starts_with('#')
            && color[1..].chars().all(|c| c.is_ascii_hexdigit());
        if !hex {
            return Err(bad(Field::Color, "a hex colour like #3fcad8"));
        }
        let icon = self.get(Field::Icon).trim();
        if icon.is_empty() {
            return Err(bad(Field::Icon, "pick an icon name, e.g. sparkles"));
        }
        let mut f = Map::new();
        f.insert("name".into(), json!(name));
        f.insert(
            "description".into(),
            json!(self.get(Field::Description).trim()),
        );
        f.insert("icon".into(), json!(icon));
        f.insert("color".into(), json!(color));
        let wf = self.get(Field::Workflow);
        f.insert(
            "default_workflow_id".into(),
            if wf.is_empty() {
                Value::Null
            } else {
                json!(wf)
            },
        );
        match &self.kind {
            FormKind::EditType { id } => Ok(SetupCall::UpdateType(UpdateParams {
                id: id.clone(),
                fields: f,
            })),
            FormKind::NewType { project } => {
                let code = self.checked_code()?;
                f.insert("code".into(), json!(code));
                if let Some(p) = project {
                    f.insert("project_id".into(), json!(p));
                }
                Ok(SetupCall::CreateType(CreateParams { fields: f }))
            }
            _ => Err(bad(Field::Name, "not a task type")),
        }
    }

    /// The form fields for source `s`; `new` adds the kind picker.
    fn source_fields(s: &SourceRow, new: bool) -> Vec<(Field, String)> {
        let k = s.kind.as_str();
        let mut out = vec![(Field::Name, s.name.clone())];
        if k == "manual" {
            out.push((Field::Initial, s.initial.clone()));
        } else {
            if new {
                out.push((Field::Kind, s.kind.clone()));
            }
            out.push((Field::Repo, s.repo.clone()));
            if matches!(k, "gitlab" | "planio") {
                out.push((Field::Host, s.host.clone()));
            }
            if matches!(k, "slack" | "planio") {
                out.push((Field::TokenEnv, s.token_env.clone()));
            }
            if k == "planio" {
                out.push((
                    Field::DoneStatus,
                    s.done_status.map(|n| n.to_string()).unwrap_or_default(),
                ));
            }
            out.push((Field::Labels, s.labels.join(", ")));
            if k == "github" {
                out.push((Field::IncludePrs, yes(s.include_prs)));
            }
            out.push((Field::Sync, s.sync_minutes.to_string()));
            out.push((Field::Initial, s.initial.clone()));
        }
        out.extend([
            (
                Field::DefaultType,
                s.default_type.clone().unwrap_or_default(),
            ),
            (Field::Workflow, s.workflow.clone().unwrap_or_default()),
            (
                Field::Priority,
                s.priority
                    .map_or_else(|| "none".to_owned(), |p| p.to_string()),
            ),
            (Field::AutoApprove, yes(s.auto_approve)),
            (Field::AutoStart, yes(s.auto_start)),
            (Field::Detect, yes(s.detect)),
            (Field::AutoAssign, yes(s.auto_assign)),
        ]);
        out
    }

    /// A new source of `kind`'s defaults.
    fn source_defaults(kind: &str) -> SourceRow {
        SourceRow {
            kind: kind.to_owned(),
            name: default_name(kind),
            token_env: default_token_env(kind).to_owned(),
            sync_minutes: SYNC_MINUTES,
            initial: "inbox".into(),
            auto_start: true,
            detect: true,
            auto_assign: true,
            ..SourceRow::default()
        }
    }

    /// After the kind picker changed on a new source: that kind's fields, keeping what was typed
    /// into fields every kind shares (a default name follows the kind).
    pub(super) fn reshape_source(&mut self) {
        if !matches!(self.kind, FormKind::NewSource { .. }) {
            return;
        }
        let kind = self.get(Field::Kind).to_owned();
        let old = std::mem::take(&mut self.fields);
        let was_default = |v: &str| {
            super::model::SOURCE_KINDS
                .iter()
                .any(|k| default_name(k) == v || default_token_env(k) == v)
        };
        self.fields = Self::source_fields(&Self::source_defaults(&kind), true)
            .into_iter()
            .map(|(f, v)| {
                let kept = old
                    .iter()
                    .find(|(x, _)| *x == f && !matches!(f, Field::Repo | Field::Kind))
                    .map(|(_, v)| v.clone())
                    .filter(|v| !(matches!(f, Field::Name | Field::TokenEnv) && was_default(v)));
                (f, kept.unwrap_or(v))
            })
            .collect();
        self.focus_on(Field::Kind);
    }

    /// The source kind this form is for.
    pub(crate) fn source_kind(&self) -> &str {
        match &self.kind {
            FormKind::EditSource { kind, .. } => kind,
            FormKind::NewSource { .. } => self.get(Field::Kind),
            _ => "",
        }
    }

    /// `f`'s label in this form: where a source reads is named for its kind.
    pub(crate) fn label(&self, f: Field) -> &'static str {
        match (f, self.source_kind()) {
            (Field::Repo, "slack") => "Channel",
            (Field::Repo, "gitlab" | "planio") => "Project",
            (Field::Labels, "slack") => "Reactions",
            (Field::Labels, "planio") => "Trackers",
            _ => f.label(),
        }
    }

    /// The hint in `f` when it is empty, for this source's kind.
    pub(crate) fn placeholder(&self, f: Field) -> &'static str {
        match (f, self.source_kind()) {
            (Field::Repo, "gitlab") => "group/name",
            (Field::Repo, "slack") => "C0123ABCD",
            (Field::Repo, "planio") => "shop",
            (Field::Host, "planio") => "acme.plan.io",
            (Field::TokenEnv, "planio") => "TAKO_PLANIO_TOKEN",
            (Field::Labels, "slack") => "All, or e.g. tako",
            (Field::Labels, "planio") => "All, or e.g. Bug",
            _ => f.placeholder(),
        }
    }

    /// The kind, `config_json` and `filters_json` the form describes, checked as takod will.
    pub(crate) fn source_config(&self) -> Result<(String, Value, Value), Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let kind = self.source_kind().to_owned();
        let at = self.get(Field::Repo).trim();
        let host = self.get(Field::Host).trim();
        let token = self.get(Field::TokenEnv).trim();
        let name_part = |p: &str| {
            !p.is_empty()
                && !p.starts_with('.')
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        let token_ok = token.len() > 5
            && token.starts_with("TAKO_")
            && token
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        let mut config = Map::new();
        match kind.as_str() {
            "github" => {
                let ok = at
                    .split_once('/')
                    .is_some_and(|(o, n)| name_part(o) && name_part(n));
                if !ok {
                    return Err(bad(Field::Repo, "owner/name, e.g. acme/shop"));
                }
                config.insert("repo".into(), json!(at));
            }
            "gitlab" => {
                let parts: Vec<&str> = at.split('/').collect();
                if parts.len() < 2 || !parts.iter().all(|p| name_part(p)) {
                    return Err(bad(Field::Repo, "group/name, e.g. acme/web/shop"));
                }
                config.insert("project".into(), json!(at));
                if !host.is_empty() {
                    if host.contains(['/', ' ']) {
                        return Err(bad(Field::Host, "a host name like gitlab.acme.dev"));
                    }
                    config.insert("host".into(), json!(host));
                }
            }
            "slack" => {
                let ok = at.len() >= 9
                    && at.starts_with(['C', 'G', 'D'])
                    && at
                        .chars()
                        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
                if !ok {
                    return Err(bad(
                        Field::Repo,
                        "a channel id like C0123ABCD, from the channel's details",
                    ));
                }
                config.insert("channel".into(), json!(at));
            }
            "planio" => {
                if !host
                    .strip_suffix(".plan.io")
                    .is_some_and(|n| !n.is_empty() && !n.starts_with('.'))
                {
                    return Err(bad(Field::Host, "your Planio host, like acme.plan.io"));
                }
                let ok = !at.is_empty()
                    && at.chars().all(|c| {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_')
                    });
                if !ok {
                    return Err(bad(
                        Field::Repo,
                        "the project identifier from its URL, e.g. shop",
                    ));
                }
                config.insert("host".into(), json!(host));
                config.insert("project".into(), json!(at));
                let done = self.get(Field::DoneStatus).trim();
                if !done.is_empty() {
                    let n: u64 = done
                        .parse()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or_else(|| bad(Field::DoneStatus, "a status number, or empty"))?;
                    config.insert("done_status_id".into(), json!(n));
                }
            }
            _ => return Ok((kind, json!({}), json!({}))),
        }
        if matches!(kind.as_str(), "slack" | "planio") {
            if !token_ok {
                return Err(bad(
                    Field::TokenEnv,
                    "a TAKO_ variable name in capitals, e.g. TAKO_SLACK_TOKEN",
                ));
            }
            config.insert("token_env".into(), json!(token));
        }
        let labels: Vec<String> = self
            .get(Field::Labels)
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let mut filters = json!({ "labels": labels });
        if kind == "github" {
            filters["include_prs"] = json!(self.get(Field::IncludePrs) == "yes");
        }
        Ok((kind, Value::Object(config), filters))
    }

    fn source_choices(
        types: &[TypeRow],
        workflows: &[(String, String)],
    ) -> Vec<(Field, Vec<(String, String)>)> {
        let types: Vec<(String, String)> = types
            .iter()
            .filter(|t| !t.archived)
            .map(|t| (t.id.clone(), t.name.clone()))
            .collect();
        vec![
            (Field::DefaultType, with_none(&types, "Intake picks")),
            (Field::Workflow, with_none(workflows, "By type")),
        ]
    }

    /// A new source for `project`, GitHub until another kind is picked.
    pub(crate) fn new_source(
        project: String,
        types: &[TypeRow],
        workflows: &[(String, String)],
    ) -> Self {
        let base = Self::source_defaults("github");
        let mut f = Self::blank(
            FormKind::NewSource { project },
            Self::source_fields(&base, true),
        );
        f.dynamic = Self::source_choices(types, workflows);
        f.dynamic.push((
            Field::Kind,
            super::model::SOURCE_KINDS
                .iter()
                .map(|k| ((*k).to_owned(), kind_name(k).to_owned()))
                .collect(),
        ));
        f
    }

    /// Editing source `s`; a manual source keeps only what applies to it.
    pub(crate) fn edit_source(
        s: &SourceRow,
        types: &[TypeRow],
        workflows: &[(String, String)],
    ) -> Self {
        let manual = s.kind == "manual";
        let mut f = Self::blank(
            FormKind::EditSource {
                id: s.id.clone(),
                kind: s.kind.clone(),
                manual,
            },
            Self::source_fields(s, false),
        );
        f.dynamic = Self::source_choices(types, workflows);
        f
    }

    /// `source.create` or `.update`.
    pub(super) fn source_call(&self, name: &str) -> Result<SetupCall, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let manual = matches!(self.kind, FormKind::EditSource { manual: true, .. });
        let is = |field| self.get(field) == "yes";
        let mut f = Map::new();
        f.insert("name".into(), json!(name));
        let mut policies = Map::new();
        let mut kind = String::new();
        if !manual {
            let (k, config, filters) = self.source_config()?;
            kind = k;
            let sync: i64 = self
                .get(Field::Sync)
                .trim()
                .parse()
                .ok()
                .filter(|m| (1..=1440).contains(m))
                .ok_or_else(|| bad(Field::Sync, "minutes, 1 to 1440"))?;
            f.insert("config_json".into(), config);
            f.insert("filters_json".into(), filters);
            policies.insert("sync_minutes".into(), json!(sync));
        }
        policies.insert("auto_approve".into(), json!(is(Field::AutoApprove)));
        policies.insert("auto_start".into(), json!(is(Field::AutoStart)));
        policies.insert("detect_workspaces".into(), json!(is(Field::Detect)));
        policies.insert("auto_assign".into(), json!(is(Field::AutoAssign)));
        f.insert("policies_json".into(), Value::Object(policies));
        f.insert("initial_state".into(), json!(self.get(Field::Initial)));
        let id_or_null = |field| {
            let v = self.get(field);
            if v.is_empty() { Value::Null } else { json!(v) }
        };
        f.insert("default_type_id".into(), id_or_null(Field::DefaultType));
        f.insert("default_workflow_id".into(), id_or_null(Field::Workflow));
        f.insert(
            "default_priority".into(),
            self.get(Field::Priority)
                .parse::<i64>()
                .map_or(Value::Null, |p| json!(p)),
        );
        match &self.kind {
            FormKind::EditSource { id, .. } => Ok(SetupCall::UpdateSource(UpdateParams {
                id: id.clone(),
                fields: f,
            })),
            FormKind::NewSource { project } => {
                f.insert("project_id".into(), json!(project));
                f.insert("kind".into(), json!(kind));
                Ok(SetupCall::CreateSource(CreateParams { fields: f }))
            }
            _ => Err(bad(Field::Name, "not a source")),
        }
    }
}

/// `list` with an empty "none" choice first.
fn with_none(list: &[(String, String)], none: &str) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), none.to_owned())];
    out.extend(list.iter().cloned());
    out
}

impl TakoApp {
    fn types_now(&self) -> Vec<TypeRow> {
        let project = self.current_project().map(|p| p.id.clone());
        self.store
            .setup
            .as_deref()
            .map(|s| type_rows(s, project.as_deref()))
            .unwrap_or_default()
    }

    fn chosen_type(&self) -> Option<TypeRow> {
        let all = self.types_now();
        let id = self.settings_ui.task_type.as_deref();
        all.iter()
            .find(|t| Some(t.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    fn workflows_now(&self) -> Vec<(String, String)> {
        self.store
            .setup
            .as_deref()
            .map(usable_workflows)
            .unwrap_or_default()
    }

    fn sources_now(&self) -> Vec<SourceRow> {
        let (Some(setup), Some(p)) = (self.store.setup.as_deref(), self.current_project()) else {
            return Vec::new();
        };
        source_rows(setup, &p.id)
    }

    fn chosen_source(&self) -> Option<SourceRow> {
        let all = self.sources_now();
        let id = self.settings_ui.source.as_deref();
        all.iter()
            .find(|s| Some(s.id.as_str()) == id)
            .or_else(|| all.first())
            .cloned()
    }

    pub(super) fn types_move(&mut self, down: bool) {
        let all = self.types_now();
        let at = self
            .chosen_type()
            .and_then(|t| all.iter().position(|x| x.id == t.id))
            .unwrap_or(0);
        let to = if down {
            (at + 1).min(all.len().saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        self.settings_ui.task_type = all.get(to).map(|t| t.id.clone());
        self.settings_ui.level_pick = None;
    }

    pub(super) fn sources_move(&mut self, down: bool) {
        let all = self.sources_now();
        let at = self
            .chosen_source()
            .and_then(|s| all.iter().position(|x| x.id == s.id))
            .unwrap_or(0);
        let to = if down {
            (at + 1).min(all.len().saturating_sub(1))
        } else {
            at.saturating_sub(1)
        };
        self.settings_ui.source = all.get(to).map(|s| s.id.clone());
    }

    /// `n` (a new global type) or `d` (the chosen type copied into this project, or globally
    /// when no project is open).
    pub(super) fn types_new(&mut self, copy: bool, cx: &mut Context<Self>) {
        let wfs = self.workflows_now();
        let form = if copy {
            let Some(ty) = self.chosen_type() else {
                return;
            };
            let project = self.current_project().map(|p| p.id.clone());
            let mut f = Form::new_type(Some(&ty), project.clone(), &wfs);
            if project.is_none() || ty.project.is_some() {
                f.set(Field::Code, format!("{}_copy", ty.code));
                f.set(Field::Name, format!("{} copy", ty.name));
            }
            f
        } else {
            Form::new_type(None, None, &wfs)
        };
        self.settings_open(form, cx);
    }

    pub(super) fn types_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(ty) = self.chosen_type() {
            let f = Form::edit_type(&ty, &self.workflows_now());
            self.settings_open(f, cx);
        }
    }

    pub(super) fn types_archive(&mut self, cx: &mut Context<Self>) {
        let Some(ty) = self.chosen_type() else {
            return;
        };
        if ty.builtin {
            self.toast(
                format!(
                    "{} is built in: edit it, or copy it into a project",
                    ty.name
                ),
                cx,
            );
            return;
        }
        if ty.archived {
            return;
        }
        self.ask(
            Confirm {
                title: format!("Archive the {} type?", ty.name).into(),
                body: "Intake stops picking it and it leaves the type pickers. Tasks of this \
                       type keep it."
                    .into(),
                label: "Archive type".into(),
                danger: true,
                action: ConfirmAction::Setup(SetupCall::ArchiveType(IdParams { id: ty.id })),
            },
            cx,
        );
    }

    pub(super) fn sources_new(&mut self, cx: &mut Context<Self>) {
        let Some(project) = self.current_project().map(|p| p.id.clone()) else {
            self.toast("Open a project first: sources belong to one".into(), cx);
            return;
        };
        let f = Form::new_source(project, &self.types_now(), &self.workflows_now());
        self.settings_open(f, cx);
    }

    pub(super) fn sources_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(s) = self.chosen_source() {
            let f = Form::edit_source(&s, &self.types_now(), &self.workflows_now());
            self.settings_open(f, cx);
        }
    }

    pub(super) fn sources_archive(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.chosen_source() else {
            return;
        };
        if s.kind == "manual" {
            self.toast(
                "The manual source holds the tasks you write; it stays".into(),
                cx,
            );
            return;
        }
        if s.archived {
            return;
        }
        self.ask(
            Confirm {
                title: format!("Archive {}?", s.name).into(),
                body: "It stops syncing and stops closing issues. The tasks it brought in \
                       stay where they are."
                    .into(),
                label: "Archive source".into(),
                danger: true,
                action: ConfirmAction::Setup(SetupCall::ArchiveSource(IdParams { id: s.id })),
            },
            cx,
        );
    }

    /// `p`: what the chosen source (or the open form) would import now.
    pub(super) fn sources_preview(&mut self, cx: &mut Context<Self>) {
        let form = self.settings_ui.form.as_ref().filter(|f| {
            matches!(
                f.kind,
                FormKind::NewSource { .. } | FormKind::EditSource { .. }
            )
        });
        let (id, params) = if let Some(f) = form {
            let id = match &f.kind {
                FormKind::EditSource { id, .. } => id.clone(),
                _ => "new".to_owned(),
            };
            let (kind, config, filters) = match f.source_config() {
                Ok(c) => c,
                Err(e) => {
                    let msg = format!("{}: {}", f.label(e.field), e.message);
                    if let Some(form) = self.settings_ui.form.as_mut() {
                        form.error = Some(e);
                    }
                    self.toast(msg, cx);
                    return;
                }
            };
            (
                id,
                SourcePreviewParams {
                    kind,
                    config,
                    filters,
                },
            )
        } else {
            let Some(s) = self.chosen_source() else {
                return;
            };
            (
                s.id.clone(),
                SourcePreviewParams {
                    kind: s.kind.clone(),
                    config: s.config.clone(),
                    filters: s.filters.clone(),
                },
            )
        };
        if params.kind == "manual" {
            self.toast(
                "The manual source imports nothing: you write its tasks".into(),
                cx,
            );
            return;
        }
        if self
            .control
            .as_ref()
            .is_some_and(|c| c.send(Request::SourcePreview(params)))
        {
            self.settings_ui.preview_import = Some((id, None));
        }
        cx.notify();
    }

    /// takod's preview answer.
    pub(crate) fn sources_preview_result(
        &mut self,
        result: Result<SourcePreviewResult, String>,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, slot)) = self.settings_ui.preview_import.as_mut() {
            *slot = Some(result);
            cx.notify();
        }
    }

    /// Sets (or, with `None`, clears after asking) the workflow `ty` uses at `level`.
    fn level_set(
        &mut self,
        ty: &TypeRow,
        level: &Level,
        workflow: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.settings_ui.level_pick = None;
        if level.level == "global" {
            let call = SetupCall::UpdateType(UpdateParams {
                id: ty.id.clone(),
                fields: Map::from_iter([(
                    "default_workflow_id".to_owned(),
                    workflow.map_or(Value::Null, |w| json!(w)),
                )]),
            });
            self.projects_send(call, cx);
            return;
        }
        match workflow {
            Some(w) => {
                let call = SetupCall::SetMapping(MappingSetParams {
                    level: level.level.to_owned(),
                    scope_id: level.scope_id.clone(),
                    task_type_id: ty.id.clone(),
                    workflow_definition_id: w,
                });
                self.projects_send(call, cx);
            }
            None => {
                let Some(id) = level.mapping.clone() else {
                    return;
                };
                self.ask(
                    Confirm {
                        title: format!("Remove the workflow {} uses at {}?", ty.name, level.title)
                            .into(),
                        body: "New tasks fall back to the next level down. Running tasks keep \
                               the workflow they started on."
                            .into(),
                        label: "Remove".into(),
                        danger: true,
                        action: ConfirmAction::Setup(SetupCall::RemoveMapping(IdParams { id })),
                    },
                    cx,
                );
            }
        }
    }

    /// A Delivery text row: its value, or the inline editor while its form is open.
    pub(super) fn text_setting_cell(
        &self,
        t: &Arc<Theme>,
        k: &Key,
        value: &Value,
        index: usize,
    ) -> AnyElement {
        let c = &t.c;
        let editing = self
            .settings_ui
            .form
            .as_ref()
            .filter(|f| matches!(&f.kind, FormKind::SettingText { key, .. } if *key == k.key));
        if let Some(form) = editing {
            let save = self.settings_click(|app, cx| app.settings_submit(cx));
            let cancel = self.settings_click(|app, cx| app.settings_close(cx));
            let error = form.error.as_ref().map(|e| {
                div()
                    .text_size(px(11.5))
                    .text_color(hsla(c.red))
                    .child(e.message.clone())
            });
            return div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .w(px(340.0))
                .child(div().font(t.fonts.mono.clone()).child(text_box(
                    t,
                    form.get(Field::Value),
                    "Empty turns it off",
                    true,
                    false,
                )))
                .children(error)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .justify_end()
                        .gap(px(6.0))
                        .child(
                            Button::new(t, ("settings-text-cancel", index), "Cancel")
                                .kind(ButtonKind::Secondary)
                                .shortcut("esc")
                                .on_click(move |e, w, cx| cancel(e, w, cx)),
                        )
                        .child(
                            Button::new(t, ("settings-text-save", index), "Save")
                                .kind(ButtonKind::Primary)
                                .disabled(form.submitting)
                                .shortcut("⏎")
                                .on_click(move |e, w, cx| save(e, w, cx)),
                        ),
                )
                .into_any_element();
        }
        let shown = match value {
            Value::Array(items) => items
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            Value::String(s) => s.clone(),
            _ => String::new(),
        };
        let key = *k;
        let open = self.settings_click(move |app, cx| app.settings_poke(&key, false, cx));
        div()
            .id(("settings-text", index))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .max_w(px(340.0))
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(t.radii.input))
            .bg(hsla(c.raised2))
            .border_1()
            .border_color(hsla(c.line))
            .hover(|s| s.bg(hsla(c.hover)))
            .cursor_pointer()
            .on_click(open)
            .child(
                div()
                    .truncate()
                    .when(!shown.is_empty(), |d| d.font(t.fonts.mono.clone()))
                    .text_color(hsla(if shown.is_empty() { c.fg3 } else { c.fg }))
                    .child(if shown.is_empty() {
                        "Off".to_owned()
                    } else {
                        shown
                    }),
            )
            .child(Icon::new(crate::components::icon::path::PENCIL, c.fg3).size(12.0))
            .into_any_element()
    }

    /// The Task types pane: the list, the chosen type, and its workflow at every level.
    pub(super) fn types_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let Some(setup) = self.store.setup.as_deref() else {
            return div().into_any_element();
        };
        let all = self.types_now();
        let Some(ty) = self.chosen_type() else {
            return StateView::empty(t, "No task types", "Press n to add one.").into_any_element();
        };
        let mut list = div().flex().flex_col().gap(px(2.0)).p(px(6.0));
        for (i, row) in all.iter().enumerate() {
            let id = row.id.clone();
            let pick = self.settings_click(move |app, _| {
                app.settings_ui.task_type = Some(id.clone());
                app.settings_ui.level_pick = None;
            });
            let colour = crate::platform::hex(&row.color).unwrap_or(c.accent);
            let sub = if row.archived {
                "Archived".to_owned()
            } else if row.project.is_some() {
                "This project".to_owned()
            } else {
                fallback_note(setup, row)
            };
            let on = row.id == ty.id;
            list = list.child(
                div()
                    .id(("settings-type", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(t.radii.control))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .when(row.archived, |d| d.opacity(0.55))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(22.0))
                            .rounded(px(6.0))
                            .bg(crate::components::wash(colour, 0.18))
                            .child(Icon::new(type_glyph(&row.icon), colour).size(13.0)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                                    .child(row.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(hsla(c.fg3))
                                    .child(sub),
                            ),
                    ),
            );
        }
        let cell = |f, e| self.settings_cell(t, f, e);
        let plain = |s: String| {
            div()
                .text_color(hsla(if s.is_empty() { c.fg3 } else { c.fg }))
                .child(if s.is_empty() { "—".to_owned() } else { s })
                .into_any_element()
        };
        let colour = crate::platform::hex(&ty.color).unwrap_or(c.accent);
        let swatch = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().size(px(14.0)).rounded(px(4.0)).bg(hsla(colour)))
            .child(
                div()
                    .font(t.fonts.mono.clone())
                    .text_color(hsla(c.fg))
                    .child(ty.color.clone()),
            )
            .into_any_element();
        let detail = setcard(t)
            .children(self.settings_id_rows(t))
            .child(srow(
                t,
                "Description",
                "What intake reads to pick it",
                "",
                cell(Field::Description, plain(ty.description.clone())),
                false,
            ))
            .child(srow(
                t,
                "Icon",
                "Shown on cards and chips",
                "",
                cell(
                    Field::Icon,
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(Icon::new(type_glyph(&ty.icon), colour).size(14.0))
                        .child(mono_pill(t, &ty.icon))
                        .into_any_element(),
                ),
                false,
            ))
            .child(srow(
                t,
                "Colour",
                "A hex value",
                "",
                cell(Field::Color, swatch),
                false,
            ))
            .child(srow(
                t,
                "Default workflow",
                "The global level below",
                "",
                cell(Field::Workflow, plain(fallback_note(setup, &ty))),
                true,
            ));
        let (name, code) = self.settings_head(&ty.name, &ty.code);
        let fresh = self.settings_fresh();
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(Icon::new(type_glyph(&ty.icon), colour).size(18.0))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(name),
            )
            .child(mono_pill(t, &code))
            .when(ty.builtin && !fresh, |d| {
                d.child(pill(t, "Built-in", c.blue))
            })
            .when(ty.project.is_some() && !fresh, |d| {
                d.child(pill(t, "This project", c.violet))
            })
            .when(ty.archived && !fresh, |d| {
                d.child(pill(t, "Archived", c.gray))
            });
        let edit = self.settings_click(|app, cx| app.settings_edit(cx));
        let dup = self.settings_click(|app, cx| app.settings_duplicate(cx));
        let new = self.settings_click(|app, cx| app.settings_new(cx));
        let archive = self.settings_click(|app, cx| app.types_archive(cx));
        let in_project = self.current_project().is_some();
        let buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                Button::new(t, "types-edit", "Edit")
                    .kind(ButtonKind::Primary)
                    .shortcut("e")
                    .on_click(move |e, w, cx| edit(e, w, cx)),
            )
            .child(
                Button::new(
                    t,
                    "types-dup",
                    if in_project && ty.project.is_none() {
                        "Override in project"
                    } else {
                        "Duplicate"
                    },
                )
                .kind(ButtonKind::Secondary)
                .shortcut("d")
                .on_click(move |e, w, cx| dup(e, w, cx)),
            )
            .when(!ty.builtin && !ty.archived, |d| {
                d.child(
                    Button::new(t, "types-archive", "Archive")
                        .kind(ButtonKind::Secondary)
                        .shortcut("x")
                        .on_click(move |e, w, cx| archive(e, w, cx)),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new(t, "types-new", "New type")
                    .kind(ButtonKind::Secondary)
                    .shortcut("n")
                    .on_click(move |e, w, cx| new(e, w, cx)),
            )
            .into_any_element();
        let levels_card = (!fresh).then(|| self.levels_card(t, setup, &ty));
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(setcard(t).w(px(230.0)).flex_none().px(px(0.0)).child(list))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(head)
                    .children(self.settings_hint(t))
                    .child(detail)
                    .child(self.settings_footer(t, || buttons))
                    .children(levels_card),
            )
            .into_any_element()
    }

    /// The resolution table for one type: which workflow it runs at each level.
    fn levels_card(&self, t: &Arc<Theme>, setup: &Setup, ty: &TypeRow) -> AnyElement {
        let c = &t.c;
        let project = self
            .current_project()
            .map(|p| (p.id.clone(), p.name.clone()));
        let rows = levels(
            setup,
            ty,
            project.as_ref().map(|(i, n)| (i.as_str(), n.as_str())),
        );
        let wfs = usable_workflows(setup);
        let n = rows.len();
        let mut card = setcard(t);
        for (i, level) in rows.into_iter().enumerate() {
            let open = self.settings_ui.level_pick.as_deref() == Some(level.key.as_str());
            let shown = level.workflow.as_deref().map(|w| workflow_name(setup, w));
            let key = level.key.clone();
            let toggle = self.settings_click(move |app, _| {
                app.settings_ui.level_pick =
                    if app.settings_ui.level_pick.as_deref() == Some(key.as_str()) {
                        None
                    } else {
                        Some(key.clone())
                    };
            });
            let value = div()
                .id(SharedString::from(format!("level-{}", level.key)))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .max_w(px(300.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(t.radii.input))
                .bg(hsla(if open { c.accent_soft } else { c.raised2 }))
                .border_1()
                .border_color(hsla(if open { c.accent_ring } else { c.line }))
                .hover(|s| s.bg(hsla(c.hover)))
                .cursor_pointer()
                .on_click(toggle)
                .child(
                    div()
                        .truncate()
                        .text_color(hsla(if shown.is_some() { c.fg } else { c.fg3 }))
                        .child(shown.clone().unwrap_or_else(|| {
                            if level.level == "global" {
                                "Generic flow".to_owned()
                            } else {
                                "Inherits".to_owned()
                            }
                        })),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(hsla(c.fg3))
                        .child("⌃⌄"),
                );
            let mut block = div().flex().flex_col().child(srow(
                t,
                &level.title,
                &level.sub,
                "",
                value.into_any_element(),
                i + 1 == n && !open,
            ));
            if open {
                let mut picks = div().flex().flex_row().flex_wrap().gap(px(6.0));
                let removable = level.mapping.is_some()
                    || (level.level == "global" && level.workflow.is_some());
                if removable {
                    let ty2 = ty.clone();
                    let lv = level.clone();
                    let clear =
                        self.settings_click(move |app, cx| app.level_set(&ty2, &lv, None, cx));
                    picks = picks.child(
                        Button::new(
                            t,
                            SharedString::from(format!("level-clear-{i}")),
                            if level.level == "global" {
                                "Generic flow"
                            } else {
                                "Inherit"
                            },
                        )
                        .kind(ButtonKind::Secondary)
                        .on_click(move |e, w, cx| clear(e, w, cx)),
                    );
                }
                for (j, (id, name)) in wfs.iter().enumerate() {
                    let ty2 = ty.clone();
                    let lv = level.clone();
                    let wid = id.clone();
                    let set = self.settings_click(move |app, cx| {
                        app.level_set(&ty2, &lv, Some(wid.clone()), cx)
                    });
                    let current = level.workflow.as_deref() == Some(id.as_str());
                    picks = picks.child(
                        Button::new(
                            t,
                            SharedString::from(format!("level-{i}-{j}")),
                            name.clone(),
                        )
                        .kind(if current {
                            ButtonKind::Primary
                        } else {
                            ButtonKind::Secondary
                        })
                        .on_click(move |e, w, cx| set(e, w, cx)),
                    );
                }
                block = block.child(
                    div()
                        .pb(px(12.0))
                        .when(i + 1 < n, |d| d.border_b_1().border_color(hsla(c.line)))
                        .child(picks),
                );
            }
            card = card.child(block);
        }
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(section_title(
                t,
                "Workflow by level",
                "first set level wins, top to bottom; a task's own override beats all",
                "",
            ))
            .when(project.is_none(), |d| {
                d.child(
                    div().text_size(px(12.0)).text_color(hsla(c.fg3)).child(
                        "Open a project to set its, its workspaces' and its sources' levels.",
                    ),
                )
            })
            .child(card)
            .into_any_element()
    }

    /// The Sources pane: this project's sources, the chosen one, and its import preview.
    pub(super) fn sources_view(&self, t: &Arc<Theme>) -> AnyElement {
        let c = &t.c;
        let Some(setup) = self.store.setup.as_deref() else {
            return div().into_any_element();
        };
        let Some(project) = self.current_project() else {
            return StateView::empty(
                t,
                "No project open",
                "Sources belong to a project: pick one in the sidebar.",
            )
            .into_any_element();
        };
        let all = self.sources_now();
        let fresh = self.settings_fresh();
        let now = now_ms();
        let chosen = self.chosen_source();
        let mut list = div().flex().flex_col().gap(px(2.0)).p(px(6.0));
        for (i, row) in all.iter().enumerate() {
            let id = row.id.clone();
            let pick = self.settings_click(move |app, _| app.settings_ui.source = Some(id.clone()));
            let (note, ok) = health(row, now);
            let on = chosen.as_ref().is_some_and(|s| s.id == row.id) && !fresh;
            list = list.child(
                div()
                    .id(("settings-source", i))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(t.radii.control))
                    .when(on, |d| d.bg(hsla(c.accent_soft)))
                    .when(!on, |d| d.hover(|s| s.bg(hsla(c.hover))))
                    .when(row.archived, |d| d.opacity(0.55))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        div()
                            .flex_none()
                            .size(px(7.0))
                            .rounded(px(4.0))
                            .bg(hsla(if ok {
                                c.green
                            } else if row.archived {
                                c.gray
                            } else {
                                c.orange
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(hsla(if on { c.accent_fg } else { c.fg }))
                                    .child(row.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(hsla(c.fg3))
                                    .child(note),
                            ),
                    ),
            );
        }
        let Some(s) = chosen else {
            return div().child(list).into_any_element();
        };
        let type_name = |id: &Option<String>| {
            id.as_deref().map_or_else(
                || "Intake picks".to_owned(),
                |id| {
                    setup
                        .task_types
                        .iter()
                        .find(|v| text(v, "id") == id)
                        .map_or_else(
                            || "A removed type".to_owned(),
                            |v| text(v, "name").to_owned(),
                        )
                },
            )
        };
        let cell = |f, e| self.settings_cell(t, f, e);
        let plain = |s: String| {
            div()
                .text_color(hsla(if s.is_empty() { c.fg3 } else { c.fg }))
                .child(if s.is_empty() { "—".to_owned() } else { s })
                .into_any_element()
        };
        let yes_no = |b: bool| plain(if b { "Yes" } else { "No" }.to_owned());
        let manual = if fresh { false } else { s.kind == "manual" };
        let state = |x: &str| match x {
            "backlog" => "Backlog",
            "ready" => "Ready",
            _ => "Inbox",
        };
        let mut connection = setcard(t).children(self.settings_id_rows(t));
        // A new source's form picks its kind; the rows follow the picked one.
        let kind = self
            .pane_form()
            .map(|f| f.source_kind().to_owned())
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| s.kind.clone());
        if !manual {
            let (where_label, where_note, labels_label, labels_note) = match kind.as_str() {
                "gitlab" => (
                    "Project",
                    "group/name, read through the glab CLI",
                    "Labels",
                    "An issue needs every one; none takes all",
                ),
                "slack" => (
                    "Channel",
                    "Its id, from the channel's details",
                    "Reactions",
                    "Emoji names a message needs, e.g. tako",
                ),
                "planio" => (
                    "Project",
                    "The identifier in its URL",
                    "Trackers",
                    "Tracker or category names, e.g. Bug",
                ),
                _ => (
                    "Repository",
                    "owner/name, read through the gh CLI",
                    "Labels",
                    "An issue needs every one; none takes all",
                ),
            };
            if fresh {
                connection = connection.child(srow(
                    t,
                    "Kind",
                    "Where the items come from",
                    "",
                    cell(Field::Kind, plain(kind_name(&kind).to_owned())),
                    false,
                ));
            }
            connection = connection.child(srow(
                t,
                where_label,
                where_note,
                "",
                cell(Field::Repo, plain(s.repo.clone())),
                false,
            ));
            if matches!(kind.as_str(), "gitlab" | "planio") {
                let (note, shown) = if kind == "gitlab" {
                    (
                        "Empty for gitlab.com",
                        if s.host.is_empty() {
                            "gitlab.com".to_owned()
                        } else {
                            s.host.clone()
                        },
                    )
                } else {
                    ("Your account, like acme.plan.io", s.host.clone())
                };
                connection = connection.child(srow(
                    t,
                    "Host",
                    note,
                    "",
                    cell(Field::Host, plain(shown)),
                    false,
                ));
            }
            if matches!(kind.as_str(), "slack" | "planio") {
                connection = connection.child(srow(
                    t,
                    "Token variable",
                    "takod reads the token from it; Tako never stores it",
                    "",
                    cell(Field::TokenEnv, plain(s.token_env.clone())),
                    false,
                ));
            }
            if kind == "planio" {
                connection = connection.child(srow(
                    t,
                    "Done status",
                    "Status number a Done issue moves to",
                    "",
                    cell(
                        Field::DoneStatus,
                        plain(
                            s.done_status
                                .map_or_else(|| "A note only".to_owned(), |n| n.to_string()),
                        ),
                    ),
                    false,
                ));
            }
            connection = connection.child(srow(
                t,
                labels_label,
                labels_note,
                "",
                cell(Field::Labels, plain(s.labels.join(", "))),
                false,
            ));
            if kind == "github" {
                connection = connection.child(srow(
                    t,
                    "Pull requests",
                    "Import them as tasks too",
                    "",
                    cell(Field::IncludePrs, yes_no(s.include_prs)),
                    false,
                ));
            }
            connection = connection.child(srow(
                t,
                "Sync every",
                "Minutes, 1 to 1440",
                "",
                cell(Field::Sync, plain(format!("{} min", s.sync_minutes))),
                true,
            ));
        } else if !fresh {
            connection = connection.child(srow(
                t,
                "Kind",
                "Every project has one",
                "",
                plain("Manual: the tasks you write".into()),
                true,
            ));
        }
        let intake = setcard(t)
            .child(srow(
                t,
                "New items start in",
                "Before intake decides",
                "",
                cell(Field::Initial, plain(state(&s.initial).into())),
                false,
            ))
            .child(srow(
                t,
                "Default type",
                "When intake isn't sure",
                "",
                cell(Field::DefaultType, plain(type_name(&s.default_type))),
                false,
            ))
            .child(srow(
                t,
                "Workflow",
                "A preference intake starts from",
                "",
                cell(
                    Field::Workflow,
                    plain(
                        s.workflow
                            .as_deref()
                            .map_or_else(|| "By type".to_owned(), |w| workflow_name(setup, w)),
                    ),
                ),
                false,
            ))
            .child(srow(
                t,
                "Default priority",
                "0 is urgent, 4 is low",
                "",
                cell(
                    Field::Priority,
                    plain(
                        s.priority
                            .map_or_else(|| "Project default".to_owned(), |p| p.to_string()),
                    ),
                ),
                false,
            ))
            .child(srow(
                t,
                "Auto-approve",
                "Sure, complete items go straight to Ready",
                "",
                cell(Field::AutoApprove, yes_no(s.auto_approve)),
                false,
            ))
            .child(srow(
                t,
                "Auto-start",
                "Ready items start when a slot is free",
                "",
                cell(Field::AutoStart, yes_no(s.auto_start)),
                false,
            ))
            .child(srow(
                t,
                "Detect workspaces",
                "Intake picks the workspaces",
                "",
                cell(Field::Detect, yes_no(s.detect)),
                false,
            ))
            .child(srow(
                t,
                "Assign agents",
                "Intake picks an agent per stage",
                "",
                cell(Field::AutoAssign, yes_no(s.auto_assign)),
                true,
            ));
        let (health_note, ok) = health(&s, now);
        let head = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(c.fg))
                    .child(if fresh {
                        "New source".to_owned()
                    } else {
                        s.name.clone()
                    }),
            )
            .when(!fresh, |d| {
                d.child(mono_pill(t, kind_name(&s.kind))).child(pill(
                    t,
                    &health_note,
                    if ok {
                        c.green
                    } else if s.archived {
                        c.gray
                    } else {
                        c.orange
                    },
                ))
            });
        let edit = self.settings_click(|app, cx| app.settings_edit(cx));
        let new = self.settings_click(|app, cx| app.settings_new(cx));
        let preview = self.settings_click(|app, cx| app.sources_preview(cx));
        let archive = self.settings_click(|app, cx| app.sources_archive(cx));
        let buttons = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                Button::new(t, "sources-edit", "Edit")
                    .kind(ButtonKind::Primary)
                    .shortcut("e")
                    .on_click(move |e, w, cx| edit(e, w, cx)),
            )
            .when(!manual, |d| {
                d.child(
                    Button::new(t, "sources-preview", "Preview import")
                        .kind(ButtonKind::Secondary)
                        .shortcut("p")
                        .on_click(move |e, w, cx| preview(e, w, cx)),
                )
            })
            .when(!manual && !s.archived, |d| {
                d.child(
                    Button::new(t, "sources-archive", "Archive")
                        .kind(ButtonKind::Secondary)
                        .shortcut("x")
                        .on_click(move |e, w, cx| archive(e, w, cx)),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new(t, "sources-new", "New source")
                    .kind(ButtonKind::Secondary)
                    .shortcut("n")
                    .on_click(move |e, w, cx| new(e, w, cx)),
            )
            .into_any_element();
        let footer = if self.pane_form().is_some() {
            let preview = self.settings_click(|app, cx| app.sources_preview(cx));
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .when(!manual, |d| {
                    d.child(
                        div().child(
                            Button::new(t, "sources-form-preview", "Preview import")
                                .kind(ButtonKind::Secondary)
                                .on_click(move |e, w, cx| preview(e, w, cx)),
                        ),
                    )
                })
                .child(self.settings_footer(t, || div().into_any_element()))
                .into_any_element()
        } else {
            buttons
        };
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w(px(230.0))
                    .flex_none()
                    .gap(px(6.0))
                    .child(setcard(t).px(px(0.0)).child(list))
                    .child(
                        div()
                            .px(px(4.0))
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg3))
                            .child(format!("{} · GitHub, GitLab, Slack, Planio", project.name)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(head)
                    .children(self.settings_hint(t))
                    .when(!manual || fresh, |d| {
                        d.child(section_title(t, "Connection and filters", "", ""))
                    })
                    .child(connection)
                    .child(section_title(t, "Intake", "how new items are handled", ""))
                    .child(intake)
                    .child(footer)
                    .children(self.preview_card(t, &s.id, fresh)),
            )
            .into_any_element()
    }

    /// The import preview for source `id` (or the new form's), when one was asked for.
    fn preview_card(&self, t: &Arc<Theme>, id: &str, fresh: bool) -> Option<AnyElement> {
        let c = &t.c;
        let (for_id, result) = self.settings_ui.preview_import.as_ref()?;
        if for_id != id && !(fresh && for_id == "new") {
            return None;
        }
        let body = match result {
            None => StateView::loading(t, "Fetching items…").into_any_element(),
            Some(Err(e)) => div()
                .text_color(hsla(c.red))
                .child(e.clone())
                .into_any_element(),
            Some(Ok(found)) if found.items.is_empty() => div()
                .text_color(hsla(c.fg2))
                .child(format!(
                    "No open item matches these filters ({} left out).",
                    found.skipped
                ))
                .into_any_element(),
            Some(Ok(found)) => {
                let mut card = setcard(t);
                let n = found.items.len();
                for (i, item) in found.items.iter().enumerate() {
                    let mut labels = div().flex().flex_row().gap(px(4.0));
                    for l in item.labels.iter().take(3) {
                        labels = labels.child(mono_pill(t, l));
                    }
                    card = card.child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .py(px(8.0))
                            .when(i + 1 < n, |d| d.border_b_1().border_color(hsla(c.line)))
                            .child(
                                div()
                                    .w(px(48.0))
                                    .flex_none()
                                    .font(t.fonts.mono.clone())
                                    .text_color(hsla(c.fg3))
                                    .child(format!("#{}", item.external_id)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(hsla(c.fg))
                                    .child(item.title.clone()),
                            )
                            .child(labels),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(card)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(c.fg3))
                            .child(format!(
                                "{n} would come in; {} open items are left out by the filters. Nothing is saved.",
                                found.skipped
                            )),
                    )
                    .into_any_element()
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(section_title(
                    t,
                    "Preview import",
                    "what syncing now would bring in",
                    "",
                ))
                .child(body)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn setup() -> Setup {
        Setup {
            task_types: vec![
                json!({"id": "t1", "project_id": null, "code": "feature", "name": "Feature",
                       "icon": "sparkles", "color": "#3fcad8", "default_workflow_id": "w1",
                       "is_builtin": 1, "archived_at": null}),
                json!({"id": "t2", "project_id": "p1", "code": "feature", "name": "Feature (shop)",
                       "icon": "sparkles", "color": "#3fcad8", "default_workflow_id": null,
                       "is_builtin": 0, "archived_at": null}),
                json!({"id": "t3", "project_id": "p2", "code": "x", "name": "Other",
                       "icon": "bug", "color": "#ff0000", "is_builtin": 0}),
                json!({"id": "t4", "project_id": null, "code": "old", "name": "Old",
                       "icon": "bug", "color": "#ff0000", "is_builtin": 0, "archived_at": 5}),
            ],
            workflows: vec![
                json!({"id": "w1", "name": "Standard", "current_version_id": "v1", "archived_at": null}),
                json!({"id": "w2", "name": "TDD", "current_version_id": "v2"}),
                json!({"id": "w3", "name": "Draft only", "current_version_id": null}),
            ],
            workspaces: vec![
                json!({"id": "ws1", "project_id": "p1", "name": "Backend", "status": "active"}),
                json!({"id": "ws2", "project_id": "p1", "name": "Old", "status": "archived"}),
            ],
            sources: vec![
                json!({"id": "s1", "project_id": "p1", "kind": "github", "name": "Issues",
                       "config_json": "{\"repo\":\"acme/shop\"}",
                       "filters_json": "{\"labels\":[\"tako\"]}",
                       "policies_json": "{\"sync_minutes\":10,\"auto_approve\":true}",
                       "initial_state": "inbox", "last_synced_at": 1_000_000}),
                json!({"id": "s0", "project_id": "p1", "kind": "manual", "name": "Manual",
                       "config_json": "{}", "filters_json": "{}", "policies_json": "{}",
                       "initial_state": "inbox"}),
            ],
            mappings: vec![json!({"id": "m1", "level": "workspace", "scope_id": "ws1",
                       "task_type_id": "t1", "workflow_definition_id": "w2"})],
            ..Setup::default()
        }
    }

    #[test]
    fn types_list_global_rows_then_the_projects_with_archived_last() {
        let rows = type_rows(&setup(), Some("p1"));
        let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["t1", "t2", "t4"]);
        assert!(rows[0].builtin && !rows[1].builtin && rows[2].archived);
        assert_eq!(
            usable_workflows(&setup()).len(),
            2,
            "drafts can't be picked"
        );
    }

    #[test]
    fn levels_follow_the_resolution_order_and_read_mappings() {
        let s = setup();
        let ty = type_rows(&s, Some("p1")).remove(0);
        let rows = levels(&s, &ty, Some(("p1", "Shop")));
        let keys: Vec<&str> = rows.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "source:s0",
                "source:s1",
                "pw:ws1",
                "ws:ws1",
                "project:p1",
                "global"
            ]
        );
        let ws = rows.iter().find(|l| l.key == "ws:ws1").unwrap();
        assert_eq!(ws.workflow.as_deref(), Some("w2"));
        assert_eq!(ws.mapping.as_deref(), Some("m1"));
        assert_eq!(rows.last().unwrap().workflow.as_deref(), Some("w1"));
        assert_eq!(levels(&s, &ty, None).len(), 1, "no project: only global");
    }

    #[test]
    fn sources_read_their_json_and_health() {
        let rows = source_rows(&setup(), "p1");
        assert_eq!(rows[0].kind, "manual");
        let gh = &rows[1];
        assert_eq!(gh.repo, "acme/shop");
        assert_eq!(gh.labels, ["tako"]);
        assert_eq!(gh.sync_minutes, 10);
        assert!(gh.auto_approve && gh.auto_start);
        assert!(health(gh, 1_000_000 + 5 * 60_000).1);
        assert!(!health(gh, 1_000_000 + 600 * 60_000).1);
        assert_eq!(health(&rows[0], 0).0, "Tasks you write");
    }

    #[test]
    fn the_type_form_checks_and_sends_takods_fields() {
        let wfs = usable_workflows(&setup());
        let mut f = Form::new_type(None, Some("p1".into()), &wfs);
        f.set(Field::Name, "Spike".into());
        f.set(Field::Code, "spike".into());
        f.set(Field::Color, "teal".into());
        assert_eq!(f.validate().unwrap_err().field, Field::Color);
        f.set(Field::Color, "#3FCAD8".into());
        f.focus_on(Field::Workflow);
        f.step(false);
        assert_eq!(
            f.get(Field::Workflow),
            "w1",
            "options are the usable workflows by name"
        );
        let SetupCall::CreateType(p) = f.validate().unwrap() else {
            panic!("not a create");
        };
        assert_eq!(p.fields["project_id"], "p1");
        assert_eq!(p.fields["code"], "spike");
        assert_eq!(p.fields["default_workflow_id"], "w1");
        let ty = type_rows(&setup(), None).remove(0);
        let edit = Form::edit_type(&ty, &wfs);
        assert!(edit.fields.iter().all(|(x, _)| *x != Field::Code));
        let SetupCall::UpdateType(p) = edit.validate().unwrap() else {
            panic!("not an update");
        };
        assert_eq!(p.id, "t1");
    }

    #[test]
    fn the_source_form_builds_config_filters_and_policies() {
        let s = setup();
        let types = type_rows(&s, Some("p1"));
        let wfs = usable_workflows(&s);
        let mut f = Form::new_source("p1".into(), &types, &wfs);
        assert_eq!(f.validate().unwrap_err().field, Field::Repo);
        f.set(Field::Repo, "acme/shop".into());
        f.set(Field::Labels, "tako, bug".into());
        f.set(Field::Sync, "0".into());
        assert_eq!(f.validate().unwrap_err().field, Field::Sync);
        f.set(Field::Sync, "15".into());
        f.set(Field::Priority, "1".into());
        let SetupCall::CreateSource(p) = f.validate().unwrap() else {
            panic!("not a create");
        };
        assert_eq!(p.fields["kind"], "github");
        assert_eq!(p.fields["config_json"], json!({"repo": "acme/shop"}));
        assert_eq!(p.fields["filters_json"]["labels"], json!(["tako", "bug"]));
        assert_eq!(p.fields["policies_json"]["sync_minutes"], 15);
        assert_eq!(p.fields["default_priority"], 1);
        assert_eq!(p.fields["default_type_id"], Value::Null);

        let manual = source_rows(&s, "p1").remove(0);
        let f = Form::edit_source(&manual, &types, &wfs);
        assert!(f.fields.iter().all(|(x, _)| *x != Field::Repo));
        let SetupCall::UpdateSource(p) = f.validate().unwrap() else {
            panic!("not an update");
        };
        assert!(p.fields.get("config_json").is_none());
    }

    #[test]
    fn the_kind_picker_reshapes_the_form_for_gitlab_slack_and_planio() {
        let s = setup();
        let types = type_rows(&s, Some("p1"));
        let wfs = usable_workflows(&s);
        let mut f = Form::new_source("p1".into(), &types, &wfs);
        assert_eq!(f.choices(Field::Kind)[2], ("slack".into(), "Slack".into()));
        f.set(Field::Labels, "tako".into());
        f.set(Field::Repo, "acme/shop".into());

        f.pick(Field::Kind, "slack");
        let has = |f: &Form, x| f.fields.iter().any(|(y, _)| *y == x);
        assert!(has(&f, Field::TokenEnv) && !has(&f, Field::IncludePrs) && !has(&f, Field::Host));
        assert_eq!(
            f.get(Field::Name),
            "Slack messages",
            "a default name follows the kind"
        );
        assert_eq!(f.get(Field::Labels), "tako", "typed values stay");
        assert_eq!(f.get(Field::Repo), "", "where it reads starts over");
        assert_eq!(f.label(Field::Repo), "Channel");
        f.set(Field::Repo, "general".into());
        assert_eq!(f.validate().unwrap_err().field, Field::Repo);
        f.set(Field::Repo, "C0123ABCD".into());
        f.set(Field::TokenEnv, "HOME".into());
        assert_eq!(f.validate().unwrap_err().field, Field::TokenEnv);
        f.set(Field::TokenEnv, "TAKO_SLACK_TOKEN".into());
        let SetupCall::CreateSource(p) = f.validate().unwrap() else {
            panic!("not a create");
        };
        assert_eq!(p.fields["kind"], "slack");
        assert_eq!(
            p.fields["config_json"],
            json!({"channel": "C0123ABCD", "token_env": "TAKO_SLACK_TOKEN"})
        );
        assert_eq!(p.fields["filters_json"], json!({"labels": ["tako"]}));

        f.pick(Field::Kind, "planio");
        assert_eq!(f.get(Field::TokenEnv), "TAKO_PLANIO_TOKEN");
        f.set(Field::Repo, "shop".into());
        f.set(Field::Host, "evil.example".into());
        assert_eq!(f.validate().unwrap_err().field, Field::Host);
        f.set(Field::Host, "acme.plan.io".into());
        f.set(Field::DoneStatus, "5".into());
        let (kind, config, _) = f.source_config().unwrap();
        assert_eq!(kind, "planio");
        assert_eq!(
            config,
            json!({"host": "acme.plan.io", "project": "shop", "done_status_id": 5,
                   "token_env": "TAKO_PLANIO_TOKEN"})
        );

        f.pick(Field::Kind, "gitlab");
        f.set(Field::Repo, "acme/web/shop".into());
        f.set(Field::Host, String::new());
        let (_, config, filters) = f.source_config().unwrap();
        assert_eq!(config, json!({"project": "acme/web/shop"}));
        assert!(filters.get("include_prs").is_none());
    }

    #[test]
    fn a_saved_slack_source_edits_its_own_fields() {
        let mut s = setup();
        s.sources.push(
            json!({"id": "s2", "project_id": "p1", "kind": "slack", "name": "Bugs",
            "config_json": "{\"channel\":\"C0123ABCD\"}", "filters_json": "{}",
            "policies_json": "{}", "initial_state": "inbox"}),
        );
        let row = source_rows(&s, "p1")
            .into_iter()
            .find(|r| r.id == "s2")
            .unwrap();
        assert_eq!(
            (row.repo.as_str(), row.token_env.as_str()),
            ("C0123ABCD", "TAKO_SLACK_TOKEN")
        );
        let f = Form::edit_source(&row, &[], &[]);
        assert!(
            f.fields.iter().all(|(x, _)| *x != Field::Kind),
            "the kind doesn't change"
        );
        assert_eq!(f.label(Field::Labels), "Reactions");
        let SetupCall::UpdateSource(p) = f.validate().unwrap() else {
            panic!("not an update");
        };
        assert_eq!(p.fields["config_json"]["channel"], "C0123ABCD");
    }

    #[test]
    fn text_settings_write_text_or_a_list_at_their_scope() {
        let key = super::super::model::PIPELINE[1];
        let mut f = Form::setting_text(&key, Scope::Project("p1".into()), &json!("make check"));
        assert_eq!(f.get(Field::Value), "make check");
        f.set(Field::Value, " make smoke ".into());
        let SetupCall::SetSetting(p) = f.validate().unwrap() else {
            panic!("not a setting");
        };
        assert_eq!(
            (p.scope.as_str(), p.value),
            ("project", json!("make smoke"))
        );
        let checks = super::super::model::MERGE[2];
        let mut f = Form::setting_text(&checks, Scope::Global, &json!(["ci"]));
        assert_eq!(f.get(Field::Value), "ci");
        f.set(Field::Value, "ci, lint".into());
        let SetupCall::SetSetting(p) = f.validate().unwrap() else {
            panic!("not a setting");
        };
        assert_eq!(p.value, json!(["ci", "lint"]));
    }
}
