//! The Agents screen's view model: the roster and one agent's detail from takod's setup rows,
//! its current work and history from the session rows, the permission editor and the forms.
//! Pure: no GPUI, no IO.

use serde_json::{Map, Value, json};
use tako_core::handle::CodeName;
use tako_proto::setup::{CreateParams, UpdateParams};

use crate::components::avatar;
use crate::connection::SetupCall;
use crate::store::{Setup, WorkRows};

/// The standing roles takod takes, in the design's order, with their labels.
pub(crate) const ROLES: [(&str, &str); 6] = [
    ("planner", "Planner"),
    ("developer", "Developer"),
    ("tester", "Tester"),
    ("reviewer", "Reviewer"),
    ("designer", "Designer"),
    ("custom", "Custom"),
];

/// What each role's outfit is (the design's `ROLE_LOOK`).
pub(crate) fn role_look(role: &str) -> &'static str {
    match role {
        "planner" => "hard hat and vest",
        "developer" => "hoodie and headphones",
        "tester" => "lab coat and goggles",
        "reviewer" => "blazer, tie and glasses",
        "designer" => "beret and turtleneck",
        _ => "everyday clothes",
    }
}

/// The design's reasoning efforts (shown, not stored: takod has no field for them yet).
pub(crate) const EFFORTS: [&str; 3] = ["low", "medium", "high"];

/// The design's permission modes (shown, not stored: takod has no field for them yet).
pub(crate) const PERM_MODES: [&str; 3] = [
    "Ask each time",
    "Auto-approve edits",
    "Full auto in worktree",
];

/// The worktree modes.
pub(crate) const WORKTREES: [&str; 3] = ["own", "shared", "shared_aware"];

/// The permission flags: key, label and what it allows (the design's `PERMS`).
pub(crate) const PERMS: [(&str, &str, &str); 6] = [
    (
        "may_merge",
        "May merge",
        "Merge the task branch after approval",
    ),
    (
        "may_approve",
        "May approve work",
        "Pass reviews for agents of lower rank",
    ),
    (
        "may_assign",
        "May assign agents",
        "Pick who works on each item",
    ),
    (
        "may_spawn_agents",
        "May start helper agents",
        "Open extra sessions for sub-work",
    ),
    (
        "may_message_user",
        "May message you",
        "Ask you questions while working",
    ),
    (
        "may_create_task",
        "May create tasks",
        "File follow-up tasks it finds",
    ),
];

/// The tools the editor offers (the design's `TOOLS`).
pub(crate) const TOOLS: [&str; 5] = ["Read", "Edit", "Bash", "WebFetch", "tako"];

/// The detail's tabs, with their keys.
pub(crate) const TABS: [(&str, &str); 5] = [
    ("Profile", "1"),
    ("Model and CLI", "2"),
    ("Rules", "3"),
    ("Permissions", "4"),
    ("Work", "5"),
];

fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn int(v: &Value, k: &str) -> i64 {
    v.get(k).and_then(Value::as_i64).unwrap_or_default()
}

/// A JSON column, sent as text or as a value.
fn json_col(v: &Value, k: &str) -> Value {
    match v.get(k) {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

/// The role's label.
pub(crate) fn role_label(code: &str) -> &'static str {
    ROLES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or("Custom", |(_, l)| l)
}

/// The avatar character: the agent's icon when it names one, else one picked from its code
/// name, so it stays the same everywhere.
pub(crate) fn character(icon: &str, code_name: &str) -> String {
    let chars = avatar::characters();
    if chars.iter().any(|c| c == icon) && icon != "human" {
        return icon.to_owned();
    }
    let pool: Vec<&String> = chars.iter().filter(|c| *c != "human").collect();
    if pool.is_empty() {
        return "tako".into();
    }
    let sum = code_name
        .bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31) + usize::from(b));
    pool[sum % pool.len()].clone()
}

/// The avatar colour: the agent's own, else one picked from its code name.
pub(crate) fn color(own: &str, code_name: &str) -> String {
    if !own.is_empty() {
        return own.to_owned();
    }
    // Gray is left out of the picks: it reads as disabled.
    let picks: Vec<&str> = avatar::COLORS
        .iter()
        .map(|c| c.0)
        .filter(|c| *c != "gray")
        .collect();
    let sum = code_name.bytes().map(usize::from).sum::<usize>();
    picks
        .get(sum % picks.len().max(1))
        .copied()
        .unwrap_or("indigo")
        .to_owned()
}

