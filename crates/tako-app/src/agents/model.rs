//! The Agents screen's view model: the roster and one agent's detail from takod's setup rows,
//! its current work and history from the session rows, the permission editor and the forms.
//! Pure: no GPUI, no IO.

use serde_json::{Map, Value, json};
use tako_core::handle::CodeName;
use tako_proto::setup::{CreateParams, UpdateParams};

use crate::components::{avatar, mascot, upload};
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

/// The roles an agent can have, as (code, name): takod's rows that aren't archived, in their
/// order; the built-in list until those are read.
pub(crate) fn roles(setup: Option<&Setup>) -> Vec<(String, String)> {
    let rows: Vec<(String, String)> = setup
        .map(|s| crate::workflow_editor::lists::roles(s, false))
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.code, r.name))
        .collect();
    if rows.is_empty() {
        ROLES
            .iter()
            .map(|(c, l)| ((*c).to_owned(), (*l).to_owned()))
            .collect()
    } else {
        rows
    }
}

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

/// The one permission takod checks: whether the agent may send you messages.
pub(crate) const MESSAGE_USER: &str = "may_message_user";

/// The page's sections, with their keys.
pub(crate) const SECTIONS: [(&str, &str); 5] = [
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

/// The avatar character: the agent's icon when it names one, else a built-in agent's own
/// (`builtin` is its code, empty for yours), else one picked from its code name, so it stays the
/// same everywhere.
pub(crate) fn character(icon: &str, builtin: &str, code_name: &str) -> String {
    let chars = avatar::characters();
    if mascot::is(icon) || upload::is(icon) || (chars.iter().any(|c| c == icon) && icon != "human")
    {
        return icon.to_owned();
    }
    if let Some(own) = mascot::of_builtin(builtin) {
        return own.to_owned();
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

/// Every character an agent can have, in the picker's order: the drawn ones, then the ones that
/// dress for the role.
pub(crate) fn characters() -> Vec<&'static str> {
    let dressed = avatar::characters().iter().map(String::as_str);
    mascot::names()
        .chain(dressed.filter(|c| *c != "human"))
        .collect()
}

/// A character's name as the picker shows it.
pub(crate) fn character_label(character: &str) -> String {
    let name = character.strip_prefix("tako-").unwrap_or(character);
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// The avatar colour: the agent's own, else the one its character was drawn in, else one picked
/// from its code name.
pub(crate) fn color(own: &str, character: &str, code_name: &str) -> String {
    if !own.is_empty() {
        return own.to_owned();
    }
    if let Some(drawn) = mascot::drawn_in(character) {
        return drawn.to_owned();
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
    /// Its CLI's code.
    pub(crate) cli: String,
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
    crate::store::session_is_live(status)
}

/// The agents in takod's order; archived (retired) ones only when asked for.
pub(crate) fn roster(setup: &Setup, work: Option<&WorkRows>, archived: bool) -> Vec<Row> {
    setup
        .agents
        .iter()
        .filter(|a| archived || text(a, "status") != "retired")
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
                // Read in place: the sidebar counts on every frame, over every session ever.
                let field = |s: &Value, k: &str| s.get(k).and_then(Value::as_str) == Some(&id);
                w.sessions
                    .iter()
                    .filter(|s| {
                        field(s, "agent_id")
                            && s.get("status").and_then(Value::as_str).is_some_and(is_live)
                    })
                    .count()
            });
            let look = character(&text(a, "icon"), &text(a, "builtin"), &code);
            Row {
                sub: format!("{who} · {}", cli_code(setup, &text(a, "cli_adapter_id"))),
                cli: cli_code(setup, &text(a, "cli_adapter_id")),
                name: text(a, "name"),
                status: text(a, "status"),
                color: color(&text(a, "color"), &look, &code),
                character: look,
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
    /// The agent's own rules (Markdown, sent at launch).
    pub(crate) instructions: String,
    /// The permission flags.
    pub(crate) permissions: Map<String, Value>,
    /// The CLI adapter's id.
    pub(crate) cli_id: String,
    /// The CLI adapter's code.
    pub(crate) cli: String,
    /// The CLI's launch command.
    pub(crate) launch: String,
    /// Model name on the Balanced profile, may be empty (the CLI's default).
    pub(crate) model: String,
    /// Model name on Economy; empty means the Balanced one.
    pub(crate) model_economy: String,
    /// Model name on Performance; empty means the Balanced one.
    pub(crate) model_performance: String,
    /// Extra launch arguments.
    pub(crate) extra_args: String,
    /// Live sessions at once.
    pub(crate) max_sessions: i64,
    /// Tako ships it (it can be put back as it came).
    pub(crate) builtin: bool,
}

/// The agent `id`, unless it's gone.
pub(crate) fn detail(setup: &Setup, id: &str) -> Option<Detail> {
    let a = setup.agents.iter().find(|a| text(a, "id") == id)?;
    let code = text(a, "code_name");
    let cli_id = text(a, "cli_adapter_id");
    let adapter = setup.cli_adapters.iter().find(|c| text(c, "id") == cli_id);
    let look = character(&text(a, "icon"), &text(a, "builtin"), &code);
    Some(Detail {
        id: id.to_owned(),
        name: text(a, "name"),
        title: text(a, "title"),
        role: text(a, "role"),
        status: text(a, "status"),
        color: color(&text(a, "color"), &look, &code),
        character: look,
        rank: int(a, "rank"),
        instructions: text(a, "instructions"),
        permissions: json_col(a, "permissions_json")
            .as_object()
            .cloned()
            .unwrap_or_default(),
        cli: adapter.map(|c| text(c, "code")).unwrap_or_default(),
        launch: adapter.map(|c| text(c, "launch_cmd")).unwrap_or_default(),
        cli_id,
        model: text(a, "model"),
        model_economy: text(a, "model_economy"),
        model_performance: text(a, "model_performance"),
        extra_args: text(a, "extra_args"),
        max_sessions: int(a, "max_concurrent_sessions").max(1),
        builtin: !text(a, "builtin").is_empty(),
        code_name: code,
    })
}

impl Detail {
    /// What the page shows for an agent that isn't saved yet: the New form's fields and picks.
    pub(crate) fn blank(form: &Form) -> Self {
        let name = form.get(Field::Name).trim().to_owned();
        let code = Some(form.get(Field::CodeName).trim())
            .filter(|c| !c.is_empty())
            .map_or_else(|| code_from(&name), str::to_owned);
        let role = form.get(Field::Role).to_owned();
        let pick = |k: &str| form.picks.get(k);
        let look = character(
            pick("icon").and_then(Value::as_str).unwrap_or(""),
            "",
            &code,
        );
        Self {
            id: String::new(),
            color: color(&form.typed_color().unwrap_or_default(), &look, &code),
            character: look,
            code_name: code,
            name,
            title: String::new(),
            status: "active".into(),
            rank: pick("rank").and_then(Value::as_i64).unwrap_or(2),
            instructions: String::new(),
            permissions: pick("permissions_json")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_else(|| default_perms(&role)),
            role,
            cli_id: String::new(),
            cli: form.get(Field::Cli).to_owned(),
            launch: String::new(),
            model: form.get(Field::Model).trim().to_owned(),
            model_economy: form.get(Field::ModelEconomy).trim().to_owned(),
            model_performance: form.get(Field::ModelPerformance).trim().to_owned(),
            extra_args: form.get(Field::Args).trim().to_owned(),
            max_sessions: pick("max_concurrent_sessions")
                .and_then(Value::as_i64)
                .unwrap_or(2),
            builtin: false,
        }
    }

    /// The agent as the open form `form` leaves it: its picks and colour over the saved row.
    pub(crate) fn drafted(mut self, form: &Form, setup: &Setup) -> Self {
        for (key, value) in &form.picks {
            let word = || value.as_str().unwrap_or_default().to_owned();
            match key.as_str() {
                "icon" => self.character = character(&word(), "", &self.code_name),
                "role" => self.role = word(),
                "rank" => self.rank = value.as_i64().unwrap_or(self.rank),
                "max_concurrent_sessions" => {
                    self.max_sessions = value.as_i64().unwrap_or(self.max_sessions);
                }
                "permissions_json" => {
                    self.permissions = value.as_object().cloned().unwrap_or_default();
                }
                "cli_adapter_id" => {
                    self.cli_id = word();
                    if let Some(c) =
                        clis(setup, &self.cli_id).find(|c| text(c, "id") == self.cli_id)
                    {
                        self.cli = text(c, "code");
                        self.launch = text(c, "launch_cmd");
                    }
                }
                _ => {}
            }
        }
        if let Some(hex) = form.typed_color() {
            self.color = hex;
        }
        self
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
    /// Model name on the Balanced profile.
    Model,
    /// Model name on the Economy profile; empty means the Balanced one.
    ModelEconomy,
    /// Model name on the Performance profile; empty means the Balanced one.
    ModelPerformance,
    /// Extra launch arguments.
    Args,
    /// The agent's rules.
    Rules,
    /// The avatar's colour, as `#RRGGBB`.
    Color,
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
            Self::ModelEconomy => "Economy model",
            Self::ModelPerformance => "Performance model",
            Self::Args => "Arguments",
            Self::Rules => "Rules",
            Self::Color => "Colour",
        }
    }

    /// The placeholder while empty.
    pub(crate) const fn placeholder(self) -> &'static str {
        match self {
            Self::Name => "Nova",
            Self::CodeName => "From the name",
            Self::Title => "Backend developer",
            Self::Role | Self::Cli => "",
            Self::Model => "The CLI's default",
            Self::ModelEconomy | Self::ModelPerformance => "Same as Model",
            Self::Args => "Like --verbose",
            Self::Rules => "Markdown the agent gets at launch",
            Self::Color => "#FFB01F",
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
            Self::CodeName
                | Self::Model
                | Self::ModelEconomy
                | Self::ModelPerformance
                | Self::Args
                | Self::Rules
                | Self::Color
        )
    }
}

/// Which form is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormKind {
    /// A new agent.
    New,
    /// An agent's profile, launch fields and rules.
    Edit {
        /// The agent.
        id: String,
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
    /// What was picked outside the fields (avatar, role, rank and the like), by column. It is
    /// sent with the form, so Cancel drops it.
    pub(crate) picks: Map<String, Value>,
    /// The CLI codes a CLI field picks from.
    pub(crate) clis: Vec<String>,
    /// The role codes a role field picks from.
    pub(crate) roles: Vec<String>,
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

/// The CLI adapters an agent can pick: those not archived, and `current` (an id), which it has.
pub(crate) fn clis<'a>(setup: &'a Setup, current: &str) -> impl Iterator<Item = &'a Value> {
    setup.cli_adapters.iter().filter(move |c| {
        c.get("archived_at").is_none_or(Value::is_null) || text(c, "id") == current
    })
}

