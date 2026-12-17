use serde_json::{Map, Value, json};

use super::*;

fn setup() -> Setup {
    Setup {
        agents: vec![
            json!({"id": "a1", "name": "Nova", "code_name": "nova", "role": "developer",
                   "status": "active", "title": "Backend developer", "rank": 3,
                   "cli_adapter_id": "c1", "capabilities_json": "[\"rust\",\"api\"]",
                   "permissions_json": "{\"may_merge\":true}", "model": "large",
                   "extra_args": "--verbose", "default_worktree_mode": "shared",
                   "max_concurrent_sessions": 2, "reports_to_agent_id": "a2",
                   "color": "teal", "icon": "ika"}),
            json!({"id": "a2", "name": "Atlas", "code_name": "atlas", "role": "planner",
                   "status": "inactive", "rank": 1, "cli_adapter_id": "c2",
                   "capabilities_json": "[]", "permissions_json": "{}",
                   "default_worktree_mode": "own", "max_concurrent_sessions": 1}),
            json!({"id": "a3", "name": "Old", "code_name": "old", "role": "tester",
                   "status": "retired", "rank": 1, "cli_adapter_id": "c1"}),
        ],
        cli_adapters: vec![
            json!({"id": "c1", "code": "claude", "launch_cmd": "claude --session-id {resume_token}"}),
            json!({"id": "c2", "code": "codex", "launch_cmd": "codex"}),
        ],
        ..Setup::default()
    }
}

fn rows() -> WorkRows {
    WorkRows {
        sessions: vec![
            json!({"id": "s1", "agent_id": "a1", "task_id": "t1", "handle": "nova@SHOP-1.be",
                   "status": "running", "started_at": 300}),
            json!({"id": "s2", "agent_id": "a1", "task_id": "t1", "handle": "nova@SHOP-1.fe",
                   "status": "completed", "started_at": 100}),
            json!({"id": "s3", "agent_id": "a1", "task_id": null, "handle": "nova@SHOP-2",
                   "status": "failed", "started_at": 200}),
            json!({"id": "s4", "agent_id": "a2", "task_id": "t1", "handle": "atlas@SHOP-1",
                   "status": "idle", "started_at": 50}),
        ],
        tasks: vec![json!({"id": "t1", "key": "SHOP-1", "title": "CSV export"})],
    }
}

fn form(mut f: Form, values: &[(Field, &str)]) -> Form {
    for (field, v) in values {
        f.focus_on(*field);
        f.type_text(v);
    }
    f
}

fn clis() -> Vec<(String, String)> {
    vec![
        ("claude".into(), "c1".into()),
        ("codex".into(), "c2".into()),
    ]
}

#[test]
fn the_roster_reads_the_setup_rows() {
    let rows = roster(&setup(), Some(&rows()));
    assert_eq!(rows.len(), 2, "retired agents are left out");
    assert_eq!(rows[0].sub, "Backend developer · claude");
    assert_eq!(rows[0].live, 1);
    assert_eq!(
        (rows[0].character.as_str(), rows[0].color.as_str()),
        ("ika", "teal")
    );
    assert_eq!(rows[1].sub, "Planner · codex", "no title shows the role");
    assert_eq!(rows[1].status, "inactive");
    assert_eq!(rows[1].live, 1);
    // A picked character and colour stay the same for the same code name.
    assert_eq!(rows[1].character, character("", "atlas"));
    assert_ne!(rows[1].character, "human");

    let d = detail(&setup(), "a1").unwrap();
    assert_eq!(d.capabilities, ["rust", "api"]);
    assert_eq!(d.reports_to.as_deref(), Some("Atlas"));
    assert_eq!(d.cli, "claude");
    assert_eq!(
        d.launch_line(),
        "claude --session-id {resume_token} --model large --verbose"
    );
    assert!(d.flag("may_merge") && !d.flag("may_assign"));
    assert!(detail(&setup(), "a3").is_none(), "retired");
}

#[test]
fn work_splits_live_sessions_from_history() {
    let (live, done) = work(&rows(), "a1", 10);
    assert_eq!(live.len(), 1);
    assert_eq!(
        (live[0].task.as_str(), live[0].title.as_str()),
        ("SHOP-1", "CSV export")
    );
    let handles: Vec<&str> = done.iter().map(|w| w.handle.as_str()).collect();
    assert_eq!(handles, ["nova@SHOP-2", "nova@SHOP-1.fe"], "newest first");
    assert_eq!(done[0].task, "", "a session with no task");
    assert_eq!(work(&rows(), "a1", 1).1.len(), 1, "history is capped");
}