/// The avatar's outfit for a standing role (custom dresses as a developer).
pub(crate) fn outfit(role: &str) -> &str {
    if avatar::roles().iter().any(|r| r == role) {
        role
    } else {
        "developer"
    }
}

/// A roster row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// The agent's id.
    pub(crate) id: String,
    /// Display name.
    pub(crate) name: String,
    /// Title, else the role, and the CLI.
    pub(crate) sub: String,
    /// The standing role.
    pub(crate) role: String,
    /// active or inactive.
    pub(crate) status: String,
    /// Live sessions now.
    pub(crate) live: usize,
    /// Avatar character.
    pub(crate) character: String,
    /// Avatar colour.
    pub(crate) color: String,
}

fn cli_code(setup: &Setup, id: &str) -> String {
    setup
        .cli_adapters
        .iter()
        .find(|a| text(a, "id") == id)
        .map(|a| text(a, "code"))
        .unwrap_or_default()
}

/// Whether a session status counts as live.
fn is_live(status: &str) -> bool {
    matches!(status, "starting" | "running" | "idle" | "waiting")
}

/// The agents that aren't retired, in takod's order.
pub(crate) fn roster(setup: &Setup, work: Option<&WorkRows>) -> Vec<Row> {
    setup
        .agents
        .iter()
        .filter(|a| text(a, "status") != "retired")
        .map(|a| {
            let id = text(a, "id");
            let code = text(a, "code_name");
            let role = text(a, "role");
            let title = text(a, "title");
            let who = if title.is_empty() {
                role_label(&role).to_owned()
            } else {
                title
            };
            let live = work.map_or(0, |w| {
                w.sessions
                    .iter()
                    .filter(|s| text(s, "agent_id") == id && is_live(&text(s, "status")))
                    .count()
            });
            Row {
                sub: format!("{who} · {}", cli_code(setup, &text(a, "cli_adapter_id"))),
                name: text(a, "name"),
                status: text(a, "status"),
                character: character(&text(a, "icon"), &code),
                color: color(&text(a, "color"), &code),
                role,
                live,
                id,
            }
        })
        .collect()
}

/// One agent, as the detail shows it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Detail {
    /// The agent's id.
    pub(crate) id: String,
    /// Never changes; used in handles.
    pub(crate) code_name: String,
    /// Display name.
    pub(crate) name: String,
    /// Title, may be empty.
    pub(crate) title: String,
    /// The standing role.
    pub(crate) role: String,
    /// active or inactive.
    pub(crate) status: String,
    /// Avatar character.
    pub(crate) character: String,
    /// Avatar colour (a design colour name or hex).
    pub(crate) color: String,
    /// Lower is more senior.
    pub(crate) rank: i64,
    /// The manager's name.
    pub(crate) reports_to: Option<String>,
    /// What the planner matches work against.
    pub(crate) capabilities: Vec<String>,
    /// The agent's own rules (Markdown, sent at launch).
    pub(crate) instructions: String,
    /// The permission flags and allowed tools.
    pub(crate) permissions: Map<String, Value>,
    /// The CLI adapter's id.
    pub(crate) cli_id: String,
    /// The CLI adapter's code.
    pub(crate) cli: String,
    /// The CLI's launch command.
    pub(crate) launch: String,
    /// Model name, may be empty.
    pub(crate) model: String,
    /// Extra launch arguments.
    pub(crate) extra_args: String,
    /// Default worktree mode.
    pub(crate) worktree: String,
    /// Live sessions at once.
    pub(crate) max_sessions: i64,
}

