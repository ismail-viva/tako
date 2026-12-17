//! The Settings screen's pure parts: its sections, the keys it edits with their limits, values
//! as takod resolves them, and the work mode and template forms.

use serde_json::{Map, Value, json};
use tako_proto::setup::{
    CreateParams, SettingSetParams, TemplateDuplicateParams, TemplateResetParams, UpdateParams,
    WorkModeResetParams,
};

use crate::connection::SetupCall;
use crate::store::Setup;

/// One entry of the section list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Section {
    /// What the list and the heading say.
    pub(crate) name: &'static str,
    /// The line under the heading.
    pub(crate) desc: &'static str,
}

/// Settings part one's sections, in the design's order.
pub(crate) const SECTIONS: [Section; 4] = [
    Section {
        name: "General",
        desc: "How Tako looks and how it starts.",
    },
    Section {
        name: "Automation",
        desc: "How far Tako goes before it asks you. Pick a scope to override the global defaults.",
    },
    Section {
        name: "Work modes",
        desc: "How a task is run. Built-ins can be changed, duplicated or reset. A project row \
               with the same code overrides the global one.",
    },
    Section {
        name: "Prompt templates",
        desc: "Text Tako gives to agents or shows you. One template per kind is active.",
    },
];

/// What kind of control a key gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A switch.
    Bool,
    /// A number with − and + inside takod's limits.
    Int {
        /// The smallest value takod takes.
        min: i64,
        /// The largest value takod takes.
        max: i64,
    },
    /// One of the theme names.
    Theme,
}

/// A setting the screen edits; `default` is takod's schema default, as JSON.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key {
    /// The setting key.
    pub(crate) key: &'static str,
    /// The row's title.
    pub(crate) title: &'static str,
    /// The row's help line.
    pub(crate) help: &'static str,
    /// Its control.
    pub(crate) kind: Kind,
    /// takod's default, as JSON text.
    pub(crate) default: &'static str,
}

const fn key(
    key: &'static str,
    title: &'static str,
    help: &'static str,
    kind: Kind,
    default: &'static str,
) -> Key {
    Key {
        key,
        title,
        help,
        kind,
        default,
    }
}

/// General: Appearance.
pub(crate) const APPEARANCE: [Key; 4] = [
    key(
        "ui.follow_system",
        "Match the system",
        "Light theme by day, dark theme at night",
        Kind::Bool,
        "false",
    ),
    key(
        "ui.theme",
        "Theme",
        "Used when the system appearance isn't followed",
        Kind::Theme,
        "\"tako-dark\"",
    ),
    key(
        "ui.theme_light",
        "Light theme",
        "Used by day when matching the system",
        Kind::Theme,
        "\"tako-light\"",
    ),
    key(
        "ui.theme_dark",
        "Dark theme",
        "Used at night when matching the system",
        Kind::Theme,
        "\"tako-dark\"",
    ),
];

/// General: App.
pub(crate) const APP: [Key; 1] = [key(
    "ui.launch_at_login",
    "Open at login",
    "The daemon keeps running either way",
    Kind::Bool,
    "false",
)];

/// Automation: the policy switches.
pub(crate) const POLICY: [Key; 4] = [
    key(
        "automation.auto_queue",
        "Queue valid tasks without me",
        "A task that passes intake joins the queue",
        Kind::Bool,
        "true",
    ),
    key(
        "automation.auto_assign",
        "Let the planner pick agents",
        "Off means you assign every work item",
        Kind::Bool,
        "true",
    ),
    key(
        "automation.plan_approval",
        "Approve plans before work starts",
        "Agents wait until you accept the plan",
        Kind::Bool,
        "false",
    ),
    key(
        "automation.auto_merge",
        "Merge without my approval",
        "Only when every required check passes",
        Kind::Bool,
        "false",
    ),
];

