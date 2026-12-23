use serde_json::{Map, Value, json};

use super::*;

fn setup() -> Setup {
    Setup {
        agents: vec![
            json!({"id": "a1", "name": "Nova", "code_name": "nova", "role": "developer",
                   "status": "active", "title": "Backend developer", "rank": 3,
                   "cli_adapter_id": "c1",
                   "permissions_json": "{\"may_message_user\":true}", "model": "large",
                   "extra_args": "--verbose", "default_worktree_mode": "shared",
                   "max_concurrent_sessions": 2, "color": "teal", "icon": "ika"}),
            json!({"id": "a2", "name": "Atlas", "code_name": "atlas", "role": "planner",
                   "status": "inactive", "rank": 1, "cli_adapter_id": "c2",
                   "permissions_json": "{}",
                   "default_worktree_mode": "shared", "max_concurrent_sessions": 1}),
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
    let rows = roster(&setup(), Some(&rows()), false);
    assert_eq!(rows.len(), 2, "retired agents are left out");
    assert_eq!(roster(&setup(), None, true)[2].status, "retired");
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
    assert_eq!(rows[1].character, character("", "", "atlas"));
    assert_ne!(rows[1].character, "human");

    let d = detail(&setup(), "a1").unwrap();
    assert_eq!(d.cli, "claude");
    assert_eq!(
        d.launch_line(),
        "claude --session-id {resume_token} --model large --verbose"
    );
    assert!(d.flag(MESSAGE_USER));
    assert!(!detail(&setup(), "a2").unwrap().flag(MESSAGE_USER));
    assert_eq!(detail(&setup(), "a3").unwrap().status, "retired");
}

#[test]
fn built_in_agents_have_their_own_characters() {
    assert_eq!(character("", "lead", "lead"), "tako-lead");
    // Whatever you rename or re-role it to; a picked icon still wins.
    assert_eq!(character("", "analyst", "tako-analyst"), "tako-planner");
    assert_eq!(character("ika", "lead", "lead"), "ika");
    // Your own agent with the same code name isn't the built-in one.
    assert!(!mascot::is(&character("", "", "lead")));
}

#[test]
fn the_picker_offers_every_character_once() {
    let all = characters();
    let mut once = all.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(
        (all.len(), once.len()),
        (38, 38),
        "6 + 20 drawn, 12 dressed"
    );
    for c in &all {
        assert_eq!(character(c, "lead", "lead"), *c, "a picked one is used");
    }
    assert_eq!(character_label("tako-fox"), "Fox");
    assert_eq!(character_label("tako"), "Tako");
    // A drawn character keeps its own colour until the agent has one.
    assert_eq!(color("", "tako-fox", "nova"), "#FA8A1E");
    assert_eq!(color("teal", "tako-fox", "nova"), "teal");
}

#[test]
fn a_custom_colour_is_any_hex() {
    let d = detail(&setup(), "a1").unwrap();
    let mut f = Form::edit(&d);
    let Ok(SetupCall::UpdateAgent(p)) = f.validate(&[]) else {
        panic!("not an update");
    };
    assert!(!p.fields.contains_key("color"), "left alone, it stays");
    for (typed, saved) in [("#12abEF", "#12ABEF"), (" 12abef ", "#12ABEF")] {
        f.pick(Field::Color, typed);
        assert_eq!(f.typed_color().as_deref(), Some(saved));
        let Ok(SetupCall::UpdateAgent(p)) = f.validate(&[]) else {
            panic!("not an update");
        };
        assert_eq!((p.id.as_str(), &p.fields["color"]), ("a1", &json!(saved)));
    }
    for bad in ["#12", "teal", "#12abeg", "##12abe", "é2abe"] {
        f.pick(Field::Color, bad);
        assert_eq!(f.typed_color(), None, "{bad:?}");
        assert_eq!(f.validate(&[]).unwrap_err().field, Field::Color);
    }
    for hex in color_chart().concat() {
        assert_eq!(parse_hex(&hex).as_deref(), Some(hex.as_str()));
    }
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
fn the_permission_switch_flips_one_flag() {
    let on = toggle_flag(&Map::new(), MESSAGE_USER);
    assert_eq!(Value::Object(on.clone()), json!({"may_message_user": true}));
    assert!(
        toggle_flag(&on, MESSAGE_USER).is_empty(),
        "off drops the key"
    );
    let SetupCall::UpdateAgent(p) = update("a1", "permissions_json", json!(on)) else {
        panic!("not an update");
    };
    assert_eq!(p.id, "a1");
    assert_eq!(p.fields["permissions_json"]["may_message_user"], true);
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
        &[(Field::Name, "Lyra Two"), (Field::Role, "xyz")],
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
               "max_concurrent_sessions": 2, "permissions_json": {}})
    );

    // A CLI takod doesn't have is refused.
    let none = Form::new_agent(Vec::new());
    let none = form(none, &[(Field::Name, "Nova")]);
    assert_eq!(none.validate(&[]).unwrap_err().field, Field::Cli);

    // A planner may message you from the start.
    let mut p = form(empty, &[(Field::Name, "Atlas")]);
    p.pick(Field::Role, "planner");
    let SetupCall::CreateAgent(p) = p.validate(&clis()).unwrap() else {
        panic!("not a create");
    };
    assert_eq!(
        p.fields["permissions_json"],
        json!({"may_message_user": true})
    );
}

#[test]
fn the_edit_form_sends_the_fields_and_the_rules() {
    let d = detail(&setup(), "a1").unwrap();
    let mut f = Form::edit(&d);
    f.focus_on(Field::Model);
    for _ in 0.."large".len() {
        f.edit_key(&crate::textedit::backspace());
    }
    f.focus_on(Field::Name);
    f.type_text(" X");
    let SetupCall::UpdateAgent(p) = f.validate(&[]).unwrap() else {
        panic!("not an update");
    };
    assert_eq!(p.fields["name"], "Nova X");
    assert_eq!(p.fields["model"], Value::Null, "an empty model clears it");

    let mut cleared = Form::edit(&d);
    cleared.focus_on(Field::Name);
    for _ in 0.."Nova".len() {
        cleared.edit_key(&crate::textedit::backspace());
    }
    assert_eq!(cleared.validate(&[]).unwrap_err().field, Field::Name);

    let mut r = Form::edit(&d);
    r.focus_on(Field::Rules);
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
    let three = ["a", "b", "c"];
    assert_eq!(cycle(&three, "c", false), "a");
    assert_eq!(cycle(&three, "a", true), "c");
}