/// The agent `id`, unless it's gone or retired.
pub(crate) fn detail(setup: &Setup, id: &str) -> Option<Detail> {
    let a = setup
        .agents
        .iter()
        .find(|a| text(a, "id") == id && text(a, "status") != "retired")?;
    let code = text(a, "code_name");
    let cli_id = text(a, "cli_adapter_id");
    let adapter = setup.cli_adapters.iter().find(|c| text(c, "id") == cli_id);
    let boss = text(a, "reports_to_agent_id");
    Some(Detail {
        id: id.to_owned(),
        name: text(a, "name"),
        title: text(a, "title"),
        role: text(a, "role"),
        status: text(a, "status"),
        character: character(&text(a, "icon"), &code),
        color: color(&text(a, "color"), &code),
        rank: int(a, "rank"),
        reports_to: setup
            .agents
            .iter()
            .find(|b| !boss.is_empty() && text(b, "id") == boss)
            .map(|b| text(b, "name")),
        capabilities: json_col(a, "capabilities_json")
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
        instructions: text(a, "instructions"),
        permissions: json_col(a, "permissions_json")
            .as_object()
            .cloned()
            .unwrap_or_default(),
        cli: adapter.map(|c| text(c, "code")).unwrap_or_default(),
        launch: adapter.map(|c| text(c, "launch_cmd")).unwrap_or_default(),
        cli_id,
        model: text(a, "model"),
        extra_args: text(a, "extra_args"),
        worktree: text(a, "default_worktree_mode"),
        max_sessions: int(a, "max_concurrent_sessions").max(1),
        code_name: code,
    })
}

impl Detail {
    /// What the details view shows for an agent that isn't saved yet: the New form's choices.
    pub(crate) fn blank(form: &Form) -> Self {
        let name = form.get(Field::Name).trim().to_owned();
        let code = code_from(&name);
        Self {
            id: String::new(),
            character: character("", &code),
            color: color("", &code),
            code_name: code,
            name,
            title: String::new(),
            role: form.get(Field::Role).to_owned(),
            status: "active".into(),
            rank: 2,
            reports_to: None,
            capabilities: Vec::new(),
            instructions: String::new(),
            permissions: Map::new(),
            cli_id: String::new(),
            cli: form.get(Field::Cli).to_owned(),
            launch: String::new(),
            model: String::new(),
            extra_args: String::new(),
            worktree: "shared".into(),
            max_sessions: 2,
        }
    }

    /// The launch command as the CLI gets it, with the model and the extra arguments.
    pub(crate) fn launch_line(&self) -> String {
        let mut line = if self.launch.is_empty() {
            self.cli.clone()
        } else {
            self.launch.clone()
        };
        if !self.model.is_empty() && !line.contains("{model}") {
            line.push_str(" --model ");
            line.push_str(&self.model);
        }
        if !self.extra_args.is_empty() {
            line.push(' ');
            line.push_str(&self.extra_args);
        }
        line
    }

    /// Whether a flag is on.
    pub(crate) fn flag(&self, key: &str) -> bool {
        self.permissions.get(key).and_then(Value::as_bool) == Some(true)
    }

    /// Whether a tool is allowed: every tool is, until a list names some.
    pub(crate) fn tool(&self, tool: &str) -> bool {
        tool_allowed(&self.permissions, tool)
    }
}

fn tool_allowed(perms: &Map<String, Value>, tool: &str) -> bool {
    perms
        .get("allowed_tools")
        .and_then(Value::as_array)
        .is_none_or(|l| l.iter().any(|t| t.as_str() == Some(tool)))
}

/// The permissions with `flag` flipped (off drops the key, so the row stays small).
pub(crate) fn toggle_flag(perms: &Map<String, Value>, flag: &str) -> Map<String, Value> {
    let mut out = perms.clone();
    if out.get(flag).and_then(Value::as_bool) == Some(true) {
        out.remove(flag);
    } else {
        out.insert(flag.to_owned(), json!(true));
    }
    out
}

/// The permissions with `tool` allowed or blocked. With no list every tool is allowed; blocking
/// one writes the list of the others; a list that allows every offered tool again is dropped.
/// Tools the editor doesn't offer stay as they were.
pub(crate) fn toggle_tool(perms: &Map<String, Value>, tool: &str) -> Map<String, Value> {
    let mut list: Vec<String> = match perms.get("allowed_tools").and_then(Value::as_array) {
        Some(l) => l
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        None => TOOLS.iter().map(|t| (*t).to_owned()).collect(),
    };
    if list.iter().any(|t| t == tool) {
        list.retain(|t| t != tool);
    } else {
        list.push(tool.to_owned());
    }
    let mut out = perms.clone();
    let everything = TOOLS.iter().all(|t| list.iter().any(|l| l == t));
    let extra = list.iter().any(|l| !TOOLS.contains(&l.as_str()));
    if everything && !extra {
        out.remove("allowed_tools");
    } else {
        out.insert("allowed_tools".into(), json!(list));
    }
    out
}