/// Automation: the limits.
pub(crate) const LIMITS: [Key; 4] = [
    key(
        "automation.max_parallel_tasks",
        "Tasks running at once",
        "Per project, 1 to 50",
        Kind::Int { min: 1, max: 50 },
        "2",
    ),
    key(
        "automation.max_retries",
        "Retries before reassigning",
        "Per work item, 0 to 10",
        Kind::Int { min: 0, max: 10 },
        "2",
    ),
    key(
        "automation.max_qa_iterations",
        "QA cycles before blocking",
        "Test and fix rounds, 1 to 50",
        Kind::Int { min: 1, max: 50 },
        "5",
    ),
    key(
        "automation.stall_minutes",
        "Minutes without progress",
        "Then the task counts as stalled, 1 to 1440",
        Kind::Int { min: 1, max: 1440 },
        "20",
    ),
];

/// The keys section `at` lists, in row order; empty for the editors.
pub(crate) fn keys(at: usize) -> Vec<Key> {
    match at {
        0 => APPEARANCE.iter().chain(APP.iter()).copied().collect(),
        1 => POLICY.iter().chain(LIMITS.iter()).copied().collect(),
        _ => Vec::new(),
    }
}

/// Where a setting is written: everywhere, or one project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    /// The global row.
    #[default]
    Global,
    /// One project's row (its id).
    Project(String),
}

/// Where a shown value comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// No row: takod's default.
    Default,
    /// The global row.
    Global,
    /// The project's own row.
    Project,
}

impl Source {
    /// The note after a row's title.
    pub(crate) fn note(self, scope: &Scope) -> &'static str {
        match (self, scope) {
            (Self::Default, _) => "built-in default",
            (Self::Global, Scope::Project(_)) => "set globally",
            (Self::Global, Scope::Global) | (Self::Project, Scope::Global) => "",
            (Self::Project, Scope::Project(_)) => "this project",
        }
    }
}

fn row_value(setup: &Setup, key: &str, scope: &str, id: Option<&str>) -> Option<Value> {
    setup
        .settings
        .iter()
        .find(|s| {
            // Global rows carry an empty scope id.
            text(s, "key") == key
                && text(s, "scope") == scope
                && (id.is_none() || s.get("scope_id").and_then(Value::as_str) == id)
        })
        .and_then(|s| match s.get("value_json") {
            Some(Value::String(raw)) => serde_json::from_str(raw).ok(),
            other => other.cloned(),
        })
}

/// A key's value at `scope` as takod's lookup gives it, and where it came from.
pub(crate) fn resolve(setup: &Setup, key: &Key, scope: &Scope) -> (Value, Source) {
    if let Scope::Project(id) = scope
        && let Some(v) = row_value(setup, key.key, "project", Some(id))
    {
        return (v, Source::Project);
    }
    if let Some(v) = row_value(setup, key.key, "global", None) {
        return (v, Source::Global);
    }
    (
        serde_json::from_str(key.default).unwrap_or(Value::Null),
        Source::Default,
    )
}

/// `setting.set` for `key` at `scope`.
pub(crate) fn set(key: &str, scope: &Scope, value: Value) -> SetupCall {
    let (scope, scope_id) = match scope {
        Scope::Global => ("global".to_owned(), None),
        Scope::Project(id) => ("project".to_owned(), Some(id.clone())),
    };
    SetupCall::SetSetting(SettingSetParams {
        key: key.to_owned(),
        scope,
        scope_id,
        value,
    })
}

/// A number moved by `delta`, kept inside the key's limits; `None` when nothing changes.
pub(crate) fn step(value: &Value, kind: Kind, delta: i64) -> Option<Value> {
    let Kind::Int { min, max } = kind else {
        return None;
    };
    let now = value.as_i64().unwrap_or(min);
    let to = now.saturating_add(delta).clamp(min, max);
    (to != now).then(|| json!(to))
}

