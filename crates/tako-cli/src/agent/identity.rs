//! `tako whoami` and `tako who`.

use std::fmt::Write as _;

use anyhow::Result;
use tako_client::Client;
use tako_proto::agent::{Teammate, Who, WhoParams, Whoami, WhoamiResult};

pub(crate) async fn whoami(client: &mut Client, json: bool) -> Result<()> {
    let me = client.call::<Whoami>(&()).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&me)?);
    } else {
        print!("{}", whoami_text(&me));
    }
    Ok(())
}

pub(crate) async fn who(client: &mut Client, all: bool, json: bool) -> Result<()> {
    let team = client.call::<Who>(&WhoParams { all }).await?;
    if json {
        println!("{}", serde_json::to_string_pretty(&team)?);
    } else {
        print!("{}", who_text(&team));
    }
    Ok(())
}

fn whoami_text(me: &WhoamiResult) -> String {
    let mut out = format!("{} ({}, {})\n", me.handle, me.agent, me.agent_role);
    match &me.task {
        Some(t) => {
            let _ = writeln!(out, "task: {} {} [{}]", t.key, t.title, t.status);
        }
        None => {
            let _ = writeln!(out, "task: none (project {})", me.project);
        }
    }
    let mut line = format!("worktree: {}", me.worktree_mode);
    if let Some(w) = &me.workspace {
        line = format!("workspace: {w} · {line}");
    }
    if let Some(r) = &me.role {
        let _ = write!(line, " · role: {r}");
    }
    if me.lead {
        line.push_str(" · lead");
    }
    let _ = writeln!(out, "{line}");
    let perms = if me.permissions.is_empty() {
        "none".to_owned()
    } else {
        me.permissions.join(", ")
    };
    let _ = writeln!(out, "permissions: {perms}");
    out
}

fn who_text(team: &[Teammate]) -> String {
    if team.is_empty() {
        return "no agents on this task\n".into();
    }
    let mut out = String::new();
    for t in team {
        let mark = if t.me { "*" } else { " " };
        let who = t
            .handle
            .clone()
            .unwrap_or_else(|| format!("{} ({})", t.code_name, t.workspace));
        let mut line = format!(
            "{mark} {who}  {}  {}  {}",
            t.agent,
            t.role,
            t.status.as_deref().unwrap_or("not started")
        );
        if t.lead {
            line.push_str("  lead");
        }
        if !t.assigned {
            line.push_str("  unassigned");
        }
        match t.can_ask {
            Some(true) => line.push_str("  can ask"),
            Some(false) => line.push_str("  reply only"),
            None => {}
        }
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

#[cfg(test)]
mod tests {
    use tako_proto::agent::TaskRef;

    use super::*;

    #[test]
    fn text_output() {
        let me = WhoamiResult {
            handle: "nova@SHOP-1.be".into(),
            session_id: "s".into(),
            agent: "Nova".into(),
            code_name: "nova".into(),
            agent_role: "developer".into(),
            project: "SHOP".into(),
            task: Some(TaskRef {
                key: "SHOP-1".into(),
                title: "Fix login".into(),
                status: "in_progress".into(),
            }),
            workspace: Some("be".into()),
            worktree_mode: "shared".into(),
            role: Some("developer".into()),
            lead: true,
            permissions: vec!["may_message_user".into()],
        };
        assert_eq!(
            whoami_text(&me),
            "nova@SHOP-1.be (Nova, developer)\ntask: SHOP-1 Fix login [in_progress]\n\
             workspace: be · worktree: shared · role: developer · lead\npermissions: may_message_user\n"
        );
        let mate = Teammate {
            code_name: "kai".into(),
            agent: "Kai".into(),
            handle: None,
            workspace: "web".into(),
            role: "reviewer".into(),
            lead: false,
            status: None,
            assigned: false,
            me: false,
            can_ask: None,
        };
        assert_eq!(
            who_text(std::slice::from_ref(&mate)),
            "  kai (web)  Kai  reviewer  not started  unassigned\n"
        );
        // Whom the caller's stage may ask, as the workflow has it.
        let open = |can_ask| Teammate {
            handle: Some("kai@SHOP-1.web".into()),
            status: Some("working".into()),
            assigned: true,
            can_ask: Some(can_ask),
            ..mate.clone()
        };
        assert_eq!(
            who_text(&[open(true), open(false)]),
            "  kai@SHOP-1.web  Kai  reviewer  working  can ask\n  \
             kai@SHOP-1.web  Kai  reviewer  working  reply only\n"
        );
        assert_eq!(who_text(&[]), "no agents on this task\n");
    }
}
