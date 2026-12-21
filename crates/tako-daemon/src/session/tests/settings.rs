//! Step 7.12: what the Settings screen changes reaches the daemon at once. A template made
//! active with `template.launch` (globally, then back to the default for one agent) shows in the
//! very next launch's instructions, with no restart.

use serde_json::{Value, json};
use tako_core::status::WorktreeMode;
use tako_proto::methods::Caller;

use super::*;

fn shared(l: &Live) -> crate::rpc::Shared {
    crate::rpc::Shared {
        db: Arc::clone(&l.db),
        events: l.registry.events().clone(),
        stop: Arc::default(),
        user_token_hash: tako_proto::token::hash("user").into(),
        sessions: Arc::clone(&l.registry),
    }
}

pub(super) fn call(s: &crate::rpc::Shared, method: &str, params: Value) -> Value {
    crate::commands::dispatch(s, &Caller::User, method, Some(params))
        .unwrap()
        .unwrap_or_else(|e| panic!("{method}: {}", e.message))
}

#[test]
fn template_and_setting_changes_reach_the_next_launch() {
    let l = live();
    let s = shared(&l);
    let (agent, project, task) = (l.f.agent, l.f.project, l.f.task);
    l.db.lock()
        .unwrap()
        .execute(
            "UPDATE agent SET cli_adapter_id = (SELECT id FROM cli_adapter WHERE code = 'claude')
             WHERE id = ?1",
            [agent.to_string()],
        )
        .unwrap();
    let session = AgentSession {
        assignment_id: None,
        project_id: project,
        agent_id: agent,
        task_id: Some(task),
        task_workspace_id: None,
        seq: 1,
        handle: "nova@SHOP-1".into(),
        status: SessionStatus::Starting,
        stop_reason: None,
        worktree_mode: WorktreeMode::Shared,
        worktree_path: "/tmp/wt".into(),
        branch: "tako/shop-1".into(),
        pid: None,
        cols: None,
        rows: None,
        resume_token: Some("0d3c3f3e-2f4b-4d47-9a51-5a0f4bb2ad11".into()),
        transcript_path: None,
        transcript_offset: 0,
        token_hash: String::new(),
        last_output_at: None,
        last_heartbeat_at: None,
        last_attached_at: None,
        started_at: None,
        stopped_at: None,
        completed_at: None,
        closed_at: None,
        closed_reason: None,
    };
    let text = || {
        let conn = l.db.lock().unwrap();
        super::super::launch::prepare(&conn, &session, false, 100)
            .unwrap()
            .instructions
            .unwrap()
    };
    let shipped = text();
    assert!(shipped.contains("SHOP-1"), "{shipped}");
    assert!(!shipped.contains("Work mode"), "{shipped}");

    // A new template changes nothing until template.launch names it.
    call(
        &s,
        "template.create",
        json!({"fields": {"kind": "launch", "name": "strict",
                "body": "STRICT {{agent.name}} {{task.key}}: {{work_mode.instructions}}"}}),
    );
    assert_eq!(text(), shipped);
    call(
        &s,
        "setting.set",
        json!({"key": "template.launch", "scope": "global", "value": "strict"}),
    );
    // The deprecated work mode variables still render, from the task's mode row.
    let strict = text();
    let mode = strict
        .strip_prefix("STRICT Nova SHOP-1: ")
        .unwrap_or_default();
    assert!(!mode.is_empty(), "{strict}");

    // An agent-scope setting wins over the global one.
    call(
        &s,
        "setting.set",
        json!({"key": "template.launch", "scope": "agent", "scope_id": agent.to_string(),
                "value": "default"}),
    );
    let back = text();
    assert_eq!(back, shipped);
}