/// The item after (or before) `now` in `list`, wrapping.
pub(crate) fn cycle<'a>(list: &[&'a str], now: &str, back: bool) -> &'a str {
    let n = list.len();
    if n == 0 {
        return "";
    }
    let at = list.iter().position(|x| *x == now).unwrap_or(0);
    list[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn flag(v: &Value, k: &str) -> Option<bool> {
    match v.get(k) {
        Some(Value::Bool(b)) => Some(*b),
        Some(Value::Number(n)) => Some(n.as_i64() != Some(0)),
        _ => None,
    }
}

fn list(v: &Value, k: &str) -> Vec<String> {
    let parsed = match v.get(k) {
        Some(Value::String(raw)) => serde_json::from_str(raw).unwrap_or(Value::Null),
        other => other.cloned().unwrap_or(Value::Null),
    };
    parsed
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn live(v: &Value) -> bool {
    v.get("archived_at").is_none_or(Value::is_null)
}

/// A work mode row as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mode {
    /// Its id.
    pub(crate) id: String,
    /// Its code (`tdd`).
    pub(crate) code: String,
    /// Its display name.
    pub(crate) name: String,
    /// One line on what it's for.
    pub(crate) description: String,
    /// What agents are told, with template variables.
    pub(crate) instructions: String,
    /// Work item kinds in order.
    pub(crate) order: Vec<String>,
    /// `policy`, `always` or `never`.
    pub(crate) approval: &'static str,
    /// Checks that must pass.
    pub(crate) checks: Vec<String>,
    /// Whether agents may change code.
    pub(crate) code_changes: bool,
    /// Its definition of done.
    pub(crate) done: String,
    /// Shipped with Tako.
    pub(crate) builtin: bool,
    /// Its project's name, for a project's own row.
    pub(crate) project: Option<String>,
}

/// The work modes: global rows, then each project's own, archived ones left out.
pub(crate) fn modes(setup: &Setup) -> Vec<Mode> {
    let project_name = |id: &str| {
        setup
            .projects
            .iter()
            .find(|p| text(p, "id") == id)
            .map_or_else(|| id.to_owned(), |p| text(p, "name").to_owned())
    };
    let mut out: Vec<Mode> = setup
        .work_modes
        .iter()
        .filter(|m| live(m))
        .map(|m| Mode {
            id: text(m, "id").to_owned(),
            code: text(m, "code").to_owned(),
            name: text(m, "name").to_owned(),
            description: text(m, "description").to_owned(),
            instructions: text(m, "instructions").to_owned(),
            order: list(m, "work_item_order_json"),
            approval: match flag(m, "plan_approval") {
                None => "policy",
                Some(true) => "always",
                Some(false) => "never",
            },
            checks: list(m, "required_checks_json"),
            code_changes: flag(m, "allow_code_changes").unwrap_or(true),
            done: text(m, "definition_of_done").to_owned(),
            builtin: flag(m, "is_builtin").unwrap_or(false),
            project: m
                .get("project_id")
                .and_then(Value::as_str)
                .map(project_name),
        })
        .collect();
    out.sort_by_key(|m| m.project.is_some());
    out
}

/// The template kinds, in the design's order; others follow by name.
pub(crate) const KINDS: [&str; 7] = [
    "launch",
    "intake",
    "recap",
    "review_summary",
    "message_header",
    "clarification",
    "definition_of_done",
];

/// A kind as a heading says it.
pub(crate) fn kind_label(kind: &str) -> String {
    let mut s = kind.replace('_', " ");
    if let Some(first) = s.get(..1).map(str::to_uppercase) {
        s.replace_range(..1, &first);
    }
    s
}

/// A template row as the editor shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Template {
    /// Its id.
    pub(crate) id: String,
    /// `launch`, `intake`, ….
    pub(crate) kind: String,
    /// Its name; `template.<kind>` picks one by name.
    pub(crate) name: String,
    /// Its text, with `{{variables}}`.
    pub(crate) body: String,
    /// Shipped with Tako.
    pub(crate) builtin: bool,
    /// The one `template.<kind>` picks globally.
    pub(crate) active: bool,
}