/// `agent.update` setting one column.
pub(crate) fn update(id: &str, key: &str, value: Value) -> SetupCall {
    let mut fields = Map::new();
    fields.insert(key.to_owned(), value);
    SetupCall::UpdateAgent(UpdateParams {
        id: id.to_owned(),
        fields,
    })
}

/// `code` after `now` in `list`, wrapping (back when `back`).
pub(crate) fn cycle<'a>(list: &[&'a str], now: &str, back: bool) -> &'a str {
    let n = list.len();
    let at = list.iter().position(|c| *c == now).unwrap_or(0);
    list[if back { (at + n - 1) % n } else { (at + 1) % n }]
}

/// A session line under Work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorkRow {
    /// The session's id.
    pub(crate) session: String,
    /// e.g. nova@SHOP-1.be.
    pub(crate) handle: String,
    /// The task's key, if any.
    pub(crate) task: String,
    /// The task's title.
    pub(crate) title: String,
    /// The session's status.
    pub(crate) status: String,
    /// When it started (or was made), Unix ms.
    pub(crate) at: i64,
}

/// The agent's live sessions, then its finished ones (newest first, at most `limit`).
pub(crate) fn work(rows: &WorkRows, agent: &str, limit: usize) -> (Vec<WorkRow>, Vec<WorkRow>) {
    let mut all: Vec<WorkRow> = rows
        .sessions
        .iter()
        .filter(|s| text(s, "agent_id") == agent)
        .map(|s| {
            let task_id = text(s, "task_id");
            let task = rows.tasks.iter().find(|t| text(t, "id") == task_id);
            WorkRow {
                session: text(s, "id"),
                handle: text(s, "handle"),
                task: task.map(|t| text(t, "key")).unwrap_or_default(),
                title: task.map(|t| text(t, "title")).unwrap_or_default(),
                status: text(s, "status"),
                at: s
                    .get("started_at")
                    .and_then(Value::as_i64)
                    .unwrap_or_else(|| int(s, "created_at")),
            }
        })
        .collect();
    all.sort_by_key(|w| std::cmp::Reverse(w.at));
    let (live, mut done): (Vec<_>, Vec<_>) = all.into_iter().partition(|w| is_live(&w.status));
    done.truncate(limit);
    (live, done)
}

/// A form field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Field {
    /// Display name.
    Name,
    /// Code name (new agents only).
    CodeName,
    /// Title.
    Title,
    /// Standing role (a choice).
    Role,
    /// CLI adapter (a choice).
    Cli,
    /// Model name.
    Model,
    /// Extra launch arguments.
    Args,
    /// Comma-separated capabilities.
    Capabilities,
    /// The agent's rules.
    Rules,
}

impl Field {
    /// The label beside it.
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::CodeName => "Code name",
            Self::Title => "Title",
            Self::Role => "Role",
            Self::Cli => "CLI",
            Self::Model => "Model",
            Self::Args => "Arguments",
            Self::Capabilities => "Skills",
            Self::Rules => "Rules",
        }
    }

    /// The placeholder while empty.
    pub(crate) const fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "Nova",
            Self::CodeName => "From the name, like nova",
            Self::Title => "Backend developer",
            Self::Role | Self::Cli => "",
            Self::Model => "The CLI's default",
            Self::Args => "Added to the launch command, like --verbose",
            Self::Capabilities => "Comma separated, like rust, api",
            Self::Rules => "Markdown the agent gets at launch",
        }
    }

    /// Whether ← → pick from a list instead of typing.
    pub(crate) const fn choice(self) -> bool {
        matches!(self, Self::Role | Self::Cli)
    }

    /// Whether the field shows in a code font.
    pub(crate) const fn mono(self) -> bool {
        matches!(
            self,
            Self::CodeName | Self::Model | Self::Args | Self::Capabilities | Self::Rules
        )
    }
}

/// Which form is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormKind {
    /// A new agent.
    New,
    /// An agent's profile and launch fields.
    Edit {
        /// The agent.
        id: String,
    },
    /// An agent's rules.
    Rules {
        /// The agent.
        id: String,
        /// Its name, for the title.
        name: String,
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
    /// Its fields and their text (a choice field holds the chosen code).
    pub(crate) fields: Vec<(Field, String)>,
    /// The CLI codes a CLI field picks from.
    pub(crate) clis: Vec<String>,
    /// The focused field's index.
    pub(crate) focus: usize,
    /// Why takod or the checks refused it.
    pub(crate) error: Option<Invalid>,
    /// Waiting for takod.
    pub(crate) submitting: bool,
}