/// The codes of the CLI adapters a new agent can pick, in takod's order.
pub(crate) fn cli_codes(setup: &Setup) -> Vec<String> {
    clis(setup, "").map(|c| text(c, "code")).collect()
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
                Field::Model,
                Field::ModelEconomy,
                Field::ModelPerformance,
                Field::Args,
                Field::Rules,
                Field::Color,
            ],
            clis,
        );
        f.set(Field::Role, "developer");
        let first = f.clis.first().cloned().unwrap_or_default();
        f.set(Field::Cli, &first);
        f
    }

    /// A form for the agent's profile, launch fields and rules.
    pub(crate) fn edit(d: &Detail) -> Self {
        let mut f = Self::with(
            FormKind::Edit { id: d.id.clone() },
            &[
                Field::Name,
                Field::Title,
                Field::Model,
                Field::ModelEconomy,
                Field::ModelPerformance,
                Field::Args,
                Field::Rules,
                Field::Color,
            ],
            Vec::new(),
        );
        f.set(Field::Name, &d.name);
        f.set(Field::Title, &d.title);
        f.set(Field::Model, &d.model);
        f.set(Field::ModelEconomy, &d.model_economy);
        f.set(Field::ModelPerformance, &d.model_performance);
        f.set(Field::Args, &d.extra_args);
        f.set(Field::Rules, &d.instructions);
        f
    }

    /// The form's colour, once what's typed is one.
    pub(crate) fn typed_color(&self) -> Option<String> {
        parse_hex(self.get(Field::Color))
    }

    fn with(kind: FormKind, fields: &[Field], clis: Vec<String>) -> Self {
        Self {
            kind,
            fields: fields.iter().map(|f| (*f, String::new())).collect(),
            picks: Map::new(),
            clis,
            roles: roles(None).into_iter().map(|r| r.0).collect(),
            was: Vec::new(),
            focus: 0,
            caret: crate::textedit::Caret::default(),
            error: None,
            submitting: false,
        }
    }

    fn set(&mut self, field: Field, value: &str) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.0 == field) {
            value.clone_into(&mut f.1);
        }
    }

    /// Notes what the form opens with, for [`Self::changed`].
    pub(crate) fn opened(mut self) -> Self {
        self.was.clone_from(&self.fields);
        self
    }

    /// Whether closing it would lose something you put in.
    pub(crate) fn changed(&self) -> bool {
        self.fields != self.was || !self.picks.is_empty()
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
            Field::Role => self.roles.clone(),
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
            self.caret.insert(&mut f.1, &typed, None);
        }
        if self.error.as_ref().is_some_and(|e| e.field == field) {
            self.error = None;
        }
    }

    /// An editing key in the focused text field (the arrows, Home and End, Backspace and
    /// Delete, by word and with Shift, select all): whether it was one.
    pub(crate) fn edit_key(&mut self, ks: &gpui::Keystroke) -> bool {
        if self.focused().choice() {
            return false;
        }
        let multiline = self.focused() == Field::Rules;
        let Some(f) = self.fields.get_mut(self.focus) else {
            return false;
        };
        let used = self.caret.key(&mut f.1, ks, multiline);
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

    /// Checks the form and builds takod's call. `cli_ids` maps CLI codes to adapter ids.
    pub(crate) fn validate(&self, cli_ids: &[(String, String)]) -> Result<SetupCall, Invalid> {
        let get = |f: Field| self.get(f).trim().to_owned();
        let bad = |field: Field, message: &str| Invalid {
            field,
            message: message.to_owned(),
        };
        let opt = |f: Field| {
            let v = get(f);
            if v.is_empty() { Value::Null } else { json!(v) }
        };
        let rules = || match self.get(Field::Rules).trim_end() {
            "" => Value::Null,
            v => json!(v),
        };
        // Empty leaves the colour as it is.
        let color_ok = || {
            if get(Field::Color).is_empty() || self.typed_color().is_some() {
                Ok(())
            } else {
                Err(bad(Field::Color, "Use six hex digits, like #FFB01F."))
            }
        };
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
                color_ok()?;
                let role = get(Field::Role);
                let mut fields = Map::new();
                fields.insert("code_name".into(), json!(code));
                fields.insert("name".into(), json!(name));
                fields.insert("role".into(), json!(role));
                fields.insert("rank".into(), json!(2));
                fields.insert("cli_adapter_id".into(), json!(cli_id));
                fields.insert("default_worktree_mode".into(), json!("shared"));
                fields.insert("max_concurrent_sessions".into(), json!(2));
                fields.insert("permissions_json".into(), json!(default_perms(&role)));
                for (key, value) in [
                    ("model", opt(Field::Model)),
                    ("model_economy", opt(Field::ModelEconomy)),
                    ("model_performance", opt(Field::ModelPerformance)),
                    ("extra_args", opt(Field::Args)),
                    ("instructions", rules()),
                    ("color", json!(self.typed_color())),
                ] {
                    if !value.is_null() {
                        fields.insert(key.into(), value);
                    }
                }
                fields.extend(self.picks.clone());
                Ok(SetupCall::CreateAgent(CreateParams { fields }))
            }
            FormKind::Edit { id } => {
                let name = get(Field::Name);
                if name.is_empty() {
                    return Err(bad(Field::Name, "An agent needs a name."));
                }
                color_ok()?;
                let mut fields = Map::new();
                fields.insert("name".into(), json!(name));
                fields.insert("title".into(), opt(Field::Title));
                fields.insert("model".into(), opt(Field::Model));
                fields.insert("model_economy".into(), opt(Field::ModelEconomy));
                fields.insert("model_performance".into(), opt(Field::ModelPerformance));
                fields.insert("extra_args".into(), opt(Field::Args));
                fields.insert("instructions".into(), rules());
                if let Some(hex) = self.typed_color() {
                    fields.insert("color".into(), json!(hex));
                }
                fields.extend(self.picks.clone());
                Ok(SetupCall::UpdateAgent(UpdateParams {
                    id: id.clone(),
                    fields,
                }))
            }
        }
    }
}