/// The templates, grouped by kind in [`KINDS`] order, each marked when it's the active one.
pub(crate) fn templates(setup: &Setup) -> Vec<Template> {
    let mut out: Vec<Template> = setup
        .templates
        .iter()
        .filter(|t| t.get("project_id").is_none_or(Value::is_null))
        .map(|t| {
            let kind = text(t, "kind").to_owned();
            let name = text(t, "name").to_owned();
            let active = active_name(setup, &kind) == name;
            Template {
                id: text(t, "id").to_owned(),
                builtin: flag(t, "is_builtin").unwrap_or(false),
                body: text(t, "body").to_owned(),
                kind,
                name,
                active,
            }
        })
        .collect();
    let rank = |k: &str| KINDS.iter().position(|x| *x == k).unwrap_or(KINDS.len());
    out.sort_by(|a, b| {
        (rank(&a.kind), &a.kind, !a.builtin, &a.name).cmp(&(
            rank(&b.kind),
            &b.kind,
            !b.builtin,
            &b.name,
        ))
    });
    out
}

/// The template name `template.<kind>` picks globally.
pub(crate) fn active_name(setup: &Setup, kind: &str) -> String {
    row_value(setup, &format!("template.{kind}"), "global", None)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "default".to_owned())
}

/// The work item kinds a mode's order may list.
pub(crate) const ITEM_KINDS: [&str; 5] = ["implement", "test", "review", "fix", "verify"];

/// The checks a mode may require.
pub(crate) const CHECKS: [&str; 4] = ["test", "review", "build", "lint"];

/// A form field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// Mode or template name.
    Name,
    /// Mode code (new modes only).
    Code,
    /// Mode description.
    Description,
    /// Mode instructions.
    Instructions,
    /// Work item order, comma separated.
    Order,
    /// Plan approval: policy, always or never.
    Approval,
    /// Required checks, comma separated.
    Checks,
    /// Code changes allowed: yes or no.
    CodeChanges,
    /// Definition of done.
    Done,
    /// Template body.
    Body,
}

impl Field {
    /// The label left of the field.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Code => "Code",
            Self::Description => "Description",
            Self::Instructions => "Instructions",
            Self::Order => "Work items",
            Self::Approval => "Plan approval",
            Self::Checks => "Checks",
            Self::CodeChanges => "Code changes",
            Self::Done => "Done when",
            Self::Body => "Body",
        }
    }

    /// The hint in an empty field.
    pub(crate) fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "Strict TDD",
            Self::Code => "strict_tdd",
            Self::Description => "One line on when to use it",
            Self::Instructions => "What agents are told, e.g. Claim {{task.key}} first.",
            Self::Order => "test, implement, review",
            Self::Checks => "None yet, e.g. test, review",
            Self::Done => "None yet, e.g. - [ ] Tests pass",
            Self::Body => "You are {{agent.name}} on {{task.key}}.",
            Self::Approval | Self::CodeChanges => "",
        }
    }

    /// Picked from a few options.
    pub(crate) fn choice(self) -> bool {
        matches!(self, Self::Approval | Self::CodeChanges)
    }

    /// Takes several lines.
    pub(crate) fn multiline(self) -> bool {
        matches!(self, Self::Instructions | Self::Done | Self::Body)
    }

    /// Set in a monospaced font.
    pub(crate) fn mono(self) -> bool {
        matches!(self, Self::Code | Self::Order | Self::Checks | Self::Body)
    }

    /// The options of a choice field.
    pub(crate) fn options(self) -> &'static [&'static str] {
        match self {
            Self::Approval => &["policy", "always", "never"],
            Self::CodeChanges => &["yes", "no"],
            _ => &[],
        }
    }
}

/// What a form makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormKind {
    /// A new global work mode.
    NewMode,
    /// Editing a work mode.
    EditMode {
        /// Its id.
        id: String,
    },
    /// A new global template of a kind.
    NewTemplate {
        /// Its kind.
        kind: String,
    },
    /// Editing a template.
    EditTemplate {
        /// Its id.
        id: String,
    },
}

/// Why a form can't be sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid {
    /// The field to fix.
    pub(crate) field: Field,
    /// What's wrong.
    pub(crate) message: String,
}

