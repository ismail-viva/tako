//! What the first run and a new project's page show, free of GPUI: the agent CLIs on this
//! computer, and what Tako picked for the project with where each can be changed.

use serde_json::Value;
use tako_proto::setup::ProjectOpened;

use crate::autonomy::of_project;
use crate::components::icon::{Glyph, path};
use crate::projects::model::DEFAULT_VERIFY;
use crate::settings::model::{self, Key, Kind, Scope};
use crate::store::Setup;

/// The `verify.command` that says there is nothing to run.
const NOTHING: &str = "none";

/// An agent CLI Tako knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Cli {
    /// Its row's id.
    id: String,
    /// Its code.
    pub(crate) code: String,
    /// Its name.
    pub(crate) name: String,
    /// It is on this computer.
    pub(crate) found: bool,
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

/// The agent CLIs Tako looks for, those on this computer first.
#[must_use]
pub(crate) fn clis(setup: &Setup) -> Vec<Cli> {
    let mut all: Vec<Cli> = setup
        .cli_adapters
        .iter()
        .filter(|a| a.get("archived_at").is_none_or(Value::is_null))
        .map(|a| Cli {
            id: text(a, "id").to_owned(),
            code: text(a, "code").to_owned(),
            name: text(a, "name").to_owned(),
            found: !text(a, "installed_at").is_empty(),
        })
        .collect();
    all.sort_by_key(|c| !c.found);
    all
}

/// `Claude Code, Codex or Gemini`.
#[must_use]
pub(crate) fn either(names: &[&str], last: &str) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., end] => format!("{} {last} {end}", rest.join(", ")),
    }
}

/// Where a row's Change goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    /// The project's name and key.
    Name,
    /// The workspace's branch.
    Branch,
    /// The workspace's check command.
    Check,
    /// The agents and the CLI each runs on.
    Agents,
    /// The CLIs Tako knows.
    Clis,
    /// When Tako asks you.
    Autonomy,
}

/// One thing Tako picked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    /// Its icon.
    pub(crate) glyph: Glyph,
    /// What it is.
    pub(crate) what: &'static str,
    /// What was picked.
    pub(crate) value: String,
    /// It is something you would type: a branch, a command.
    pub(crate) mono: bool,
    /// Where it came from, or what it means.
    pub(crate) note: String,
    /// Nothing was found: something is left for you to do.
    pub(crate) missing: bool,
    /// Where to change it.
    pub(crate) change: Change,
}

/// What Tako picked for the project `o`, as it is now: a change shows here at once.
#[must_use]
pub(crate) fn rows(setup: Option<&Setup>, o: &ProjectOpened) -> Vec<Row> {
    let none = Setup::default();
    let setup = setup.unwrap_or(&none);
    let by_id = |rows: &[Value], id: &str| rows.iter().find(|r| text(r, "id") == id).cloned();
    let or = |found: Option<&Value>, k: &str, else_: &str| {
        let now = found.map_or("", |v| text(v, k));
        (if now.is_empty() { else_ } else { now }).to_owned()
    };
    let project = by_id(&setup.projects, &o.project_id);
    let workspace = by_id(&setup.workspaces, &o.workspace_id);
    let row = |glyph, what, value: String, note: String, change| Row {
        glyph,
        what,
        value,
        mono: false,
        note,
        missing: false,
        change,
    };
    let key = or(project.as_ref(), "key_prefix", &o.key_prefix);
    let branch = or(workspace.as_ref(), "default_branch", &o.branch);
    let branch_note = if branch == o.branch {
        "the default branch"
    } else {
        ""
    };
    vec![
        row(
            path::PROJECTS,
            "Project",
            or(project.as_ref(), "name", &o.name),
            format!("keys look like {key}-1"),
            Change::Name,
        ),
        Row {
            mono: true,
            ..row(
                path::BRANCH,
                "Branch",
                branch,
                branch_note.to_owned(),
                Change::Branch,
            )
        },
        check(setup, o),
        cli(setup),
        row(
            path::AGENTS,
            "Team",
            team(setup),
            String::new(),
            Change::Agents,
        ),
        row(
            path::SHIELD,
            "Asks you",
            of_project(Some(setup), &o.project_id).name.to_owned(),
            String::new(),
            Change::Autonomy,
        ),
    ]
}

/// The command that checks a merge: the one set, else the one found in the repository.
fn check(setup: &Setup, o: &ProjectOpened) -> Row {
    let key = Key {
        key: "verify.command",
        title: "",
        help: "",
        kind: Kind::Text,
        default: r#""""#,
    };
    let own = setup.settings.iter().find(|s| {
        text(s, "key") == key.key
            && text(s, "scope") == "workspace"
            && text(s, "scope_id") == o.workspace_id
    });
    let set = match own {
        Some(s) => serde_json::from_str::<String>(text(s, "value_json")).unwrap_or_default(),
        None => {
            let (v, _) = model::resolve(setup, &key, &Scope::Project(o.project_id.clone()));
            v.as_str().unwrap_or_default().to_owned()
        }
    };
    let (value, note, missing) = match (&o.check, &o.check_from) {
        _ if set == NOTHING => ("Nothing to run".to_owned(), String::new(), false),
        _ if set != DEFAULT_VERIFY => (set, "set by you".to_owned(), false),
        (Some(found), Some(from)) => (found.clone(), format!("from {from}"), false),
        (Some(found), None) => (found.clone(), String::new(), false),
        (None, _) => (
            "None found".to_owned(),
            "Tako asks you for one before the first merge".to_owned(),
            true,
        ),
    };
    Row {
        glyph: path::CHECK,
        what: "Check command",
        mono: !missing && value != "Nothing to run",
        value,
        note,
        missing,
        change: Change::Check,
    }
}