/// The colours the custom picker charts: a row of greys, then twelve hues from light to dark.
pub(crate) fn color_chart() -> Vec<Vec<String>> {
    const HUES: [&str; 12] = [
        "#F04438", "#FF7A2A", "#FFB01F", "#F2D024", "#9BD62F", "#2FC46B", "#1FC4B0", "#2FC3EE",
        "#2E93FF", "#5B6CF5", "#A55CF2", "#F04FA0",
    ];
    let greys = (0..12u32).map(|i| {
        let v = 255 - i * 21;
        format!("#{v:02X}{v:02X}{v:02X}")
    });
    let mut rows = vec![greys.collect()];
    for amount in [0.6, 0.3, 0.0, -0.25, -0.5] {
        rows.push(
            HUES.iter()
                .map(|h| avatar::shade(h, amount).to_uppercase())
                .collect(),
        );
    }
    rows
}

/// `#RRGGBB` in upper case from what was typed; the `#` may be left out.
pub(crate) fn parse_hex(typed: &str) -> Option<String> {
    let digits = typed.trim();
    let digits = digits.strip_prefix('#').unwrap_or(digits);
    (digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()))
        .then(|| format!("#{}", digits.to_ascii_uppercase()))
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

/// What a new agent may do: a planner messages you; others start with nothing.
fn default_perms(role: &str) -> Map<String, Value> {
    let mut m = Map::new();
    if role == "planner" {
        m.insert(MESSAGE_USER.into(), json!(true));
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
            .filter(|_| !(self.focused().choice()))
            .map(|f| self.caret.copied(&f.1))
    }

    fn clear_field(&mut self) {
        if !(self.focused().choice())
            && let Some(f) = self.fields.get_mut(self.focus)
        {
            self.caret.cut(&mut f.1);
        }
    }

    fn multiline(&self) -> bool {
        self.focused() == Field::Rules
    }
}

#[cfg(test)]
mod tests;