/// A work mode or template form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// What it makes.
    pub(crate) kind: FormKind,
    /// The fields and their text, in order.
    pub(crate) fields: Vec<(Field, String)>,
    /// The focused field's index.
    pub(crate) focus: usize,
    /// Why takod (or the form) refused it.
    pub(crate) error: Option<Invalid>,
    /// Sent; waiting for takod.
    pub(crate) submitting: bool,
}

fn joined(items: &[String]) -> String {
    items.join(", ")
}

fn split(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Form {
    fn new(kind: FormKind, fields: Vec<(Field, String)>) -> Self {
        Self {
            kind,
            fields,
            focus: 0,
            error: None,
            submitting: false,
        }
    }

    /// A new work mode, starting from `from` when duplicating.
    pub(crate) fn new_mode(from: Option<&Mode>) -> Self {
        let base = from.cloned().unwrap_or(Mode {
            order: vec!["implement".into(), "test".into(), "review".into()],
            approval: "policy",
            checks: vec!["test".into(), "review".into()],
            code_changes: true,
            ..Mode::default()
        });
        let (name, code) = match from {
            Some(m) => (format!("{} copy", m.name), format!("{}_copy", m.code)),
            None => (String::new(), String::new()),
        };
        Self::new(
            FormKind::NewMode,
            vec![
                (Field::Name, name),
                (Field::Code, code),
                (Field::Description, base.description.clone()),
                (Field::Instructions, base.instructions.clone()),
                (Field::Order, joined(&base.order)),
                (Field::Approval, base.approval.to_owned()),
                (Field::Checks, joined(&base.checks)),
                (Field::CodeChanges, yes_no(base.code_changes)),
                (Field::Done, base.done),
            ],
        )
    }

    /// Editing `m`.
    pub(crate) fn edit_mode(m: &Mode) -> Self {
        let mut f = Self::new_mode(Some(m));
        f.kind = FormKind::EditMode { id: m.id.clone() };
        f.fields.retain(|(field, _)| *field != Field::Code);
        f.set(Field::Name, m.name.clone());
        f
    }

    /// A new template of `kind`, starting from `from`'s body when given.
    pub(crate) fn new_template(kind: &str, from: Option<&Template>) -> Self {
        Self::new(
            FormKind::NewTemplate {
                kind: kind.to_owned(),
            },
            vec![
                (
                    Field::Name,
                    from.map(|t| format!("{}-copy", t.name)).unwrap_or_default(),
                ),
                (
                    Field::Body,
                    from.map(|t| t.body.clone()).unwrap_or_default(),
                ),
            ],
        )
    }

    /// Editing template `t`.
    pub(crate) fn edit_template(t: &Template) -> Self {
        let mut f = Self::new(
            FormKind::EditTemplate { id: t.id.clone() },
            vec![(Field::Name, t.name.clone()), (Field::Body, t.body.clone())],
        );
        f.focus = 1;
        f
    }

    /// The sheet's title.
    pub(crate) fn title(&self) -> &'static str {
        match self.kind {
            FormKind::NewMode => "New work mode",
            FormKind::EditMode { .. } => "Edit work mode",
            FormKind::NewTemplate { .. } => "New template",
            FormKind::EditTemplate { .. } => "Edit template",
        }
    }

    /// The text of `field`.
    pub(crate) fn get(&self, field: Field) -> &str {
        self.fields
            .iter()
            .find(|(f, _)| *f == field)
            .map_or("", |(_, v)| v.as_str())
    }

    fn set(&mut self, field: Field, value: String) {
        if let Some((_, v)) = self.fields.iter_mut().find(|(f, _)| *f == field) {
            *v = value;
        }
    }

    /// The focused field.
    pub(crate) fn focused(&self) -> Field {
        self.fields.get(self.focus).map_or(Field::Name, |(f, _)| *f)
    }

    /// Focuses `field`.
    pub(crate) fn focus_on(&mut self, field: Field) {
        if let Some(i) = self.fields.iter().position(|(f, _)| *f == field) {
            self.focus = i;
        }
    }

    /// Tab (or shift tab).
    pub(crate) fn tab(&mut self, back: bool) {
        let n = self.fields.len().max(1);
        self.focus = if back {
            (self.focus + n - 1) % n
        } else {
            (self.focus + 1) % n
        };
    }

    /// Types `text` into the focused text field.
    pub(crate) fn type_text(&mut self, text: &str) {
        let f = self.focused();
        if f.choice() || (text == "\n" && !f.multiline()) {
            return;
        }
        if let Some((_, v)) = self.fields.get_mut(self.focus) {
            v.push_str(text);
        }
        self.error = None;
    }

    /// Deletes the last character of the focused text field.
    pub(crate) fn backspace(&mut self) {
        if self.focused().choice() {
            return;
        }
        if let Some((_, v)) = self.fields.get_mut(self.focus) {
            v.pop();
        }
        self.error = None;
    }

    /// Moves a choice field to its previous or next option.
    pub(crate) fn step(&mut self, back: bool) {
        let f = self.focused();
        if !f.choice() {
            return;
        }
        let now = self.get(f).to_owned();
        self.set(f, cycle(f.options(), &now, back).to_owned());
    }

    /// Picks `option` for choice field `field`.
    pub(crate) fn pick(&mut self, field: Field, option: &str) {
        self.set(field, option.to_owned());
    }

    /// The body a template form previews.
    pub(crate) fn body(&self) -> Option<&str> {
        self.fields
            .iter()
            .any(|(f, _)| *f == Field::Body)
            .then(|| self.get(Field::Body))
    }

    /// Checks the form and turns it into takod's call.
    pub(crate) fn validate(&self) -> Result<SetupCall, Invalid> {
        let bad = |field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let name = self.get(Field::Name).trim();
        if name.is_empty() {
            return Err(bad(Field::Name, "give it a name"));
        }
        match &self.kind {
            FormKind::NewTemplate { kind } => {
                let mut f = Map::new();
                f.insert("kind".into(), json!(kind));
                f.insert("name".into(), json!(name));
                f.insert("body".into(), json!(self.get(Field::Body)));
                Ok(SetupCall::CreateTemplate(CreateParams { fields: f }))
            }
            FormKind::EditTemplate { id } => {
                let mut f = Map::new();
                f.insert("name".into(), json!(name));
                f.insert("body".into(), json!(self.get(Field::Body)));
                Ok(SetupCall::UpdateTemplate(UpdateParams {
                    id: id.clone(),
                    fields: f,
                }))
            }
            FormKind::NewMode | FormKind::EditMode { .. } => {
                let order = split(self.get(Field::Order));
                if let Some(x) = order.iter().find(|x| !ITEM_KINDS.contains(&x.as_str())) {
                    return Err(bad(
                        Field::Order,
                        &format!("{x} isn't a work item; use {}", ITEM_KINDS.join(", ")),
                    ));
                }
                let checks = split(self.get(Field::Checks));
                if let Some(x) = checks.iter().find(|x| !CHECKS.contains(&x.as_str())) {
                    return Err(bad(
                        Field::Checks,
                        &format!("{x} isn't a check; use {}", CHECKS.join(", ")),
                    ));
                }
                let mut f = Map::new();
                f.insert("name".into(), json!(name));
                f.insert(
                    "description".into(),
                    json!(self.get(Field::Description).trim()),
                );
                f.insert("instructions".into(), json!(self.get(Field::Instructions)));
                f.insert("work_item_order_json".into(), json!(order));
                f.insert(
                    "plan_approval".into(),
                    match self.get(Field::Approval) {
                        "always" => json!(true),
                        "never" => json!(false),
                        _ => Value::Null,
                    },
                );
                f.insert("required_checks_json".into(), json!(checks));
                f.insert(
                    "allow_code_changes".into(),
                    json!(self.get(Field::CodeChanges) != "no"),
                );
                f.insert("definition_of_done".into(), json!(self.get(Field::Done)));
                match &self.kind {
                    FormKind::EditMode { id } => Ok(SetupCall::UpdateWorkMode(UpdateParams {
                        id: id.clone(),
                        fields: f,
                    })),
                    _ => {
                        let code = self.get(Field::Code).trim();
                        let ok = code.chars().next().is_some_and(|c| c.is_ascii_lowercase())
                            && code
                                .chars()
                                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
                        if !ok {
                            return Err(bad(
                                Field::Code,
                                "lower-case letters, digits and _, starting with a letter",
                            ));
                        }
                        f.insert("code".into(), json!(code));
                        Ok(SetupCall::CreateWorkMode(CreateParams { fields: f }))
                    }
                }
            }
        }
    }
}