#[test]
fn the_permission_editor_flips_flags_and_tools() {
    let none = Map::new();
    let merged = toggle_flag(&none, "may_merge");
    assert_eq!(Value::Object(merged.clone()), json!({"may_merge": true}));
    assert!(
        toggle_flag(&merged, "may_merge").is_empty(),
        "off drops the key"
    );

    // Every tool is allowed until one is blocked.
    let d = detail(&setup(), "a1").unwrap();
    assert!(TOOLS.iter().all(|t| d.tool(t)));
    let no_bash = toggle_tool(&merged, "Bash");
    assert_eq!(
        no_bash["allowed_tools"],
        json!(["Read", "Edit", "WebFetch", "tako"])
    );
    assert_eq!(no_bash["may_merge"], true, "flags stay");
    assert!(!tool_allowed(&no_bash, "Bash") && tool_allowed(&no_bash, "Read"));
    // Allowing it again drops the list.
    assert_eq!(toggle_tool(&no_bash, "Bash"), merged);
    // A tool the editor doesn't offer is kept.
    let mut odd = Map::new();
    odd.insert("allowed_tools".into(), json!(["Read", "Grep"]));
    assert_eq!(
        toggle_tool(&odd, "Edit")["allowed_tools"],
        json!(["Read", "Grep", "Edit"])
    );
    assert_eq!(toggle_tool(&odd, "Read")["allowed_tools"], json!(["Grep"]));

    // The flags and tools go out as one permissions_json update.
    let SetupCall::UpdateAgent(p) = update("a1", "permissions_json", json!(no_bash)) else {
        panic!("not an update");
    };
    assert_eq!(p.id, "a1");
    assert_eq!(p.fields["permissions_json"]["may_merge"], true);
}

#[test]
fn a_new_agent_needs_a_name_a_code_name_and_a_cli() {
    let empty = Form::new_agent(vec!["claude".into(), "codex".into()]);
    assert_eq!(empty.get(Field::Role), "developer");
    assert_eq!(empty.get(Field::Cli), "claude");
    assert_eq!(empty.validate(&clis()).unwrap_err().field, Field::Name);

    let bad = form(
        empty.clone(),
        &[(Field::Name, "Nova"), (Field::CodeName, "9x")],
    );
    assert_eq!(bad.validate(&clis()).unwrap_err().field, Field::CodeName);

    // Typing a role does nothing; ← → pick one.
    let mut f = form(
        empty.clone(),
        &[
            (Field::Name, "Lyra Two"),
            (Field::Role, "xyz"),
            (Field::Capabilities, "Review, , security "),
        ],
    );
    assert_eq!(f.get(Field::Role), "developer");
    f.focus_on(Field::Role);
    f.step(false);
    f.step(false);
    assert_eq!(f.get(Field::Role), "reviewer");
    f.focus_on(Field::Cli);
    f.step(true);
    assert_eq!(f.get(Field::Cli), "codex");
    let SetupCall::CreateAgent(p) = f.validate(&clis()).unwrap() else {
        panic!("not a create");
    };
    assert_eq!(
        Value::Object(p.fields),
        json!({"code_name": "lyra-two", "name": "Lyra Two", "role": "reviewer", "rank": 2,
               "cli_adapter_id": "c2", "default_worktree_mode": "shared",
               "max_concurrent_sessions": 2, "capabilities_json": ["review", "security"],
               "permissions_json": {}})
    );

    // A CLI takod doesn't have is refused.
    let none = Form::new_agent(Vec::new());
    let none = form(none, &[(Field::Name, "Nova")]);
    assert_eq!(none.validate(&[]).unwrap_err().field, Field::Cli);

    // A planner may assign and message you from the start.
    let mut p = form(empty, &[(Field::Name, "Atlas")]);
    p.pick(Field::Role, "planner");
    let SetupCall::CreateAgent(p) = p.validate(&clis()).unwrap() else {
        panic!("not a create");
    };
    assert_eq!(
        p.fields["permissions_json"],
        json!({"may_assign": true, "may_message_user": true})
    );
}

#[test]
fn the_edit_and_rules_forms_send_updates() {
    let d = detail(&setup(), "a1").unwrap();
    let mut f = Form::edit(&d);
    assert_eq!(f.get(Field::Capabilities), "rust, api");
    f.focus_on(Field::Model);
    for _ in 0.."large".len() {
        f.backspace();
    }
    f.focus_on(Field::Name);
    f.type_text(" X");
    let SetupCall::UpdateAgent(p) = f.validate(&[]).unwrap() else {
        panic!("not an update");
    };
    assert_eq!(p.fields["name"], "Nova X");
    assert_eq!(p.fields["model"], Value::Null, "an empty model clears it");
    assert_eq!(p.fields["capabilities_json"], json!(["rust", "api"]));

    let mut cleared = Form::edit(&d);
    cleared.focus_on(Field::Name);
    for _ in 0.."Nova".len() {
        cleared.backspace();
    }
    assert_eq!(cleared.validate(&[]).unwrap_err().field, Field::Name);

    let mut r = Form::rules(&d);
    assert_eq!(r.title(), "Rules for Nova");
    r.type_text("- Write tests first\n");
    let SetupCall::UpdateAgent(p) = r.validate(&[]).unwrap() else {
        panic!("not an update");
    };
    assert_eq!(p.fields["instructions"], "- Write tests first");
}

#[test]
fn code_names_come_from_names() {
    assert_eq!(code_from("Nova"), "nova");
    assert_eq!(code_from(" Lyra  Two. "), "lyra-two");
    assert_eq!(code_from("R2·D2"), "r2d2");
    assert_eq!(cycle(&WORKTREES, "shared_aware", false), "own");
    assert_eq!(cycle(&WORKTREES, "own", true), "shared_aware");
}