fn working(agent: &Value) -> bool {
    text(agent, "status") == "active" && agent.get("archived_at").is_none_or(Value::is_null)
}

/// The CLIs the agents run on; when none of them is here, what is missing.
fn cli(setup: &Setup) -> Row {
    let all = clis(setup);
    let used: Vec<&Cli> = all
        .iter()
        .filter(|c| {
            setup
                .agents
                .iter()
                .any(|a| working(a) && text(a, "cli_adapter_id") == c.id)
        })
        .collect();
    let here: Vec<&str> = used
        .iter()
        .filter(|c| c.found)
        .map(|c| c.name.as_str())
        .collect();
    let names: Vec<&str> = used.iter().map(|c| c.name.as_str()).collect();
    let missing = here.is_empty();
    let (value, note) = if missing {
        let look = if names.is_empty() {
            "your agents’ CLI".to_owned()
        } else {
            either(&names, "or")
        };
        (
            "None found".to_owned(),
            format!("agents need {look} to start"),
        )
    } else {
        (either(&here, "and"), "found on your PATH".to_owned())
    };
    Row {
        glyph: path::SESSIONS,
        what: "Agent CLI",
        value,
        mono: false,
        note,
        missing,
        change: if missing {
            Change::Clis
        } else {
            Change::Agents
        },
    }
}

/// `6 built-in agents`, and yours when there are some.
fn team(setup: &Setup) -> String {
    let active = || setup.agents.iter().filter(|a| working(a));
    let built_in = active().filter(|a| !text(a, "builtin").is_empty()).count();
    let own = active().count() - built_in;
    let agents = |n: usize| if n == 1 { "agent" } else { "agents" };
    match own {
        0 => format!("{built_in} built-in {}", agents(built_in)),
        _ => format!(
            "{built_in} built-in {} and {own} of yours",
            agents(built_in)
        ),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    fn opened() -> ProjectOpened {
        ProjectOpened {
            project_id: "p1".into(),
            name: "Shop Api".into(),
            key_prefix: "SA".into(),
            workspace_id: "w1".into(),
            branch: "main".into(),
            check: Some("cargo test".into()),
            check_from: Some("Cargo.toml".into()),
            ..ProjectOpened::default()
        }
    }

    fn setup(installed: Option<&str>) -> Setup {
        Setup {
            cli_adapters: vec![
                json!({"id": "c2", "code": "codex", "name": "Codex", "installed_at": null}),
                json!({"id": "c1", "code": "claude", "name": "Claude Code",
                       "installed_at": installed}),
                json!({"id": "c3", "code": "old", "name": "Old", "archived_at": 5}),
            ],
            agents: vec![
                json!({"id": "a1", "builtin": "lead", "status": "active", "cli_adapter_id": "c1"}),
                json!({"id": "a2", "builtin": "developer", "status": "active",
                       "cli_adapter_id": "c1"}),
                json!({"id": "a3", "builtin": null, "status": "retired", "cli_adapter_id": "c2"}),
            ],
            ..Setup::default()
        }
    }

    fn find(rows: &[Row], what: &str) -> Row {
        rows.iter().find(|r| r.what == what).unwrap().clone()
    }

    #[test]
    fn the_clis_on_this_computer_come_first() {
        let found = clis(&setup(Some("/bin/claude")));
        let names: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.found)).collect();
        assert_eq!(names, [("Claude Code", true), ("Codex", false)]);
        assert_eq!(either(&["A"], "or"), "A");
        assert_eq!(either(&["A", "B", "C"], "or"), "A, B or C");
    }

    #[test]
    fn the_rows_say_what_was_picked_and_follow_a_change() {
        let mut s = setup(Some("/bin/claude"));
        let now = rows(Some(&s), &opened());
        assert_eq!(find(&now, "Project").value, "Shop Api");
        assert_eq!(find(&now, "Project").note, "keys look like SA-1");
        assert_eq!(find(&now, "Check command").note, "from Cargo.toml");
        assert_eq!(find(&now, "Agent CLI").value, "Claude Code");
        assert_eq!(find(&now, "Team").value, "2 built-in agents");
        assert_eq!(find(&now, "Asks you").value, "Before merge");
        assert!(now.iter().all(|r| !r.missing));

        s.projects = vec![json!({"id": "p1", "name": "Shop", "key_prefix": "SHOP"})];
        s.settings = vec![
            json!({"scope": "workspace", "scope_id": "w1", "key": "verify.command",
                   "value_json": "\"make check\""}),
        ];
        let now = rows(Some(&s), &opened());
        assert_eq!(find(&now, "Project").note, "keys look like SHOP-1");
        assert_eq!(find(&now, "Check command").value, "make check");
        assert_eq!(find(&now, "Check command").note, "set by you");
    }

    #[test]
    fn what_is_missing_says_what_to_do() {
        let o = ProjectOpened {
            check: None,
            check_from: None,
            ..opened()
        };
        let now = rows(Some(&setup(None)), &o);
        let check = find(&now, "Check command");
        assert!(check.missing && !check.mono);
        let cli = find(&now, "Agent CLI");
        assert!(cli.missing);
        assert_eq!(cli.note, "agents need Claude Code to start");
        assert_eq!(cli.change, Change::Clis);
    }
}