fn yes_no(b: bool) -> String {
    if b { "yes" } else { "no" }.to_owned()
}

/// `template.duplicate` of `t` as `<name>-copy`.
pub(crate) fn duplicate_template(t: &Template) -> SetupCall {
    SetupCall::DuplicateTemplate(TemplateDuplicateParams {
        id: t.id.clone(),
        name: format!("{}-copy", t.name),
    })
}

/// `template.reset` of a built-in template; `None` for others.
pub(crate) fn reset_template(t: &Template) -> Option<SetupCall> {
    t.builtin.then(|| {
        SetupCall::ResetTemplate(TemplateResetParams {
            kind: t.kind.clone(),
            name: t.name.clone(),
        })
    })
}

/// `work_mode.reset` of a built-in global mode; `None` for others.
pub(crate) fn reset_mode(m: &Mode) -> Option<SetupCall> {
    (m.builtin && m.project.is_none()).then(|| {
        SetupCall::ResetWorkMode(WorkModeResetParams {
            code: m.code.clone(),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Setup {
        Setup {
            projects: vec![json!({"id": "p1", "name": "Shop"})],
            settings: vec![
                json!({"scope": "global", "scope_id": "",
                       "key": "automation.max_parallel_tasks", "value_json": "3"}),
                json!({"scope": "project", "scope_id": "p1",
                       "key": "automation.max_parallel_tasks", "value_json": "6"}),
                json!({"scope": "global", "scope_id": null,
                       "key": "template.launch", "value_json": "\"strict\""}),
            ],
            work_modes: vec![
                json!({"id": "m2", "code": "tdd", "name": "TDD", "project_id": "p1",
                       "work_item_order_json": "[\"test\",\"implement\"]",
                       "plan_approval": 1, "is_builtin": 0, "allow_code_changes": 1}),
                json!({"id": "m1", "code": "standard", "name": "Standard",
                       "work_item_order_json": "[\"implement\",\"test\",\"review\"]",
                       "required_checks_json": "[\"test\"]",
                       "plan_approval": null, "is_builtin": 1, "allow_code_changes": 0}),
            ],
            templates: vec![
                json!({"id": "t2", "kind": "intake", "name": "default", "body": "Read it",
                       "is_builtin": 1}),
                json!({"id": "t3", "kind": "launch", "name": "strict", "body": "STRICT",
                       "is_builtin": 0}),
                json!({"id": "t1", "kind": "launch", "name": "default",
                       "body": "You are {{agent.name}}", "is_builtin": 1}),
            ],
            ..Setup::default()
        }
    }

    /// A value comes from the project row, then the global row, then takod's default.
    #[test]
    fn values_resolve_like_takod_and_round_trip_to_setting_set() {
        let s = setup();
        let max = LIMITS[0];
        let p1 = Scope::Project("p1".into());
        assert_eq!(resolve(&s, &max, &p1), (json!(6), Source::Project));
        assert_eq!(
            resolve(&s, &max, &Scope::Global),
            (json!(3), Source::Global)
        );
        assert_eq!(
            resolve(&s, &LIMITS[1], &p1),
            (json!(2), Source::Default),
            "no row: the schema default"
        );
        assert_eq!(Source::Global.note(&p1), "set globally");
        assert_eq!(Source::Default.note(&Scope::Global), "built-in default");

        // + on 50 stays put; − moves inside the limits; a switch flips.
        assert_eq!(step(&json!(50), max.kind, 1), None);
        assert_eq!(step(&json!(6), max.kind, -1), Some(json!(5)));
        assert_eq!(step(&json!(1), max.kind, -1), None);
        let SetupCall::SetSetting(p) = set(max.key, &p1, json!(5)) else {
            panic!("not setting.set");
        };
        assert_eq!(
            (
                p.key.as_str(),
                p.scope.as_str(),
                p.scope_id.as_deref(),
                p.value
            ),
            (
                "automation.max_parallel_tasks",
                "project",
                Some("p1"),
                json!(5)
            )
        );
        let SetupCall::SetSetting(p) = set("ui.launch_at_login", &Scope::Global, json!(true))
        else {
            panic!("not setting.set");
        };
        assert_eq!((p.scope.as_str(), p.scope_id), ("global", None));
        assert_eq!(cycle(&["a", "b", "c"], "a", true), "c");
    }

    #[test]
    fn work_modes_and_templates_read_their_rows() {
        let s = setup();
        let m = modes(&s);
        assert_eq!(
            m.iter().map(|m| m.code.as_str()).collect::<Vec<_>>(),
            ["standard", "tdd"],
            "global first"
        );
        assert_eq!(
            (m[0].approval, m[0].code_changes, m[0].builtin),
            ("policy", false, true)
        );
        assert_eq!(
            (m[1].approval, m[1].project.as_deref()),
            ("always", Some("Shop"))
        );
        assert!(reset_mode(&m[0]).is_some() && reset_mode(&m[1]).is_none());

        let t = templates(&s);
        assert_eq!(
            t.iter()
                .map(|t| (t.kind.as_str(), t.name.as_str(), t.active))
                .collect::<Vec<_>>(),
            [
                ("launch", "default", false),
                ("launch", "strict", true),
                ("intake", "default", true)
            ]
        );
        assert_eq!(kind_label("review_summary"), "Review summary");
    }

    /// The forms send what takod's work mode and template calls take, and catch bad input
    /// before it goes.
    #[test]
    fn forms_send_takods_fields() {
        let s = setup();
        let std = &modes(&s)[0];
        let mut f = Form::new_mode(Some(std));
        assert_eq!(
            (f.get(Field::Name), f.get(Field::Code)),
            ("Standard copy", "standard_copy")
        );
        f.focus_on(Field::Approval);
        f.step(false);
        f.focus_on(Field::Order);
        f.type_text(", nap");
        assert_eq!(f.validate().unwrap_err().field, Field::Order);
        for _ in 0..5 {
            f.backspace();
        }
        let Ok(SetupCall::CreateWorkMode(p)) = f.validate() else {
            panic!("not work_mode.create");
        };
        assert_eq!(p.fields["code"], "standard_copy");
        assert_eq!(p.fields["plan_approval"], json!(true));
        assert_eq!(
            p.fields["work_item_order_json"],
            json!(["implement", "test", "review"])
        );
        assert_eq!(p.fields["allow_code_changes"], json!(false));

        let mut e = Form::edit_mode(std);
        assert!(e.fields.iter().all(|(f, _)| *f != Field::Code));
        e.focus_on(Field::Name);
        while !e.get(Field::Name).is_empty() {
            e.backspace();
        }
        assert_eq!(e.validate().unwrap_err().field, Field::Name);

        let tpl = &templates(&s)[0];
        let mut te = Form::edit_template(tpl);
        assert_eq!(te.focused(), Field::Body);
        te.type_text("\non {{task.key}}");
        assert_eq!(te.body(), Some("You are {{agent.name}}\non {{task.key}}"));
        let Ok(SetupCall::UpdateTemplate(p)) = te.validate() else {
            panic!("not template.update");
        };
        assert_eq!(
            (p.id.as_str(), &p.fields["name"]),
            ("t1", &json!("default"))
        );
        assert!(Form::edit_mode(std).body().is_none());
        assert!(matches!(
            duplicate_template(tpl),
            SetupCall::DuplicateTemplate(TemplateDuplicateParams { ref name, .. }) if name == "default-copy"
        ));
    }
}