/// The CLI adapter codes, in takod's order.
pub(crate) fn cli_codes(setup: &Setup) -> Vec<String> {
    setup.cli_adapters.iter().map(|c| text(c, "code")).collect()
}

impl Form {
    /// A new agent form: a developer on the first CLI.
    pub(crate) fn new_agent(clis: Vec<String>) -> Self {
        let mut f = Self::with(
            FormKind::New,
            &[
                Field::Name,
                Field::CodeName,
                Field::Role,
                Field::Cli,
                Field::Capabilities,
            ],
            clis,
        );
        f.set(Field::Role, "developer");
        let first = f.clis.first().cloned().unwrap_or_default();
        f.set(Field::Cli, &first);
        f
    }

    /// A form for the agent's profile and launch fields.
    pub(crate) fn edit(d: &Detail) -> Self {
        let mut f = Self::with(
            FormKind::Edit { id: d.id.clone() },
            &[
                Field::Name,
                Field::Title,
                Field::Model,
                Field::Args,
                Field::Capabilities,
            ],
            Vec::new(),
        );
        f.set(Field::Name, &d.name);
        f.set(Field::Title, &d.title);
        f.set(Field::Model, &d.model);
        f.set(Field::Args, &d.extra_args);
        f.set(Field::Capabilities, &d.capabilities.join(", "));
        f
    }

    /// A form for the agent's rules.
    pub(crate) fn rules(d: &Detail) -> Self {
        let mut f = Self::with(
            FormKind::Rules {
                id: d.id.clone(),
                name: d.name.clone(),
            },
            &[Field::Rules],
            Vec::new(),
        );
        f.set(Field::Rules, &d.instructions);
        f
    }

    fn with(kind: FormKind, fields: &[Field], clis: Vec<String>) -> Self {
        Self {
            kind,
            fields: fields.iter().map(|f| (*f, String::new())).collect(),
            clis,
            focus: 0,
            error: None,
            submitting: false,
        }
    }

    fn set(&mut self, field: Field, value: &str) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.0 == field) {
            value.clone_into(&mut f.1);
        }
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

    /// The options a choice field picks from.
    pub(crate) fn options(&self, field: Field) -> Vec<String> {
        match field {
            Field::Role => ROLES.iter().map(|(c, _)| (*c).to_owned()).collect(),
            Field::Cli => self.clis.clone(),
            _ => Vec::new(),
        }
    }

    /// Moves the focus (Tab, Shift-Tab), wrapping.
    pub(crate) fn tab(&mut self, back: bool) {
        let n = self.fields.len();
        self.focus = if back {
            (self.focus + n - 1) % n
        } else {
            (self.focus + 1) % n
        };
    }

    /// Focuses `field`.
    pub(crate) fn focus_on(&mut self, field: Field) {
        if let Some(i) = self.fields.iter().position(|f| f.0 == field) {
            self.focus = i;
        }
    }

    /// Picks `value` for a choice field.
    pub(crate) fn pick(&mut self, field: Field, value: &str) {
        self.set(field, value);
        if self.error.as_ref().is_some_and(|e| e.field == field) {
            self.error = None;
        }
    }

    /// Steps the focused choice field (← →).
    pub(crate) fn step(&mut self, back: bool) {
        let field = self.focused();
        let options = self.options(field);
        if options.is_empty() {
            return;
        }
        let refs: Vec<&str> = options.iter().map(String::as_str).collect();
        let next = cycle(&refs, self.get(field), back).to_owned();
        self.pick(field, &next);
    }

    /// Types into the focused field; a choice field ignores it, a code name is lower case.
    pub(crate) fn type_text(&mut self, typed: &str) {
        let field = self.focused();
        if field.choice() {
            return;
        }
        let typed = if field == Field::CodeName {
            typed.to_lowercase()
        } else {
            typed.to_owned()
        };
        if let Some(f) = self.fields.get_mut(self.focus) {
            f.1.push_str(&typed);
        }
        if self.error.as_ref().is_some_and(|e| e.field == field) {
            self.error = None;
        }
    }

    /// Deletes the last character of the focused field.
    pub(crate) fn backspace(&mut self) {
        if self.focused().choice() {
            return;
        }
        if let Some(f) = self.fields.get_mut(self.focus) {
            f.1.pop();
        }
    }

    /// Checks the form and builds takod's call. `cli_ids` maps CLI codes to adapter ids.
    pub(crate) fn validate(&self, cli_ids: &[(String, String)]) -> Result<SetupCall, Invalid> {
        let get = |f: Field| self.get(f).trim().to_owned();
        let bad = |field: Field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let caps: Vec<String> = get(Field::Capabilities)
            .split(',')
            .map(|c| c.trim().to_lowercase())
            .filter(|c| !c.is_empty())
            .collect();
        match &self.kind {
            FormKind::New => {
                let name = get(Field::Name);
                if name.is_empty() {
                    return Err(bad(Field::Name, "An agent needs a name."));
                }
                let mut code = get(Field::CodeName);
                if code.is_empty() {
                    code = code_from(&name);
                }
                if code.parse::<CodeName>().is_err() {
                    return Err(bad(
                        Field::CodeName,
                        "Use a lower-case letter, then letters, digits, - or _, like nova.",
                    ));
                }
                let cli = get(Field::Cli);
                let Some((_, cli_id)) = cli_ids.iter().find(|(c, _)| *c == cli) else {
                    return Err(bad(
                        Field::Cli,
                        "Add an agent CLI first, in Settings › Agent CLIs.",
                    ));
                };
                let role = get(Field::Role);
                let mut fields = Map::new();
                fields.insert("code_name".into(), json!(code));
                fields.insert("name".into(), json!(name));
                fields.insert("role".into(), json!(role));
                fields.insert("rank".into(), json!(2));
                fields.insert("cli_adapter_id".into(), json!(cli_id));
                fields.insert("default_worktree_mode".into(), json!("shared"));
                fields.insert("max_concurrent_sessions".into(), json!(2));
                fields.insert("capabilities_json".into(), json!(caps));
                fields.insert("permissions_json".into(), json!(default_perms(&role)));
                Ok(SetupCall::CreateAgent(CreateParams { fields }))
            }
            FormKind::Edit { id } => {
                let name = get(Field::Name);
                if name.is_empty() {
                    return Err(bad(Field::Name, "An agent needs a name."));
                }
                let opt = |f: Field| {
                    let v = get(f);
                    if v.is_empty() { Value::Null } else { json!(v) }
                };
                let mut fields = Map::new();
                fields.insert("name".into(), json!(name));
                fields.insert("title".into(), opt(Field::Title));
                fields.insert("model".into(), opt(Field::Model));
                fields.insert("extra_args".into(), opt(Field::Args));
                fields.insert("capabilities_json".into(), json!(caps));
                Ok(SetupCall::UpdateAgent(UpdateParams {
                    id: id.clone(),
                    fields,
                }))
            }
            FormKind::Rules { id, .. } => {
                let rules = self.get(Field::Rules).trim_end().to_owned();
                Ok(update(
                    id,
                    "instructions",
                    if rules.is_empty() {
                        Value::Null
                    } else {
                        json!(rules)
                    },
                ))
            }
        }
    }
}

/// A code name from a display name: lower case, spaces and dots as `-`, other marks dropped.
pub(crate) fn code_from(name: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if matches!(ch, ' ' | '-' | '_' | '.') && !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// What a new agent may do: a planner assigns and messages you; others start with nothing.
fn default_perms(role: &str) -> Map<String, Value> {
    let mut m = Map::new();
    if role == "planner" {
        m.insert("may_assign".into(), json!(true));
        m.insert("may_message_user".into(), json!(true));
    }
    m
}

impl crate::keys::TextForm for Form {
    fn type_text(&mut self, text: &str) {
        Form::type_text(self, text);
    }

    fn field_text(&self) -> Option<String> {
        self.fields
            .get(self.focus)
            .filter(|_| !self.focused().choice())
            .map(|f| f.1.clone())
    }

    fn clear_field(&mut self) {
        if !self.focused().choice()
            && let Some(f) = self.fields.get_mut(self.focus)
        {
            f.1.clear();
        }
    }

    fn multiline(&self) -> bool {
        matches!(self.kind, FormKind::Rules { .. })
    }
}

#[cfg(test)]
mod tests;
